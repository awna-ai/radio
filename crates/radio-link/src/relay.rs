//! A relay shared by networks, admitting only their registered member keys.
use iroh_relay::server::{
    Access, AccessControl, CertConfig, ClientRateLimit, ClientRequest,
    DEFAULT_CERT_RELOAD_INTERVAL, QuicConfig, RelayConfig, Server, ServerConfig, TlsConfig,
    reloading_resolver,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ffi::CString,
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
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

const FOLDER: &str = "the relay folder is not usable";
const MAX_MEMBERS: usize = 250_000;
const MAX_BYTES: u64 = 16 * 1024 * 1024;
// Per-connection placeholders, replaced by the later caps step.
const RECEIVE_RATE: u32 = 2 * 1024 * 1024;
const RECEIVE_BURST: u32 = 4 * 1024 * 1024;

#[derive(Default, Debug)]
struct State {
    networks: BTreeMap<String, HashSet<iroh::EndpointId>>,
    counts: HashMap<iroh::EndpointId, usize>,
    unreadable: BTreeSet<String>,
}
impl State {
    fn replace(&mut self, network: &str, members: Option<HashSet<iroh::EndpointId>>) {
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

/// Updates apply at the next connection. Watching another process's file changes
/// and disconnecting members removed while connected are later steps.
#[derive(Clone, Debug)]
pub struct Registry {
    folder: Arc<File>,
    state: Arc<RwLock<State>>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Network {
    members: Vec<String>,
}

fn endpoint_set(members: &[String]) -> Result<HashSet<iroh::EndpointId>, String> {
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

fn private_folder(path: &Path) -> Result<File, String> {
    // A trailing slash must not turn a symlink into an accepted directory.
    let normalized: PathBuf = path.components().collect();
    let path = normalized.as_path();
    match fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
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
    if metadata.uid() != unsafe { libc::geteuid() } || metadata.mode() & 0o077 != 0 {
        return Err(FOLDER.into());
    }
    Ok(folder)
}

fn open_at(folder: &File, name: &str, flags: i32) -> Result<File, String> {
    let name = CString::new(name).map_err(|_| FOLDER)?;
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
        return Err(FOLDER.into());
    }
    // SAFETY: openat returned a new, owned descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

impl Registry {
    pub fn open(path: &Path) -> Result<Self, String> {
        let folder = private_folder(path)?;
        let mut state = State::default();
        for entry in fs::read_dir(path).map_err(|_| FOLDER)? {
            let name = entry.map_err(|_| FOLDER)?.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let Some(id) = name
                .strip_suffix(".json")
                .filter(|id| crate::wire::hex64(id))
            else {
                continue;
            };
            match Self::load(&folder, name) {
                Ok(members) => state.replace(id, Some(members)),
                Err(_) => {
                    state.unreadable.insert(name.to_owned());
                }
            }
        }
        Ok(Self {
            folder: Arc::new(folder),
            state: Arc::new(RwLock::new(state)),
        })
    }

    fn load(folder: &File, name: &str) -> Result<HashSet<iroh::EndpointId>, String> {
        let file = open_at(folder, name, libc::O_RDONLY)?;
        let metadata = file.metadata().map_err(|_| FOLDER)?;
        // SAFETY: geteuid has no arguments or memory preconditions.
        if !metadata.is_file()
            || metadata.uid() != unsafe { libc::geteuid() }
            || metadata.mode() & 0o7777 != 0o600
            || metadata.len() > MAX_BYTES
        {
            return Err(FOLDER.into());
        }
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| FOLDER)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(FOLDER.into());
        }
        let network: Network = serde_json::from_slice(&bytes).map_err(|_| FOLDER)?;
        endpoint_set(&network.members)
    }

    pub fn admit(&self, network: &str, members: &[String]) -> Result<(), String> {
        if !crate::wire::hex64(network) {
            return Err("not a network".into());
        }
        let set = endpoint_set(members)?;
        let bytes = serde_json::to_vec(&Network {
            members: members.to_vec(),
        })
        .map_err(|_| FOLDER)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err("too many members".into());
        }
        // Serialize disk writes with the in-memory swap across all clones.
        let mut state = self.state.write().map_err(|_| FOLDER)?;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let temporary = format!(
            ".{network}.{}-{}",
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
            file.write_all(&bytes).map_err(|_| FOLDER)?;
            file.sync_all().map_err(|_| FOLDER)?;
            let from = CString::new(temporary.as_str()).map_err(|_| FOLDER)?;
            let to = CString::new(format!("{network}.json")).map_err(|_| FOLDER)?;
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
            let _ = self.unlink(&temporary);
            return Err(error.into());
        }
        state.replace(network, Some(set));
        Ok(())
    }

    fn unlink(&self, name: &str) -> Result<bool, String> {
        let name = CString::new(name).map_err(|_| FOLDER)?;
        // SAFETY: name is terminated and folder is a live directory descriptor.
        if unsafe { libc::unlinkat(self.folder.as_raw_fd(), name.as_ptr(), 0) } == 0 {
            return Ok(true);
        }
        if std::io::Error::last_os_error().kind() == std::io::ErrorKind::NotFound {
            return Ok(false);
        }
        Err(FOLDER.into())
    }

    pub fn remove(&self, network: &str) -> Result<bool, String> {
        if !crate::wire::hex64(network) {
            return Err("not a network".into());
        }
        let mut state = self.state.write().map_err(|_| FOLDER)?;
        let removed = self.unlink(&format!("{network}.json"))?;
        let existed = state.networks.contains_key(network);
        state.replace(network, None);
        Ok(removed || existed)
    }

    pub fn allows(&self, endpoint: &iroh::EndpointId) -> bool {
        self.state
            .read()
            .is_ok_and(|state| state.counts.contains_key(endpoint))
    }
    pub fn networks(&self) -> Vec<(String, usize)> {
        self.state
            .read()
            .expect("registry lock poisoned")
            .networks
            .iter()
            .map(|(id, members)| (id.clone(), members.len()))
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
            Access::Deny { reason: None }
        }
    }
}

pub struct RelayOptions {
    pub http: SocketAddr,
    /// Certificate chain PEM, key PEM, HTTPS bind address and QUIC bind address.
    pub tls: Option<(PathBuf, PathBuf, SocketAddr, SocketAddr)>,
}

pub async fn serve(options: RelayOptions, registry: Registry) -> Result<Server, String> {
    let mut relay = RelayConfig::new(options.http);
    relay.access = Arc::new(RelayAccess(registry));
    let mut rate = ClientRateLimit::new(NonZeroU32::new(RECEIVE_RATE).unwrap());
    rate.max_burst_bytes = NonZeroU32::new(RECEIVE_BURST);
    relay.limits.client_rx = Some(rate);
    let mut config = ServerConfig::default();
    if let Some((cert, key, https, quic)) = options.tls {
        let builder = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|_| "TLS is not usable")?
        .with_no_client_auth();
        let resolver = reloading_resolver(
            builder.crypto_provider(),
            cert,
            key,
            DEFAULT_CERT_RELOAD_INTERVAL,
        )
        .await
        .map_err(|_| "the relay certificate is not usable")?;
        relay.tls = Some(TlsConfig::new(
            https,
            CertConfig::Manual {
                server_config: builder.with_cert_resolver(resolver),
            },
        ));
        config.quic = Some(QuicConfig::new(quic));
    }
    config.relay = Some(relay);
    Server::spawn(config)
        .await
        .map_err(|_| "the relay could not start".into())
}

#[cfg(test)]
#[path = "relay_tests.rs"]
mod tests;
