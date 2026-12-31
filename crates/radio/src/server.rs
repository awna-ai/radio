mod blocks;
mod hides;
mod left_networks;
mod link_ops;
mod marks;
mod moderation_ops;
mod mutes;
mod name_ops;
mod network_links;
mod quotes;
mod rate_ops;
mod relay_ops;
mod relay_push;
mod room_cache;
mod room_checks;
mod room_home;
mod room_outbox;
mod room_push;
mod shared_links;
use crate::confirm::{self, Ask, HumanRoom, HumanText, HumanWrite, Step, StepKind};
use crate::deliberation::{NOT_DELIBERATION, NOT_SEAT, Record, TIME_BOX};
use crate::install::{FileLock, names_file};
use crate::log::{Field, Log};
use marks::asks_person;
pub use marks::{Stopped, changes_mark};
use radio_client::{
    Computer, Delivery, Fleet, HeldConvene, JoinCodeInfo, Member, Message, OPS, PROTOCOL_MAJOR,
    PROTOCOL_MINOR, Protocol, REQUEST_MAX_BYTES, Request, Response, Room, StatusLine,
};
use radio_link::fleet_db::Role;
use radio_panels::TimeBox;
use radio_rooms::{
    Author, Belongs, Counted, HeldKind, HeldRoom, HeldWrite, LeakCheck, OWNED, READ_MAX, RoomRow,
    RoomStore,
};
use relay_ops::WaitingRelay;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Write},
    net::IpAddr,
    os::{
        fd::AsRawFd,
        unix::{
            fs::{FileTypeExt, OpenOptionsExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// The protocol majors this daemon serves.
pub const SUPPORTED_MAJORS: &[u32] = &[1];
const TIMEOUT: Duration = Duration::from_secs(5);
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);
/// How often requests have the room store tidied.
const TIDY: Duration = Duration::from_secs(3600);
const NOT_REQUEST: &str = "not a request";
const TOO_LONG: &str = "the request is too long";
const TOOK_TOO_LONG: &str = "the request took too long";
const REFUSED: &str = "refused: another user";
const REMOVED_HERE: &str = "this computer was removed from that network";
const UNKNOWN_ROOMS: &str =
    "this computer still holds rooms of a network with that id, and not that network's keys";
const UNBOUND: &str = "radio.sock could not be set up";
pub const SHARED_NO_MEMBERS: &str = "a shared computer has no members of its own";
pub const SHARED_NO_ROOMS: &str = "a shared computer holds no rooms of its own";
pub const NO_INVITATIONS: &str = "the room takes no invitations";
const SHARED_READ_ONLY: &str =
    "the link between the room's two networks doesn't count here, so the room is read only";
pub const NO_PARTICIPANTS: &str = "the room has no participants";
pub const NOT_COMPUTER_ID: &str = "not a computer id";
pub const NOT_NETWORK_MEMBER: &str = "that computer is not a member of the network";
pub const SHARED_ROOMS_ONLY: &str = "a shared computer's personal networks carry rooms only";
pub const LATER_PORT_ONLY: &str = "--port is only for a shared computer's later personal network";
pub const LATER_NEEDS_PORT: &str = "a shared computer's later personal network needs --port <port>";
pub const SHARED_JOIN: &str = "this computer is shared; join with --shared";
pub const NOT_SHARED_JOIN: &str =
    "this computer is not shared; --shared needs a computer in no network";
pub const SHARED_FOUNDS_NONE: &str = "a shared computer founds no network";
pub const SHARED_HAS_OWN: &str =
    "this computer holds rooms or members of its own; it can't be shared";
const NOT_MEMBER: &str = "not a member";
const BOUND_ELSEWHERE: &str = "the member is bound to another network";
const ANOTHER_NETWORK: &str = "the room is in another network";
const ROOM_EXISTS: &str = "the room already exists";
const QUEUE_FAILED: &str = "the post could not be queued";
const NOT_LEAK_CHECK: &str = "not a leak check result";
const EDIT_NEEDS_CHECK: &str = "an edited post needs its leak check again";
const NOT_BOUND_THERE: &str = "that member is not bound to that network";
const TURN_AS_SEAT: &str = "a held turn is sent as its seat";
const ROOM_AS_COMPUTER: &str = "a held room is opened by this computer";
const NOT_A_NAME: &str = "not a name";
const NO_CONFIRM: &str = "this computer cannot show Radio's confirmation";
const ALREADY_ASKED: &str = "that held post already waits for confirmation";
const POST_ASKED: &str = "that post already waits for confirmation";
const WRITE_ASKED: &str = "that write already waits for confirmation";
const ROUND_ENDED: &str = "that round has ended";
const KEPT_ELSEWHERE: &str = "Kept by: another computer, which chooses who gets it, now and later";
const TOO_MANY_ASKS: &str = "too many steps wait for confirmation";
/// The longest the server waits for a connection before it applies confirmed steps.
const CONFIRM_POLL: Duration = Duration::from_millis(200);
/// The longest author name the home's link takes in a member's post.
const NAME_MAX_BYTES: usize = 64;
/// The most records in one page. The largest record's id, name, roles and version with a 4 KiB
/// section JSON escapes to under 32 KiB, so a full page fits the client's 8 MiB cap.
const RECORDS_PAGE_MAX: usize = 256;
const TOO_MANY_RECORDS: &str = "too many records for one answer; ask for them in pages";
const NOT_LINK_NAME: &str =
    "this computer's name breaks the computer-name rule; restart Radio with --name";

fn kept_peers(peers: Vec<radio_link::KeptPeer>) -> Vec<radio_client::KeptPeer> {
    peers
        .into_iter()
        .map(|peer| radio_client::KeptPeer {
            id: peer.id.to_string(),
            name: peer.name,
            state: peer.state.as_str().into(),
        })
        .collect()
}

fn success() -> Response {
    Response {
        ok: true,
        ..Default::default()
    }
}
fn failure(error: String) -> Response {
    Response {
        refused: [REFUSED, NOT_MEMBER, OWNED, NOT_SEAT, BOUND_ELSEWHERE]
            .contains(&error.as_str())
            .then_some(true),
        error: Some(error),
        ..Default::default()
    }
}

type NetworkAsk = dyn Fn(
        radio_link::SecretKey,
        &[radio_link::RelayUrl],
        &radio_link::code::NetworkCode,
        Option<&radio_link::participant::NameRecord>,
        String,
        radio_link::admit::Limits,
    ) -> Result<radio_link::join::NetworkAsk, &'static str>
    + Send
    + Sync;

/// A local socket server that owns the stores and answers pending sends on separate threads.
pub struct Server {
    /// None in a command that changes a mark while Radio is stopped: it serves nothing.
    listener: Option<UnixListener>,
    /// Holds the exclusive socket lock until the server is dropped.
    _lock: FileLock,
    store: RoomStore,
    rooms_db_path: PathBuf,
    host: String,
    link_dir: Option<PathBuf>,
    clients_dir: Option<PathBuf>,
    log_path: Option<PathBuf>,
    install_record: Option<PathBuf>,
    started_at: f64,
    pending_send: Option<Waiting>,
    waiting_sends: Arc<AtomicUsize>,
    pending_message: Option<WaitingMessage>,
    pending_relay: Option<WaitingRelay>,
    relay_changes: Arc<Mutex<relay_ops::RelayChanges>>,
    relay_transport: Arc<dyn radio_link::relay_client::RelayTransport>,
    network_ask: Arc<NetworkAsk>,
    relay_push_wake: Arc<(Mutex<bool>, Condvar)>,
    relay_push_tick: Duration,
    relay_push_backoff: radio_link::fleet_db::RelayBackoff,
    waiting_messages: Arc<AtomicUsize>,
    handlers: Arc<dyn radio_link::handler::Handlers>,
    send_cap: usize,
    fleet_db_path: Option<PathBuf>,
    fleet_db: Option<Arc<Mutex<radio_link::fleet_db::FleetDb>>>,
    link: Option<radio_link::node::Node>,
    room_push: Option<room_push::Worker>,
    /// Compares the secrets of the rooms shared between the personal network and a linked one.
    room_checks: Option<room_checks::Worker>,
    room_push_wake: Option<std::sync::mpsc::SyncSender<()>>,
    rooms_tidied: Option<Instant>,
    networks_linked: Option<Instant>,
    network_links: Arc<Mutex<network_links::NetworkLinks>>,
    shared: Arc<radio_link::admit::Shared>,
    link_port: u16,
    own_uid: u32,
    request_deadline: Duration,
    answer_deadline: Duration,
    log: Log,
    busy: Arc<Mutex<()>>,
    stopping: Arc<AtomicBool>,
    /// The person's confirmation outside the socket, or None where Radio cannot ask for it.
    confirm: Option<Arc<confirm::Confirm>>,
    confirmations: Arc<confirm::Confirmations>,
    /// How long the screen stays clear between two alerts.
    alert_pause: Duration,
}

/// The running build's hash, read once per process: the build cannot change while it runs.
fn build_hash() -> Result<&'static str, String> {
    static BUILD_HASH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    if let Some(hash) = BUILD_HASH.get() {
        return Ok(hash);
    }
    let bytes = std::env::current_exe()
        .ok()
        .and_then(|path| fs::read(path).ok())
        .ok_or("the build's hash could not be read")?;
    let _ = BUILD_HASH.set(crate::install::hash(&bytes));
    Ok(BUILD_HASH.get().unwrap())
}

/// The lock one Radio holds for `socket` while it serves, made with its folder when missing.
fn serve_lock(socket: &Path) -> Result<FileLock, String> {
    let parent = socket.parent().ok_or(UNBOUND)?;
    radio_rooms::private_dir(parent, true).map_err(|_| UNBOUND)?;
    let mut lock_path = socket.as_os_str().to_os_string();
    lock_path.push(".lock");
    let lock_path = PathBuf::from(lock_path);
    let mut options = fs::OpenOptions::new();
    options
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW);
    let mut attempts = 0;
    loop {
        let lock = options.open(&lock_path).map_err(|_| UNBOUND)?;
        lock.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|_| UNBOUND)?;
        // SAFETY: the file descriptor is live and flock has no memory preconditions.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            let code = std::io::Error::last_os_error().raw_os_error();
            if code == Some(libc::EWOULDBLOCK) || code == Some(libc::EAGAIN) {
                return Err("another Radio serves radio.sock".into());
            }
            return Err(UNBOUND.into());
        }
        if names_file(&lock_path, &lock).map_err(|_| UNBOUND)? {
            return Ok(FileLock(lock));
        }
        attempts += 1;
        if attempts == 3 {
            return Err(UNBOUND.into());
        }
    }
}

impl Server {
    #[cfg(test)]
    fn network_links_for_test(&self) -> std::sync::MutexGuard<'_, network_links::NetworkLinks> {
        self.network_links
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Sets the event log used by this server.
    pub fn with_log(mut self, log: Log) -> Self {
        self.log = log;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_relay_transport(
        mut self,
        transport: Arc<dyn radio_link::relay_client::RelayTransport>,
    ) -> Self {
        self.relay_transport = transport;
        self
    }

    /// Answers alerts with `confirm`, one straight after the other unless `with_alert_pause`
    /// follows.
    #[cfg(test)]
    pub(crate) fn with_confirm(mut self, confirm: Option<Arc<confirm::Confirm>>) -> Self {
        self.confirm = confirm;
        self.with_alert_pause(Duration::ZERO)
    }

    #[cfg(test)]
    pub(crate) fn with_alert_pause(mut self, pause: Duration) -> Self {
        self.alert_pause = pause;
        self
    }

    /// Waits until no dialog thread runs, then applies every confirmed step, answering each
    /// step's result in order.
    #[cfg(test)]
    pub(crate) fn settle_confirmations(&mut self) -> Vec<Result<Response, String>> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while confirm::lock(&self.confirmations).showing {
            assert!(
                Instant::now() < deadline,
                "a confirmation alert is still showing"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        self.apply_confirmed()
    }

    #[cfg(test)]
    fn with_network_ask(mut self, ask: Arc<NetworkAsk>) -> Self {
        self.network_ask = ask;
        self
    }

    /// Returns the mutex held while the server handles a request.
    pub fn busy(&self) -> Arc<Mutex<()>> {
        Arc::clone(&self.busy)
    }

    /// Returns the flag that prevents queued requests from starting during shutdown.
    pub fn stopping(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stopping)
    }

    /// Binds `socket` and opens the store, making the home room `<host>` when it is missing. The
    /// rooms this computer keeps for its networks go on under `host`, whatever its name was before.
    pub fn bind(socket: &Path, rooms_db: &Path, host: String) -> Result<Self, String> {
        let lock = serve_lock(socket)?;
        match fs::symlink_metadata(socket) {
            Ok(meta) if meta.file_type().is_socket() => {
                if UnixStream::connect(socket).is_ok() {
                    return Err("another Radio serves radio.sock".into());
                }
                fs::remove_file(socket).map_err(|_| UNBOUND)?;
            }
            Ok(_) => return Err("radio.sock is not a socket".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(UNBOUND.into()),
        }
        let listener = UnixListener::bind(socket).map_err(|_| UNBOUND)?;
        fs::set_permissions(socket, fs::Permissions::from_mode(0o600)).map_err(|_| UNBOUND)?;
        let mut store = RoomStore::open(rooms_db)?;
        store.ensure_room(&host, &host, &format!("Room on {host}"), now()?)?;
        if store
            .room(&host)?
            .is_some_and(|room| room.network != "local")
        {
            return Err("the computer's room is held by a network room".into());
        }
        store.rename_home(&host)?;
        Ok(Self::new(Some(listener), lock, store, rooms_db, host))
    }

    fn new(
        listener: Option<UnixListener>,
        lock: FileLock,
        store: RoomStore,
        rooms_db: &Path,
        host: String,
    ) -> Self {
        // SAFETY: geteuid has no arguments or memory preconditions.
        let own_uid = unsafe { libc::geteuid() };
        Self {
            listener,
            _lock: lock,
            store,
            rooms_db_path: rooms_db.to_path_buf(),
            host,
            link_dir: None,
            clients_dir: None,
            log_path: None,
            install_record: None,
            started_at: now().unwrap_or(0.0),
            pending_send: None,
            waiting_sends: Arc::new(AtomicUsize::new(0)),
            pending_message: None,
            pending_relay: None,
            relay_changes: Arc::new(Mutex::new(relay_ops::RelayChanges::default())),
            relay_transport: Arc::new(radio_link::relay_client::HttpsTransport),
            network_ask: Arc::new(radio_link::node::ask_network),
            relay_push_wake: Arc::new((Mutex::new(false), Condvar::new())),
            relay_push_tick: Duration::from_secs(30),
            relay_push_backoff: radio_link::fleet_db::RelayBackoff::default(),
            waiting_messages: Arc::new(AtomicUsize::new(0)),
            handlers: Arc::new(radio_link::handler::NoHandlers),
            send_cap: 4,
            fleet_db_path: None,
            fleet_db: None,
            link: None,
            room_push: None,
            room_checks: None,
            room_push_wake: None,
            rooms_tidied: None,
            networks_linked: None,
            network_links: Arc::new(Mutex::new(network_links::NetworkLinks::default())),
            shared: Arc::default(),
            link_port: radio_link::endpoint::PORT,
            own_uid,
            request_deadline: TIMEOUT,
            answer_deadline: TIMEOUT,
            log: Log::none(),
            busy: Arc::new(Mutex::new(())),
            stopping: Arc::new(AtomicBool::new(false)),
            // Tests never show a real alert: each picks its own backend with `with_confirm`.
            confirm: if cfg!(test) { None } else { confirm::system() },
            confirmations: Arc::default(),
            alert_pause: confirm::ALERT_PAUSE,
        }
    }

    /// Sets the folder holding this computer's link key.
    pub fn with_link_dir(mut self, dir: PathBuf) -> Self {
        self.link_dir = Some(dir);
        self
    }

    /// Sets the installed app handler and refusal audit hooks.
    pub fn with_handlers(mut self, handlers: Arc<dyn radio_link::handler::Handlers>) -> Self {
        self.handlers = handlers;
        self
    }

    /// Sets the folder containing installed apps' client records.
    pub fn with_clients_dir(mut self, dir: PathBuf) -> Self {
        self.clients_dir = Some(dir);
        self
    }

    /// Sets Radio's log and install record, which `log_read` and `about` read.
    pub fn with_state_files(mut self, log: PathBuf, install_record: PathBuf) -> Self {
        self.log_path = Some(log);
        self.install_record = Some(install_record);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_send_cap(mut self, cap: usize) -> Self {
        self.send_cap = cap;
        self
    }

    /// Sets the path of the fleet store opened on the first fleet operation.
    pub fn with_fleet_db(mut self, path: PathBuf) -> Self {
        self.fleet_db_path = Some(path);
        self
    }

    fn fleet_db(
        &mut self,
    ) -> Result<std::sync::MutexGuard<'_, radio_link::fleet_db::FleetDb>, String> {
        self.link_dir.as_ref().ok_or("the link is not set up")?;
        let path = self
            .fleet_db_path
            .as_deref()
            .ok_or("the link is not set up")?;
        if self.fleet_db.is_none() {
            self.fleet_db = Some(Arc::new(Mutex::new(radio_link::fleet_db::FleetDb::open(
                path,
            )?)));
        }
        self.fleet_db
            .as_ref()
            .unwrap()
            .lock()
            .map_err(|_| "fleet.db could not be read".into())
    }

    /// The shared mark. A computer with no index store yet is not shared, and reading the mark
    /// never creates one; a store that exists but can't be read refuses (fails closed).
    fn shared_computer(&mut self) -> Result<bool, String> {
        if self.link_dir.is_none() {
            return Ok(false);
        }
        let Some(path) = self.fleet_db_path.as_deref() else {
            return Ok(false);
        };
        if self.fleet_db.is_none()
            && fs::symlink_metadata(path).is_err_and(|error| {
                error.kind() == std::io::ErrorKind::NotFound
                    || error.raw_os_error() == Some(libc::ENOTDIR)
            })
        {
            return Ok(false);
        }
        Ok(self.fleet_db()?.shared_computer()?)
    }

    /// Whether a room other than this computer's own empty room exists; the daemon opens
    /// that one at every start, so it alone never counts.
    fn holds_own_rooms(&self) -> Result<bool, String> {
        Ok(self
            .store
            .rooms(None, 2)?
            .iter()
            .any(|room| room.id != self.host || room.last_seq > 0))
    }

    fn mark_membership(&mut self, shared: bool, founding: bool) -> Result<(), String> {
        if self.fleet_db()?.in_no_network()? {
            if shared && (self.holds_own_rooms()? || self.store.has_members()?) {
                return Err(SHARED_HAS_OWN.into());
            }
            // Write only a change, so an unchanged join never waits on the index store's lock.
            if self.fleet_db()?.shared_computer()? != shared
                && self.fleet_db()?.set_shared_computer(shared)?
            {
                self.restart_link();
                self.log.event(
                    "link",
                    "shared",
                    &[("on", Field::Number(u64::from(shared)))],
                );
            }
        } else {
            let marked = self.shared_computer()?;
            if founding && marked {
                return Err(SHARED_FOUNDS_NONE.into());
            }
            if !founding && shared != marked {
                return Err(if marked { SHARED_JOIN } else { NOT_SHARED_JOIN }.into());
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn with_link_port(mut self, port: u16) -> Self {
        self.link_port = port;
        self
    }

    /// Tries to start the configured link before serving local requests.
    pub fn start_link_now(mut self) -> Self {
        if self.fleet_db_path.as_ref().is_some_and(|path| {
            fs::symlink_metadata(path)
                .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        }) {
            return self;
        }
        let clients = self.clients_dir.clone();
        if let Ok(mut db) = self.fleet_db() {
            radio_link::delivery::sweep(&mut db, clients.as_deref());
        }
        let _ = self.start_link();
        self.sync_network_links();
        self
    }

    fn room_home(&mut self) -> Result<Option<Arc<dyn radio_link::room::RoomHome>>, String> {
        if self.shared_computer()? {
            return Ok(None);
        }
        drop(self.fleet_db()?);
        let fleet = self
            .fleet_db
            .as_ref()
            .ok_or("the link is not set up")?
            .clone();
        Ok(Some(Arc::new(room_home::Home::open(
            &self.rooms_db_path,
            self.host.clone(),
            fleet,
            self.room_push_wake.clone(),
            shared_links::SharedLinks::new(self.index_file()?),
        )?)))
    }

    fn room_cache(&mut self) -> Result<Arc<dyn radio_link::room::RoomCache>, String> {
        drop(self.fleet_db()?);
        let fleet = self
            .fleet_db
            .as_ref()
            .ok_or("the link is not set up")?
            .clone();
        Ok(Arc::new(room_cache::Cache::open(
            &self.rooms_db_path,
            self.host.clone(),
            fleet,
            shared_links::SharedLinks::new(self.index_file()?),
        )?))
    }

    fn start_link(&mut self) -> Result<(), String> {
        if self.link.as_ref().is_some_and(|node| node.running()) {
            return Ok(());
        }
        self.stop_link();
        let (wake, receiver) = std::sync::mpsc::sync_channel(1);
        self.room_push_wake = Some(wake.clone());
        let result = (|| -> Result<_, String> {
            self.link_dir.as_ref().ok_or("the link is not set up")?;
            self.fleet_db_path
                .as_ref()
                .ok_or("the link is not set up")?;
            if !radio_link::wire::member_name(&self.host) {
                return Err(NOT_LINK_NAME.into());
            }
            let mut addrs = self.fleet_db()?.direct_addrs()?;
            for addr in &mut addrs {
                addr.set_port(self.link_port);
            }
            if addrs.is_empty() {
                return Err(radio_link::endpoint::NO_OWN_ADDRESS.into());
            }
            let key = radio_link::key::load_or_create(self.link_dir.as_deref().unwrap())?;
            let shared = self.shared_computer()?;
            let local = radio_link::link::Local {
                room_cache: Some(self.room_cache()?),
                rooms_only: shared,
                shared: self.shared.clone(),
                deliveries: None,
                rooms: self.room_home()?,
                name: self.host.clone(),
                clients: if shared {
                    None
                } else {
                    self.clients_dir.clone()
                },
                sha: build_hash()?.to_owned(),
            };
            let db = self.fleet_db.as_ref().unwrap().clone();
            // A newer record of the personal network may be its founder's yes to an ask, or end a link.
            let hook = self.network_sync()?.record_hook();
            let links = shared_links::SharedLinks::new(self.index_file()?);
            let signs = {
                let (links, db) = (links.clone(), db.clone());
                Arc::new(move || links.signs_personal(&db)) as radio_link::node::Signs
            };
            let node = radio_link::node::Node::start(
                key,
                &addrs,
                db.clone(),
                local,
                radio_link::admit::Limits::default(),
                if shared {
                    Arc::new(radio_link::handler::NoHandlers)
                } else {
                    self.handlers.clone()
                },
                Some(hook),
                Some(signs),
            )?;
            let checks = (!shared)
                .then(|| {
                    let (fleet, link) = (db.clone(), node.room_pusher());
                    room_checks::Worker::start(&self.rooms_db_path, None, fleet, node.id(), link)
                })
                .transpose()?;
            let worker = room_push::Worker::start(
                &self.rooms_db_path,
                room_push::Audience::Personal { fleet: db, links },
                self.host.clone(),
                node.id(),
                node.room_pusher(),
                wake,
                receiver,
            )?;
            Ok((node, (worker, checks), addrs.len()))
        })();
        match result {
            Ok((node, (worker, checks), count)) => {
                self.set_linking(Some(node.linking()));
                self.link = Some(node);
                self.room_push = Some(worker);
                self.room_checks = checks;
                self.log.event(
                    "link",
                    "start",
                    &[
                        ("addresses", Field::Number(count as u64)),
                        ("port", Field::Number(u64::from(self.link_port))),
                    ],
                );
                Ok(())
            }
            Err(error) => {
                self.room_push_wake.take();
                self.log
                    .event("link", "off", &[("error", Field::Text(&error))]);
                Err(error)
            }
        }
    }

    fn retry_link(&mut self) -> Result<(), String> {
        let has_addrs = self
            .fleet_db()?
            .direct_addrs()
            .is_ok_and(|addrs| !addrs.is_empty());
        if has_addrs {
            let _ = self.start_link();
        }
        Ok(())
    }

    fn stop_link(&mut self) {
        let (worker, checks) = (self.room_push.take(), self.room_checks.take());
        if let Some(worker) = &worker {
            worker.stop();
        }
        if let Some(checks) = &checks {
            checks.stop();
        }
        self.room_push_wake.take();
        self.set_linking(None);
        self.link.take();
        drop((worker, checks));
    }

    fn set_linking(&self, linking: Option<radio_link::node::Linking>) {
        let mut links =
            (self.network_links.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        links.personal_rooms = linking.as_ref().and(self.room_push_wake.clone());
        links.personal = linking;
    }

    /// Once an hour, from the serve loop and before a request, drops what caches keep no longer and
    /// gives up on posts that waited too long. The personal link's worker does so too, but a computer
    /// may have no such link, and a push no longer prunes.
    fn tidy_rooms(&mut self) {
        if self.rooms_tidied.is_some_and(|at| at.elapsed() < TIDY) {
            return;
        }
        self.rooms_tidied = Some(Instant::now());
        if let Ok(now) = now() {
            let _ = self.store.prune_cache(now);
            let _ = self.store.expire_outbox(now);
        }
    }

    fn wake_rooms(&self) {
        if let Some(wake) = &self.room_push_wake {
            let _ = wake.try_send(());
        }
        // A sync holding the links is not waited for: the workers look again within seconds.
        if let Ok(links) = self.network_links.try_lock() {
            links.wake_rooms();
        }
    }

    fn restart_link(&mut self) {
        self.stop_link();
        let _ = self.start_link();
    }

    fn serve_one(&mut self, mut stream: UnixStream) {
        self.tidy_rooms();
        let accepted = Instant::now();
        if timeouts(&stream).is_err() {
            return;
        }
        let uid = peer_uid(&stream);
        let wrong_uid = uid != Some(self.own_uid);
        let mut op = "unknown".to_owned();
        let mut response = if wrong_uid {
            failure(REFUSED.into())
        } else {
            let result = read_request(&stream, accepted, self.request_deadline)
                .and_then(|line| {
                    serde_json::from_slice::<serde_json::Value>(&line)
                        .map_err(|_| NOT_REQUEST.to_owned())
                })
                .and_then(|value| {
                    if let Some(known) = value
                        .get("op")
                        .and_then(serde_json::Value::as_str)
                        .filter(|op| OPS.contains(op))
                    {
                        op = known.to_owned();
                    }
                    self.dispatch(value)
                });
            result.unwrap_or_else(failure)
        };
        let pending = self.pending_send.take();
        if let Some(waiting) = pending.filter(|_| response.ok) {
            let log = self.log.clone();
            let deadline = self.answer_deadline;
            let worker_op = op.clone();
            let spawned = stream.try_clone().and_then(|mut stream| {
                std::thread::Builder::new().spawn(move || {
                    let Waiting { pending, _slot } = waiting;
                    let response = match pending.wait() {
                        Ok(size) => Response {
                            size: Some(size),
                            ..success()
                        },
                        Err(error) => failure(error.into()),
                    };
                    answer(
                        &mut stream,
                        &response,
                        &worker_op,
                        wrong_uid,
                        uid,
                        &log,
                        deadline,
                    );
                })
            });
            if spawned.is_ok() {
                return;
            }
            response = failure("the send could not be started".into());
        }
        let pending = self.pending_message.take();
        if let Some(waiting) = pending.filter(|_| response.ok) {
            let log = self.log.clone();
            let deadline = self.answer_deadline;
            let worker_op = op.clone();
            let spawned = stream.try_clone().and_then(|mut stream| {
                std::thread::Builder::new().spawn(move || {
                    let WaitingMessage { pending, _slot } = waiting;
                    let response = match pending.wait_timeout(Duration::from_secs(45)) {
                        Ok(reply) => Response {
                            reply: Some(reply.reply),
                            exit: Some(reply.exit),
                            ..success()
                        },
                        Err(error) => failure(error.into()),
                    };
                    answer(
                        &mut stream,
                        &response,
                        &worker_op,
                        wrong_uid,
                        uid,
                        &log,
                        deadline,
                    );
                })
            });
            if spawned.is_ok() {
                return;
            }
            response = failure("the message could not be started".into());
        }
        let pending = self.pending_relay.take();
        if let Some(waiting) = pending.filter(|_| response.ok) {
            let wake = self.relay_push_wake.clone();
            let log = self.log.clone();
            let deadline = self.answer_deadline;
            let worker_op = op.clone();
            let spawned = stream.try_clone().and_then(|mut stream| {
                std::thread::Builder::new().spawn(move || {
                    let response = waiting
                        .run()
                        .unwrap_or_else(|error| failure(network_phrase(&error).to_owned()));
                    relay_push::wake_after_answer(&wake, &response);
                    answer(
                        &mut stream,
                        &response,
                        &worker_op,
                        wrong_uid,
                        uid,
                        &log,
                        deadline,
                    );
                })
            });
            if spawned.is_ok() {
                return;
            }
            response = failure("the relay change could not be started".into());
        }
        relay_push::wake_after_answer(&self.relay_push_wake, &response);
        answer(
            &mut stream,
            &response,
            &op,
            wrong_uid,
            uid,
            &self.log,
            self.answer_deadline,
        );
    }

    fn dispatch(&mut self, mut value: serde_json::Value) -> Result<Response, String> {
        let object = value.as_object_mut().ok_or(NOT_REQUEST)?;
        let version = object
            .get("v")
            .and_then(serde_json::Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .ok_or(NOT_REQUEST)?;
        if !SUPPORTED_MAJORS.contains(&version) {
            return Ok(Response {
                error: Some("unsupported_version".into()),
                supported: Some(SUPPORTED_MAJORS.to_vec()),
                ..Default::default()
            });
        }
        object.remove("v");
        let request = serde_json::from_value(value).map_err(|_| NOT_REQUEST)?;
        self.apply(request)
    }

    fn apply(&mut self, request: Request) -> Result<Response, String> {
        let now = now()?;
        let existing_room_write = match &request {
            Request::Post { room, networks, .. }
            | Request::StatusSet { room, networks, .. }
            | Request::StatusClear { room, networks, .. }
            | Request::DeliberationTurn { room, networks, .. }
            | Request::DeliberationTimeBox { room, networks, .. }
            | Request::DeliberationStep { room, networks, .. } => Some((room, *networks)),
            _ => None,
        };
        let room_write = existing_room_write.is_some()
            || matches!(
                &request,
                Request::CreateRoom { .. }
                    | Request::QuotePost { .. }
                    | Request::DeliberationConvene { .. }
                    | Request::RoomInvite { .. }
                    | Request::RoomRemove { .. }
            );
        if let Some((room, true)) = existing_room_write
            && !matches!(
                &request,
                Request::Post { .. } | Request::StatusSet { .. } | Request::StatusClear { .. }
            )
            && self.store.is_cached(room)?
        {
            return Err(radio_rooms::HOMED_ELSEWHERE.into());
        }
        if matches!(
            &request,
            Request::Post { networks: true, .. }
                | Request::StatusSet { networks: true, .. }
                | Request::StatusClear { networks: true, .. }
                | Request::DeliberationTurn { networks: true, .. }
                | Request::DeliberationTimeBox { networks: true, .. }
                | Request::DeliberationStep { networks: true, .. }
        ) && self.shared_computer()?
        {
            return Err(SHARED_NO_MEMBERS.into());
        }
        let label = match &request {
            Request::Post { room, networks, .. }
            | Request::StatusSet { room, networks, .. }
            | Request::StatusClear { room, networks, .. }
            | Request::Read { room, networks, .. }
            | Request::Status { room, networks }
            | Request::DeliberationTurn { room, networks, .. }
            | Request::DeliberationState { room, networks }
            | Request::DeliberationResult { room, networks }
            | Request::DeliberationTimeBox { room, networks, .. }
            | Request::DeliberationStep { room, networks, .. }
                if *networks =>
            {
                if let Some(row) = self.store.room(room)? {
                    let scope = self.scope_of(row.belongs())?;
                    Some((row.network, scope, row.shared_with))
                } else {
                    None
                }
            }
            Request::QuotePost {
                room,
                network: Some(_),
                ..
            } => match self.store.room(room)? {
                Some(row) if row.network != "local" => {
                    let scope = self.scope_of(row.belongs())?;
                    Some((row.network, scope, row.shared_with))
                }
                _ => None,
            },
            _ => None,
        };
        let mut response = success();
        match request {
            request if asks_person(&request) => {
                return self
                    .ask_mark(request)
                    .map_err(|error| network_phrase(&error).to_owned());
            }
            Request::Hello {} => {
                response.radio = Some(env!("CARGO_PKG_VERSION").into());
                response.protocol = Some(Protocol {
                    major: PROTOCOL_MAJOR,
                    minor: PROTOCOL_MINOR,
                });
                response.majors = Some(SUPPORTED_MAJORS.to_vec());
                response.ops = Some(OPS.iter().map(|op| (*op).into()).collect());
            }
            Request::About {} => {
                let (installed, mut apps) = crate::install::recorded_installation(
                    self.install_record.as_deref(),
                    self.clients_dir.as_deref(),
                    self.own_uid,
                );
                // A store that can't be read leaves the counts out; the rest still answers.
                for entry in &mut apps {
                    entry.members = self.store.member_count(&entry.app).ok();
                }
                let (installed_by, installed_version) = installed.unzip();
                response.about = Some(radio_client::About {
                    state: if self.stopping.load(Ordering::SeqCst) {
                        "stopping"
                    } else {
                        "running"
                    }
                    .into(),
                    started_at: self.started_at,
                    version: env!("CARGO_PKG_VERSION").into(),
                    name: Some(self.host.clone()),
                    protocol: Protocol {
                        major: PROTOCOL_MAJOR,
                        minor: PROTOCOL_MINOR,
                    },
                    installed_by,
                    installed_version,
                    apps,
                });
            }
            Request::LogRead { after, limit } => {
                response.log = Some(crate::log::read_page(
                    self.log_path.as_deref(),
                    self.own_uid,
                    after,
                    limit,
                )?);
            }
            request @ (Request::Join { .. }
            | Request::ComputerRemove { .. }
            | Request::Leave { .. }
            | Request::FleetInit { .. }
            | Request::CodeCreate { .. }
            | Request::CodeList { .. }
            | Request::CodeRevoke { .. }
            | Request::ComputerList { .. }
            | Request::ComputerAccept { .. }
            | Request::ComputerBlock { .. }
            | Request::ComputerTrust { .. }) => {
                return self.fleet_request(request, now, false);
            }
            request @ (Request::NetworkList { .. }
            | Request::NetworkInit { .. }
            | Request::NetworkCodeCreate { .. }
            | Request::NetworkCodeList { .. }
            | Request::NetworkCodeRevoke { .. }
            | Request::NetworkAdmitterAdd { .. }
            | Request::NetworkAdmitterRemove { .. }
            | Request::NetworkModeratorAdd { .. }
            | Request::NetworkModeratorRemove { .. }
            | Request::NetworkRelayAdd { .. }
            | Request::NetworkRelayWeight { .. }
            | Request::NetworkRelayRemove { .. }
            | Request::NetworkRelayList { .. }
            | Request::NetworkRate { .. }
            | Request::NetworkModerate { .. }
            | Request::NetworkModerateUndo { .. }
            | Request::NetworkParticipantBlock { .. }
            | Request::NetworkNameSet { .. }
            | Request::NetworkVouch { .. }
            | Request::NetworkVouchRemove { .. }
            | Request::NetworkParticipantList { .. }
            | Request::NetworkLeftList { .. }
            | Request::NetworkLinkDecline { .. }
            | Request::NetworkLinkUnlink { .. }
            | Request::NetworkLinkList { .. }
            | Request::NetworkRelayKnown { .. }
            | Request::NetworkJoin { .. }
            | Request::NetworkLeave { .. }
            | Request::NetworkForget { .. }
            | Request::NetworkComputerList { .. }
            | Request::NetworkComputerAccept { .. }
            | Request::NetworkComputerBlock { .. }
            | Request::NetworkComputerTrust { .. }
            | Request::NetworkComputerRemove { .. }) => {
                let stop = match &request {
                    Request::NetworkLeave { network } | Request::NetworkForget { network } => {
                        Some(network.clone())
                    }
                    _ => None,
                };
                let joining = matches!(
                    &request,
                    Request::NetworkJoin { code, .. }
                        if radio_link::code::NetworkCode::parse(code).is_ok()
                );
                let sync = matches!(
                    &request,
                    Request::NetworkLeave { .. }
                        | Request::NetworkForget { .. }
                        | Request::NetworkRelayRemove { .. }
                        | Request::NetworkInit { .. }
                        | Request::NetworkAdmitterAdd { .. }
                        | Request::NetworkAdmitterRemove { .. }
                        | Request::NetworkModeratorAdd { .. }
                        | Request::NetworkModeratorRemove { .. }
                        | Request::NetworkComputerAccept { .. }
                        | Request::NetworkComputerBlock { .. }
                        | Request::NetworkComputerTrust { .. }
                        | Request::NetworkComputerRemove { .. }
                ) || joining;
                let result = self
                    .network_request(request, now)
                    .map_err(|error| network_phrase(&error).to_owned());
                if sync
                    && result.as_ref().is_ok_and(|response| {
                        response.ok && (!joining || response.network.is_some())
                    })
                {
                    if let Some(id) = stop {
                        self.network_links
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .stop_one(&id, &self.log);
                    }
                    self.sync_network_links();
                }
                return result;
            }
            Request::NetworkScopeSet { .. }
            | Request::NetworkWorkTogetherSet { .. }
            | Request::NetworkDirectSet { .. }
            | Request::NetworkLinkMark { .. }
            | Request::NetworkLinkRequest { .. }
            | Request::NetworkLinkAccept { .. }
            | Request::NetworkLeftDelete { .. } => unreachable!("the person is asked above"),
            Request::Id {} => {
                let dir = self.link_dir.as_deref().ok_or("the link is not set up")?;
                let key = radio_link::key::load_or_create(dir)?;
                response.id = Some(radio_link::key::endpoint_id(&key));
            }
            Request::Keep {
                app,
                computers,
                network,
            } => {
                if network.is_none() && self.shared_computer()? {
                    return Err(SHARED_ROOMS_ONLY.into());
                }
                if !self.store.registered(&app)? {
                    return Err("the app is not registered".into());
                }
                let kept = if let Some(network) = network {
                    self.app_network(&network)?;
                    self.network_links
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .node(&network)
                        .ok_or("the link stopped")?
                        .keep(&app, &computers)?
                } else {
                    self.start_link()?;
                    self.link.as_ref().unwrap().keep(&app, &computers)?
                };
                response.kept = Some(kept_peers(kept));
            }
            Request::Kept { app, network } => {
                if !self.store.registered(&app)? {
                    return Err("the app is not registered".into());
                }
                let kept = if let Some(network) = network {
                    self.app_network_member(&network)?;
                    self.network_links
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .node(&network)
                        .map(|node| node.kept(&app))
                        .unwrap_or_default()
                } else {
                    self.link
                        .as_ref()
                        .filter(|node| node.running())
                        .map(|node| node.kept(&app))
                        .unwrap_or_default()
                };
                response.kept = Some(kept_peers(kept));
            }
            Request::Message {
                network,
                app,
                computer,
                body,
            } => {
                if network.is_none() && self.shared_computer()? {
                    return Err(SHARED_ROOMS_ONLY.into());
                }
                if network.is_none() {
                    drop(self.fleet_db()?);
                }
                if !self.store.registered(&app)? {
                    return Err("the app is not registered".into());
                }
                if let Some(network) = &network {
                    self.app_network(network)?;
                } else {
                    self.start_link()?;
                }
                if body.is_empty() {
                    return Err("the message is empty".into());
                }
                if body.len() > 8192 {
                    return Err("the message is larger than 8 KiB".into());
                }
                if self.waiting_messages.load(Ordering::Acquire) >= 4 {
                    return Err("too many messages at once; try again".into());
                }
                let pending = if let Some(network) = &network {
                    self.network_links
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .node(network)
                        .ok_or("the link stopped")?
                        .start_message(&computer, &app, &body)?
                } else {
                    self.link
                        .as_ref()
                        .unwrap()
                        .start_message(&computer, &app, &body)?
                };
                self.waiting_messages.fetch_add(1, Ordering::AcqRel);
                let slot = WaitingSend(self.waiting_messages.clone());
                self.pending_message = Some(WaitingMessage {
                    pending,
                    _slot: slot,
                });
            }
            Request::Send {
                network,
                app,
                computer,
                name,
                file,
            } => {
                if network.is_none() && self.shared_computer()? {
                    return Err(SHARED_ROOMS_ONLY.into());
                }
                if network.is_none() {
                    drop(self.fleet_db()?);
                }
                if !self.store.registered(&app)? {
                    return Err("the app is not registered".into());
                }
                if let Some(network) = &network {
                    self.app_network(network)?;
                } else {
                    self.start_link()?;
                }
                if !Path::new(&file).is_absolute() {
                    return Err("the file must be an absolute path".into());
                }
                if !radio_link::wire::file_name(&name) {
                    return Err("not a file name".into());
                }
                if self.waiting_sends.load(Ordering::Acquire) >= self.send_cap {
                    return Err("too many sends at once; try again".into());
                }
                let pending = if let Some(network) = &network {
                    self.network_links
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .node(network)
                        .ok_or("the link stopped")?
                        .start_send(&computer, &app, &name, Path::new(&file))?
                } else {
                    self.link.as_ref().unwrap().start_send(
                        &computer,
                        &app,
                        &name,
                        Path::new(&file),
                    )?
                };
                self.waiting_sends.fetch_add(1, Ordering::AcqRel);
                let slot = WaitingSend(self.waiting_sends.clone());
                self.pending_send = Some(Waiting {
                    pending,
                    _slot: slot,
                });
            }
            Request::DeliveryFolderSet {
                app,
                folder,
                personal_only,
            } => {
                drop(self.fleet_db()?);
                if !self.store.registered(&app)? {
                    return Err("the app is not registered".into());
                }
                if !radio_link::delivery::installed(self.clients_dir.as_deref(), &app) {
                    return Err("the app is not installed".into());
                }
                self.fleet_db()?
                    .set_delivery_folder(&app, Path::new(&folder), personal_only)?;
            }
            Request::DeliveryFolderClear { app } => {
                drop(self.fleet_db()?);
                if !self.store.registered(&app)? {
                    return Err("the app is not registered".into());
                }
                response.removed = Some(self.fleet_db()?.clear_delivery_folder(&app)?);
            }
            Request::Deliveries { app, after, limit } => {
                drop(self.fleet_db()?);
                if !self.store.registered(&app)? {
                    return Err("the app is not registered".into());
                }
                let limit = limit.unwrap_or(100);
                if !(1..=500).contains(&limit) {
                    return Err("not a limit".into());
                }
                // SQLite ids cannot exceed i64::MAX, so larger cursors have no later row.
                let after = i64::try_from(after.unwrap_or(0)).unwrap_or(i64::MAX);
                response.deliveries = Some(
                    self.fleet_db()?
                        .arrivals(&app, after, limit as usize)?
                        .into_iter()
                        .map(|row| Delivery {
                            id: row.id,
                            computer: row.computer,
                            key: row.key,
                            name: row.name,
                            size: row.size,
                            at: row.at,
                            network: row.network,
                            scope: row.scope,
                        })
                        .collect(),
                );
            }
            Request::Resign {
                app,
                section,
                roles,
            } => {
                if self.shared_computer()? {
                    return Err(SHARED_ROOMS_ONLY.into());
                }
                self.retry_link()?;
                if !self.store.registered(&app)? {
                    return Err("the app is not registered".into());
                }
                let dir = self.link_dir.as_deref().ok_or("the link is not set up")?;
                let node = radio_link::key::load_or_create(dir)?;
                let host = self.host.clone();
                let addrs = self.fleet_db()?.direct_addrs()?;
                let record = self.fleet_db()?.resign(
                    &node,
                    &host,
                    &addrs,
                    &app,
                    section.as_deref(),
                    roles.as_deref(),
                    now,
                )?;
                if let Some(node) = &self.link {
                    node.publish(record.clone());
                }
                response.record = Some(computer_record(record, &app));
            }
            Request::ComputerRecords { app, after, limit } => {
                if self.shared_computer()? {
                    return Err(SHARED_ROOMS_ONLY.into());
                }
                if !radio_link::wire::app_name(&app) {
                    return Err("not an app name".into());
                }
                if limit.is_some_and(|limit| limit == 0 || limit as usize > RECORDS_PAGE_MAX) {
                    return Err("not a limit".into());
                }
                self.fleet_db()?.fleet()?.ok_or("not in a fleet")?;
                let dir = self.link_dir.as_deref().unwrap();
                let node = radio_link::key::load_or_create(dir)?;
                // The fetch looks at every computer, so a read in pages starts it once.
                if after.is_none()
                    && let Some(link) = &self.link
                {
                    link.fetch_records();
                }
                // A request with neither field is an older client's, which reads one answer.
                let paged = after.is_some() || limit.is_some();
                let page = paged.then(|| limit.map_or(RECORDS_PAGE_MAX, |limit| limit as usize));
                let records = listed_computer_records(
                    &*self.fleet_db()?,
                    &node.public().to_string(),
                    &app,
                    after.as_deref(),
                    page,
                )?;
                let past_a_page = records.len() > RECORDS_PAGE_MAX;
                response.records = Some(records);
                if past_a_page && !fits_the_client(&response) {
                    return Err(TOO_MANY_RECORDS.into());
                }
            }
            Request::LinkAddressAdd { address } => {
                self.retry_link()?;
                let changed;
                {
                    let mut db = self.fleet_db()?;
                    let ip = address
                        .parse::<IpAddr>()
                        .map_err(|_| radio_link::fleet_db::NOT_LINK_ADDRESS)?;
                    let before = db.link_addresses()?;
                    let after = db.add_link_address(ip)?;
                    changed = before != after;
                    response.addresses = Some(after.into_iter().map(|ip| ip.to_string()).collect());
                }
                response.port = Some(radio_link::endpoint::PORT);
                if changed {
                    self.restart_link();
                    self.sync_network_links();
                }
            }
            Request::LinkAddressList {} => {
                self.retry_link()?;
                response.addresses = Some(
                    self.fleet_db()?
                        .link_addresses()?
                        .into_iter()
                        .map(|ip| ip.to_string())
                        .collect(),
                );
                response.port = Some(radio_link::endpoint::PORT);
            }
            Request::LinkAddressRemove { address } => {
                self.retry_link()?;
                {
                    let mut db = self.fleet_db()?;
                    let ip = address
                        .parse::<IpAddr>()
                        .map_err(|_| radio_link::fleet_db::NOT_LINK_ADDRESS)?;
                    response.removed = Some(db.remove_link_address(ip)?);
                }
                response.port = Some(radio_link::endpoint::PORT);
                if response.removed == Some(true) {
                    self.restart_link();
                    self.sync_network_links();
                }
                response.addresses = Some(
                    self.fleet_db()?
                        .link_addresses()?
                        .into_iter()
                        .map(|ip| ip.to_string())
                        .collect(),
                );
            }
            Request::Register {
                app,
                app_version,
                members,
            } => {
                if !members.is_empty() && self.shared_computer()? {
                    return Err(SHARED_NO_MEMBERS.into());
                }
                let members: Vec<_> = members
                    .into_iter()
                    .map(|member| {
                        let network = member.network;
                        let member = Member {
                            kind: member.kind,
                            name: member.name,
                        };
                        (author(member), network)
                    })
                    .collect();
                self.store
                    .register_bound(&app, &app_version, &members, now)?;
            }
            Request::ListRooms {
                after,
                limit,
                networks,
            } => {
                if limit.is_some_and(|limit| limit == 0 || limit as usize > READ_MAX) {
                    return Err("not a limit".into());
                }
                let limit = limit.unwrap_or(500) as usize;
                let mut index = None;
                let mut own_names = std::collections::HashMap::new();
                let mut cursor = after;
                let mut rooms = Vec::new();
                // Filter before applying the page limit, so hidden rooms cannot shorten a page.
                while rooms.len() < limit {
                    let page = self.store.rooms(cursor.as_deref(), READ_MAX)?;
                    let finished = page.len() < READ_MAX;
                    for mut row in page {
                        cursor = Some(row.id.clone());
                        if !networks && row.network != "local" {
                            continue;
                        }
                        // Another computer may have the name this one has.
                        if row.home == self.host && !self.store.is_cached(&row.id)? {
                            let named = (row.network.clone(), row.shared_with.is_some());
                            if !own_names.contains_key(&named) {
                                let name = self.own_name_in(row.belongs())?;
                                own_names.insert(named.clone(), name);
                            }
                            if let Some(name) = &own_names[&named] {
                                row.home = name.clone();
                            }
                        }
                        let scope = if networks {
                            Some(if row.network == "local" {
                                "local".to_owned()
                            } else {
                                if index.is_none() {
                                    index = Some(
                                        self.fleet_db()
                                            .and_then(|db| db.networks().map_err(String::from))
                                            .map_err(|error| network_phrase(&error).to_owned())?,
                                    );
                                }
                                let scope = (index.as_ref().unwrap().iter())
                                    .find(|network| network.id == row.network)
                                    .map_or("unknown", |network| network.scope.as_str());
                                counted_scope(scope, row.shared_with.is_some()).to_owned()
                            })
                        } else {
                            None
                        };
                        rooms.push(Room {
                            id: row.id,
                            home: row.home,
                            title: row.title,
                            created: row.created,
                            last_seq: row.last_seq,
                            network: networks.then_some(row.network),
                            scope,
                            shared_with: row.shared_with.filter(|_| networks),
                        });
                        if rooms.len() == limit {
                            break;
                        }
                    }
                    if finished {
                        break;
                    }
                }
                response.rooms = Some(rooms);
            }
            Request::Read {
                room,
                since,
                limit,
                networks,
                reader,
            } => {
                let person = self.person_reads(reader)?;
                self.require_room(&room, networks)?;
                if limit.is_some_and(|limit| limit == 0 || limit as usize > READ_MAX) {
                    return Err("not a limit".into());
                }
                let limit = limit.unwrap_or(if since.is_some() { 500 } else { 50 }) as usize;
                let records = self.moderation_store(&room)?;
                let hosts = self.answered_hosts(&room, records.as_ref())?;
                let left_out = self.left_out(&room, records.as_ref())?;
                let (messages, outbox, mut authors) = self
                    .store
                    .read_with_outbox(&room, since, limit, &left_out)?;
                let hides: std::collections::HashMap<_, _> = match &records {
                    Some((network, members)) => hides::classify(
                        &self.store,
                        members,
                        network,
                        &room,
                        &messages
                            .iter()
                            .map(|message| message.seq)
                            .collect::<Vec<_>>(),
                    )?,
                    None => Vec::new(),
                }
                .into_iter()
                .collect();
                let moderated_copy = self.moderated_copy(&room)?;
                if moderated_copy && let Some((_, members)) = &records {
                    let mut differs = false;
                    for member in self.store.differing_members(&room)? {
                        let key = member
                            .parse::<radio_link::EndpointId>()
                            .map_err(|_| "fleet.db could not be read")?;
                        differs |= members.standing(&key)? != radio_link::admit::Standing::Refused;
                    }
                    if differs {
                        response.note = Some(room_checks::NOTE.into());
                    }
                }
                let shown = match &records {
                    Some((_, members)) => {
                        self.shown_authors(&room, members, &messages, &mut authors)?
                    }
                    None => Default::default(),
                };
                response.outbox = outbox.map(|rows| {
                    rows.into_iter()
                        .map(|row| radio_client::OutboxPost {
                            kind: match row.quote {
                                Some(_) => "quote".into(),
                                None => row.kind.word().into(),
                            },
                            key: row.status_key,
                            expires_at: row.expires_at,
                            post_id: row.post_id,
                            author_host: hosts.own(row.author_host),
                            author: member(row.author),
                            body: row.body,
                            sent_at: row.queued_at,
                            seq: row.seq,
                            delivered_at: row.delivered_at,
                            unreachable: row.failed_at.is_some(),
                        })
                        .collect()
                });
                let mut messages: Vec<_> = messages
                    .into_iter()
                    .map(|mut row| {
                        let hide = hides.get(&row.seq);
                        let (hidden, note) = hides::for_read(&mut row, hide, moderated_copy);
                        Message {
                            seq: row.seq,
                            kind: row.kind.word().into(),
                            author_host: hosts.of(row.author_host, authors.get(&row.seq)),
                            author: member(row.author),
                            body: row.body,
                            sent_at: row.sent_at,
                            delivered_at: row.delivered_at,
                            hidden,
                            note,
                            participant: authors
                                .get(&row.seq)
                                .and_then(|key| shown.get(key))
                                .cloned(),
                            quote: None,
                        }
                    })
                    .collect();
                self.answer_quotes(&room, &mut messages, person)?;
                response.messages = Some(messages);
            }
            Request::Status { room, networks } => {
                self.require_room(&room, networks)?;
                let mut lines = self.visible_status(&room, now)?;
                let shown = match self.moderation_store(&room)? {
                    Some((_, members)) => {
                        let sides = self.sides(&room)?;
                        let home = self.home_member(&room, &members)?;
                        for line in &mut lines {
                            line.set_by_key = line.set_by_key.take().or(home.clone());
                        }
                        name_ops::shown(
                            &members,
                            lines.iter().filter_map(|line| line.set_by_key.as_ref()),
                            sides.as_ref(),
                        )?
                    }
                    None => Default::default(),
                };
                response.status = Some(
                    lines
                        .into_iter()
                        .map(|row| StatusLine {
                            key: row.key,
                            line: row.line,
                            set_by: member(row.set_by),
                            set_at: row.set_at,
                            expires_at: row.expires_at,
                            participant: row.set_by_key.and_then(|key| shown.get(&key)).cloned(),
                        })
                        .collect(),
                );
            }
            Request::CreateRoom {
                room,
                title,
                network,
                author,
                drafted_from,
                leak_check,
                shared_with,
            } => {
                if self.store.is_cached(&room)? {
                    return Err(ROOM_EXISTS.into());
                }
                if self.shared_computer()? {
                    return Err(SHARED_NO_ROOMS.into());
                }
                let network = network.as_deref().unwrap_or("local");
                let belongs = self.require_openable(network, shared_with.as_deref())?;
                let held = held_write(HeldKind::Room, drafted_from.as_deref(), leak_check)?;
                // No author is the person, as before minor 35; a named one is checked as a member.
                let author = author.map(|author| self.member(author)).transpose()?;
                if let Some(author) = &author {
                    self.require_bound_to(author, belongs)?;
                }
                match author {
                    Some(author) if self.must_hold_in(belongs, &author, &held)? => {
                        let write = held_room(&room, belongs, &title, None, &held);
                        self.hold_room(&author, write, now, &mut response)?;
                    }
                    author
                        if author.as_ref().is_none_or(Author::is_human)
                            && self.others(belongs)? =>
                    {
                        self.ask_human_room(belongs, room, &title, None, now)?;
                        response.confirming = Some(true);
                    }
                    _ => self
                        .store
                        .create_room(&room, &self.host, &title, now, belongs)?,
                }
            }
            Request::Post {
                network,
                room,
                author,
                body,
                networks,
                drafted_from,
                leak_check,
            } => {
                let author = self.member(author)?;
                let held = held_write(HeldKind::Post, drafted_from.as_deref(), leak_check)?;
                radio_rooms::validate_post(&self.host, &author, &body, now)?;
                self.require_in_network(&room, networks, network.as_deref())?;
                let post_id = self.require_postable(&room, &author, networks)?;
                if self.must_hold(&room, &author, &held)? {
                    self.hold(&room, &author, &body, held, now, &mut response)?;
                } else if self.must_confirm(&room, &author)? {
                    if post_id.is_none() {
                        self.require_own_rate(&room, Counted::Post, body.len(), now)?;
                    }
                    let body = radio_rooms::clean_body(&body);
                    self.ask_human_write(room, author, HumanText::Post { body })?;
                    response.confirming = Some(true);
                } else {
                    self.write_post(&room, &author, &body, post_id, now, networks, &mut response)?;
                }
            }
            Request::QuotePost {
                from,
                from_network,
                messages,
                result,
                room,
                network,
                author,
                note,
                assistants_may_read,
            } => self.quote_post(
                quotes::Ask {
                    from,
                    from_network,
                    messages,
                    result,
                    room,
                    network,
                    author,
                    note,
                    assistants_may_read,
                },
                now,
                &mut response,
            )?,
            Request::StatusSet {
                network,
                room,
                key,
                line,
                author,
                expires_at,
                networks,
                drafted_from,
                leak_check,
            } => {
                let author = self.member(author)?;
                let mut held = held_write(HeldKind::Status, drafted_from.as_deref(), leak_check)?;
                held.key = Some(&key);
                held.expires_at = expires_at;
                radio_rooms::validate_status_set(
                    &key, &line, &self.host, &author, expires_at, now,
                )?;
                self.require_in_network(&room, networks, network.as_deref())?;
                let post_id = self.require_postable(&room, &author, networks)?;
                self.require_status_owner(&room, &key, &author, now)?;
                if self.must_hold(&room, &author, &held)? {
                    self.hold(&room, &author, &line, held, now, &mut response)?;
                } else if self.must_confirm(&room, &author)? {
                    if post_id.is_none() {
                        let text = key.len() + ": ".len() + line.len();
                        self.require_own_rate(&room, Counted::Status, text, now)?;
                    }
                    let line = radio_rooms::clean_status_line(&line);
                    let text = HumanText::StatusSet {
                        key,
                        line,
                        expires_at,
                    };
                    self.ask_human_write(room, author, text)?;
                    response.confirming = Some(true);
                } else {
                    self.write_status(
                        &room,
                        &author,
                        &key,
                        &line,
                        expires_at,
                        post_id,
                        now,
                        networks,
                        &mut response,
                    )?;
                }
            }
            Request::DeliberationConvene {
                room,
                title,
                author,
                kind,
                n,
                seats,
                time_box,
                network,
                drafted_from,
                leak_check,
                shared_with,
            } => {
                if self.shared_computer()? {
                    return Err(SHARED_NO_MEMBERS.into());
                }
                let network = network.as_deref().unwrap_or("local");
                let belongs = self.require_openable(network, shared_with.as_deref())?;
                let held = held_write(HeldKind::Convene, drafted_from.as_deref(), leak_check)?;
                let author = self.member(author)?;
                self.require_bound_to(&author, belongs)?;
                let terms = HeldConvene {
                    kind,
                    n,
                    seats,
                    time_box,
                };
                let record = self.convene(&terms, belongs, now)?;
                if self.must_hold_in(belongs, &author, &held)? {
                    // The seats and the time box are taken again at approval; nothing is kept now.
                    let terms = serde_json::to_string(&terms)
                        .map_err(|_| "the room store could not be written")?;
                    let write = held_room(&room, belongs, &title, Some(&terms), &held);
                    self.hold_room(&author, write, now, &mut response)?;
                } else if author.is_human() && self.others(belongs)? {
                    // As above: the seats and the time box are taken again when it is confirmed.
                    self.ask_human_room(belongs, room, &title, Some(terms), now)?;
                    response.confirming = Some(true);
                } else {
                    self.store.create_deliberation(
                        &room,
                        &self.host,
                        &title,
                        &record.to_json()?,
                        now,
                        belongs,
                    )?;
                }
            }
            Request::DeliberationTurn {
                room,
                author,
                body,
                networks,
                drafted_from,
                leak_check,
            } => {
                let author = self.seat(author)?;
                let held = held_write(HeldKind::Turn, drafted_from.as_deref(), leak_check)?;
                // Parse the text the room keeps, so the counted block is the one the room shows.
                let body = radio_rooms::clean_body(&body);
                self.require_own_room(&room, networks)?;
                self.require_open_to(&room, &author)?;
                self.require_bound_here(&room, &author)?;
                self.require_unmuted(&room)?;
                let mut record = self.deliberation(&room, now, networks)?;
                let round = record.open_round();
                record.turn(&author, &body)?;
                if self.must_hold(&room, &author, &held)? {
                    // The round is taken again at approval; nothing is kept now.
                    self.hold(&room, &author, &body, held, now, &mut response)?;
                } else if self.must_confirm(&room, &author)? {
                    // The turn is counted only once it is confirmed, so the round goes on without it.
                    self.require_own_rate(&room, Counted::Post, body.len(), now)?;
                    self.ask_human_write(room, author, HumanText::Turn { body, round })?;
                    response.confirming = Some(true);
                } else {
                    self.write_turn(&room, &author, &body, record, round, now, &mut response)?;
                }
            }
            Request::DeliberationState { room, networks } => {
                response.deliberation = Some(self.deliberation(&room, now, networks)?.view());
            }
            Request::DeliberationResult { room, networks } => {
                let record = self.deliberation(&room, now, networks)?;
                let (result, markdown) = self.deliberation_result(&room, &record)?;
                response.result = Some(result);
                response.markdown = Some(markdown);
            }
            Request::DeliberationTimeBox {
                room,
                author,
                time_box,
                networks,
            } => {
                let author = self.member(author)?;
                TimeBox::parse(&time_box).map_err(|_| TIME_BOX)?;
                self.require_writable_room(&room, networks)?;
                self.require_bound_here(&room, &author)?;
                let mut record = self.deliberation(&room, now, networks)?;
                record.set_time_box(&time_box, now)?;
                self.store.replace_deliberation(&room, &record.to_json()?)?;
                response.deliberation = Some(record.view());
            }
            Request::DeliberationStep {
                room,
                author,
                networks,
            } => {
                let author = self.seat(author)?;
                self.require_writable_room(&room, networks)?;
                self.require_bound_here(&room, &author)?;
                let mut record = self.deliberation(&room, now, networks)?;
                record.step(&author)?;
                self.store.replace_deliberation(&room, &record.to_json()?)?;
                response.deliberation = Some(record.view());
            }
            Request::RoomInvite {
                room,
                computer,
                networks,
            } => {
                let keys = self.room_invite(&room, &computer, networks)?;
                response.room_participants = self.room_participants(&room, &keys);
                response.participants = Some(keys);
            }
            Request::RoomRemove {
                room,
                computer,
                networks,
            } => {
                let keys = self.room_remove(&room, &computer, networks)?;
                response.room_participants = self.room_participants(&room, &keys);
                response.participants = Some(keys);
            }
            Request::OutboxList { network } => {
                if let Some(network) = &network {
                    if !radio_rooms::is_network_id(network) {
                        return Err("not a network".into());
                    }
                    if self.room_scope(network)? == "unknown" {
                        return Err("no such network".into());
                    }
                }
                response.held_posts = Some(
                    self.store
                        .held_list(network.as_deref())?
                        .into_iter()
                        .map(held_post)
                        .collect(),
                );
            }
            Request::OutboxApprove {
                id,
                body,
                leak_check,
                as_member,
            } => {
                // What can be checked with no change is checked now, as `approve` checks it.
                if let Some(word) = &leak_check {
                    leak_check_word(word)?;
                }
                let held = self.store.held(&id)?.ok_or(radio_rooms::NO_SUCH_HELD)?;
                self.require_room_network(&held.network)?;
                if body.is_some() && leak_check.is_none() {
                    return Err(EDIT_NEEDS_CHECK.into());
                }
                if matches!(
                    held.kind,
                    HeldKind::Post | HeldKind::Status | HeldKind::Turn
                ) {
                    self.require_link(&held.room)?;
                    self.require_unmuted(&held.room)?;
                }
                // A held room or deliberation may still open in a full network.
                if matches!(
                    held.kind,
                    HeldKind::Post | HeldKind::Status | HeldKind::Turn
                ) && self.others_network(&held.room)?.is_some()
                {
                    self.store.require_space(&held.network)?;
                }
                let ask = self.confirmation_ask(&held, Some((body.as_deref(), as_member.as_ref())));
                self.ask_confirmation(
                    Step {
                        about: id,
                        kind: StepKind::Approve {
                            body,
                            leak_check,
                            as_member,
                        },
                        ask,
                    },
                    ALREADY_ASKED,
                )?;
                response.confirming = Some(true);
            }
            Request::OutboxDecline { id } => {
                let held = self.store.held(&id)?.ok_or(radio_rooms::NO_SUCH_HELD)?;
                let ask = self.confirmation_ask(&held, None);
                self.ask_confirmation(
                    Step {
                        about: id,
                        kind: StepKind::Decline,
                        ask,
                    },
                    ALREADY_ASKED,
                )?;
                response.confirming = Some(true);
            }
            Request::StatusClear {
                network,
                room,
                key,
                author,
                networks,
            } => {
                let author = self.member(author)?;
                radio_rooms::validate_status_clear(&key, &self.host, &author, now)?;
                self.require_in_network(&room, networks, network.as_deref())?;
                if networks && self.store.is_cached(&room)? {
                    let post_id = self.queued_write(&room, &author)?;
                    self.require_link(&room)?;
                    self.require_bound_here(&room, &author)?;
                    self.require_unmuted(&room)?;
                    self.require_status_owner(&room, &key, &author, now)?;
                    // The key is the member's own text: where its writes are held, a clear leaves
                    // only for a line the room already shows.
                    let undrafted = held_write(HeldKind::Status, None, None)?;
                    if self.must_hold(&room, &author, &undrafted)?
                        && !self.store.has_live_status(&room, &key, now)?
                    {
                        response.removed = Some(false);
                    } else if self.must_confirm(&room, &author)? {
                        self.ask_human_write(room, author, HumanText::StatusClear { key })?;
                        response.confirming = Some(true);
                    } else {
                        self.store
                            .queue_status_clear(&room, &self.host, &author, &key, &post_id, now)?;
                        response.post_id = Some(post_id);
                        response.queued = Some(true);
                    }
                } else {
                    self.require_writable_room(&room, networks)?;
                    self.require_bound_here(&room, &author)?;
                    // The person can always take a line away; there are no more clears than sets.
                    if !author.is_human() {
                        self.require_unmuted(&room)?;
                        self.require_own_rate(&room, Counted::Status, key.len(), now)?;
                    }
                    // With no line to clear, nothing is sent and nothing is asked.
                    if self.must_confirm(&room, &author)?
                        && self.store.has_live_status(&room, &key, now)?
                    {
                        self.ask_human_write(room, author, HumanText::StatusClear { key })?;
                        response.confirming = Some(true);
                    } else {
                        self.clear_status(&room, &author, &key, now, networks, &mut response)?;
                    }
                }
            }
        }
        if room_write {
            self.wake_rooms();
        }
        // The label was read before the write, so its lookup cannot fail after it.
        if let Some((network, scope, shared_with)) = label {
            response.room_network = Some(network);
            response.room_scope = Some(scope);
            response.room_shared_with = shared_with;
        }
        Ok(response)
    }

    /// The released fleet operations, shared by their network counterparts.
    fn fleet_request(
        &mut self,
        request: Request,
        now: f64,
        shared: bool,
    ) -> Result<Response, String> {
        let mut response = success();
        match request {
            Request::Join { code } => {
                let code = radio_link::code::JoinCode::parse(&code)?;
                self.check_personal_join(&code.fleet)?;
                self.mark_membership(shared, false)?;
                if self.fleet_db()?.fleet()?.is_some() {
                    return Err("already in a fleet".into());
                }
                if code.hints.direct.is_empty() {
                    return Err("the join code has no address to dial".into());
                }
                self.start_link()?;
                self.link.as_ref().unwrap().join(code, now)?;
                let record = self.fleet_db()?.fleet()?.ok_or("not in a fleet")?;
                response.fleet = Some(Fleet {
                    id: record.body.id,
                    name: record.body.name,
                    version: record.body.version,
                    founder: record.body.founder,
                });
            }
            Request::ComputerRemove { computer } => {
                self.start_link()?;
                response.delivered =
                    Some(self.link.as_ref().unwrap().remove(&computer, now)? as u64);
            }
            Request::Leave {} => {
                self.start_link()?;
                response.delivered = Some(self.link.as_ref().unwrap().leave(now)? as u64);
            }
            Request::FleetInit { name } => {
                drop(self.fleet_db()?);
                if !radio_link::wire::member_name(&name) {
                    return Err("not a fleet name".into());
                }
                self.mark_membership(false, true)?;
                let dir = self.link_dir.as_deref().unwrap().to_path_buf();
                let node = radio_link::key::load_or_create(&dir)?;
                let dir = absolute_link_dir(&dir)?;
                let (record, file) = self.fleet_db()?.found(&node, &name, &dir)?;
                response.fleet = Some(Fleet {
                    id: record.body.id,
                    name: record.body.name,
                    version: record.body.version,
                    founder: record.body.founder,
                });
                response.recovery_file = Some(file.to_string_lossy().into_owned());
            }
            Request::CodeCreate { name, ttl } => {
                self.retry_link()?;
                let dir = self.link_dir.as_deref().unwrap();
                let node = radio_link::key::load_or_create(dir)?;
                let hints = radio_link::code::Hints {
                    direct: self.fleet_db()?.direct_addrs()?,
                };
                let (code, row) =
                    self.fleet_db()?
                        .create_code(&node, name.as_deref(), ttl, hints, now)?;
                response.code = Some(code.encode());
                response.code_id = Some(row.id);
                response.expires_at = Some(row.expires_at);
            }
            Request::CodeList {} => {
                response.codes = Some(
                    self.fleet_db()?
                        .codes(now)?
                        .into_iter()
                        .map(|row| JoinCodeInfo {
                            id: row.id,
                            name: row.name,
                            created: row.created,
                            expires_at: row.expires_at,
                            uses: row.uses,
                        })
                        .collect(),
                );
            }
            Request::CodeRevoke { id } => {
                response.removed = Some(self.fleet_db()?.revoke_code(&id, now)?);
            }
            Request::ComputerList {} => {
                let (rows, shared) = {
                    let db = self.fleet_db()?;
                    db.fleet()?.ok_or("not in a fleet")?;
                    (db.computers()?, db.shared_computers()?)
                };
                response.computers = Some(
                    rows.into_iter()
                        .map(|row| {
                            let mut one = listed_computer(row, self.link.as_ref(), now as u64);
                            one.shared = shared.contains(&one.id).then_some(true);
                            one
                        })
                        .collect(),
                );
            }
            Request::ComputerAccept { computer: target } => {
                let row = match &self.link {
                    Some(node) => node.accept(&target)?,
                    None => self.fleet_db()?.accept(&target)?,
                };
                response.computer = Some(computer(row));
            }
            Request::ComputerBlock { computer: target } => {
                let row = match &self.link {
                    Some(node) => node.block(&target)?,
                    None => self.fleet_db()?.block(&target)?,
                };
                response.computer = Some(computer(row));
            }
            Request::ComputerTrust { computer: target } => {
                response.computer = Some(computer(self.fleet_db()?.trust(&target)?));
            }
            _ => unreachable!("not a fleet operation"),
        }
        Ok(response)
    }

    fn network_info(&self, row: radio_link::fleet_db::Network) -> radio_client::NetworkInfo {
        let removed = self.removed_network(&row).unwrap_or(false);
        let work_together = !removed
            && row.scope == radio_link::fleet_db::Scope::Internal
            && row.state == "member"
            && self
                .network_store_reader(&row.id)
                .and_then(|db| db.works_together().map_err(str::to_owned))
                .unwrap_or(false);
        let rooms_full = row.scope != radio_link::fleet_db::Scope::Personal
            && self.store.network_full(&row.id).unwrap_or(false);
        radio_client::NetworkInfo {
            id: row.id,
            name: row.name,
            scope: row.scope.as_str().into(),
            state: if removed { "removed" } else { row.state }.into(),
            work_together,
            direct_port: row.direct_port,
            version: None,
            founder: None,
            admitters: None,
            moderators: None,
            relays: None,
            relay_weights: None,
            rooms_full: rooms_full.then_some(true),
            rate: None,
        }
    }

    fn require_network(&mut self, id: &str) -> Result<radio_client::NetworkInfo, String> {
        let row = self.fleet_db()?.network(id)?;
        Ok(self.network_info(row))
    }

    fn require_member_network(&mut self, id: &str) -> Result<radio_client::NetworkInfo, String> {
        let row = self.fleet_db()?.network(id)?;
        if self.removed_network(&row)? {
            return Err(REMOVED_HERE.into());
        }
        self.require_unleft_network(id)
    }

    fn require_unleft_network(&mut self, id: &str) -> Result<radio_client::NetworkInfo, String> {
        let network = self.require_network(id)?;
        if network.state == "left" {
            return Err("that network was left".into());
        }
        Ok(network)
    }

    fn app_network_member(&mut self, network: &str) -> Result<radio_client::NetworkInfo, String> {
        let info = self
            .require_member_network(network)
            .map_err(|error| network_phrase(&error).to_owned())?;
        if info.scope == "personal" {
            return Err("the personal network never works together".into());
        }
        if info.scope == "external" {
            return Err("an external network never works together".into());
        }
        Ok(info)
    }

    fn app_network(&mut self, network: &str) -> Result<(), String> {
        let info = self.app_network_member(network)?;
        if !info.work_together {
            return Err(radio_link::node::NOT_TOGETHER.into());
        }
        Ok(())
    }

    fn require_personal_network(&mut self, id: &str) -> Result<radio_client::NetworkInfo, String> {
        let network = self
            .fleet_db()?
            .personal_network()?
            .ok_or("no such network")?;
        if network.id != id {
            return Err("no such network".into());
        }
        Ok(self.network_info(network))
    }

    fn network_request(&mut self, request: Request, now: f64) -> Result<Response, String> {
        let mut shared = false;
        let (id, legacy) = match request {
            Request::NetworkList {} => {
                self.prune_removed_later()?;
                return Ok(Response {
                    shared: Some(self.shared_computer()?),
                    networks: Some({
                        let rows = self.fleet_db()?.networks()?;
                        let later = self.fleet_db()?.later_personals()?;
                        let mut infos: Vec<_> =
                            rows.into_iter().map(|row| self.network_info(row)).collect();
                        let at = infos
                            .iter()
                            .position(|row| row.scope == "personal")
                            .map_or(0, |at| at + 1);
                        let additions = later
                            .into_iter()
                            .map(|row| self.later_personal_row(&row))
                            .collect::<Vec<_>>();
                        infos.splice(at..at, additions);
                        infos
                    }),
                    ..success()
                });
            }
            Request::NetworkInit { name, scope } => {
                let scope =
                    radio_link::fleet_db::Scope::parse(scope.as_deref().unwrap_or("personal"))?;
                if scope != radio_link::fleet_db::Scope::Personal {
                    return self.init_scoped_network(&name, scope);
                }
                (None, Request::FleetInit { name })
            }
            Request::NetworkJoin {
                code,
                shared: join_shared,
                port,
                name,
            } => {
                self.prune_removed_later()?;
                shared = join_shared;
                if let Ok(code) = radio_link::code::NetworkCode::parse(&code) {
                    if port.is_some() {
                        return Err(LATER_PORT_ONLY.into());
                    }
                    return self.join_scoped_network(code, shared, name.as_deref(), now);
                }
                let personal = radio_link::code::JoinCode::parse(&code)?;
                if name.is_some() {
                    return Err(name_ops::PERSONAL.into());
                }
                if port.is_some()
                    && self.fleet_db.is_none()
                    && self.fleet_db_path.as_deref().is_none_or(|path| {
                        fs::symlink_metadata(path)
                            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
                    })
                {
                    return Err(LATER_PORT_ONLY.into());
                }
                self.check_personal_join(&personal.fleet)?;
                if port.is_some() && !shared {
                    return Err(LATER_PORT_ONLY.into());
                }
                let first = self.fleet_db()?.fleet()?;
                if port.is_some() && first.is_none() {
                    return Err(LATER_PORT_ONLY.into());
                }
                if first.is_some() && shared {
                    self.mark_membership(shared, false)?;
                    if first
                        .as_ref()
                        .is_some_and(|record| record.body.id == personal.fleet)
                        || self
                            .fleet_db()?
                            .later_personals()?
                            .iter()
                            .any(|row| row.id == personal.fleet)
                    {
                        return Err("already in that personal network".into());
                    }
                    if self.fleet_db()?.later_personals()?.len()
                        >= radio_link::fleet_db::LATER_PERSONAL_MAX
                    {
                        return Err(radio_link::fleet_db::LATER_PERSONAL_FULL.into());
                    }
                    let port = port.ok_or(LATER_NEEDS_PORT)?;
                    self.check_later_port(port)?;
                    return self.join_later_personal(personal, port, now);
                }
                (None, Request::Join { code })
            }
            Request::NetworkCodeCreate {
                network,
                name,
                ttl,
                uses,
            } => {
                let info = self.require_member_network(&network)?;
                if info.scope != "personal" {
                    let (mut db, key) = self.network_store_and_key(&network)?;
                    let (code, row) =
                        db.create_network_code(&key, name.as_deref(), ttl, uses, now)?;
                    return Ok(Response {
                        network: Some(info),
                        code: Some(code.encode()),
                        code_id: Some(row.id),
                        expires_at: Some(row.expires_at),
                        ..success()
                    });
                }
                if uses.is_some_and(|uses| uses != 1) {
                    return Err("a personal network's codes have one use".into());
                }
                (Some(network), Request::CodeCreate { name, ttl })
            }
            Request::NetworkCodeList { network } => {
                let info = self.require_network(&network)?;
                if info.scope != "personal" {
                    let (mut db, _) = self.network_store_and_key(&network)?;
                    let rows = if matches!(info.state.as_str(), "left" | "removed") {
                        db.codes_read_only(now)?
                    } else {
                        db.codes(now)?
                    };
                    let codes = rows
                        .into_iter()
                        .map(|row| JoinCodeInfo {
                            id: row.id,
                            name: row.name,
                            created: row.created,
                            expires_at: row.expires_at,
                            uses: row.uses,
                        })
                        .collect();
                    return Ok(Response {
                        network: Some(info),
                        codes: Some(codes),
                        ..success()
                    });
                }
                (Some(network), Request::CodeList {})
            }
            Request::NetworkCodeRevoke { network, id } => {
                let info = self.require_unleft_network(&network)?;
                if info.scope != "personal" {
                    let (mut db, _) = self.network_store_and_key(&network)?;
                    return Ok(Response {
                        network: Some(info),
                        removed: Some(db.revoke_code(&id, now)?),
                        ..success()
                    });
                }
                (Some(network), Request::CodeRevoke { id })
            }
            Request::NetworkAdmitterAdd { network, computer } => {
                return self.network_role_change(&network, &computer, Role::Admitter, true);
            }
            Request::NetworkAdmitterRemove { network, computer } => {
                return self.network_role_change(&network, &computer, Role::Admitter, false);
            }
            Request::NetworkModeratorAdd { network, computer } => {
                return self.network_role_change(&network, &computer, Role::Moderator, true);
            }
            Request::NetworkModeratorRemove { network, computer } => {
                return self.network_role_change(&network, &computer, Role::Moderator, false);
            }
            Request::NetworkRelayAdd {
                network,
                url,
                token,
                weight,
            } => {
                return self.network_relay_add(&network, url, token, weight);
            }
            Request::NetworkRelayWeight {
                network,
                url,
                weight,
            } => {
                return self.network_relay_weight(&network, url, weight);
            }
            Request::NetworkRelayRemove { network, url } => {
                return self.network_relay_remove(&network, url);
            }
            Request::NetworkRelayList { network } => {
                return self.network_relay_list(&network);
            }
            Request::NetworkRate {
                network,
                minute,
                day,
            } => {
                return self.network_rate(&network, minute, day);
            }
            Request::NetworkModerate { network, act } => {
                return self.network_moderate(&network, &act, false);
            }
            Request::NetworkModerateUndo { network, act } => {
                return self.network_moderate(&network, &act, true);
            }
            Request::NetworkParticipantBlock {
                network,
                computer,
                on,
            } => {
                return self.network_participant_block(&network, computer.as_deref(), on);
            }
            Request::NetworkNameSet { network, name } => {
                return self.network_name_set(&network, &name, now);
            }
            Request::NetworkVouch {
                network,
                computer,
                name,
            } => {
                return self.network_vouch(&network, &computer, Some(&name), now);
            }
            Request::NetworkVouchRemove { network, computer } => {
                return self.network_vouch(&network, &computer, None, now);
            }
            Request::NetworkLinkDecline {
                network,
                computer,
                entry,
            } => {
                return self.network_link_decline(&network, &computer, &entry);
            }
            Request::NetworkLinkUnlink { network, entry } => {
                return self.network_link_unlink(&network, &entry);
            }
            Request::NetworkLinkList { network } => {
                return self.network_link_list(&network);
            }
            Request::NetworkLeftList { after, limit } => {
                return self.network_left_list(after.as_deref(), limit);
            }
            Request::NetworkParticipantList {
                network,
                after,
                limit,
            } => {
                return self.network_participant_list(&network, after.as_deref(), limit);
            }
            // With a `url` it changes a mark, which `apply` asks the person for.
            Request::NetworkRelayKnown { known, .. } => {
                return self.network_relay_known(None, known, now);
            }
            Request::NetworkLeave { network } => {
                self.prune_removed_later()?;
                if self
                    .fleet_db()?
                    .later_personals()?
                    .iter()
                    .any(|row| row.id == network)
                {
                    return self.leave_later_personal(&network, now);
                }
                let info = self.require_unleft_network(&network)?;
                if info.scope != "personal" {
                    let _guard = self.relay_guard(&network, false)?;
                    // Signing is best effort; the retained store and key are not
                    // required to leave the local index.
                    if let Ok((mut db, key)) = self.network_store_and_key(&network) {
                        let _ = db.leave(&key, now);
                    }
                    self.fleet_db()?.leave_network(&network)?;
                    let mut info = info;
                    info.work_together = self.require_network(&network)?.work_together;
                    info.direct_port = None;
                    return Ok(Response {
                        network: Some(info),
                        delivered: Some(0),
                        ..success()
                    });
                }
                (Some(network), Request::Leave {})
            }
            Request::NetworkForget { network } => {
                self.prune_removed_later()?;
                radio_link::fleet_db::network_store_path(Path::new(""), &network)
                    .map_err(|_| "not a network")?;
                if self
                    .fleet_db()?
                    .later_personals()?
                    .iter()
                    .any(|row| row.id == network)
                {
                    return Err("the personal network is never forgotten; leave it instead".into());
                }
                let info = self.require_network(&network)?;
                if info.scope == "personal" {
                    return Err("the personal network is never forgotten; leave it instead".into());
                }
                if info.state != "left" {
                    return Err("leave the network first".into());
                }
                let _guard = self.relay_guard(&network, false)?;
                self.store.delete_network_rooms(&network)?;
                self.fleet_db()?.forget_network(&network)?;
                let networks = self.fleet_db()?.networks()?;
                let later = self.fleet_db()?.later_personals()?;
                remove_orphan_network_files(
                    self.link_dir.as_deref().ok_or("the link is not set up")?,
                    self.fleet_db_path
                        .as_deref()
                        .ok_or("the link is not set up")?,
                    &networks,
                    &later,
                )?;
                return Ok(Response {
                    network: Some(info),
                    ..success()
                });
            }
            Request::NetworkComputerList { network } => {
                let info = self.require_network(&network)?;
                if info.scope != "personal" {
                    let store = self.network_store(&network)?;
                    let rows = store.computers()?;
                    let mut waiting = store.waiting_participants()?;
                    let links = self
                        .network_links
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let node = links.node(&network);
                    return Ok(Response {
                        network: Some(info),
                        computers: Some(
                            rows.into_iter()
                                .map(|row| {
                                    let mut one = listed_computer(row, node, now as u64);
                                    one.participant =
                                        waiting.remove(&one.id).map(name_ops::participant);
                                    one
                                })
                                .collect(),
                        ),
                        ..success()
                    });
                }
                (Some(network), Request::ComputerList {})
            }
            Request::NetworkComputerAccept {
                network,
                computer: target,
            } => {
                let info = self.require_member_network(&network)?;
                if info.scope != "personal" {
                    let pending = {
                        let links = self
                            .network_links
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        links
                            .node(&network)
                            .map(|node| node.admit_accept(&target, now))
                            .transpose()?
                    };
                    let (row, delivered) = if let Some(pending) = pending {
                        let row = pending.computer.clone();
                        (row, pending.wait())
                    } else {
                        let (mut db, key) = self.network_store_and_key(&network)?;
                        let (row, _) = db.admit_accept(&key, &target, now)?;
                        (row, Ok(0))
                    };
                    // Also when telling the others takes long: the computer is let in already.
                    self.pass_on_name(&network, &row.key);
                    let delivered = delivered?;
                    return Ok(Response {
                        network: Some(self.require_network(&network)?),
                        computer: Some(computer(row)),
                        delivered: Some(delivered as u64),
                        ..success()
                    });
                }
                (Some(network), Request::ComputerAccept { computer: target })
            }
            Request::NetworkComputerBlock { network, computer } => {
                (Some(network), Request::ComputerBlock { computer })
            }
            Request::NetworkComputerTrust { network, computer } => {
                (Some(network), Request::ComputerTrust { computer })
            }
            Request::NetworkComputerRemove { network, computer } => {
                (Some(network), Request::ComputerRemove { computer })
            }
            _ => unreachable!("not a network operation"),
        };
        let before = id
            .as_deref()
            .map(|id| self.require_personal_network(id))
            .transpose()?;
        let leaving = matches!(legacy, Request::Leave {});
        let result = self.fleet_request(legacy, now, shared);
        let after = if leaving {
            None
        } else {
            self.fleet_db()
                .ok()
                .and_then(|db| db.personal_network().ok().flatten())
                .map(|row| self.network_info(row))
        };
        twin_answer(result, leaving, before, after)
    }

    fn set_network_work_together(
        &self,
        network: &str,
        on: bool,
        now: f64,
        asked: Option<&[String]>,
    ) -> Result<usize, String> {
        let pending = {
            let links = self
                .network_links
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            links
                .node(network)
                .map(|node| node.set_work_together(on, now, asked))
                .transpose()?
        };
        let delivered = if let Some(pending) = pending {
            pending.wait()?
        } else {
            let (mut db, key) = self.network_store_and_key(network)?;
            db.set_work_together_with(&key, on, now, asked)?;
            0
        };
        Ok(delivered)
    }

    fn network_store_and_key(
        &self,
        id: &str,
    ) -> Result<(radio_link::fleet_db::FleetDb, radio_link::SecretKey), String> {
        let key = radio_link::key::load_network_key(
            self.link_dir.as_deref().ok_or("the link is not set up")?,
            id,
        )?;
        Ok((self.network_store(id)?, key))
    }

    fn network_store(&self, id: &str) -> Result<radio_link::fleet_db::FleetDb, String> {
        radio_link::fleet_db::FleetDb::open_existing(&self.network_store_file(id)?)
            .map_err(String::from)
    }

    fn network_store_reader(&self, id: &str) -> Result<radio_link::fleet_db::FleetDb, String> {
        radio_link::fleet_db::FleetDb::open_reader(&self.network_store_file(id)?)
            .map_err(String::from)
    }

    fn network_store_file(&self, id: &str) -> Result<std::path::PathBuf, String> {
        let path = radio_link::fleet_db::network_store_path(
            self.fleet_db_path
                .as_deref()
                .ok_or("the link is not set up")?,
            id,
        )?;
        if !std::fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
            return Err("no such network".into());
        }
        Ok(path)
    }

    fn network_role_change(
        &mut self,
        id: &str,
        computer: &str,
        role: Role,
        add: bool,
    ) -> Result<Response, String> {
        let mut network = self.require_member_network(id)?;
        if network.scope == "personal" {
            return Err(match role {
                Role::Admitter => "the personal network has no admitters yet",
                Role::Moderator => "the personal network has no moderators",
            }
            .into());
        }
        let _guard = self.relay_guard(id, false)?;
        let (mut db, key) = self.network_store_and_key(id)?;
        let record = db.change_role(&key, computer, role, add)?;
        drop(db);
        if matches!(role, Role::Moderator)
            && let Some(node) = self
                .network_links
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .node(id)
        {
            node.refresh_membership();
        }
        if let Ok(sync) = self.network_sync() {
            network_links::start_network_push(&sync, id, &record);
        }
        network.version = Some(record.body.version);
        match role {
            Role::Admitter => network.admitters = Some(record.body.admitters),
            Role::Moderator => network.moderators = Some(record.body.moderators),
        }
        Ok(Response {
            network: Some(network),
            ..success()
        })
    }

    /// What a join is told of a network that still has a row in the index.
    fn listed_here(&self, row: &radio_link::fleet_db::Network) -> Result<String, String> {
        Ok(if self.removed_network(row)? {
            REMOVED_HERE
        } else if row.state == "left" {
            "that network was left"
        } else {
            "already a member of that network"
        }
        .into())
    }

    /// Refuses, before anything is dialed, a personal code whose network can't be personal here,
    /// whatever its record says. The record itself is checked as it is stored.
    fn check_personal_join(&mut self, id: &str) -> Result<(), String> {
        use radio_link::fleet_db::{Scope, WAS_EXTERNAL};
        let (later, row, external, left) = {
            let db = self.fleet_db()?;
            (
                db.later_personals()?.iter().any(|row| row.id == id),
                db.networks()?.into_iter().find(|row| row.id == id),
                db.marked_external(id)?,
                db.left_personal(id)?.is_some(),
            )
        };
        if later {
            return Err("already in that personal network".into());
        }
        match row {
            // Being in a personal network has refusals of its own, which follow.
            Some(row) if row.scope == Scope::Personal => return Ok(()),
            Some(row) => return Err(self.listed_here(&row)?),
            None => {}
        }
        if external {
            return Err(WAS_EXTERNAL.into());
        }
        if !left {
            self.check_unknown_rooms(id)?;
        }
        Ok(())
    }

    /// Refuses a network this computer keeps rooms of and nothing else: it left that network under a
    /// Radio that kept no keys, so nothing here can tell it from another one under the same id.
    fn check_unknown_rooms(&self, id: &str) -> Result<(), String> {
        if self.store.holds_rooms_of(id)? {
            return Err(UNKNOWN_ROOMS.into());
        }
        Ok(())
    }

    fn check_network_join(&mut self, id: &str) -> Result<(), String> {
        use radio_link::fleet_db::{NETWORKS_OTHER_MAX, Scope, WAS_PERSONAL};
        let db = self.fleet_db()?;
        let rows = db.networks()?;
        if let Some(row) = rows.iter().find(|row| row.id == id) {
            drop(db);
            return Err(self.listed_here(row)?);
        }
        if db.fleet()?.is_some_and(|record| record.body.id == id)
            || db.later_personals()?.iter().any(|row| row.id == id)
        {
            return Err("already a member of that network".into());
        }
        if db.left_personal(id)?.is_some() {
            return Err(WAS_PERSONAL.into());
        }
        if rows
            .iter()
            .filter(|row| row.scope != Scope::Personal)
            .count()
            >= NETWORKS_OTHER_MAX
        {
            return Err("too many networks; at most 8 besides the personal one".into());
        }
        drop(db);
        self.check_unknown_rooms(id)?;
        if !radio_link::wire::member_name(&self.host) {
            return Err(NOT_LINK_NAME.into());
        }
        Ok(())
    }

    fn check_later_port(&mut self, port: u16) -> Result<(), String> {
        use radio_link::fleet_db::{DIRECT_PORT_RANGE, DIRECT_PORT_TAKEN};
        if port == radio_link::endpoint::PORT {
            return Err(radio_link::endpoint::NETWORK_PORT.into());
        }
        if port < 1024 {
            return Err(DIRECT_PORT_RANGE.into());
        }
        let link_port = self.link_port;
        let db = self.fleet_db()?;
        if port == link_port
            || db
                .networks()?
                .iter()
                .any(|row| row.direct_port == Some(port))
            || db
                .later_personals()?
                .iter()
                .any(|row| row.direct_port == port)
        {
            return Err(DIRECT_PORT_TAKEN.into());
        }
        Ok(())
    }

    fn prune_removed_later(&mut self) -> Result<(), String> {
        if self.fleet_db.is_none()
            && self.fleet_db_path.as_deref().is_none_or(|path| {
                fs::symlink_metadata(path).is_err_and(|error| {
                    error.kind() == std::io::ErrorKind::NotFound
                        || error.raw_os_error() == Some(libc::ENOTDIR)
                })
            })
        {
            return Ok(());
        }
        let rows = self.fleet_db()?.later_personals()?;
        let mut removed = false;
        for row in rows {
            let gone = self
                .network_store_reader(&row.id)
                .and_then(|db| db.fleet().map_err(String::from))
                .is_ok_and(|record| record.is_none_or(|record| record.body.id != row.id));
            if !gone {
                continue;
            }
            self.network_links
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .stop_one(&row.id, &self.log);
            let left = self.leaving_later(&row.id);
            self.fleet_db()?
                .remove_later_personal(&row.id, left.as_ref())?;
            removed = true;
            self.log.event(
                "network",
                "later_removed",
                &[("network", Field::Text(&row.id))],
            );
        }
        if removed {
            let networks = self.fleet_db()?.networks()?;
            let later = self.fleet_db()?.later_personals()?;
            remove_orphan_network_files(
                self.link_dir.as_deref().ok_or("the link is not set up")?,
                self.fleet_db_path
                    .as_deref()
                    .ok_or("the link is not set up")?,
                &networks,
                &later,
            )?;
        }
        Ok(())
    }

    /// The keys to keep for a later personal network as its row goes. The store is opened to write, so
    /// one an older Radio left is brought up to date first. The log says when it has none to give: it
    /// can't be read, or an older Radio cleared it. The index then has only keys an earlier leave kept,
    /// or none, and with none any rooms of the network here refuse every join under its id.
    fn leaving_later(&self, id: &str) -> Option<radio_link::fleet_db::LeftPersonal> {
        let left = self
            .network_store(id)
            .and_then(|store| store.leaving_personal(id).map_err(String::from))
            .ok()
            .flatten();
        if left.is_none() {
            self.log.event(
                "network",
                "later_keys_missing",
                &[("network", Field::Text(id))],
            );
        }
        left
    }

    fn later_personal_row(
        &self,
        row: &radio_link::fleet_db::LaterPersonal,
    ) -> radio_client::NetworkInfo {
        self.later_personal_info(row)
            .unwrap_or_else(|_| radio_client::NetworkInfo {
                id: row.id.clone(),
                name: row.name.clone(),
                scope: "personal".into(),
                state: "member".into(),
                work_together: false,
                direct_port: Some(row.direct_port),
                version: None,
                founder: None,
                admitters: None,
                moderators: None,
                relays: None,
                relay_weights: None,
                rooms_full: None,
                rate: None,
            })
    }

    fn later_personal_info(
        &self,
        row: &radio_link::fleet_db::LaterPersonal,
    ) -> Result<radio_client::NetworkInfo, String> {
        let record = self
            .network_store_reader(&row.id)?
            .fleet()?
            .ok_or("the network has no record")?;
        Ok(radio_client::NetworkInfo {
            id: row.id.clone(),
            name: record.body.name,
            scope: "personal".into(),
            state: "member".into(),
            work_together: false,
            direct_port: Some(row.direct_port),
            version: Some(record.body.version),
            founder: Some(record.body.founder),
            admitters: None,
            moderators: None,
            relays: None,
            relay_weights: None,
            rooms_full: None,
            rate: None,
        })
    }

    fn join_later_personal(
        &mut self,
        code: radio_link::code::JoinCode,
        port: u16,
        now: f64,
    ) -> Result<Response, String> {
        use radio_link::fleet_db::{FleetDb, network_store_path};
        if code.hints.direct.is_empty() {
            return Err("the join code has no address to dial".into());
        }
        let mut addrs = self.fleet_db()?.direct_addrs()?;
        for addr in &mut addrs {
            addr.set_port(port);
        }
        if addrs.is_empty() {
            return Err(radio_link::endpoint::NO_OWN_ADDRESS.into());
        }
        if !radio_link::wire::member_name(&self.host) {
            return Err(NOT_LINK_NAME.into());
        }
        let sha = build_hash()?.to_owned();
        let link_dir = self.link_dir.clone().ok_or("the link is not set up")?;
        let networks = self.fleet_db()?.networks()?;
        let later = self.fleet_db()?.later_personals()?;
        let index = self
            .fleet_db_path
            .as_deref()
            .ok_or("the link is not set up")?;
        remove_orphan_network_files(&link_dir, index, &networks, &later)?;
        let id = code.fleet.clone();
        let path = network_store_path(index, &id)?;
        let key_path = link_dir
            .join(radio_link::key::NETWORKS_DIR)
            .join(format!("{id}.key"));
        let files = [
            path.clone(),
            path.with_file_name(format!("{id}.db-wal")),
            path.with_file_name(format!("{id}.db-shm")),
            key_path.clone(),
        ];
        for file in &files {
            match fs::symlink_metadata(file) {
                Err(error)
                    if error.kind() == std::io::ErrorKind::NotFound
                        || error.raw_os_error() == Some(libc::ENOTDIR) => {}
                _ => {
                    return Err(if file == &key_path {
                        "the network key already exists"
                    } else {
                        "fleet.db could not be opened"
                    }
                    .into());
                }
            }
        }
        let key = radio_link::key::create_network_key(&link_dir, &id)?;
        let mut node = None;
        let result = (|| -> Result<Response, String> {
            let mut store = FleetDb::open(&path)?;
            if let Some(left) = self.fleet_db()?.left_personal(&id)? {
                store.hold_to_left(&left)?;
            }
            node = Some(network_links::start_later(
                key,
                &addrs,
                store,
                &self.host,
                &sha,
                self.shared.clone(),
            )?);
            node.as_ref().unwrap().join(code, now)?;
            let store = FleetDb::open_existing(&path)?;
            let record = store.fleet()?.ok_or("the network has no record")?;
            if record.body.id != id {
                return Err("the join answer named another network".into());
            }
            let info = self.later_personal_info(&radio_link::fleet_db::LaterPersonal {
                id: id.clone(),
                name: record.body.name.clone(),
                direct_port: port,
            })?;
            self.check_later_port(port)?;
            self.fleet_db()?
                .add_later_personal(&id, &record.body.name, port)?;
            self.network_links
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert_later(id.clone(), node.take().unwrap(), addrs, &self.log);
            Ok(Response {
                network: Some(info),
                ..success()
            })
        })();
        if result.is_err() {
            drop(node.take());
            for file in files {
                let _ = fs::remove_file(file);
            }
        }
        result
    }

    fn leave_later_personal(&mut self, id: &str, now: f64) -> Result<Response, String> {
        // Retry a link that was off before asking it to sign and deliver its leave.
        self.sync_network_links();
        let row = self
            .fleet_db()?
            .later_personals()?
            .into_iter()
            .find(|row| row.id == id)
            .ok_or("no such network")?;
        let info = self.later_personal_row(&row);
        let taken = {
            let mut links = self
                .network_links
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            links.take_later(id, &self.log)
        };
        let result = (|| {
            let outcome = if let Some((node, addrs)) = taken {
                let outcome = node.leave(now);
                if let Err(error) = outcome
                    && error != radio_link::node::STILL_TELLING
                {
                    self.network_links
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .insert_later(id.to_owned(), node, addrs, &self.log);
                    return Err(error.into());
                }
                drop(node);
                outcome
            } else {
                Ok(0)
            };
            // A timed-out leave must not leave an index row whose background task
            // can erase its fleet record. Dropping the node ends that task first.
            let index = self
                .fleet_db_path
                .as_deref()
                .ok_or("the link is not set up")?;
            let mut db = radio_link::fleet_db::FleetDb::open_existing(index)?;
            db.remove_later_personal(id, self.leaving_later(id).as_ref())?;
            let networks = db.networks()?;
            let later = db.later_personals()?;
            remove_orphan_network_files(
                self.link_dir.as_deref().ok_or("the link is not set up")?,
                index,
                &networks,
                &later,
            )?;
            let delivered = outcome
                .map_err(|_| "left the personal network; delivery to peers was not confirmed")?;
            Ok(Response {
                network: Some(info),
                delivered: Some(delivered as u64),
                ..success()
            })
        })();
        self.network_links
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .finish_later_leave(id);
        result
    }

    fn join_scoped_network(
        &mut self,
        code: radio_link::code::NetworkCode,
        shared: bool,
        name: Option<&str>,
        now: f64,
    ) -> Result<Response, String> {
        use radio_link::{
            fleet_db::{FleetDb, Scope, network_store_path},
            join::NetworkAsk,
            participant::{Record, clean_name, own_name},
        };
        // Before anything is written: a name that can't be shown asks nobody.
        let name = name.map(clean_name).transpose()?;
        if code.hints.relays.is_empty() {
            return Err("the join code has no address to dial".into());
        }
        if self.fleet_db.is_none() {
            let path = self
                .fleet_db_path
                .as_deref()
                .ok_or(radio_link::relay_gate::REFUSED)?;
            let db = FleetDb::open_existing(path).map_err(|_| radio_link::relay_gate::REFUSED)?;
            self.fleet_db = Some(Arc::new(Mutex::new(db)));
        }
        self.fleet_db()?.relay_gate(&code.hints.relays)?;
        self.check_network_join(&code.network)?;
        self.mark_membership(shared, false)?;
        let link_dir = self.link_dir.clone().ok_or("the link is not set up")?;
        let id = &code.network;
        let networks = self.fleet_db()?.networks()?;
        let later = self.fleet_db()?.later_personals()?;
        let index = self
            .fleet_db_path
            .as_deref()
            .ok_or("the link is not set up")?;
        remove_orphan_network_files(&link_dir, index, &networks, &later)?;
        let store_path = network_store_path(index, id)?;
        let wal = store_path.with_file_name(format!("{id}.db-wal"));
        let shm = store_path.with_file_name(format!("{id}.db-shm"));
        let made = [store_path.clone(), wal, shm];
        let member_key = link_dir
            .join(radio_link::key::NETWORKS_DIR)
            .join(format!("{id}.key"));
        let check_collisions = || {
            for (path, phrase) in made
                .iter()
                .map(|path| (path, "fleet.db could not be opened"))
                .chain(std::iter::once((
                    &member_key,
                    "the network key already exists",
                )))
            {
                match fs::symlink_metadata(path) {
                    Err(error)
                        if error.kind() == std::io::ErrorKind::NotFound
                            || error.raw_os_error() == Some(libc::ENOTDIR) => {}
                    _ => return Err(phrase),
                }
            }
            Ok(())
        };
        check_collisions()?;
        let key = radio_link::key::load_or_create_joining_key(&link_dir, &code.network)?;
        let relays = code
            .hints
            .relays
            .iter()
            .map(|url| url.parse())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| radio_link::relay_gate::REFUSED)?;
        let chosen = name
            .map(|name| own_name(&key, id, &name, now))
            .transpose()?;
        let answer = (self.network_ask)(
            key.clone(),
            &relays,
            &code,
            chosen.as_ref(),
            build_hash()?.into(),
            radio_link::admit::Limits::default(),
        )?;
        let NetworkAsk::Admitted(answer) = answer else {
            return Ok(Response {
                waiting: Some(true),
                ..success()
            });
        };
        if answer.fleet.body.id != code.network
            || radio_link::fleet::accept(None, &answer.fleet).is_err()
        {
            return Err("the join answer is not valid".into());
        }
        self.fleet_db()?.relay_gate(&answer.fleet.body.relays)?;
        self.check_network_join(&code.network)?;
        check_collisions()?;
        // External until the person says which it is, in Radio's own alert (N15), and until then none of
        // its links count. No one is at a shared computer to answer, so nothing is held there.
        let shared = self.shared_computer()?;
        let scope = if shared {
            Scope::Internal
        } else {
            Scope::External
        };
        radio_link::key::promote_joining_key(&link_dir, id)?;
        let mut result = (|| {
            let mut store = FleetDb::open(&store_path)?;
            store.joined_network(&key.public(), &code, &answer, now)?;
            if let Some(chosen) = chosen {
                store.apply_participant(&Record::Name(chosen), &key.public())?;
            }
            let row = self
                .fleet_db()?
                .add_joined_network(id, &answer.fleet.body.name, scope)?;
            let mut network = self.network_info(row);
            network.version = Some(answer.fleet.body.version);
            network.founder = Some(answer.fleet.body.founder.clone());
            Ok(Response {
                network: Some(network),
                ..success()
            })
        })();
        if result.is_err() {
            for path in made {
                let _ = fs::remove_file(path);
            }
            let _ = radio_link::key::demote_network_key(&link_dir, id);
        }
        if let Ok(response) = &mut result
            && !shared
            && self
                .fleet_db()
                .is_ok_and(|db| db.scope_unsaid(id) == Ok(true))
            && self.ask_joined_scope(id)
        {
            response.confirming = Some(true);
        }
        result
    }

    fn init_scoped_network(
        &mut self,
        name: &str,
        scope: radio_link::fleet_db::Scope,
    ) -> Result<Response, String> {
        use radio_link::fleet_db::{FleetDb, NETWORKS_OTHER_MAX, Scope, network_store_path};
        if !radio_link::wire::member_name(name) {
            return Err("not a network name".into());
        }
        self.mark_membership(false, true)?;
        let networks = self.fleet_db()?.networks()?;
        let link_dir = self
            .link_dir
            .as_ref()
            .ok_or("the link is not set up")?
            .clone();
        let later = self.fleet_db()?.later_personals()?;
        let fleet_db_path = self
            .fleet_db_path
            .as_deref()
            .ok_or("the link is not set up")?;
        remove_orphan_network_files(&link_dir, fleet_db_path, &networks, &later)?;
        if networks
            .iter()
            .filter(|row| row.scope != Scope::Personal)
            .count()
            >= NETWORKS_OTHER_MAX
        {
            return Err("too many networks; at most 8 besides the personal one".into());
        }
        let id = radio_link::fleet::new_network_id()?;
        let store_path = network_store_path(fleet_db_path, &id)?;
        let key = radio_link::key::create_network_key(&link_dir, &id)?;
        let mut made = vec![
            link_dir
                .join(radio_link::key::NETWORKS_DIR)
                .join(format!("{id}.key")),
        ];
        let result = (|| {
            let recovery_path = absolute_link_dir(&link_dir)?
                .join(radio_link::key::NETWORKS_DIR)
                .join(format!("{id}.recovery.key"));
            let wal = store_path.with_file_name(format!("{id}.db-wal"));
            let shm = store_path.with_file_name(format!("{id}.db-shm"));
            // A collision must never open or remove a file this call did not make.
            for (path, phrase) in [
                (&store_path, "fleet.db could not be opened"),
                (&wal, "fleet.db could not be opened"),
                (&shm, "fleet.db could not be opened"),
                (&recovery_path, "the recovery key could not be written"),
            ] {
                match fs::symlink_metadata(path) {
                    Err(error)
                        if error.kind() == std::io::ErrorKind::NotFound
                            || error.raw_os_error() == Some(libc::ENOTDIR) => {}
                    Ok(_) if path == &recovery_path => {
                        return Err("a recovery key file is waiting to be moved".into());
                    }
                    _ => return Err(phrase.into()),
                }
            }
            made.extend([store_path.clone(), wal, shm, recovery_path.clone()]);
            let mut store = FleetDb::open(&store_path)?;
            let record = store.found_network(&key, &id, name, &recovery_path)?;
            let row = self.fleet_db()?.add_network(&id, name, scope)?;
            let mut network = self.network_info(row);
            network.version = Some(record.body.version);
            network.founder = Some(record.body.founder);
            Ok(Response {
                network: Some(network),
                recovery_file: Some(recovery_path.to_string_lossy().into_owned()),
                ..success()
            })
        })();
        if result.is_err() {
            for path in made {
                let _ = fs::remove_file(path);
            }
        }
        result
    }

    fn require_room_network(&mut self, network: &str) -> Result<(), String> {
        if network == "local" {
            return Ok(());
        }
        if network.len() != 64
            || !network
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err("not a network".into());
        }
        let row = self
            .fleet_db()
            .and_then(|db| db.network(network).map_err(String::from))
            .map_err(|error| network_phrase(&error).to_owned())?;
        if row.state != "member" {
            return Err("that network was left".into());
        }
        if self.removed_network(&row)? {
            return Err(REMOVED_HERE.into());
        }
        Ok(())
    }

    /// Whose messages this computer leaves out of `room`, and after which number, by the records of
    /// its network.
    fn left_out(
        &self,
        room: &str,
        records: Option<&(String, radio_link::fleet_db::FleetDb)>,
    ) -> Result<Vec<(String, u64)>, String> {
        let Some((network, members)) = records else {
            return Ok(Vec::new());
        };
        let mut keys = mutes::room_mutes(&self.store, members, network, room)?;
        // After the mutes, so that a block of somebody muted leaves out everything.
        keys.extend(
            members
                .blocked_participants()?
                .into_iter()
                .map(|key| (key, 0)),
        );
        Ok(keys)
    }

    /// What an answer about `room` says for the computer a message is from: its name, or for this one
    /// its name in the room's network (SECURITY N12).
    fn answered_hosts(
        &mut self,
        room: &str,
        records: Option<&(String, radio_link::fleet_db::FleetDb)>,
    ) -> Result<name_ops::Hosts, String> {
        let (own_name, own_key) = match records {
            Some((_, members)) => (
                Some(name_ops::own_name(Some(members))),
                members.own_network_key()?,
            ),
            None => (
                self.others_network(room)?.map(|_| name_ops::own_name(None)),
                None,
            ),
        };
        // Looked up only where they are answered by another name.
        let mut own_names = HashSet::new();
        if own_name.is_some() {
            own_names = self.store.own_names()?;
            own_names.insert(self.host.clone());
        }
        Ok(name_ops::Hosts {
            own_name,
            own_key,
            own_names,
        })
    }

    /// Who wrote each of these messages, by computer. One nobody signed for is put to its room's
    /// home in `authors`, when that is known.
    fn shown_authors(
        &self,
        room: &str,
        members: &radio_link::fleet_db::FleetDb,
        messages: &[radio_rooms::Message],
        authors: &mut HashMap<u64, String>,
    ) -> Result<HashMap<String, radio_client::Participant>, String> {
        if let Some(home) = self.home_member(room, members)? {
            for message in messages {
                authors.entry(message.seq).or_insert_with(|| home.clone());
            }
        }
        let sides = self.sides(room)?;
        Ok(name_ops::shown(members, authors.values(), sides.as_ref())?)
    }

    fn room_scope(&mut self, network: &str) -> Result<String, String> {
        if network == "local" {
            return Ok("local".into());
        }
        match self
            .fleet_db()
            .and_then(|db| db.network(network).map_err(String::from))
        {
            Ok(row) => Ok(row.scope.as_str().into()),
            Err(error) if error == "no such network" => Ok("unknown".into()),
            Err(error) => Err(network_phrase(&error).to_owned()),
        }
    }

    /// What a room that belongs there counts as: one of the personal network shared with a linked one has
    /// others in it, as one of an internal network has (SECURITY N7).
    fn scope_of(&mut self, belongs: Belongs) -> Result<String, String> {
        let scope = self.room_scope(belongs.network)?;
        Ok(counted_scope(&scope, belongs.shared_with.is_some()).into())
    }

    fn require_room(&self, room: &str, networks: bool) -> Result<(), String> {
        self.store
            .room(room)?
            .filter(|row| networks || row.network == "local")
            .ok_or_else(|| "no such room".to_owned())
            .map(|_| ())
    }

    /// Refuses a write whose app named the network it expects `room` in, when the room is in
    /// another. Room ids are shared across networks and the first room to arrive keeps its id, so
    /// an id alone may name a room somebody else sent. A hidden room answers as a missing one.
    fn require_in_network(
        &self,
        room: &str,
        networks: bool,
        expected: Option<&str>,
    ) -> Result<(), String> {
        let Some(expected) = expected else {
            return Ok(());
        };
        if expected != "local" && !radio_rooms::is_network_id(expected) {
            return Err("not a network".into());
        }
        self.store
            .room(room)?
            .filter(|row| networks || row.network == "local")
            .ok_or("no such room")
            .and_then(|row| {
                if row.network == expected {
                    Ok(())
                } else {
                    Err(ANOTHER_NETWORK)
                }
            })
            .map_err(String::from)
    }

    /// The checks every write queued for a cached room's home shares, and its fresh retry id.
    fn queued_write(&mut self, room: &str, author: &radio_rooms::Author) -> Result<String, String> {
        let row = self.store.room(room)?.ok_or("no such room")?;
        self.require_room_network(&row.network)?;
        // The home's link counts a name in bytes; refuse here what it would refuse, so one
        // write never holds the queue behind it.
        if radio_rooms::clean_author(author)?.name.len() > NAME_MAX_BYTES {
            return Err(NOT_A_NAME.into());
        }
        random_id()
    }

    /// Checks where a room to be opened would belong: a network this computer is in, or none, and
    /// the linked one it is shared with.
    fn require_openable<'a>(
        &mut self,
        network: &'a str,
        shared_with: Option<&'a str>,
    ) -> Result<Belongs<'a>, String> {
        self.require_room_network(network)?;
        if let Some(other) = shared_with {
            self.require_shared_link(network, other)?;
        }
        Ok(Belongs {
            network,
            shared_with,
        })
    }

    /// Adds an accepted member of a room's network, or in a shared room of the linked one, to the
    /// room's participants, the room's opener first, and answers them all. Local rooms take no
    /// invitations, and of the personal network's only those shared with a linked one do.
    fn room_invite(
        &mut self,
        room: &str,
        computer: &str,
        networks: bool,
    ) -> Result<Vec<String>, String> {
        let network = self.network_with_participants(room, networks, NO_INVITATIONS)?;
        let key = computer_id(computer)?;
        let db = self.linking_store(&network)?;
        let opener = self.linking_key(&network)?.public().to_string();
        // This computer's own key has no accepted row in its own network store.
        let standing = db.standing(&key)?;
        drop(db);
        let shared_with = self.store.room(room)?.and_then(|row| row.shared_with);
        if computer != opener && standing != radio_link::admit::Standing::Accepted {
            // One that the room's own network removed comes in by no card of the other's.
            let Some(other) = shared_with
                .as_deref()
                .filter(|_| standing != radio_link::admit::Standing::Refused)
            else {
                return Err(NOT_NETWORK_MEMBER.into());
            };
            self.require_linked_member(&network, other, &key)?;
        }
        let joins = computer != opener && !self.store.is_participant(room, computer)?;
        // The person confirms their write for those in the room when they were asked; the store
        // refuses the same way while a held write waits.
        if joins && confirm::lock(&self.confirmations).writes_into(room) {
            return Err(radio_rooms::ROOM_AWAITS_APPROVAL.into());
        }
        let participants = self
            .store
            .add_participant(room, &network, &self.host, &opener, computer)?;
        // The other network is to know who joined. The invitation stands without it: a later round
        // does the same.
        if joins
            && shared_with.is_some()
            && let Ok(sync) = self.network_sync()
        {
            sync.start_link_round();
        }
        Ok(participants)
    }

    /// Takes a computer out of a room homed here and answers who is left, the room's opener
    /// first. It need not be in the network any more.
    fn room_remove(
        &mut self,
        room: &str,
        computer: &str,
        networks: bool,
    ) -> Result<Vec<String>, String> {
        let network = self.network_with_participants(room, networks, NO_PARTICIPANTS)?;
        computer_id(computer)?;
        let opener = self.linking_key(&network)?.public().to_string();
        self.store
            .remove_participant(room, &network, &self.host, &opener, computer)
    }

    /// The network of a room homed here that has participants; a local room, or a personal one that
    /// isn't shared, has none and is refused as `without`.
    fn network_with_participants(
        &mut self,
        room: &str,
        networks: bool,
        without: &'static str,
    ) -> Result<String, String> {
        if self.shared_computer()? {
            return Err(SHARED_NO_ROOMS.into());
        }
        let row = self.require_own_room(room, networks)?;
        if row.network == "local"
            || row.shared_with.is_none()
                && self
                    .fleet_db()?
                    .personal_network()?
                    .is_some_and(|personal| personal.id == row.network)
        {
            return Err(without.into());
        }
        Ok(row.network)
    }

    /// Checks that a room is homed here and nobody has left its network.
    fn require_own_room(&mut self, room: &str, networks: bool) -> Result<RoomRow, String> {
        self.store.require_writable(room, networks)?;
        let row = self.store.room(room)?.ok_or("no such room")?;
        self.require_room_network(&row.network)?;
        Ok(row)
    }

    /// [`Self::require_own_room`] for a write that is never held.
    fn require_writable_room(&mut self, room: &str, networks: bool) -> Result<(), String> {
        self.require_own_room(room, networks)?;
        self.require_link(room)
    }

    /// Whether `room` is shared with a linked network and read only here: their link doesn't count, or
    /// it is homed here and this computer is not in both (SECURITY N7).
    fn link_stopped(&mut self, room: &str) -> Result<bool, String> {
        let row = self.store.room(room)?.ok_or("no such room")?;
        let Some(other) = &row.shared_with else {
            return Ok(false);
        };
        let homed = !self.store.is_cached(room)?;
        let links = shared_links::SharedLinks::new(self.index_file()?);
        Ok(links.stopped(&row.network, other, homed)?)
    }

    /// Refuses what is written into a shared room that is read only here, or whose link can't be read.
    fn require_link(&mut self, room: &str) -> Result<(), String> {
        self.require_room(room, true)?;
        if self.link_stopped(room).unwrap_or(true) {
            return Err(SHARED_READ_ONLY.into());
        }
        Ok(())
    }

    /// [`Self::require_link`] for the person, whose writes are never held: a member's is, by
    /// [`Self::must_hold`].
    fn require_open_to(&mut self, room: &str, author: &Author) -> Result<(), String> {
        if author.is_human() {
            self.require_link(room)?;
        }
        Ok(())
    }

    fn member(&mut self, member: Member) -> Result<Author, String> {
        if self.shared_computer()? {
            return Err(SHARED_NO_MEMBERS.into());
        }
        let author = author(member);
        if self.store.is_member(&author)? {
            Ok(author)
        } else {
            Err(NOT_MEMBER.into())
        }
    }

    /// Refuses a member that registered apps bind to another network than the room's or the linked one
    /// it is shared with. While their link doesn't count nobody writes there, which every caller sees
    /// to. A member with two bindings matches no room, and a bound member writes in no local room.
    fn require_bound_to(&mut self, author: &Author, belongs: Belongs) -> Result<(), String> {
        let bindings = self.store.bindings(author)?;
        let here = match bindings.as_slice() {
            [] => true,
            [bound] => bound == belongs.network || Some(bound.as_str()) == belongs.shared_with,
            _ => false,
        };
        if here {
            Ok(())
        } else {
            Err(BOUND_ELSEWHERE.into())
        }
    }

    /// [`Self::require_bound_to`] for an existing room, checked after the room's own lookup
    /// so a hidden room still answers as a missing one.
    fn require_bound_here(&mut self, room: &str, author: &Author) -> Result<(), String> {
        let row = self.store.room(room)?.ok_or("no such room")?;
        self.require_bound_to(author, row.belongs())
    }

    /// Whether a member's write into `room` waits for the person (SECURITY N4), asked after the
    /// bound check: a member with no binding writing into an external room, or into a room of a
    /// network with no index row, is held, and so is a write drafted in a network that ranks
    /// above the room's, and every member's into a shared room that is read only here (N7). The
    /// person's own writes never are.
    fn must_hold(
        &mut self,
        room: &str,
        author: &Author,
        held: &HeldWrite<'_>,
    ) -> Result<bool, String> {
        if !author.is_human() && self.link_stopped(room)? {
            return Ok(true);
        }
        let row = self.store.room(room)?.ok_or("no such room")?;
        self.must_hold_in(row.belongs(), author, held)
    }

    /// [`Self::must_hold`] for a room that is not opened yet.
    fn must_hold_in(
        &mut self,
        belongs: Belongs,
        author: &Author,
        held: &HeldWrite<'_>,
    ) -> Result<bool, String> {
        if author.is_human() {
            return Ok(false);
        }
        let scope = self.scope_of(belongs)?;
        if matches!(scope.as_str(), "external" | "unknown")
            && self.store.bindings(author)?.is_empty()
        {
            return Ok(true);
        }
        let Some(from) = held.drafted_from else {
            return Ok(false);
        };
        // A draft from a network with no index row ranks highest: it fails closed.
        let from_rank = match from {
            "local" => 3,
            from => match self.room_scope(from)?.as_str() {
                "unknown" => 3,
                scope => scope_rank(scope),
            },
        };
        Ok(from_rank > scope_rank(&scope))
    }

    /// Whether a write into `room` waits for the person's confirmation (SECURITY N15): their own
    /// write into any room but one of the personal network's own, one of unknown scope included.
    fn must_confirm(&mut self, room: &str, author: &Author) -> Result<bool, String> {
        Ok(author.is_human() && self.others_network(room)?.is_some())
    }

    /// The network of `room` unless the room is the person's own, as [`Self::others`] says.
    fn others_network(&mut self, room: &str) -> Result<Option<String>, String> {
        let row = self.store.room(room)?.ok_or("no such room")?;
        Ok(self.others(row.belongs())?.then_some(row.network))
    }

    /// Whether a room that belongs there is not the person's own: any but a local one and one of the
    /// personal network that isn't shared, one of unknown scope included.
    fn others(&mut self, belongs: Belongs) -> Result<bool, String> {
        let scope = self.scope_of(belongs)?;
        Ok(!matches!(scope.as_str(), "local" | "personal"))
    }

    /// Refuses a write of `text` bytes by this computer into a room homed here once it has written as
    /// much into the room's network, or into the one it is shared with, as any participant may, or the
    /// first's rooms are full here (SECURITY N14). The person's own rooms have neither bound, and what is
    /// written into them counts toward none.
    fn require_own_rate(
        &mut self,
        room: &str,
        counted: Counted,
        text: usize,
        now: f64,
    ) -> Result<(), String> {
        let Some(network) = self.others_network(room)? else {
            return Ok(());
        };
        let shared_with = self.store.room(room)?.and_then(|row| row.shared_with);
        for counts in shared_with.iter().chain([&network]) {
            let rate = self.network_own_rate(counts)?;
            let shared_only = self.room_scope(counts)? == "personal";
            self.store
                .require_own_rate(counts, shared_only, counted, text, rate, now)?;
        }
        self.store.require_space(&network)
    }

    /// Refuses a write into a cached room whose network's rooms are full here: what its home then
    /// numbers could not be kept (SECURITY N14).
    fn require_cache_space(&mut self, room: &str) -> Result<(), String> {
        match self.others_network(room)? {
            Some(network) => self.store.require_space(&network),
            None => Ok(()),
        }
    }

    /// Asks the person to confirm their own write, as the room keeps it; nothing is written now.
    fn ask_human_write(
        &mut self,
        room: String,
        author: Author,
        text: HumanText,
    ) -> Result<(), String> {
        let row = self.store.room(&room)?.ok_or("no such room")?;
        let author = member(author);
        let sent_as = one_line_member(&author);
        let mut lines = self.belongs_lines(row.belongs());
        lines.push(format!("Room: {room}"));
        // Whoever that computer lets in later is sent this too.
        if self.store.is_cached(&room)? {
            lines.push(KEPT_ELSEWHERE.into());
        }
        // Neither a room id, a status key nor a shown author holds a line break, so no two
        // writes share what a step is about.
        let (kind, confirm_label, header, about) = match &text {
            HumanText::Post { body } => (
                "post",
                "Post",
                "Post this as you?",
                format!("post\n{room}\n{sent_as}\n{body}"),
            ),
            HumanText::StatusSet {
                key,
                line,
                expires_at,
            } => (
                "status line",
                "Set",
                "Set this status line as you?",
                format!("status_set\n{room}\n{sent_as}\n{key}\n{expires_at:?}\n{line}"),
            ),
            HumanText::StatusClear { key } => (
                "status line, cleared",
                "Clear",
                "Clear this status line as you?",
                format!("status_clear\n{room}\n{sent_as}\n{key}"),
            ),
            // A seat has one turn a round, so only one of its turns waits.
            HumanText::Turn { .. } => (
                "turn",
                "Post",
                "Post this turn as you?",
                format!("turn\n{room}\n{sent_as}"),
            ),
        };
        lines.extend([format!("Kind: {kind}"), format!("Sent as: {sent_as}")]);
        let asked = match &text {
            HumanText::Post { body } => {
                push_text(&mut lines, body);
                POST_ASKED
            }
            HumanText::StatusSet {
                key,
                line,
                expires_at,
            } => {
                push_status(&mut lines, key, *expires_at);
                push_text(&mut lines, line);
                WRITE_ASKED
            }
            HumanText::StatusClear { key } => {
                push_status(&mut lines, key, None);
                WRITE_ASKED
            }
            HumanText::Turn { body, round } => {
                lines.push(format!("Round: {round}"));
                push_text(&mut lines, body);
                WRITE_ASKED
            }
        };
        self.ask_confirmation(
            Step {
                about,
                ask: Ask {
                    confirm_label: confirm_label.into(),
                    header: header.into(),
                    message: lines.join("\n"),
                },
                kind: StepKind::Write(HumanWrite {
                    network: row.network,
                    home: row.home,
                    created: row.created,
                    room,
                    author,
                    text,
                }),
            },
            asked,
        )
    }

    /// Makes the person's confirmed write, checked again now: only into the very room they were
    /// asked about, never a later one of the same name.
    fn confirmed_write(
        &mut self,
        write: HumanWrite,
        response: &mut Response,
    ) -> Result<(), String> {
        let now = now()?;
        let author = self.member(write.author)?;
        let room = write.room.as_str();
        self.store
            .room(room)?
            .filter(|row| {
                (&row.network, &row.home, row.created)
                    == (&write.network, &write.home, write.created)
            })
            .ok_or("no such room")?;
        match write.text {
            HumanText::Post { body } => {
                let post_id = self.require_postable(room, &author, true)?;
                self.write_post(room, &author, &body, post_id, now, true, response)
            }
            HumanText::StatusSet {
                key,
                line,
                expires_at,
            } => {
                let post_id = self.require_postable(room, &author, true)?;
                self.write_status(
                    room, &author, &key, &line, expires_at, post_id, now, true, response,
                )
            }
            HumanText::StatusClear { key } if self.store.is_cached(room)? => {
                let post_id = self.queued_write(room, &author)?;
                self.require_link(room)?;
                self.require_unmuted(room)?;
                self.store
                    .queue_status_clear(room, &self.host, &author, &key, &post_id, now)?;
                response.post_id = Some(post_id);
                response.queued = Some(true);
                Ok(())
            }
            HumanText::StatusClear { key } => {
                self.require_writable_room(room, true)?;
                self.clear_status(room, &author, &key, now, true, response)
            }
            HumanText::Turn { body, round } => {
                self.require_writable_room(room, true)?;
                self.require_unmuted(room)?;
                let mut record = self.deliberation(room, now, true)?;
                if record.open_round() != round {
                    return Err(ROUND_ENDED.into());
                }
                record.turn(&author, &body)?;
                self.write_turn(room, &author, &body, record, round, now, response)
            }
        }
    }

    /// Asks the person to confirm a room or, with its terms, a deliberation they open in another
    /// network; nothing is opened now, and the room's id stays free.
    fn ask_human_room(
        &mut self,
        belongs: Belongs,
        room: String,
        title: &str,
        terms: Option<HeldConvene>,
        now: f64,
    ) -> Result<(), String> {
        radio_rooms::validate_room(&room, &self.host, title, now)?;
        if self.store.room(&room)?.is_some() {
            return Err(ROOM_EXISTS.into());
        }
        let title = radio_rooms::clean_title(title);
        let (kind, header) = if terms.is_some() {
            ("deliberation", "Open this deliberation as you?")
        } else {
            ("room", "Open this room as you?")
        };
        let mut lines = self.belongs_lines(belongs);
        lines.extend([
            format!("Room: {room}"),
            format!("Kind: {kind}"),
            "Opened by: this computer".into(),
        ]);
        if let Some(terms) = &terms {
            push_terms(&mut lines, terms);
        }
        push_text(&mut lines, &title);
        self.ask_confirmation(
            Step {
                // Only one room of a name can be opened, so only one waits.
                about: format!("open\n{room}"),
                ask: Ask {
                    confirm_label: "Open".into(),
                    header: header.into(),
                    message: lines.join("\n"),
                },
                kind: StepKind::Open(HumanRoom {
                    network: belongs.network.to_owned(),
                    shared_with: belongs.shared_with.map(str::to_owned),
                    room,
                    title,
                    terms,
                }),
            },
            WRITE_ASKED,
        )
    }

    /// Opens the room or deliberation the person confirmed, checked again now; a time box counts
    /// from now.
    fn confirmed_room(&mut self, open: &HumanRoom) -> Result<(), String> {
        if self.shared_computer()? {
            return Err(SHARED_NO_ROOMS.into());
        }
        let belongs = self.require_openable(&open.network, open.shared_with.as_deref())?;
        let now = now()?;
        let (room, title) = (&open.room, &open.title);
        match &open.terms {
            Some(terms) => {
                let record = self.convene(terms, belongs, now)?.to_json()?;
                self.store
                    .create_deliberation(room, &self.host, title, &record, now, belongs)
            }
            None => self
                .store
                .create_room(room, &self.host, title, now, belongs),
        }
    }

    /// Sets a status line that [`Self::require_postable`] took, or queues it for a cached room's
    /// home.
    #[allow(clippy::too_many_arguments)]
    fn write_status(
        &mut self,
        room: &str,
        author: &Author,
        key: &str,
        line: &str,
        expires_at: Option<f64>,
        post_id: Option<String>,
        now: f64,
        networks: bool,
        response: &mut Response,
    ) -> Result<(), String> {
        if let Some(post_id) = post_id {
            self.store.queue_status_set(
                room, &self.host, author, key, line, expires_at, &post_id, now,
            )?;
            response.post_id = Some(post_id);
            response.queued = Some(true);
        } else {
            let text = key.len() + ": ".len() + line.len();
            self.require_own_rate(room, Counted::Status, text, now)?;
            response.seq = Some(self.store.set_status_visible(
                room, key, line, &self.host, author, expires_at, now, networks,
            )?);
        }
        Ok(())
    }

    /// Clears a status line of a room kept here.
    fn clear_status(
        &mut self,
        room: &str,
        author: &Author,
        key: &str,
        now: f64,
        networks: bool,
        response: &mut Response,
    ) -> Result<(), String> {
        let seq = self
            .store
            .clear_status_visible(room, key, &self.host, author, now, networks)?;
        response.removed = Some(seq.is_some());
        response.seq = seq;
        Ok(())
    }

    /// Writes a turn that `record` has taken in `round`.
    #[allow(clippy::too_many_arguments)]
    fn write_turn(
        &mut self,
        room: &str,
        author: &Author,
        body: &str,
        mut record: Record,
        round: u32,
        now: f64,
        response: &mut Response,
    ) -> Result<(), String> {
        self.require_own_rate(room, Counted::Post, body.len(), now)?;
        response.seq = Some(self.store.post_turn(
            room,
            &self.host,
            author,
            body,
            |seq| {
                record.counted(round, seq);
                record.to_json()
            },
            now,
        )?);
        response.deliberation = Some(record.view());
        Ok(())
    }

    /// The checks a post or a status line into `room` passes before it is held, asked for or
    /// written; answers a fresh retry id when the room is a cached one, whose home it is queued for.
    fn require_postable(
        &mut self,
        room: &str,
        author: &Author,
        networks: bool,
    ) -> Result<Option<String>, String> {
        let post_id = if networks && self.store.is_cached(room)? {
            let post_id = self.queued_write(room, author)?;
            self.require_open_to(room, author)?;
            self.require_cache_space(room)?;
            Some(post_id)
        } else {
            self.require_own_room(room, networks)?;
            self.require_open_to(room, author)?;
            None
        };
        self.require_bound_here(room, author)?;
        self.require_unmuted(room)?;
        Ok(post_id)
    }

    /// Writes a post that [`Self::require_postable`] took, or queues it for a cached room's home.
    #[allow(clippy::too_many_arguments)]
    fn write_post<'a>(
        &mut self,
        room: &str,
        author: &Author,
        text: impl Into<radio_rooms::Text<'a>>,
        post_id: Option<String>,
        now: f64,
        networks: bool,
        response: &mut Response,
    ) -> Result<(), String> {
        let text = text.into();
        if let Some(post_id) = post_id {
            self.store
                .queue_post(room, &self.host, author, text, &post_id, now)?;
            response.post_id = Some(post_id);
            response.queued = Some(true);
        } else {
            self.require_own_rate(room, Counted::Post, text.size(), now)?;
            response.seq = Some(
                self.store
                    .post_visible(room, &self.host, author, text, now, networks)?,
            );
        }
        Ok(())
    }

    /// Holds one write for the person and answers `held` and its id.
    fn hold(
        &mut self,
        room: &str,
        author: &Author,
        body: &str,
        held: HeldWrite<'_>,
        now: f64,
        response: &mut Response,
    ) -> Result<(), String> {
        let id = random_id()?;
        self.store
            .hold(&id, room, &self.host, author, body, held, now)?;
        response.held = Some(true);
        response.held_id = Some(id);
        Ok(())
    }

    /// Holds one room creation for the person and answers `held` and its id.
    fn hold_room(
        &mut self,
        author: &Author,
        write: HeldRoom<'_>,
        now: f64,
        response: &mut Response,
    ) -> Result<(), String> {
        let id = random_id()?;
        self.store.hold_room(&id, &self.host, author, write, now)?;
        response.held = Some(true);
        response.held_id = Some(id);
        Ok(())
    }

    /// A deliberation's record from its terms: each seat a registered member bound to no network
    /// but the room's or the linked one it is shared with, and the time box counted from `now`.
    fn convene(
        &mut self,
        terms: &HeldConvene,
        belongs: Belongs,
        now: f64,
    ) -> Result<Record, String> {
        let seats = terms
            .seats
            .iter()
            .map(|seat| self.seat(seat.clone()))
            .collect::<Result<Vec<_>, _>>()?;
        let mut from = Vec::with_capacity(seats.len());
        for seat in &seats {
            self.require_bound_to(seat, belongs)?;
            let bound = self.store.bindings(seat)?.pop();
            from.push(bound.filter(|bound| bound != belongs.network));
        }
        Record::convene(&terms.kind, terms.n, seats)?
            .seated_from(from)
            .time_boxed(terms.time_box.as_deref(), now)
    }

    /// The alert's line for a network. The name is shown only when it reads cleanly; the id
    /// alone never fails the ask.
    fn network_line(&mut self, network: &str) -> String {
        format!("Network: {}", self.named_network(network))
    }

    /// The alert's lines for where a room belongs: whoever is in the linked network it is shared with
    /// may be in the room too.
    fn belongs_lines(&mut self, belongs: Belongs) -> Vec<String> {
        let mut lines = vec![self.network_line(belongs.network)];
        lines.extend(belongs.shared_with.map(|other| self.shared_line(other)));
        lines
    }

    fn shared_line(&mut self, other: &str) -> String {
        format!("Shared with: network {}", self.named_network(other))
    }

    /// A network's id, with its name when that reads cleanly.
    fn named_network(&mut self, network: &str) -> String {
        self.network_name(network)
            .map_or_else(|| network.into(), |name| format!("{network} ({name})"))
    }

    /// The name of a network this computer is in, when it reads cleanly.
    fn network_name(&mut self, network: &str) -> Option<String> {
        self.fleet_db()
            .ok()
            .and_then(|db| db.network(network).ok())
            .map(|row| row.name)
            .filter(|name| radio_link::wire::member_name(name))
    }

    /// The alert for approving (with the edited body and `as` asked for) or declining `held`.
    fn confirmation_ask(
        &mut self,
        held: &radio_rooms::Held,
        approve: Option<(Option<&str>, Option<&Member>)>,
    ) -> Ask {
        let mut lines = self.belongs_lines(held.belongs());
        lines.push(format!("Room: {}", held.room));
        // A room kept elsewhere: whoever its home lets in later is sent this too. No write into a
        // room of the person's own computers is held, so this is always another network's.
        if self.store.is_cached(&held.room).unwrap_or(true) {
            lines.push(KEPT_ELSEWHERE.into());
        }
        lines.extend([
            format!(
                "Kind: {}",
                match held.kind {
                    HeldKind::Post => "post",
                    HeldKind::Status => "status line",
                    HeldKind::Turn => "turn",
                    HeldKind::Room => "room",
                    HeldKind::Convene => "deliberation",
                }
            ),
            format!("From: {} {}", held.author.kind, held.author.name),
        ]);
        match held.kind {
            HeldKind::Status => {
                push_status(
                    &mut lines,
                    held.key.as_deref().unwrap_or_default(),
                    held.expires_at,
                );
            }
            HeldKind::Convene => match held
                .terms
                .as_deref()
                .and_then(|raw| serde_json::from_str::<HeldConvene>(raw).ok())
            {
                Some(terms) => push_terms(&mut lines, &terms),
                None => lines.push("Terms: unreadable".into()),
            },
            _ => {}
        }
        let mut text = held.body.as_str();
        let confirm_label = if let Some((body, as_member)) = approve {
            // A turn is sent as its own seat, whatever `as` asks (`approve` refuses one).
            lines.push(match (held.kind, as_member) {
                (HeldKind::Turn, _) => {
                    format!("Sent as: {} {}", held.author.kind, held.author.name)
                }
                // `as` is the request's own text, checked only when applied: shown on one line.
                (_, Some(member)) => format!("Sent as: {}", one_line_member(member)),
                (_, None) => "Sent as: you".into(),
            });
            text = body.unwrap_or(text);
            "Approve"
        } else {
            "Decline"
        };
        let text = match held.kind {
            HeldKind::Room | HeldKind::Convene => radio_rooms::clean_title(text),
            HeldKind::Status => radio_rooms::clean_status_line(text),
            HeldKind::Post | HeldKind::Turn => radio_rooms::clean_body(text),
        };
        push_text(&mut lines, &text);
        Ask {
            confirm_label: confirm_label.into(),
            header: format!("{confirm_label} a held post?"),
            message: lines.join("\n"),
        }
    }

    /// Puts `step` behind the alert on screen, starting the dialog thread when none runs.
    /// Answers `asked` when a step for the same thing already waits.
    fn ask_confirmation(&self, step: Step, asked: &str) -> Result<(), String> {
        let backend = self.confirm.clone().ok_or(NO_CONFIRM)?;
        let mut queue = confirm::lock(&self.confirmations);
        if queue.asked(&step.about) {
            return Err(asked.into());
        }
        if queue.full(&step.kind) {
            return Err(TOO_MANY_ASKS.into());
        }
        queue.waiting.push_back(step);
        if !queue.showing {
            let confirmations = Arc::clone(&self.confirmations);
            let (pause, log) = (self.alert_pause, self.log.clone());
            let spawned = std::thread::Builder::new()
                .spawn(move || confirm::show_waiting(&confirmations, &*backend, pause, &log));
            if spawned.is_err() {
                queue.waiting.pop_back();
                return Err(NO_CONFIRM.into());
            }
            queue.showing = true;
        }
        Ok(())
    }

    /// Applies every step the person confirmed, on the server thread, oldest first.
    fn apply_confirmed(&mut self) -> Vec<Result<Response, String>> {
        let steps: Vec<Step> = confirm::lock(&self.confirmations)
            .confirmed
            .drain(..)
            .collect();
        let stopping = self.stopping();
        steps
            .into_iter()
            .take_while(|_| !stopping.load(Ordering::SeqCst))
            .map(|step| {
                let op = step.kind.op();
                let result = self.apply_step(step);
                match &result {
                    Ok(_) => self
                        .log
                        .event("confirm", "applied", &[("op", Field::Text(op))]),
                    Err(error) => self.log.event(
                        "confirm",
                        "refused",
                        &[("op", Field::Text(op)), ("error", Field::Text(error))],
                    ),
                }
                result
            })
            .collect()
    }

    /// Takes one confirmed step as its op took it before it waited, checked again now.
    fn apply_step(&mut self, step: Step) -> Result<Response, String> {
        let mut response = success();
        match step.kind {
            StepKind::Approve {
                body,
                leak_check,
                as_member,
            } => {
                self.approve(
                    &step.about,
                    body,
                    leak_check,
                    as_member,
                    now()?,
                    &mut response,
                )?;
                self.wake_rooms();
            }
            StepKind::Decline => {
                if !self.store.remove_held(&step.about)? {
                    return Err(radio_rooms::NO_SUCH_HELD.into());
                }
                response.declined = Some(true);
            }
            StepKind::Mark { request, members } => {
                // None of these changes which links run.
                let unlinked = marks::signs_link(&request)
                    || matches!(
                        request,
                        Request::NetworkRelayKnown { .. } | Request::NetworkLeftDelete { .. }
                    );
                response = self
                    .change_mark(request, &step.ask, members.as_deref(), now()?)
                    .map_err(|error| network_phrase(&error).to_owned())?;
                if !unlinked {
                    self.sync_network_links();
                }
            }
            StepKind::Write(write) => {
                self.confirmed_write(write, &mut response)?;
                self.wake_rooms();
            }
            StepKind::Open(open) => {
                self.confirmed_room(&open)?;
                self.wake_rooms();
            }
            StepKind::Quote(quote) => {
                self.confirmed_quote(quote, &mut response)?;
                self.wake_rooms();
            }
        }
        Ok(response)
    }

    /// Opens a held room, or convenes a held deliberation, as this computer, at approval time.
    fn approve_room(
        &mut self,
        held: &radio_rooms::Held,
        title: &str,
        as_member: Option<Member>,
        now: f64,
    ) -> Result<(), String> {
        if as_member.is_some() {
            return Err(ROOM_AS_COMPUTER.into());
        }
        if self.shared_computer()? {
            return Err(SHARED_NO_ROOMS.into());
        }
        let belongs = self.require_openable(&held.network, held.shared_with.as_deref())?;
        let record = match &held.terms {
            Some(terms) => {
                let terms: HeldConvene =
                    serde_json::from_str(terms).map_err(|_| "the room store could not be read")?;
                Some(self.convene(&terms, belongs, now)?.to_json()?)
            }
            None => None,
        };
        self.store
            .release_room(&held.id, &self.host, title, record.as_deref(), now)
    }

    /// Sends a held write through the path its op takes now, removing it in the same transaction.
    fn approve(
        &mut self,
        id: &str,
        body: Option<String>,
        leak_check: Option<String>,
        as_member: Option<Member>,
        now: f64,
        response: &mut Response,
    ) -> Result<(), String> {
        let check = leak_check.as_deref().map(leak_check_word).transpose()?;
        let held = self.store.held(id)?.ok_or(radio_rooms::NO_SUCH_HELD)?;
        if body.is_some() && check.is_none() {
            return Err(EDIT_NEEDS_CHECK.into());
        }
        let body = body.unwrap_or_else(|| held.body.clone());
        if matches!(held.kind, HeldKind::Room | HeldKind::Convene) {
            return self.approve_room(&held, &body, as_member, now);
        }
        let author = match (held.kind, as_member) {
            (HeldKind::Turn, Some(_)) => return Err(TURN_AS_SEAT.into()),
            // The seat is checked again: it may have been unregistered or bound elsewhere since.
            (HeldKind::Turn, None) => {
                let seat = self.seat(member(held.author.clone()))?;
                self.require_bound_here(&held.room, &seat)?;
                seat
            }
            (_, None) => Author::human(self.host.clone()),
            (_, Some(member)) if member.kind == radio_rooms::HUMAN => author(member),
            (_, Some(member)) => {
                let member = self.member(member)?;
                if self.store.bindings(&member)?.is_empty() {
                    return Err(NOT_BOUND_THERE.into());
                }
                self.require_bound_to(&member, held.belongs())
                    .map_err(|error| match error.as_str() {
                        BOUND_ELSEWHERE => NOT_BOUND_THERE.into(),
                        _ => error,
                    })?;
                member
            }
        };
        let room = held.room.as_str();
        if self.store.is_cached(room)? {
            self.require_room_network(&held.network)?;
            self.require_link(room)?;
            self.require_unmuted(room)?;
            // The home's link counts a name in bytes; refuse here what it would refuse.
            if radio_rooms::clean_author(&author)?.name.len() > NAME_MAX_BYTES {
                return Err(NOT_A_NAME.into());
            }
            self.require_cache_space(room)?;
            let post_id = random_id()?;
            match held.kind {
                HeldKind::Post => self
                    .store
                    .release_queued_post(id, room, &self.host, &author, &body, &post_id, now)?,
                HeldKind::Status => {
                    let key = held.key.as_deref().ok_or("not a status key")?;
                    self.require_status_owner(room, key, &author, now)?;
                    self.store.release_queued_status(
                        id,
                        room,
                        &self.host,
                        &author,
                        key,
                        &body,
                        held.expires_at,
                        &post_id,
                        now,
                    )?
                }
                HeldKind::Turn | HeldKind::Room | HeldKind::Convene => {
                    return Err(radio_rooms::HOMED_ELSEWHERE.into());
                }
            }
            response.post_id = Some(post_id);
            response.queued = Some(true);
            return Ok(());
        }
        self.require_writable_room(room, true)?;
        self.require_unmuted(room)?;
        let (counted, text) = match held.kind {
            HeldKind::Status => {
                let key = held.key.as_deref().unwrap_or_default();
                (Counted::Status, key.len() + ": ".len() + body.len())
            }
            _ => (Counted::Post, body.len()),
        };
        self.require_own_rate(room, counted, text, now)?;
        response.seq = Some(match held.kind {
            HeldKind::Post => self
                .store
                .release_post(id, room, &self.host, &author, &body, now)?,
            HeldKind::Status => {
                let key = held.key.as_deref().ok_or("not a status key")?;
                self.store.release_status(
                    id,
                    room,
                    key,
                    &body,
                    &self.host,
                    &author,
                    held.expires_at,
                    now,
                )?
            }
            HeldKind::Turn => {
                let body = radio_rooms::clean_body(&body);
                let mut record = self.deliberation(room, now, true)?;
                let round = record.open_round();
                record.turn(&author, &body)?;
                let seq = self.store.release_turn(
                    id,
                    room,
                    &self.host,
                    &author,
                    &body,
                    |seq| {
                        record.counted(round, seq);
                        record.to_json()
                    },
                    now,
                )?;
                response.deliberation = Some(record.view());
                seq
            }
            // Opened by `approve_room` before the room's own path is taken.
            HeldKind::Room | HeldKind::Convene => return Err(radio_rooms::NO_SUCH_HELD.into()),
        });
        Ok(())
    }

    /// A member, with its name cleaned as the store keeps it, so one member is one seat.
    fn seat(&mut self, member: Member) -> Result<Author, String> {
        radio_rooms::clean_author(&self.member(member)?)
    }

    /// A deliberation's record, first ended and kept so if its time box has run out at `now`.
    fn deliberation(&mut self, room: &str, now: f64, networks: bool) -> Result<Record, String> {
        self.require_room(room, networks)?;
        let mut record =
            Record::from_json(&self.store.deliberation(room)?.ok_or(NOT_DELIBERATION)?)?;
        let writable = match self.require_writable_room(room, networks) {
            Ok(()) => true,
            Err(error)
                if error == "that network was left"
                    || error == "no such network"
                    || error == REMOVED_HERE
                    || error == SHARED_READ_ONLY =>
            {
                false
            }
            Err(error) => return Err(error),
        };
        if writable && record.expire(now) {
            self.store.replace_deliberation(room, &record.to_json()?)?;
            self.wake_rooms();
        }
        Ok(record)
    }

    /// The result of `room`'s deliberation and its markdown, each seat labelled with its
    /// network, the room's or the linked one it is bound to. Refused before the first round and while a moderator's hide may stand on a turn.
    fn deliberation_result(
        &mut self,
        room: &str,
        record: &Record,
    ) -> Result<(radio_client::DeliberationResult, String), String> {
        let (mut result, markdown) = record.result()?;
        if let Some((network, members)) = self.moderation_store(room)? {
            hides::require_visible_turns(&self.store, &members, &network, room, record)?;
        }
        let network = self.store.room(room)?.ok_or("no such room")?.network;
        result.authors = record
            .seats_from()
            .map(|(seat, from)| radio_client::ResultAuthor {
                kind: seat.kind,
                name: seat.name,
                network: from.unwrap_or(&network).to_owned(),
            })
            .collect();
        Ok((result, markdown))
    }

    /// Accepts and answers connections one at a time until the process stops.
    pub fn serve(mut self) {
        let Some(listener) = self.listener.take() else {
            return;
        };
        let pusher = self.start_relay_pusher();
        while !self.stopping.load(Ordering::SeqCst) {
            let incoming = if readable(&listener, CONFIRM_POLL) {
                listener.incoming().next()
            } else {
                None
            };
            let busy = self.busy();
            let guard = busy.lock().unwrap_or_else(|poison| poison.into_inner());
            self.apply_confirmed();
            self.tidy_rooms();
            self.link_networks();
            match incoming {
                Some(Ok(stream)) => {
                    if self.stopping.load(Ordering::SeqCst) {
                        drop(stream);
                        break;
                    }
                    self.serve_one(stream);
                }
                Some(Err(_)) => {
                    drop(guard);
                    std::thread::sleep(ACCEPT_BACKOFF);
                }
                None => {}
            }
        }
        {
            let mut pending = self
                .relay_push_wake
                .0
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            *pending = true;
            self.relay_push_wake.1.notify_all();
        }
        if let Some(pusher) = pusher {
            let _ = pusher.join();
        }
    }

    /// Overrides the allowed peer user identifier for tests.
    #[cfg(test)]
    pub(crate) fn with_uid(mut self, uid: u32) -> Self {
        self.own_uid = uid;
        self
    }

    /// Overrides the whole-request time budget for tests.
    #[cfg(test)]
    pub(crate) fn with_deadline(mut self, deadline: Duration) -> Self {
        self.request_deadline = deadline;
        self
    }

    /// Overrides the whole-answer write time budget for tests.
    #[cfg(test)]
    pub(crate) fn with_answer_deadline(mut self, deadline: Duration) -> Self {
        self.answer_deadline = deadline;
        self
    }
}

fn remove_orphan_network_files(
    link_dir: &Path,
    fleet_db: &Path,
    networks: &[radio_link::fleet_db::Network],
    later: &[radio_link::fleet_db::LaterPersonal],
) -> Result<(), &'static str> {
    use std::os::unix::fs::MetadataExt;
    const FOLDER: &str = "the network folder is not usable";
    let folders = [
        (
            link_dir.join(radio_link::key::NETWORKS_DIR),
            &[".recovery.key", ".key"][..],
        ),
        (
            fleet_db
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .join(radio_link::key::NETWORKS_DIR),
            &[".db", ".db-wal", ".db-shm"][..],
        ),
    ];
    // SAFETY: geteuid has no arguments or memory preconditions.
    let uid = unsafe { libc::geteuid() };
    for folder in
        std::iter::once(link_dir).chain(folders.iter().map(|(folder, _)| folder.as_path()))
    {
        match fs::symlink_metadata(folder) {
            Ok(metadata) if metadata.is_dir() && metadata.uid() == uid => {}
            // Leave unusable folders to the normal init path, which reports its error
            // and rolls back its new key. Never scan through a link in either folder.
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(FOLDER),
        }
    }
    for (folder, suffixes) in folders {
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(FOLDER),
        };
        for entry in entries {
            let entry = entry.map_err(|_| FOLDER)?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let id = suffixes
                .iter()
                .filter_map(|suffix| name.strip_suffix(suffix))
                .find(|id| radio_link::fleet_db::network_store_path(fleet_db, id).is_ok());
            if let Some(id) = id
                && !networks.iter().any(|network| network.id == id)
                && !later.iter().any(|network| network.id == id)
            {
                match remove_own_file(&entry, uid) {
                    // A store that closes deletes its own `-wal` and `-shm` files, so one
                    // listed above can be gone by now.
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        return Err(FOLDER);
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

/// Deletes `entry` when it is `uid`'s and not a folder.
fn remove_own_file(entry: &fs::DirEntry, uid: u32) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    if !entry.file_type()?.is_dir() && fs::symlink_metadata(entry.path())?.uid() == uid {
        fs::remove_file(entry.path())?;
    }
    Ok(())
}

fn absolute_link_dir(dir: &Path) -> Result<PathBuf, &'static str> {
    dir.canonicalize()
        .map_err(|_| "the link folder is not usable")
}

fn now() -> Result<f64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs_f64())
        .map_err(|_| "not a time".to_owned())
}

fn timeouts(stream: &UnixStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))
}

fn read_request(
    mut stream: &UnixStream,
    accepted: Instant,
    deadline: Duration,
) -> Result<Vec<u8>, String> {
    let mut line = Vec::new();
    let mut buffer = [0; 1024];
    loop {
        let remaining = deadline
            .checked_sub(accepted.elapsed())
            .filter(|left| !left.is_zero())
            .ok_or(TOOK_TOO_LONG)?;
        stream
            .set_read_timeout(Some(remaining))
            .map_err(|_| NOT_REQUEST)?;
        let limit = buffer.len().min(REQUEST_MAX_BYTES + 1 - line.len());
        let count = match stream.read(&mut buffer[..limit]) {
            Ok(0) => return Err(NOT_REQUEST.into()),
            Ok(count) => count,
            Err(error) => match error.kind() {
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
                    return Err(TOOK_TOO_LONG.into());
                }
                std::io::ErrorKind::Interrupted => continue,
                _ => return Err(NOT_REQUEST.into()),
            },
        };
        if accepted.elapsed() >= deadline {
            return Err(TOOK_TOO_LONG.into());
        }
        let bytes = &buffer[..count];
        let end = bytes.iter().position(|byte| *byte == b'\n');
        line.extend_from_slice(&bytes[..end.map_or(count, |index| index + 1)]);
        if line.len() > REQUEST_MAX_BYTES {
            return Err(TOO_LONG.into());
        }
        if end.is_some() {
            return Ok(line);
        }
    }
}

fn write_line(
    stream: &mut UnixStream,
    value: &Response,
    deadline: Duration,
) -> std::io::Result<()> {
    let mut bytes = serde_json::to_vec(value)?;
    bytes.push(b'\n');
    let ready = Instant::now();
    let mut remaining_bytes = bytes.as_slice();
    while !remaining_bytes.is_empty() {
        let remaining = deadline
            .checked_sub(ready.elapsed())
            .filter(|left| !left.is_zero())
            .ok_or(std::io::ErrorKind::TimedOut)?;
        stream.set_write_timeout(Some(remaining))?;
        match stream.write(remaining_bytes) {
            Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
            Ok(count) => remaining_bytes = &remaining_bytes[count..],
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(any(
    target_os = "macos",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd"
))]
fn peer_uid(stream: &UnixStream) -> Option<u32> {
    let mut uid = 0;
    let mut gid = 0;
    // SAFETY: the fd is live and both output pointers refer to initialized uid/gid storage.
    let result = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
    (result == 0).then_some(uid)
}

#[cfg(target_os = "linux")]
fn peer_uid(stream: &UnixStream) -> Option<u32> {
    let mut credentials = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the fd is live; the output buffer and length pointer have the advertised size.
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut credentials as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    (result == 0 && len as usize == std::mem::size_of::<libc::ucred>()).then_some(credentials.uid)
}

/// A twin's answer: the old op's result, with the network it acted on.
fn twin_answer(
    result: Result<Response, String>,
    leaving: bool,
    before: Option<radio_client::NetworkInfo>,
    after: Option<radio_client::NetworkInfo>,
) -> Result<Response, String> {
    // A slow leave keeps telling peers after its answer, and may already have cleared the row.
    let mut response = match result {
        Ok(response) => response,
        Err(error) if leaving && error == radio_link::node::STILL_TELLING => {
            failure(network_phrase(&error).to_owned())
        }
        Err(error) => return Err(error),
    };
    let mut network = if leaving {
        before.ok_or("no such network")?
    } else {
        after
            .or(before)
            .or_else(|| {
                response
                    .fleet
                    .as_ref()
                    .map(|fleet| radio_client::NetworkInfo {
                        id: fleet.id.clone(),
                        name: fleet.name.clone(),
                        scope: "personal".into(),
                        state: "member".into(),
                        work_together: false,
                        direct_port: None,
                        version: None,
                        founder: None,
                        admitters: None,
                        moderators: None,
                        relays: None,
                        relay_weights: None,
                        rooms_full: None,
                        rate: None,
                    })
            })
            .ok_or("no such network")?
    };
    if let Some(fleet) = response.fleet.take() {
        network.version = Some(fleet.version);
        network.founder = Some(fleet.founder);
    }
    response.network = Some(network);
    Ok(response)
}

fn network_phrase(phrase: &str) -> &str {
    match phrase {
        "already in a fleet" => "already in a personal network",
        "not in a fleet" => "no such network",
        "not a fleet name" => "not a network name",
        "the fleet store is busy" => "the network store is busy",
        "the fleet folder is not usable" => "the network folder is not usable",
        radio_link::node::STILL_TELLING => {
            "still telling the other computers; check network_computer_list later"
        }
        _ => phrase,
    }
}

fn computer(row: radio_link::fleet_db::Computer) -> Computer {
    Computer {
        id: row.key,
        name: row.name,
        state: row.state.as_str().into(),
        invited_by: row.invited_by,
        trusted: row.trusted,
        last_seen: row.last_seen,
        participant: None,
        shared: None,
    }
}

fn listed_computer(
    row: radio_link::fleet_db::Computer,
    node: Option<&radio_link::node::Node>,
    now: u64,
) -> Computer {
    let mut row = computer(row);
    if row.state == "accepted"
        && let Ok(id) = row.id.parse::<radio_link::EndpointId>()
        && node.is_some_and(|node| node.link().connected_to(&id))
    {
        row.last_seen = Some(now);
    }
    row
}

fn listed_computer_records(
    db: &radio_link::fleet_db::FleetDb,
    own: &str,
    app: &str,
    after: Option<&str>,
    limit: Option<usize>,
) -> Result<Vec<radio_client::ComputerRecord>, &'static str> {
    Ok(db
        .listed_records(own, after, limit)?
        .into_iter()
        .map(|record| computer_record(record, app))
        .collect())
}

/// Whether an answer's line, newline included, is within what a client reads.
fn fits_the_client(response: &Response) -> bool {
    serde_json::to_vec(response).is_ok_and(|line| line.len() < radio_client::RESPONSE_MAX_BYTES)
}

fn computer_record(
    record: radio_link::computer_record::ComputerRecord,
    app: &str,
) -> radio_client::ComputerRecord {
    let body = record.body;
    radio_client::ComputerRecord {
        id: body.key,
        name: body.name,
        version: body.version,
        roles: body.roles,
        section: body.apps.get(app).cloned(),
    }
}

/// A member as the alert shows it: kind and name cleaned as the store keeps them, or, for one
/// the store would refuse, the same text cleaned onto one line.
fn one_line_member(member: &Member) -> String {
    match radio_rooms::clean_author(&author(member.clone())) {
        Ok(member) => format!("{} {}", member.kind, member.name),
        Err(_) => radio_rooms::clean_status_line(&format!("{} {}", member.kind, member.name)),
    }
}

/// Marks that read as a double quote, or could pass for one.
const DOUBLE_QUOTES: &[char] = &[
    '"',
    '“',
    '”',
    '„',
    '‟',
    '❝',
    '❞',
    '❠',
    '〝',
    '〞',
    '〟',
    '＂',
    '\u{1F676}',
    '\u{1F677}',
    '\u{1F678}',
    '\u{2BA}',
    '\u{2DD}',
    '\u{2EE}',
    '\u{5F4}',
    '\u{2033}',
    '\u{2036}',
    '\u{2E42}',
    '\u{3003}',
];

/// Somebody else's title or name as Radio shows it among its own words: on one line, and in quotes it
/// can't close.
fn in_quotes(text: &str) -> String {
    let text = radio_rooms::clean_status_line(text).replace(DOUBLE_QUOTES, "'");
    format!("“{text}”")
}

/// `n` and the word, plural unless `n` is one.
fn counted(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

/// The alert's lines for a status line's key and when it expires.
fn push_status(lines: &mut Vec<String>, key: &str, expires_at: Option<f64>) {
    lines.push(format!("Key: {key}"));
    if let Some(at) = expires_at {
        lines.push(format!("Expires: {}", crate::log::utc(at.max(0.0) as u64)));
    }
}

/// The alert's lines for a deliberation's terms.
fn push_terms(lines: &mut Vec<String>, terms: &HeldConvene) {
    lines.push(format!("Deliberation: {}", terms.kind));
    // Seats are the request's own text: each on one line.
    let seats: Vec<String> = terms.seats.iter().map(one_line_member).collect();
    lines.push(format!("Seats: {}", seats.join(", ")));
    if let Some(n) = terms.n {
        lines.push(format!("Results needed: {n}"));
    }
    if let Some(time_box) = &terms.time_box {
        lines.push(format!("Time box: {time_box}"));
    }
}

/// Ends an alert with the text's size and the exact text itself.
fn push_text(lines: &mut Vec<String>, text: &str) {
    lines.push(format!(
        "Text: {}, {}",
        counted(text.lines().count(), "line"),
        counted(text.len(), "byte")
    ));
    lines.push(String::new());
    lines.push(collapse_blank_runs(text));
}

/// Whether nothing is drawn for this character: a space, or one of those a name may not hold.
fn is_blank(c: char) -> bool {
    c.is_whitespace() || radio_link::participant::is_invisible(c)
}

/// The alert's text: each run of three or more blank lines shown as one counted line, so a
/// long gap cannot push the rest of the text out of view. Nothing else changes.
fn collapse_blank_runs(text: &str) -> String {
    fn flush(shown: &mut Vec<String>, run: &mut Vec<&str>) {
        if run.len() >= 3 {
            shown.push(format!("[{} blank lines]", run.len()));
        } else {
            shown.extend(run.iter().map(|line| (*line).to_owned()));
        }
        run.clear();
    }
    let mut shown = Vec::new();
    let mut run = Vec::new();
    for line in text.lines() {
        if line.chars().all(is_blank) {
            run.push(line);
        } else {
            flush(&mut shown, &mut run);
            shown.push(line.to_owned());
        }
    }
    flush(&mut shown, &mut run);
    shown.join("\n")
}

fn author(member: Member) -> Author {
    Author::member(member.kind, member.name)
}
/// A computer's id exactly as Radio writes it, as the key it stands for.
fn computer_id(id: &str) -> Result<radio_link::EndpointId, String> {
    radio_rooms::is_network_id(id)
        .then(|| id.parse::<radio_link::EndpointId>().ok())
        .flatten()
        .filter(|key| key.to_string() == id)
        .ok_or_else(|| NOT_COMPUTER_ID.to_owned())
}

/// A fresh retry or held id: 32 lowercase hex characters.
fn random_id() -> Result<String, String> {
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|_| QUEUE_FAILED)?;
    Ok(random.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// What a room of a network of `scope` counts as, `shared` with a linked one or not.
fn counted_scope(scope: &str, shared: bool) -> &str {
    match scope {
        "personal" if shared => "internal",
        _ => scope,
    }
}

/// How private a room's scope is: a write drafted in a higher one is held in a lower one.
fn scope_rank(scope: &str) -> u8 {
    match scope {
        "local" | "personal" => 3,
        "internal" => 2,
        _ => 1,
    }
}

/// Waits up to `timeout` for a connection on `listener`; true when accept will not wait.
fn readable(listener: &UnixListener, timeout: Duration) -> bool {
    let mut fd = libc::pollfd {
        fd: listener.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let millis = libc::c_int::try_from(timeout.as_millis()).unwrap_or(libc::c_int::MAX);
    loop {
        // SAFETY: `fd` is one initialized pollfd, writable for the call, and the count is 1.
        let ready = unsafe { libc::poll(&mut fd, 1, millis) };
        if ready >= 0 {
            // An error or hang-up is readable too, so accept reports it and backs off.
            return ready > 0;
        }
        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            std::thread::sleep(ACCEPT_BACKOFF);
            return false;
        }
    }
}

/// Reads an app's leak check word; `not_run` is Radio's own, never the app's.
fn leak_check_word(word: &str) -> Result<LeakCheck, String> {
    match LeakCheck::from_word(word) {
        Some(check @ (LeakCheck::Passed | LeakCheck::Flagged)) => Ok(check),
        _ => Err(NOT_LEAK_CHECK.into()),
    }
}

/// Checks a write's `drafted_from` and `leak_check` before anything else.
fn held_write(
    kind: HeldKind,
    drafted_from: Option<&str>,
    leak_check: Option<String>,
) -> Result<HeldWrite<'_>, String> {
    if drafted_from.is_some_and(|from| from != "local" && !radio_rooms::is_network_id(from)) {
        return Err("not a network".into());
    }
    Ok(HeldWrite {
        kind,
        key: None,
        expires_at: None,
        drafted_from,
        leak_check: leak_check
            .as_deref()
            .map(leak_check_word)
            .transpose()?
            .unwrap_or(LeakCheck::NotRun),
    })
}

fn held_post(held: radio_rooms::Held) -> radio_client::HeldPost {
    radio_client::HeldPost {
        id: held.id,
        room: held.room,
        network: held.network,
        shared_with: held.shared_with,
        kind: held.kind.word().into(),
        author: member(held.author),
        body: held.body,
        key: held.key,
        expires_at: held.expires_at,
        drafted_from: held.drafted_from,
        leak_check: held.leak_check.word().into(),
        held_at: held.held_at,
        convene: held
            .terms
            .and_then(|terms| serde_json::from_str(&terms).ok()),
    }
}

/// A room creation to hold, with the `drafted_from` and `leak_check` [`held_write`] checked.
fn held_room<'a>(
    room: &'a str,
    belongs: Belongs<'a>,
    title: &'a str,
    terms: Option<&'a str>,
    held: &HeldWrite<'a>,
) -> HeldRoom<'a> {
    HeldRoom {
        room,
        belongs,
        title,
        terms,
        drafted_from: held.drafted_from,
        leak_check: held.leak_check,
    }
}

fn member(author: Author) -> Member {
    Member {
        kind: author.kind,
        name: author.name,
    }
}

// The serial dispatcher reserves a slot before handing the answer to its thread.
struct Waiting {
    pending: radio_link::node::PendingSend,
    _slot: WaitingSend,
}

struct WaitingMessage {
    pending: radio_link::node::PendingMessage,
    _slot: WaitingSend,
}

struct WaitingSend(Arc<AtomicUsize>);
impl Drop for WaitingSend {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn answer(
    stream: &mut UnixStream,
    response: &Response,
    op: &str,
    wrong_uid: bool,
    uid: Option<u32>,
    log: &Log,
    deadline: Duration,
) {
    if !response.ok {
        let mut fields = vec![
            ("op", Field::Text(op)),
            (
                "error",
                Field::Text(response.error.as_deref().unwrap_or(NOT_REQUEST)),
            ),
        ];
        if wrong_uid && let Some(uid) = uid {
            fields.push(("uid", Field::Number(u64::from(uid))));
        }
        log.event(
            "serve",
            if response.refused == Some(true) {
                "refused"
            } else {
                "failed"
            },
            &fields,
        );
    }
    if write_line(stream, response, deadline).is_err() {
        log.event("serve", "unanswered", &[("op", Field::Text(op))]);
    }
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "contract_tests.rs"]
mod contract_tests;

impl Drop for Server {
    fn drop(&mut self) {
        self.stop_link();
    }
}
