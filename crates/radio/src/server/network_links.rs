use super::*;
use radio_link::{
    fleet::FleetRecord,
    fleet_db::Network,
    moderation::ModerationRecord,
    node::{Linking, Node},
    participant,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::SocketAddr;

const REBIND_GRACE: Duration = Duration::from_secs(2);

type StartedLink = (
    Node,
    Option<super::room_push::Worker>,
    Option<super::room_checks::Worker>,
);

struct RunningLink {
    // Dropped before the workers, ending their outstanding requests.
    node: Node,
    /// Pushes this computer's rooms to their participants; none on a shared computer.
    pushes: Option<super::room_push::Worker>,
    checks: Option<super::room_checks::Worker>,
    relays: Vec<String>,
    weights: Vec<u16>,
    direct: Option<Vec<SocketAddr>>,
    together: Arc<radio_link::link::Together>,
}

impl Drop for RunningLink {
    fn drop(&mut self) {
        if let Some(checks) = &self.checks {
            checks.stop();
        }
    }
}

struct LaterLink {
    node: Node,
    addrs: Vec<SocketAddr>,
}

#[derive(Default)]
pub(super) struct NetworkLinks {
    later: HashMap<String, LaterLink>,
    leaving: HashSet<String>,
    links: HashMap<String, RunningLink>,
    /// What the personal network's links go over, while its own link is up.
    pub(super) personal: Option<Linking>,
    /// Wakes the worker that sends the personal network's rooms, while its own link is up.
    pub(super) personal_rooms: Option<std::sync::mpsc::SyncSender<()>>,
    pushing: HashMap<String, usize>,
    // Networks whose record changed while their push was in flight.
    owed: HashSet<String>,
    // Networks a push of signed records runs for, each with those that came in meanwhile.
    moderating: HashMap<String, Vec<ModerationRecord>>,
    naming: HashMap<String, Vec<participant::Record>>,
    /// The asks to link that this computer made since it started, and whether each arrived.
    pub(super) handing: HashMap<(String, String), super::link_ops::Handing>,
    /// The ask handed over last, so the next round goes on after it.
    pub(super) handed: Option<super::link_ops::Pair>,
    /// The computers that somebody tried to invite into a shared room before a card showed that they
    /// are members of the linked network, by the pair their cards go between.
    pub(super) wanted: BTreeMap<super::link_ops::Pair, BTreeSet<String>>,
    /// The pair whose cards were renewed last, so the next round goes on after it.
    pub(super) carded: Option<super::link_ops::Pair>,
    /// While the round between networks runs: whether it is to go round once more.
    pub(super) linking: Option<bool>,
}

/// Waits for a push to end, and says how much of it was delivered.
type Told = Box<dyn FnOnce() -> Result<usize, &'static str>>;

/// A record this computer signed that the network's other members are to be handed. Each kind has its
/// own push in a network, so a removal is sent without waiting for members slow to take a name.
pub(super) trait Signed: Clone + Send + 'static {
    /// What the push of this kind is logged as.
    const PUSH: &'static str;
    fn pushes(links: &mut NetworkLinks) -> &mut HashMap<String, Vec<Self>>;
    /// Whether `self` makes the older `waiting` one needless.
    fn replaces(&self, waiting: &Self) -> bool;
    fn push(node: &Node, records: Vec<Self>) -> Result<Told, &'static str>;
}

impl Signed for ModerationRecord {
    const PUSH: &'static str = "moderation_push";
    fn pushes(links: &mut NetworkLinks) -> &mut HashMap<String, Vec<Self>> {
        &mut links.moderating
    }
    fn replaces(&self, _: &Self) -> bool {
        false
    }
    fn push(node: &Node, records: Vec<Self>) -> Result<Told, &'static str> {
        let pending = node.push_moderation(records)?;
        Ok(Box::new(|| pending.wait()))
    }
}

impl Signed for participant::Record {
    const PUSH: &'static str = "participant_push";
    fn pushes(links: &mut NetworkLinks) -> &mut HashMap<String, Vec<Self>> {
        &mut links.naming
    }
    /// A newer name, or a newer vouch for the same participant.
    fn replaces(&self, waiting: &Self) -> bool {
        (waiting.signer(), waiting.subject()) == (self.signer(), self.subject())
    }
    fn push(node: &Node, records: Vec<Self>) -> Result<Told, &'static str> {
        let pending = node.push_participants(records)?;
        Ok(Box::new(|| pending.wait()))
    }
}

impl NetworkLinks {
    #[cfg(test)]
    pub(super) fn set_pushing_for_test(&mut self, id: &str, count: usize) {
        if count == 0 {
            self.pushing.remove(id);
        } else {
            self.pushing.insert(id.into(), count);
        }
    }

    #[cfg(test)]
    pub(super) fn pushing_for_test(&self, id: &str) -> bool {
        self.pushing.get(id).copied().unwrap_or(0) > 0
    }

    #[cfg(test)]
    pub(super) fn push_count_for_test(&self, id: &str) -> usize {
        self.pushing.get(id).copied().unwrap_or(0)
    }

    #[cfg(test)]
    pub(super) fn moderation_rounds_for_test(&self, id: &str) -> u64 {
        self.node(id)
            .map_or(0, |node| node.link().moderation_rounds())
    }

    /// As if a push of these records for the network were in flight.
    #[cfg(test)]
    pub(super) fn hold_for_test<R: Signed>(&mut self, id: &str) {
        R::pushes(self).insert(id.into(), Vec::new());
    }

    #[cfg(test)]
    pub(super) fn waiting_for_test<R: Signed>(&mut self, id: &str) -> Option<Vec<R>> {
        R::pushes(self).get(id).cloned()
    }

    #[cfg(test)]
    pub(super) fn insert_for_test(
        &mut self,
        id: String,
        (node, pushes, checks): StartedLink,
        relays: Vec<String>,
        weights: Vec<u16>,
        together: Arc<radio_link::link::Together>,
    ) {
        self.links.insert(
            id,
            RunningLink {
                node,
                pushes,
                checks,
                relays,
                weights,
                direct: None,
                together,
            },
        );
    }

    #[cfg(test)]
    pub(super) fn running_for_test(&self) -> Vec<(String, Vec<String>, Vec<u16>)> {
        self.links
            .iter()
            .filter(|(_, link)| link.node.running())
            .map(|(id, link)| (id.clone(), link.relays.clone(), link.weights.clone()))
            .collect()
    }

    #[cfg(test)]
    pub(super) fn direct_for_test(&self, id: &str) -> Option<Option<Vec<SocketAddr>>> {
        self.links
            .get(id)
            .filter(|link| link.node.running())
            .map(|link| link.direct.clone())
    }

    pub(super) fn node(&self, id: &str) -> Option<&Node> {
        self.links
            .get(id)
            .map(|link| &link.node)
            .filter(|node| node.running())
    }

    #[cfg(test)]
    pub(super) fn together_for_test(&self, id: &str) -> Option<&radio_link::link::Together> {
        self.links
            .get(id)
            .filter(|link| link.node.running())
            .map(|link| link.together.as_ref())
    }

    /// Has every network's worker look for rooms it owes.
    pub(super) fn wake_rooms(&self) {
        for link in self.links.values() {
            if let Some(pushes) = &link.pushes {
                pushes.wake();
            }
        }
    }

    #[cfg(test)]
    pub(super) fn node_for_test(&self, id: &str) -> Option<&Node> {
        self.node(id)
    }
}

/// Owned inputs shared with a relay worker, without any of the server's store locks.
#[derive(Clone)]
pub(super) struct NetworkSync {
    pub(super) links: Arc<Mutex<NetworkLinks>>,
    pub(super) link_dir: PathBuf,
    pub(super) index_path: PathBuf,
    pub(super) host: String,
    pub(super) sha: String,
    pub(super) log: Log,
    pub(super) handlers: Arc<dyn radio_link::handler::Handlers>,
    pub(super) deliveries: Arc<Mutex<radio_link::fleet_db::FleetDb>>,
    pub(super) clients: Option<PathBuf>,
    pub(super) shared: Arc<radio_link::admit::Shared>,
    /// The room store a network link's rooms are kept in; none on a shared computer.
    pub(super) rooms: Option<PathBuf>,
    /// The networks whose record a relay change is about to replace.
    pub(super) changes: Arc<Mutex<super::relay_ops::RelayChanges>>,
}

impl NetworkSync {
    pub(super) fn record_hook(&self) -> Arc<dyn Fn() + Send + Sync> {
        let Self {
            links,
            link_dir,
            index_path,
            host,
            sha,
            log,
            handlers,
            deliveries,
            clients,
            shared,
            rooms,
            changes,
        } = self.clone();
        let links = Arc::downgrade(&links);
        let scheduled = Arc::new(AtomicBool::new(false));
        Arc::new(move || {
            if scheduled.swap(true, Ordering::AcqRel) {
                return;
            }
            let scheduled_thread = scheduled.clone();
            let links = links.clone();
            let link_dir = link_dir.clone();
            let index_path = index_path.clone();
            let host = host.clone();
            let sha = sha.clone();
            let log = log.clone();
            let handlers = handlers.clone();
            let deliveries = deliveries.clone();
            let clients = clients.clone();
            let shared = shared.clone();
            let rooms = rooms.clone();
            let changes = changes.clone();
            if std::thread::Builder::new()
                .name("radio-network-rebind".into())
                .spawn(move || {
                    std::thread::sleep(REBIND_GRACE);
                    scheduled_thread.store(false, Ordering::Release);
                    let Some(links) = links.upgrade() else {
                        return;
                    };
                    let sync = NetworkSync {
                        links,
                        link_dir,
                        index_path,
                        host,
                        sha,
                        log,
                        handlers,
                        deliveries,
                        clients,
                        shared,
                        rooms,
                        changes,
                    };
                    if let Err(error) = sync.run() {
                        sync.log
                            .event("network", "sync_off", &[("error", Field::Text(error))]);
                    }
                    // The record may be the other founder's yes, or end a link.
                    sync.start_link_round();
                })
                .is_err()
            {
                scheduled.store(false, Ordering::Release);
            }
        })
    }

    /// Starts one network's link. Unless this computer is shared, the link takes posts into the
    /// rooms homed here, caches the rooms their homes send it, and pushes its own to their participants.
    pub(super) fn start(
        &self,
        id: &str,
        key: radio_link::SecretKey,
        relays: radio_link::endpoint::NetworkRelays,
        direct: Option<Vec<SocketAddr>>,
        db: radio_link::fleet_db::FleetDb,
        together: Arc<radio_link::link::Together>,
    ) -> Result<StartedLink, &'static str> {
        let db = Arc::new(Mutex::new(db));
        let own = key.public();
        let (wake, receiver) = std::sync::mpsc::sync_channel(1);
        // A room store that will not open leaves the link up; each part tries it again when used.
        let path = self.rooms.as_ref();
        let links = super::shared_links::SharedLinks::new(self.index_path.clone());
        let signs = {
            let (links, id) = (links.clone(), id.to_owned());
            Arc::new(move || links.signs(&id)) as radio_link::node::Signs
        };
        let home = path.map(|path| {
            let store = self.rooms_on(id, radio_rooms::RoomStore::open(path));
            Arc::new(super::room_home::NetworkHome::open(
                super::room_home::LinkStore::new(path, store),
                self.host.clone(),
                id.to_owned(),
                own.to_string(),
                wake.clone(),
                db.clone(),
                links.clone(),
            )) as Arc<dyn radio_link::room::RoomHome>
        });
        let cache = path.map(|path| {
            Arc::new(super::room_cache::NetworkCache::open(
                path,
                self.deliveries.clone(),
                db.clone(),
                id.to_owned(),
                (own.to_string(), self.host.clone()),
                links.clone(),
            )) as Arc<dyn radio_link::room::RoomCache>
        });
        let node = Node::start_network(
            key,
            relays,
            direct,
            db.clone(),
            self.sha.clone(),
            radio_link::admit::Limits::default(),
            together,
            self.handlers.clone(),
            Some(self.deliveries.clone()),
            self.clients.clone(),
            self.shared.clone(),
            Some(self.record_hook()),
            home,
            cache,
            Some(signs),
        )?;
        let pushes = path.and_then(|path| {
            self.rooms_on(
                id,
                super::room_push::Worker::start(
                    path,
                    super::room_push::Audience::Participants {
                        network: id.to_owned(),
                        members: db.clone(),
                        links,
                    },
                    self.host.clone(),
                    own,
                    node.room_pusher(),
                    wake,
                    receiver,
                ),
            )
        });
        let checks = path.and_then(|path| {
            self.rooms_on(
                id,
                super::room_checks::Worker::start(
                    path,
                    Some(id.to_owned()),
                    db,
                    own,
                    node.room_pusher(),
                ),
            )
        });
        Ok((node, pushes, checks))
    }

    /// Passes on a part of a network's rooms, or logs why it is off.
    fn rooms_on<T>(&self, id: &str, part: Result<T, String>) -> Option<T> {
        part.map_err(|error| {
            self.log.event(
                "network",
                "rooms_off",
                &[("network", Field::Text(id)), ("error", Field::Text(&error))],
            );
        })
        .ok()
    }

    pub(super) fn run(&self) -> Result<(), &'static str> {
        // Serialize the index snapshot with reconciliation, so a worker cannot
        // restart a link from rows read before a completed leave or forget.
        let mut links = self
            .links
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let rows = (|| {
            if !fs::symlink_metadata(&self.index_path).is_ok_and(|metadata| metadata.is_file()) {
                return Err("no such network");
            }
            let db = radio_link::fleet_db::FleetDb::open_existing(&self.index_path)?;
            Ok((
                db.networks()?,
                db.later_personals()?,
                db.link_addresses()?,
                db.shared_computer()?,
            ))
        })();
        let (rows, later, addresses, shared) = match rows {
            Ok(snapshot) => snapshot,
            Err(error) => {
                links.stop_all(&self.log);
                return Err(error);
            }
        };
        links.sync(&rows, &addresses, self);
        links.sync_later(&later, &addresses, shared, self);
        Ok(())
    }
}

impl NetworkLinks {
    fn stop_all(&mut self, log: &Log) {
        let ids: Vec<_> = self
            .links
            .keys()
            .chain(self.later.keys())
            .cloned()
            .collect();
        for id in ids {
            self.stop_one(&id, log);
        }
    }

    pub(super) fn stop_one(&mut self, id: &str, log: &Log) {
        let stopped = self.links.remove(id).is_some();
        let later = self.later.remove(id).is_some();
        if stopped || later {
            log.event("network", "link_stop", &[("network", Field::Text(id))]);
        }
    }

    pub(super) fn take_later(&mut self, id: &str, log: &Log) -> Option<(Node, Vec<SocketAddr>)> {
        self.leaving.insert(id.to_owned());
        let link = self.later.remove(id)?;
        log.event("network", "link_stop", &[("network", Field::Text(id))]);
        link.node.running().then_some((link.node, link.addrs))
    }

    pub(super) fn finish_later_leave(&mut self, id: &str) {
        self.leaving.remove(id);
    }

    #[cfg(test)]
    pub(super) fn later_node(&self, id: &str) -> Option<&Node> {
        self.later
            .get(id)
            .map(|link| &link.node)
            .filter(|node| node.running())
    }

    pub(super) fn insert_later(
        &mut self,
        id: String,
        node: Node,
        addrs: Vec<SocketAddr>,
        log: &Log,
    ) {
        log.event(
            "network",
            "link_start",
            &[
                ("network", Field::Text(&id)),
                ("relays", Field::Number(0)),
                (
                    "direct",
                    Field::Number(addrs.first().map_or(0, |addr| u64::from(addr.port()))),
                ),
            ],
        );
        self.leaving.remove(&id);
        self.later.insert(id, LaterLink { node, addrs });
    }

    fn sync_later(
        &mut self,
        rows: &[radio_link::fleet_db::LaterPersonal],
        addresses: &[IpAddr],
        shared: bool,
        config: &NetworkSync,
    ) {
        let eligible: HashSet<_> = rows
            .iter()
            .filter(|_| shared && !addresses.is_empty())
            .map(|row| row.id.as_str())
            .collect();
        let stopped: Vec<_> = self
            .later
            .keys()
            .filter(|id| !self.leaving.contains(id.as_str()) && !eligible.contains(id.as_str()))
            .cloned()
            .collect();
        for id in stopped {
            self.stop_one(&id, &config.log);
        }
        for row in rows.iter().filter(|row| eligible.contains(row.id.as_str())) {
            if self.leaving.contains(&row.id) {
                continue;
            }
            let addrs: Vec<_> = addresses
                .iter()
                .map(|ip| SocketAddr::new(*ip, row.direct_port))
                .collect();
            if self
                .later
                .get(&row.id)
                .is_some_and(|link| link.addrs == addrs && link.node.running())
            {
                continue;
            }
            self.stop_one(&row.id, &config.log);
            let started = (|| {
                let path = radio_link::fleet_db::network_store_path(&config.index_path, &row.id)?;
                let store = radio_link::fleet_db::FleetDb::open_existing(&path)?;
                if store.fleet()?.is_none_or(|record| record.body.id != row.id) {
                    return Err("the network has no record");
                }
                let key = radio_link::key::load_network_key(&config.link_dir, &row.id)?;
                start_later(
                    key,
                    &addrs,
                    store,
                    &config.host,
                    &config.sha,
                    config.shared.clone(),
                )
            })();
            match started {
                Ok(node) => self.insert_later(row.id.clone(), node, addrs, &config.log),
                Err(error) => self.off(&row.id, error, &config.log),
            }
        }
    }

    fn off(&mut self, id: &str, error: &str, log: &Log) {
        self.stop_one(id, log);
        log.event(
            "network",
            "link_off",
            &[("network", Field::Text(id)), ("error", Field::Text(error))],
        );
    }

    fn sync(&mut self, rows: &[Network], addresses: &[IpAddr], config: &NetworkSync) {
        use radio_link::fleet_db::{FleetDb, Scope, network_store_path};
        let eligible: HashSet<_> = rows
            .iter()
            .filter(|row| row.scope != Scope::Personal && row.state == "member")
            .map(|row| row.id.as_str())
            .collect();
        let stopped: Vec<_> = self
            .links
            .keys()
            .filter(|id| !eligible.contains(id.as_str()))
            .cloned()
            .collect();
        for id in stopped {
            self.stop_one(&id, &config.log);
        }
        for row in rows.iter().filter(|row| eligible.contains(row.id.as_str())) {
            let id = &row.id;
            let direct: Option<Vec<SocketAddr>> = row
                .direct_port
                .filter(|_| row.scope == Scope::Internal && !addresses.is_empty())
                .map(|port| {
                    addresses
                        .iter()
                        .map(|ip| SocketAddr::new(*ip, port))
                        .collect()
                });
            if let Some(link) = self.links.get(id) {
                link.together
                    .set_internal(row.scope == Scope::Internal && row.state == "member");
                link.node.refresh_together();
                if self.pushing.get(id).copied().unwrap_or(0) > 0 && link.node.running() {
                    continue;
                }
            }
            let stored = (|| {
                let path = network_store_path(&config.index_path, id)?;
                if !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
                    return Err("no such network");
                }
                let db = FleetDb::open_existing(&path)?;
                let record = db.fleet()?.ok_or("the network has no record")?;
                Ok::<_, &'static str>((db, record.body.relays, record.body.relay_weights))
            })();
            let (db, relays, weights) = match stored {
                Ok(stored) => stored,
                Err(error) => {
                    self.off(id, error, &config.log);
                    continue;
                }
            };
            if relays.is_empty() {
                self.stop_one(id, &config.log);
                continue;
            }
            if !radio_link::wire::member_name(&config.host) {
                self.off(id, NOT_LINK_NAME, &config.log);
                continue;
            }
            let parsed = match radio_link::endpoint::NetworkRelays::new(&relays, &weights) {
                Ok(parsed) => parsed,
                Err(error) => {
                    self.off(id, error, &config.log);
                    continue;
                }
            };
            if let Some(link) = self.links.get(id)
                && link.relays == relays
                && link.weights == weights
                && link.direct == direct
                && link.node.running()
            {
                continue;
            }
            self.stop_one(id, &config.log);
            let together = Arc::new(radio_link::link::Together::new(
                id.clone(),
                row.scope == Scope::Internal && row.state == "member",
            ));
            let started = radio_link::key::load_network_key(&config.link_dir, id).and_then(|key| {
                config.start(id, key, parsed, direct.clone(), db, together.clone())
            });
            match started {
                Ok((node, pushes, checks)) => {
                    config.log.event(
                        "network",
                        "link_start",
                        &[
                            ("network", Field::Text(id)),
                            ("relays", Field::Number(relays.len() as u64)),
                            (
                                "home",
                                Field::Text(
                                    &node
                                        .home_relay()
                                        .map_or(String::new(), |url| url.to_string()),
                                ),
                            ),
                            (
                                "direct",
                                Field::Number(
                                    direct
                                        .as_ref()
                                        .and_then(|addrs| addrs.first())
                                        .map_or(0, |addr| addr.port() as u64),
                                ),
                            ),
                        ],
                    );
                    self.links.insert(
                        id.clone(),
                        RunningLink {
                            node,
                            pushes,
                            checks,
                            relays,
                            weights,
                            direct,
                            together,
                        },
                    );
                }
                Err(error) => self.off(id, error, &config.log),
            }
        }
    }
}

impl Server {
    /// Hands records this computer signed to the network's other members, when its links are set up.
    pub(super) fn pass_on<R: Signed>(&mut self, id: &str, records: Vec<R>) {
        if !records.is_empty()
            && let Ok(sync) = self.network_sync()
        {
            pass_on(&sync, id, records);
        }
    }

    pub(super) fn network_sync(&mut self) -> Result<NetworkSync, String> {
        drop(self.fleet_db()?);
        Ok(NetworkSync {
            links: self.network_links.clone(),
            link_dir: self.link_dir.clone().ok_or("the link is not set up")?,
            index_path: self.fleet_db_path.clone().ok_or("the link is not set up")?,
            host: self.host.clone(),
            sha: build_hash()?.into(),
            log: self.log.clone(),
            handlers: self.handlers.clone(),
            deliveries: self
                .fleet_db
                .as_ref()
                .ok_or("the link is not set up")?
                .clone(),
            clients: self.clients_dir.clone(),
            shared: self.shared.clone(),
            rooms: (!self.shared_computer()?).then(|| self.rooms_db_path.clone()),
            changes: self.relay_changes.clone(),
        })
    }

    pub(super) fn sync_network_links(&mut self) {
        let result = self
            .network_sync()
            .and_then(|config| config.run().map_err(String::from));
        if let Err(error) = result {
            self.network_links
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .stop_all(&self.log);
            self.log
                .event("network", "sync_off", &[("error", Field::Text(&error))]);
        }
    }
}

/// Start a push on the current link and defer its rebind until the wait ends. While a push for
/// the network is in flight, only mark it as owing one: the push that ends sends the newest record.
pub(super) fn start_network_push(sync: &NetworkSync, id: &str, record: &FleetRecord) {
    if let Some(linking) = sync.personal_linking(id) {
        push_personal(sync, linking, record);
        return;
    }
    if record.body.relays.is_empty() {
        return;
    }
    {
        let mut links = sync
            .links
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if links.pushing.contains_key(id) {
            links.owed.insert(id.into());
            return;
        }
        if links.node(id).is_none() {
            return;
        }
        links.pushing.insert(id.into(), 1);
    }
    push_held(sync, id, record);
}

/// The personal network's link has no relays to bind again, so nothing waits for its push to end. A
/// computer that is off asks for the record in its next round with another.
fn push_personal(sync: &NetworkSync, linking: Linking, record: &FleetRecord) {
    let (log, record) = (sync.log.clone(), record.clone());
    let started = std::thread::Builder::new()
        .name("radio-personal-push".into())
        .spawn(move || {
            let (id, version) = (record.body.id.clone(), record.body.version);
            let pushed = linking.push_network_record(record);
            let delivered = pushed.and_then(|pending| pending.wait());
            let end = match delivered {
                Ok(delivered) => ("delivered", Field::Number(delivered as u64)),
                Err(error) => ("error", Field::Text(error)),
            };
            log.event(
                "network",
                "record_push",
                &[
                    ("network", Field::Text(&id)),
                    ("version", Field::Number(version)),
                    end,
                ],
            );
        });
    if started.is_err() {
        sync.log.event(
            "network",
            "record_push",
            &[("error", Field::Text("the push could not be started"))],
        );
    }
}

/// Push `record` for a network whose push count the caller already holds; the count is released
/// through `finish_network_push` however the push ends.
fn push_held(sync: &NetworkSync, id: &str, record: &FleetRecord) {
    let version = record.body.version;
    let pending = {
        let links = sync
            .links
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        links
            .node(id)
            .ok_or("the network's link is not running")
            .and_then(|node| node.linking().push_network_record(record.clone()))
    };
    let pending = match pending {
        Ok(pending) => pending,
        Err(error) => {
            sync.log.event(
                "network",
                "record_push",
                &[
                    ("network", Field::Text(id)),
                    ("version", Field::Number(version)),
                    ("error", Field::Text(error)),
                ],
            );
            finish_network_push(sync, id);
            return;
        }
    };
    let worker_sync = sync.clone();
    let worker_id = id.to_owned();
    if std::thread::Builder::new()
        .name("radio-network-push".into())
        .spawn(move || {
            let result = pending.wait();
            let mut fields = vec![
                ("network", Field::Text(&worker_id)),
                ("version", Field::Number(version)),
            ];
            match result {
                Ok(delivered) => fields.push(("delivered", Field::Number(delivered as u64))),
                Err(error) => fields.push(("error", Field::Text(error))),
            }
            worker_sync.log.event("network", "record_push", &fields);
            finish_network_push(&worker_sync, &worker_id);
            if let Err(error) = worker_sync.run() {
                worker_sync
                    .log
                    .event("network", "sync_off", &[("error", Field::Text(error))]);
            }
        })
        .is_err()
    {
        sync.log.event(
            "network",
            "record_push",
            &[
                ("network", Field::Text(id)),
                ("version", Field::Number(version)),
                ("error", Field::Text("the push could not be started")),
            ],
        );
        finish_network_push(sync, id);
    }
}

/// Hands records this computer signed to the network's other members in the background; one that is
/// off, or any while this computer's own link is, reads them later, in a catch-up. One thread does it
/// for a network and a kind of record, and what comes in meanwhile goes with its next push.
fn pass_on<R: Signed>(sync: &NetworkSync, id: &str, records: Vec<R>) {
    {
        let mut links = sync
            .links
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(waiting) = R::pushes(&mut links).get_mut(id) {
            for record in records {
                waiting.retain(|waiting| !record.replaces(waiting));
                waiting.push(record);
            }
            return;
        }
        if links.node(id).is_none() {
            return;
        }
        R::pushes(&mut links).insert(id.into(), records);
    }
    let (worker_sync, worker_id) = (sync.clone(), id.to_owned());
    if std::thread::Builder::new()
        .name(format!("radio-{}", R::PUSH))
        .spawn(move || while hand_over_waiting::<R>(&worker_sync, &worker_id) {})
        .is_err()
    {
        R::pushes(
            &mut sync
                .links
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
        .remove(id);
        log_hand_over(sync, id, R::PUSH, 0, Err("the push could not be started"));
    }
}

/// Hands over what is waiting; false once nothing is, which ends the network's push.
pub(super) fn hand_over_waiting<R: Signed>(sync: &NetworkSync, id: &str) -> bool {
    let (count, pending) = {
        let mut links = sync
            .links
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let pushes = R::pushes(&mut links);
        let records = pushes.get_mut(id).map(std::mem::take).unwrap_or_default();
        if records.is_empty() {
            pushes.remove(id);
            return false;
        }
        let count = records.len();
        let pending = links
            .node(id)
            .ok_or("the network's link is not running")
            .and_then(|node| R::push(node, records));
        (count, pending)
    };
    let result = pending.and_then(|told| told());
    log_hand_over(sync, id, R::PUSH, count, result);
    true
}

fn log_hand_over(
    sync: &NetworkSync,
    id: &str,
    event: &str,
    records: usize,
    result: Result<usize, &'static str>,
) {
    let outcome = match result {
        Ok(delivered) => ("delivered", Field::Number(delivered as u64)),
        Err(error) => ("error", Field::Text(error)),
    };
    let records = ("records", Field::Number(records as u64));
    let fields = [("network", Field::Text(id)), records, outcome];
    sync.log.event("network", event, &fields);
}

/// Release one push of the network. When it was the last and a change came in meanwhile, the
/// count stays held and one push of the newest stored record starts, so no rebind slips between.
pub(super) fn finish_network_push(sync: &NetworkSync, id: &str) {
    let owed = {
        let mut links = sync
            .links
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let last = links.pushing.get(id).is_some_and(|count| *count <= 1);
        if last && links.owed.remove(id) {
            true
        } else {
            if let Some(count) = links.pushing.get_mut(id) {
                *count -= 1;
                if *count == 0 {
                    links.pushing.remove(id);
                }
            }
            false
        }
    };
    if !owed {
        return;
    }
    let newest = radio_link::fleet_db::network_store_path(&sync.index_path, id)
        .and_then(|path| radio_link::fleet_db::FleetDb::open_existing(&path))
        .and_then(|db| db.fleet()?.ok_or("the network has no record"));
    match newest {
        Ok(record) if !record.body.relays.is_empty() => push_held(sync, id, &record),
        Ok(_) => finish_network_push(sync, id),
        Err(error) => {
            sync.log.event(
                "network",
                "record_push",
                &[("network", Field::Text(id)), ("error", Field::Text(error))],
            );
            finish_network_push(sync, id);
        }
    }
}

pub(super) fn start_later(
    key: radio_link::SecretKey,
    addrs: &[SocketAddr],
    store: radio_link::fleet_db::FleetDb,
    host: &str,
    sha: &str,
    shared: Arc<radio_link::admit::Shared>,
) -> Result<Node, &'static str> {
    if !radio_link::wire::member_name(host) {
        return Err(NOT_LINK_NAME);
    }
    Node::start(
        key,
        addrs,
        Arc::new(Mutex::new(store)),
        later_local(host, sha, shared),
        radio_link::admit::Limits::default(),
        Arc::new(radio_link::handler::NoHandlers),
        None,
        None,
    )
}

/// A later membership's link: no rooms (room requests answer `no_room`), no clients,
/// and peers' sectioned computer records neither stored nor served.
fn later_local(
    host: &str,
    sha: &str,
    shared: Arc<radio_link::admit::Shared>,
) -> radio_link::link::Local {
    radio_link::link::Local {
        rooms: None,
        room_cache: None,
        rooms_only: true,
        shared,
        deliveries: None,
        name: host.to_owned(),
        clients: None,
        sha: sha.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_link_carries_no_rooms_clients_or_sections() {
        let local = later_local("garden", &"a".repeat(64), Arc::default());
        assert!(local.rooms.is_none(), "a later link must answer no_room");
        assert!(
            local.room_cache.is_none(),
            "a later link must refuse room pushes"
        );
        assert!(
            local.rooms_only,
            "a later link must refuse sectioned records"
        );
        assert!(local.clients.is_none() && local.deliveries.is_none());
    }

    #[test]
    fn a_later_leave_blocks_background_restart_until_cleanup_finishes() {
        let path = std::env::temp_dir().join(format!(
            "radio-later-leave-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        let log_path = path.join("audit.log");
        let log = Log::open(&log_path).unwrap();
        let config = NetworkSync {
            links: Arc::default(),
            link_dir: path.join("link"),
            index_path: path.join("fleet.db"),
            host: "garden".into(),
            sha: "a".repeat(64),
            log: log.clone(),
            handlers: Arc::new(radio_link::handler::NoHandlers),
            deliveries: Arc::new(Mutex::new(
                radio_link::fleet_db::FleetDb::open(&path.join("fleet.db")).unwrap(),
            )),
            clients: None,
            shared: Arc::default(),
            rooms: None,
            changes: Arc::default(),
        };
        let row = radio_link::fleet_db::LaterPersonal {
            id: "b".repeat(64),
            name: "orchard".into(),
            direct_port: 7400,
        };
        config
            .deliveries
            .lock()
            .unwrap()
            .add_later_personal(&row.id, &row.name, row.direct_port)
            .unwrap();
        let mut links = NetworkLinks::default();
        assert!(links.take_later(&row.id, &log).is_none());
        links.sync_later(
            std::slice::from_ref(&row),
            &["127.0.0.1".parse().unwrap()],
            true,
            &config,
        );
        assert!(
            fs::read_to_string(&log_path).unwrap().is_empty(),
            "sync tried to restart the membership during leave"
        );
        links.finish_later_leave(&row.id);
        links.sync_later(
            std::slice::from_ref(&row),
            &["127.0.0.1".parse().unwrap()],
            true,
            &config,
        );
        assert!(
            fs::read_to_string(&log_path).unwrap().contains("link_off"),
            "sync did not resume after leave cleanup"
        );
        drop(config);
        fs::remove_dir_all(path).unwrap();
    }
}
