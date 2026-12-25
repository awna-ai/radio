//! A relay shared by networks, admitting only their registered member keys.
use iroh_relay::server::{
    Access, AccessControl, ClientRateLimit, ClientRequest, DEFAULT_CERT_RELOAD_INTERVAL,
    QuicConfig, Server, ServerConfig, reloading_resolver,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ffi::{CStr, CString},
    fs::{self, DirBuilder, File, OpenOptions},
    io::{Read, Write},
    net::SocketAddr,
    num::NonZeroU32,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
compile_error!("the relay registry supports macOS and Linux only");

const FOLDER: &str = "the relay folder is not usable";
pub const MAX_MEMBERS: usize = 250_000;
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const TOKEN_BYTES_MAX: u64 = 64 * 1024;
pub const TOKEN_TTL_DEFAULT: u64 = 86_400;
pub const TOKEN_TTL_MIN: u64 = 60;
pub const TOKEN_TTL_MAX: u64 = 604_800;
pub const TOKENS_MAX: usize = 64;
pub const MEMBERS_DEFAULT: u32 = 1_000;
pub const NETWORK_RATE_DEFAULT: u32 = 4 * 1024 * 1024;
pub const NETWORK_RATE_MIN: u32 = 64 * 1024;
pub const NETWORK_RATE_MAX: u32 = 1024 * 1024 * 1024;
pub const ENDPOINT_CONNECTIONS_MAX: usize = 4;
pub const PER_IP_DEFAULT: usize = 64;
pub const PER_IP_MAX: usize = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub members: u32,
    pub rate: u32,
}
impl Limits {
    pub const DEFAULT: Self = Self {
        members: MEMBERS_DEFAULT,
        rate: NETWORK_RATE_DEFAULT,
    };

    /// A network without stored limits (one registered before caps, or written by
    /// `Registry::admit`) keeps the old member ceiling.
    pub const LEGACY: Self = Self {
        members: MAX_MEMBERS as u32,
        rate: NETWORK_RATE_DEFAULT,
    };

    pub fn valid(self) -> bool {
        (1..=MAX_MEMBERS as u32).contains(&self.members)
            && (NETWORK_RATE_MIN..=NETWORK_RATE_MAX).contains(&self.rate)
    }

    fn budget(self) -> Result<Arc<Mutex<iroh_relay::server::streams::Bucket>>, String> {
        let bucket = iroh_relay::server::streams::Bucket::new(
            self.rate.saturating_mul(2) as i64,
            self.rate as i64,
            std::time::Duration::from_millis(100),
        )
        .map_err(|_| FOLDER)?;
        Ok(Arc::new(Mutex::new(bucket)))
    }
}

// These cap one connection; the shared network budget caps the network.
const RECEIVE_RATE: u32 = 2 * 1024 * 1024;
const RECEIVE_BURST: u32 = 4 * 1024 * 1024;

#[derive(Default, Debug)]
struct State {
    networks: BTreeMap<String, HashSet<iroh::EndpointId>>,
    counts: HashMap<iroh::EndpointId, usize>,
    unreadable: BTreeSet<String>,
    data: BTreeMap<String, Network>,
    budgets: BTreeMap<String, (Limits, Arc<Mutex<iroh_relay::server::streams::Bucket>>)>,
}
impl State {
    fn budget(&mut self, id: &str, limits: Limits) -> Result<(), String> {
        if self.budgets.get(id).is_none_or(|(old, _)| *old != limits) {
            self.budgets.insert(id.into(), (limits, limits.budget()?));
        }
        Ok(())
    }
    fn replace(&mut self, network: &str, members: Option<HashSet<iroh::EndpointId>>) {
        self.data.remove(network);
        if members.is_none() {
            self.budgets.remove(network);
        }
        if let Some(old) = self.networks.remove(network) {
            for id in old {
                let count = self
                    .counts
                    .get_mut(&id)
                    .expect("a stored member has a count");
                *count -= 1;
                if *count == 0 {
                    self.counts.remove(&id);
                }
            }
        }
        if let Some(members) = members {
            for id in &members {
                *self.counts.entry(*id).or_default() += 1;
            }
            self.networks.insert(network.to_owned(), members);
        }
        self.unreadable.remove(&format!("{network}.json"));
    }
}

/// Admission reads memory; registry changes take effect without restarting.
#[derive(Clone, Debug)]
pub struct Registry {
    folder: Arc<File>,
    writers: Arc<Mutex<()>>,
    state: Arc<RwLock<State>>,
    #[cfg(test)]
    fail_folder_sync: Arc<std::sync::atomic::AtomicBool>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Network {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    limits: Option<Limits>,
    #[serde(deserialize_with = "member_set")]
    members: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    record: Option<crate::fleet::FleetRecord>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    removed: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    out: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    notices: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    out_version: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    out_epoch: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    out_record: u64,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    seen: BTreeSet<(String, u64)>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    held: BTreeSet<(String, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    admissions: Vec<(String, u64)>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    inviters: BTreeMap<String, String>,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

impl Network {
    fn carried(&self) -> Result<HashSet<iroh::EndpointId>, String> {
        endpoint_set(
            self.members
                .iter()
                .filter(|key| self.carries(key))
                .collect::<Vec<_>>()
                .into_iter(),
        )
    }

    fn carries(&self, key: &str) -> bool {
        self.members.contains(key)
            && (!self.out.contains(key)
                || self
                    .record
                    .as_ref()
                    .is_some_and(|record| record.body.founder == key))
    }

    fn limits(&self) -> Limits {
        self.limits.unwrap_or(Limits::LEGACY)
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Tokens {
    tokens: Vec<Token>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Token {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    limits: Option<Limits>,
    hash: String,
    expires: u64,
}

fn token_hash(token: &str) -> String {
    data_encoding::HEXLOWER.encode(&Sha256::digest(token.as_bytes()))
}

fn member_set<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeSet<String>, D::Error> {
    let members = Vec::<String>::deserialize(deserializer)?;
    let count = members.len();
    let set: BTreeSet<_> = members.into_iter().collect();
    if set.len() != count {
        return Err(serde::de::Error::custom("not an endpoint id"));
    }
    Ok(set)
}

fn endpoint_set<'a>(
    members: impl ExactSizeIterator<Item = &'a String>,
) -> Result<HashSet<iroh::EndpointId>, String> {
    if members.len() > MAX_MEMBERS {
        return Err("too many members".into());
    }
    let mut set = HashSet::with_capacity(members.len());
    for member in members {
        if !crate::wire::hex64(member) {
            return Err("not an endpoint id".into());
        }
        let id = member.parse().map_err(|_| "not an endpoint id")?;
        if !set.insert(id) {
            return Err("not an endpoint id".into());
        }
    }
    Ok(set)
}

fn private_folder(path: &Path, create: bool) -> Result<File, String> {
    // A trailing slash must not turn a symlink into an accepted directory.
    let normalized: PathBuf = path.components().collect();
    let path = normalized.as_path();
    match fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(error) if create && error.kind() == std::io::ErrorKind::NotFound => {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(path)
                .map_err(|_| FOLDER)?;
        }
        Err(_) => return Err(FOLDER.into()),
    }
    let folder = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| FOLDER)?;
    let metadata = folder.metadata().map_err(|_| FOLDER)?;
    // SAFETY: geteuid has no arguments or memory preconditions.
    if metadata.uid() != unsafe { libc::geteuid() } || metadata.mode() & 0o7777 != 0o700 {
        return Err(FOLDER.into());
    }
    Ok(folder)
}

struct Directory(*mut libc::DIR);
impl Drop for Directory {
    fn drop(&mut self) {
        // SAFETY: fdopendir transferred ownership of the duplicated descriptor to this stream.
        unsafe { libc::closedir(self.0) };
    }
}

// The mutex orders clones sharing a descriptor; flock orders separately opened registries.
struct FolderLock<'a>(&'a File);
impl<'a> FolderLock<'a> {
    fn acquire(folder: &'a File) -> Result<Self, String> {
        loop {
            // SAFETY: folder is a live directory descriptor, held for the guard's lifetime.
            if unsafe { libc::flock(folder.as_raw_fd(), libc::LOCK_EX) } == 0 {
                return Ok(Self(folder));
            }
            if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                return Err(FOLDER.into());
            }
        }
    }
}
impl Drop for FolderLock<'_> {
    fn drop(&mut self) {
        loop {
            // SAFETY: the guard still borrows the live descriptor on which it acquired the lock.
            if unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) } == 0
                || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
            {
                break;
            }
        }
    }
}

fn folder_names(folder: &File) -> Result<Vec<String>, String> {
    // SAFETY: folder is live; fcntl returns a new close-on-exec descriptor, owned here
    // until fdopendir succeeds.
    let fd = unsafe { libc::fcntl(folder.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
    if fd < 0 {
        return Err(FOLDER.into());
    }
    // SAFETY: fd is a newly duplicated directory descriptor.
    let stream = unsafe { libc::fdopendir(fd) };
    if stream.is_null() {
        // SAFETY: fdopendir failed, so fd is still ours.
        unsafe { libc::close(fd) };
        return Err(FOLDER.into());
    }
    let stream = Directory(stream);
    let mut names = Vec::new();
    loop {
        // SAFETY: the errno pointer is thread-local and valid on each supported platform.
        #[cfg(target_os = "macos")]
        unsafe {
            *libc::__error() = 0
        };
        #[cfg(target_os = "linux")]
        unsafe {
            *libc::__errno_location() = 0
        };
        // SAFETY: the directory stream is owned here; its entry remains valid until the next call.
        let entry = unsafe { libc::readdir(stream.0) };
        if entry.is_null() {
            if std::io::Error::last_os_error().raw_os_error() != Some(0) {
                return Err(FOLDER.into());
            }
            break;
        }
        // SAFETY: readdir supplies a NUL-terminated d_name for this entry.
        if let Ok(name) = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_str() {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

fn stale_temp(name: &str) -> bool {
    let Some((network, suffix)) = name.strip_prefix('.').and_then(|s| s.split_once('.')) else {
        return false;
    };
    let Some((pid, counter)) = suffix.split_once('-') else {
        return false;
    };
    (crate::wire::hex64(network) || network == "tokens")
        && !pid.is_empty()
        && pid.bytes().all(|b| b.is_ascii_digit())
        && !counter.is_empty()
        && counter.bytes().all(|b| b.is_ascii_digit())
}

fn regular_at(folder: &File, name: &str) -> Result<bool, String> {
    let name = CString::new(name).map_err(|_| FOLDER)?;
    let mut metadata = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: name is terminated, folder is live and metadata has room for one stat result.
    if unsafe {
        libc::fstatat(
            folder.as_raw_fd(),
            name.as_ptr(),
            metadata.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        if std::io::Error::last_os_error().kind() == std::io::ErrorKind::NotFound {
            return Ok(false);
        }
        return Err(FOLDER.into());
    }
    // SAFETY: fstatat succeeded and initialized metadata.
    Ok(unsafe { metadata.assume_init() }.st_mode & libc::S_IFMT == libc::S_IFREG)
}

fn unlink_at(folder: &File, name: &str) -> Result<bool, String> {
    let name = CString::new(name).map_err(|_| FOLDER)?;
    // SAFETY: name is terminated and folder is a live directory descriptor.
    if unsafe { libc::unlinkat(folder.as_raw_fd(), name.as_ptr(), 0) } == 0 {
        return Ok(true);
    }
    if std::io::Error::last_os_error().kind() == std::io::ErrorKind::NotFound {
        return Ok(false);
    }
    Err(FOLDER.into())
}

fn sweep_temp(folder: &File, name: &str) -> Result<bool, String> {
    if !stale_temp(name) || !regular_at(folder, name)? {
        return Ok(false);
    }
    if unlink_at(folder, name)? {
        folder.sync_all().map_err(|_| FOLDER)?;
    }
    Ok(true)
}

fn open_at(folder: &File, name: &str, flags: i32) -> Result<File, String> {
    try_open_at(folder, name, flags).map_err(|_| FOLDER.into())
}

fn try_open_at(folder: &File, name: &str, flags: i32) -> std::io::Result<File> {
    let name = CString::new(name)?;
    // SAFETY: folder is live and name is a terminated filename. The returned fd is owned here.
    let fd = unsafe {
        libc::openat(
            folder.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            0o600,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: openat returned a new, owned descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn private_bytes(file: File, maximum: u64) -> Result<Vec<u8>, String> {
    let metadata = file.metadata().map_err(|_| FOLDER)?;
    // SAFETY: geteuid has no arguments or memory preconditions.
    if !metadata.is_file()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o7777 != 0o600
        || metadata.len() > maximum
    {
        return Err(FOLDER.into());
    }
    let mut bytes = Vec::new();
    file.take(maximum + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| FOLDER)?;
    if bytes.len() as u64 > maximum {
        return Err(FOLDER.into());
    }
    Ok(bytes)
}

impl Registry {
    pub fn mint_token(&self, ttl: u64, now: u64, limits: Limits) -> Result<String, String> {
        if !(TOKEN_TTL_MIN..=TOKEN_TTL_MAX).contains(&ttl) {
            return Err("not a token lifetime".into());
        }
        if !limits.valid() {
            return Err(FOLDER.into());
        }
        let expires = now.checked_add(ttl).ok_or("not a token lifetime")?;
        let _writer = self.writers.lock().map_err(|_| FOLDER)?;
        let _folder_lock = FolderLock::acquire(&self.folder)?;
        let mut tokens = self.load_tokens()?;
        tokens.tokens.retain(|token| token.expires > now);
        if tokens.tokens.len() >= TOKENS_MAX {
            return Err("too many live tokens".into());
        }
        let mut secret = [0u8; 32];
        getrandom::fill(&mut secret).map_err(|_| "could not make a token")?;
        let token = format!("rt1.{}", data_encoding::HEXLOWER.encode(&secret));
        tokens.tokens.push(Token {
            limits: Some(limits),
            hash: token_hash(&token),
            expires,
        });
        self.write_tokens(&tokens)?;
        Ok(token)
    }

    /// Registration uses this to spend the operator's single-use admit token.
    pub fn spend_token(&self, token: &str, now: u64) -> Result<(), String> {
        if !crate::relay_client::relay_token(token) {
            return Err("not a live token".into());
        }
        let _writer = self.writers.lock().map_err(|_| FOLDER)?;
        let _folder_lock = FolderLock::acquire(&self.folder)?;
        self.spend_token_locked(token, now)
    }

    fn spend_token_locked(&self, token: &str, now: u64) -> Result<(), String> {
        let mut tokens = self.load_tokens()?;
        let hash = token_hash(token);
        let index = tokens
            .tokens
            .iter()
            .position(|entry| entry.hash == hash && entry.expires > now)
            .ok_or("not a live token")?;
        tokens.tokens.remove(index);
        tokens.tokens.retain(|entry| entry.expires > now);
        self.write_tokens(&tokens)
    }

    pub fn live_tokens(&self, now: u64) -> Result<usize, String> {
        let _writer = self.writers.lock().map_err(|_| FOLDER)?;
        let _folder_lock = FolderLock::acquire(&self.folder)?;
        Ok(self
            .load_tokens()?
            .tokens
            .iter()
            .filter(|token| token.expires > now)
            .count())
    }

    fn load_tokens(&self) -> Result<Tokens, String> {
        let file = match try_open_at(&self.folder, "tokens.json", libc::O_RDONLY) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Tokens::default());
            }
            Err(_) => return Err(FOLDER.into()),
        };
        let bytes = private_bytes(file, TOKEN_BYTES_MAX)?;
        let tokens: Tokens = serde_json::from_slice(&bytes).map_err(|_| FOLDER)?;
        let mut hashes = HashSet::new();
        if tokens.tokens.len() > TOKENS_MAX
            || tokens.tokens.iter().any(|token| {
                !token.limits.unwrap_or(Limits::DEFAULT).valid()
                    || !crate::wire::hex64(&token.hash)
                    || !hashes.insert(&token.hash)
            })
        {
            return Err(FOLDER.into());
        }
        Ok(tokens)
    }

    fn write_tokens(&self, tokens: &Tokens) -> Result<(), String> {
        let bytes = serde_json::to_vec(tokens).map_err(|_| FOLDER)?;
        self.write_file("tokens", &bytes)?;
        self.sync_folder()
    }

    pub fn open_existing(path: &Path) -> Result<Self, String> {
        Self::from_folder(private_folder(path, false)?, false)
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        Self::from_folder(private_folder(path, true)?, true)
    }

    fn from_folder(folder: File, sweep: bool) -> Result<Self, String> {
        let mut state = State::default();
        let folder_lock = sweep.then(|| FolderLock::acquire(&folder)).transpose()?;
        for name in folder_names(&folder)? {
            if sweep && sweep_temp(&folder, &name)? {
                continue;
            }
            let Some(id) = name
                .strip_suffix(".json")
                .filter(|id| crate::wire::hex64(id))
            else {
                continue;
            };
            match Self::load(&folder, &name) {
                Ok(data) => {
                    state.budget(id, data.limits())?;
                    state.replace(id, Some(data.carried()?));
                    state.data.insert(id.to_owned(), data);
                }
                Err(_) => {
                    state.unreadable.insert(name.to_owned());
                }
            }
        }
        drop(folder_lock);
        Ok(Self {
            folder: Arc::new(folder),
            writers: Arc::new(Mutex::new(())),
            state: Arc::new(RwLock::new(state)),
            #[cfg(test)]
            fail_folder_sync: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        })
    }

    fn sync_folder(&self) -> Result<(), String> {
        #[cfg(test)]
        if self.fail_folder_sync.load(Ordering::Relaxed) {
            return Err(FOLDER.into());
        }
        self.folder.sync_all().map_err(|_| FOLDER.into())
    }

    fn load(folder: &File, name: &str) -> Result<Network, String> {
        let file = open_at(folder, name, libc::O_RDONLY)?;
        let bytes = private_bytes(file, MAX_BYTES)?;
        let network: Network = serde_json::from_slice(&bytes).map_err(|_| FOLDER)?;
        network.validate()?;
        if network
            .record
            .as_ref()
            .is_some_and(|record| name != format!("{}.json", record.body.id))
        {
            return Err(FOLDER.into());
        }
        Ok(network)
    }

    pub fn admit(&self, network: &str, members: &[String]) -> Result<(), String> {
        if !crate::wire::hex64(network) {
            return Err("not a network".into());
        }
        let set = endpoint_set(members.iter())?;
        let data = Network {
            members: members.iter().cloned().collect(),
            ..Network::default()
        };
        data.validate()?;
        let bytes = serde_json::to_vec(&data).map_err(|_| FOLDER)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err("too many members".into());
        }
        // Order writers across clones without making connection checks wait on disk.
        let _writer = self.writers.lock().map_err(|_| FOLDER)?;
        let _folder_lock = FolderLock::acquire(&self.folder)?;
        self.write_file(network, &bytes)?;
        let mut state = self.state.write().map_err(|_| FOLDER)?;
        state.budget(network, data.limits())?;
        state.replace(network, Some(set));
        state.data.insert(network.to_owned(), data);
        drop(state);
        self.sync_folder()
    }

    fn write_file(&self, stem: &str, bytes: &[u8]) -> Result<(), String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let temporary = format!(
            ".{stem}.{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let mut file = open_at(
            &self.folder,
            &temporary,
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
        )?;
        let result = (|| {
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(|_| FOLDER)?;
            file.write_all(bytes).map_err(|_| FOLDER)?;
            file.sync_all().map_err(|_| FOLDER)?;
            let from = CString::new(temporary.as_str()).map_err(|_| FOLDER)?;
            let to = CString::new(format!("{stem}.json")).map_err(|_| FOLDER)?;
            // SAFETY: both names are terminated and both descriptors refer to our held directory.
            if unsafe {
                libc::renameat(
                    self.folder.as_raw_fd(),
                    from.as_ptr(),
                    self.folder.as_raw_fd(),
                    to.as_ptr(),
                )
            } != 0
            {
                return Err(FOLDER);
            }
            Ok(())
        })();
        if let Err(error) = result {
            let _ = unlink_at(&self.folder, &temporary);
            return Err(error.into());
        }
        Ok(())
    }

    pub fn remove(&self, network: &str) -> Result<bool, String> {
        if !crate::wire::hex64(network) {
            return Err("not a network".into());
        }
        let _writer = self.writers.lock().map_err(|_| FOLDER)?;
        let _folder_lock = FolderLock::acquire(&self.folder)?;
        let removed = unlink_at(&self.folder, &format!("{network}.json"))?;
        let mut state = self.state.write().map_err(|_| FOLDER)?;
        let existed = state.networks.contains_key(network);
        state.replace(network, None);
        drop(state);
        if removed {
            self.sync_folder()?;
        }
        Ok(removed || existed)
    }

    pub fn notice(&self, endpoint: &iroh::EndpointId) -> Option<String> {
        let state = self.state.read().ok()?;
        let key = endpoint.to_string();
        state.data.iter().find_map(|(network, data)| {
            if data.record.is_none() || !data.members.contains(&key) || data.carries(&key) {
                return None;
            }
            let notice = crate::relay_out::Notice {
                network: network.clone(),
                epoch: data.out_epoch,
                record: data.out_record,
                signature: data.notices.get(&key)?.clone(),
            };
            serde_json::to_string(&notice).ok()
        })
    }

    pub fn allows(&self, endpoint: &iroh::EndpointId) -> bool {
        self.state
            .read()
            .is_ok_and(|state| state.counts.contains_key(endpoint))
    }
    pub(crate) fn budgets(
        &self,
        endpoint: &iroh::EndpointId,
    ) -> Vec<Arc<Mutex<iroh_relay::server::streams::Bucket>>> {
        let Ok(state) = self.state.read() else {
            return vec![];
        };
        state
            .networks
            .iter()
            .filter(|(_, members)| members.contains(endpoint))
            .filter_map(|(id, _)| state.budgets.get(id).map(|(_, budget)| budget.clone()))
            .collect()
    }

    pub fn networks(&self) -> Vec<(String, usize, Limits)> {
        let state = self.state.read().expect("registry lock poisoned");
        state
            .networks
            .iter()
            .map(|(id, members)| {
                (
                    id.clone(),
                    state
                        .data
                        .get(id)
                        .map_or(members.len(), |data| data.members.len()),
                    state
                        .data
                        .get(id)
                        .map(Network::limits)
                        .unwrap_or(Limits::LEGACY),
                )
            })
            .collect()
    }
    pub fn unreadable(&self) -> Vec<String> {
        self.state
            .read()
            .expect("registry lock poisoned")
            .unreadable
            .iter()
            .cloned()
            .collect()
    }
}

#[derive(Debug)]
pub struct RelayAccess(pub Registry);
impl AccessControl for RelayAccess {
    async fn on_connect(&self, request: &ClientRequest) -> Access {
        if self.0.allows(&request.endpoint_id()) {
            Access::Allow
        } else {
            Access::Deny {
                reason: self.0.notice(&request.endpoint_id()),
            }
        }
    }
}

/// Whether a URL follows the shared relay-name rule.
pub fn relay_url(url: &str) -> bool {
    crate::code::relay_name(url)
}

pub struct RelayOptions {
    pub per_ip: usize,
    pub url: Option<String>,
    pub http: SocketAddr,
    pub tls: Option<Tls>,
}

pub struct Tls {
    pub cert: PathBuf,
    pub key: PathBuf,
    pub https: SocketAddr,
    pub quic: Option<SocketAddr>,
}

fn private_tls_key(path: &Path) -> Result<File, String> {
    const CERTIFICATE: &str = "the relay certificate is not usable";
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| CERTIFICATE)?;
    let metadata = file.metadata().map_err(|_| CERTIFICATE)?;
    // SAFETY: geteuid has no arguments or memory preconditions.
    if !metadata.is_file()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o077 != 0
    {
        return Err(CERTIFICATE.into());
    }
    Ok(file)
}

pub struct RelayServer {
    http: SocketAddr,
    https: Option<SocketAddr>,
    tasks: tokio::task::JoinSet<()>,
    ctx: Arc<crate::relay_http::Ctx>,
    quic: Option<Server>,
}

impl std::fmt::Debug for RelayServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelayServer")
            .field("http", &self.http)
            .field("https", &self.https)
            .field("quic", &self.quic_addr())
            .finish_non_exhaustive()
    }
}

impl RelayServer {
    #[cfg(test)]
    pub(crate) fn receive_limit(&self) -> Option<ClientRateLimit> {
        self.ctx.rate
    }

    pub fn http_addr(&self) -> Option<SocketAddr> {
        Some(self.http)
    }
    pub fn https_addr(&self) -> Option<SocketAddr> {
        self.https
    }
    pub fn quic_addr(&self) -> Option<SocketAddr> {
        self.quic.as_ref().and_then(Server::quic_addr)
    }
    pub async fn join(&mut self) {
        if let Some(quic) = &mut self.quic {
            tokio::select! { _ = self.tasks.join_next() => {}, _ = quic.join() => {} }
        } else {
            self.tasks.join_next().await;
        }
    }
    pub async fn shutdown(mut self) -> Result<(), String> {
        self.tasks.abort_all();
        while self.tasks.join_next().await.is_some() {}
        self.ctx.shutdown_upgrades().await;
        self.ctx.clients.shutdown().await;
        if let Some(quic) = self.quic {
            quic.shutdown()
                .await
                .map_err(|_| "the relay could not shut down")?;
        }
        Ok(())
    }
}

pub async fn serve(options: RelayOptions, registry: Registry) -> Result<RelayServer, String> {
    serve_with(options, registry, crate::relay_http::ESTABLISH_TIMEOUT).await
}

async fn serve_with(
    options: RelayOptions,
    registry: Registry,
    establish: std::time::Duration,
) -> Result<RelayServer, String> {
    if !(1..=PER_IP_MAX).contains(&options.per_ip) {
        return Err("not a per-address connection limit".into());
    }
    let mut tls_config = None;
    let mut https_addr = None;
    let mut quic_addr = None;
    if let Some(Tls {
        cert,
        key,
        https,
        quic,
    }) = options.tls
    {
        let _key_file = private_tls_key(&key)?;
        let builder = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|_| "TLS is not usable")?
        .with_no_client_auth();
        // This checks the initial key only: the resolver reopens its path on reload.
        let resolver = reloading_resolver(
            builder.crypto_provider(),
            cert,
            key,
            DEFAULT_CERT_RELOAD_INTERVAL,
        )
        .await
        .map_err(|_| "the relay certificate is not usable")?;
        tls_config = Some(builder.with_cert_resolver(resolver));
        https_addr = Some(https);
        quic_addr = quic;
    }
    let http = tokio::net::TcpListener::bind(options.http)
        .await
        .map_err(|_| "the relay could not start")?;
    let http_addr = http.local_addr().map_err(|_| "the relay could not start")?;
    let https = if let Some(addr) = https_addr {
        Some(
            tokio::net::TcpListener::bind(addr)
                .await
                .map_err(|_| "the relay could not start")?,
        )
    } else {
        None
    };
    let https_addr = https
        .as_ref()
        .map(|listener| listener.local_addr())
        .transpose()
        .map_err(|_| "the relay could not start")?;
    let quic = if let Some(bind_addr) = quic_addr {
        let mut config = QuicConfig::new(bind_addr);
        config.server_config = tls_config.clone();
        let mut server_config = ServerConfig::default();
        server_config.relay = None;
        server_config.quic = Some(config);
        Some(
            Server::spawn(server_config)
                .await
                .map_err(|_| "the relay could not start")?,
        )
    } else {
        None
    };
    let clients = iroh_relay::server::clients::Clients::default();
    let mut rate =
        ClientRateLimit::new(NonZeroU32::new(RECEIVE_RATE).ok_or("the relay could not start")?);
    rate.max_burst_bytes = NonZeroU32::new(RECEIVE_BURST);
    let ctx = Arc::new(crate::relay_http::Ctx {
        clients,
        endpoints: Arc::default(),
        ips: Arc::default(),
        per_ip: options.per_ip,
        upgrades: Mutex::new(Some(tokio::task::JoinSet::new())),
        key_cache: iroh_relay::KeyCache::new(iroh_relay::defaults::DEFAULT_KEY_CACHE_CAPACITY),
        access: Arc::new(RelayAccess(registry.clone())),
        registry,
        url: options.url,
        metrics: Arc::new(iroh_relay::server::Metrics::default()),
        rate: Some(rate),
        establish,
        tls: tls_config.is_some(),
    });
    let mut tasks = tokio::task::JoinSet::new();
    tasks.spawn(crate::relay_http::accept_loop(
        http,
        None,
        ctx.clone(),
        https.is_none(),
    ));
    if let (Some(listener), Some(config)) = (https, tls_config) {
        tasks.spawn(crate::relay_http::accept_loop(
            listener,
            Some(Arc::new(config)),
            ctx.clone(),
            true,
        ));
    }
    Ok(RelayServer {
        http: http_addr,
        https: https_addr,
        tasks,
        ctx,
        quic,
    })
}

#[cfg(test)]
#[path = "relay_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "relay_register_tests.rs"]
mod register_tests;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    BadRequest(&'static str),
    Forbidden(&'static str),
    NotFound,
    Conflict,
    Folder,
    FolderAfterUpdate(Vec<iroh::EndpointId>),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordOutcome {
    Applied,
    Already,
    Refused(&'static str),
}
#[path = "relay_registration.rs"]
mod registration;
