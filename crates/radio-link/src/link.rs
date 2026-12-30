use crate::{
    EndpointId, SecretKey,
    admit::{Admission, Gate, Limits, Standing},
    computer_record::ComputerRecord,
    endpoint::{self, NetworkRelays, Reach},
    frame::{self, CONTROL_CAP, RECORD_CAP},
    handler::{Envelope, Handlers, Messages, Ran, Reply, valid_reply},
    membership::SignedRecord,
    peers::{Connector, KeptPeer, Peers, Use},
    wire::{self, Answer, Hello, LINK_MAJOR, LINK_MINOR, Protocol, Request},
};
use iroh::{
    Endpoint,
    endpoint::{Connection, RecvStream, SendStream},
};
use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::{
    sync::{Semaphore, mpsc},
    task::{JoinHandle, JoinSet},
    time::{Instant, timeout, timeout_at},
};

pub const REFUSED: u32 = 1;
pub const IDLE: u32 = 2;
pub const BAD_FRAME: u32 = 3;
pub const NO_TOPIC: &str = "a network has no topic yet";
const BAD_BODY: &str = "the file body is not valid";
pub(crate) const UNANSWERED: &str = "the computer did not answer";
const OLDER: &str = "that computer's Radio is older";

/// The scope mark and current member agreement for one network link.
pub struct Together {
    network: String,
    internal: AtomicBool,
    on: AtomicBool,
}

impl Together {
    pub fn new(network: String, internal: bool) -> Self {
        Self {
            network,
            internal: AtomicBool::new(internal),
            on: AtomicBool::new(false),
        }
    }

    pub fn set_internal(&self, internal: bool) {
        self.internal.store(internal, Ordering::Release);
    }

    pub fn internal(&self) -> bool {
        self.internal.load(Ordering::Acquire)
    }

    pub fn scope(&self) -> &'static str {
        if self.internal() {
            "internal"
        } else {
            "external"
        }
    }

    pub fn allowed(&self) -> bool {
        self.internal() && self.on.load(Ordering::Acquire)
    }
}

/// When this computer last answered each member's network version ask, the personal network's
/// catch-up turns, and what each member may still ask about moderation records, names and vouches.
#[derive(Default)]
pub(crate) struct CatchUpWindow {
    answered: std::sync::Mutex<std::collections::HashMap<EndpointId, Instant>>,
    turns: crate::catch_up_link::Turns,
    moderation: crate::moderation_link::Allowances,
    participants: crate::moderation_link::Allowance,
    participant_pages: crate::moderation_link::Allowance,
    room_checks: crate::moderation_link::Allowance,
    linked: crate::linked_link::Allowances,
    pub(crate) rounds: std::sync::atomic::AtomicU64,
    pub(crate) moderation_rounds: std::sync::atomic::AtomicU64,
}

impl CatchUpWindow {
    fn take_room_check(&self, key: EndpointId, now: Instant) -> bool {
        self.room_checks
            .take(key, now, std::time::Duration::from_secs(60), 240)
    }

    /// Forgets answers older than `window`, then takes `key`'s answer unless it had one within it.
    pub(crate) fn take(&self, key: EndpointId, now: Instant, window: std::time::Duration) -> bool {
        let Ok(mut answered) = self.answered.lock() else {
            return false;
        };
        answered.retain(|_, at| now.saturating_duration_since(*at) < window);
        if answered.contains_key(&key) {
            return false;
        }
        answered.insert(key, now);
        true
    }
}

fn sections_allowed(
    rooms_only: bool,
    together: Option<&Together>,
    record: &ComputerRecord,
) -> bool {
    record.body.apps.is_empty() || (!rooms_only && together.is_none_or(Together::allowed))
}

fn envelope_scope(together: Option<&Together>) -> &'static str {
    together.map_or("personal", Together::scope)
}

#[derive(Clone)]
pub struct Local {
    pub rooms: Option<Arc<dyn crate::room::RoomHome>>,
    pub room_cache: Option<Arc<dyn crate::room::RoomCache>>,
    /// A shared computer's personal link: computer records carrying app sections are neither stored nor served.
    pub rooms_only: bool,
    pub shared: Arc<crate::admit::Shared>,
    /// The store that holds delivery folders and arrivals when it is not the link's
    /// own store (a network link's is the personal store).
    // Never hold the network store's lock and the personal store's lock at the same time.
    pub deliveries: Option<Arc<std::sync::Mutex<crate::fleet_db::FleetDb>>>,
    /// What this computer calls itself. A network link never says it, and puts its key's name here.
    pub name: String,
    pub sha: String,
    pub clients: Option<std::path::PathBuf>,
}

#[derive(Debug)]
pub enum Event {
    Arrived {
        from: EndpointId,
        app: String,
        name: String,
        size: u64,
    },
    Computer {
        from: EndpointId,
        record: ComputerRecord,
    },
    Network {
        from: EndpointId,
        record: crate::fleet::FleetRecord,
        /// Told whether this computer now holds a record at least as new.
        held: tokio::sync::oneshot::Sender<bool>,
    },
    WorkTogether {
        from: EndpointId,
        record: crate::work_together::WorkTogetherRecord,
    },
    Moderation {
        from: EndpointId,
        record: crate::moderation::ModerationRecord,
        /// Told whether this computer now holds the record.
        held: tokio::sync::oneshot::Sender<bool>,
    },
    Participant {
        from: EndpointId,
        record: crate::participant::Record,
        /// Told whether this computer now holds it, or a later one.
        held: tokio::sync::oneshot::Sender<bool>,
    },
    /// A member asks this computer to sign that `keys` are members; none when it doesn't.
    MemberCardsFor {
        keys: Vec<String>,
        signed: tokio::sync::oneshot::Sender<Option<Vec<crate::member_card::MemberCard>>>,
    },
    Record {
        from: EndpointId,
        record: SignedRecord,
        connection: Connection,
    },
    Hello {
        from: EndpointId,
        hello: Hello,
    },
    Join {
        from: EndpointId,
        connection: Connection,
    },
}

#[derive(Clone)]
pub struct Link {
    together: Option<Arc<Together>>,
    topic: Option<Arc<crate::fleet_topic::FleetTopic>>,
    endpoint: Endpoint,
    reach: Reach,
    home_relay: Option<tokio::sync::watch::Receiver<iroh::RelayUrl>>,
    gate: Arc<Gate>,
    local: Local,
    messages: Arc<Messages>,
    peers: Arc<Peers<LinkConnector>>,
    catch_up: Arc<CatchUpWindow>,
    notices: Arc<Semaphore>,
}

impl Link {
    pub async fn bind(
        key: SecretKey,
        addrs: &[SocketAddr],
        admission: Arc<dyn Admission>,
        limits: Limits,
        local: Local,
        handlers: Arc<dyn Handlers>,
    ) -> Result<Self, &'static str> {
        Self::bind_reach(
            key,
            Reach::Personal(addrs.to_vec()),
            admission,
            limits,
            local,
            handlers,
            None,
        )
        .await
    }

    /// A link in a network that is not the personal one. This computer goes by the name its key there
    /// makes, whatever `local` calls it (SECURITY N12).
    #[allow(clippy::too_many_arguments)]
    pub async fn bind_network(
        key: SecretKey,
        relays: NetworkRelays,
        direct: Option<Vec<SocketAddr>>,
        admission: Arc<dyn Admission>,
        limits: Limits,
        mut local: Local,
        handlers: Arc<dyn Handlers>,
        together: Arc<Together>,
    ) -> Result<Self, &'static str> {
        local.name = wire::short_name(&key.public().to_string());
        Self::bind_reach(
            key,
            Reach::Network { relays, direct },
            admission,
            limits,
            local,
            handlers,
            Some(together),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn bind_reach(
        key: SecretKey,
        reach: Reach,
        admission: Arc<dyn Admission>,
        limits: Limits,
        local: Local,
        handlers: Arc<dyn Handlers>,
        together: Option<Arc<Together>>,
    ) -> Result<Self, &'static str> {
        if !wire::member_name(&local.name) {
            return Err("the computer's name is not usable");
        }
        if !wire::hex64(&local.sha) {
            return Err("the build's hash is not usable");
        }
        let gate = Arc::new(
            Gate::with_handlers(admission, limits, handlers)
                .with_shared(&local.shared)
                .with_alpns(reach.alpns()),
        );
        let messages = gate.messages.clone();
        let lookup = iroh::address_lookup::memory::MemoryLookup::new();
        let endpoint =
            endpoint::bind_with_lookup(key, &reach, gate.clone(), lookup.clone()).await?;
        if matches!(&reach, Reach::Network { .. }) {
            tokio::spawn(crate::relay_notice::run(
                endpoint.clone(),
                gate.admission.clone(),
                gate.membership_changed.clone(),
            ));
        }
        let home_relay = if let Reach::Network { relays, .. } = &reach {
            if relays.pinned {
                let (home, fallback) = relays.pick(&endpoint.id());
                let (current, receiver) = tokio::sync::watch::channel(home.clone());
                if let Some(fallback) = fallback {
                    tokio::spawn(crate::home_watch::run(
                        endpoint.clone(),
                        home,
                        fallback,
                        relays.lost_after,
                        relays.probe_every,
                        current,
                    ));
                }
                Some(receiver)
            } else {
                None
            }
        } else {
            None
        };
        let topic = gate.alpns.gossip.map(|alpn| {
            let gossip = iroh_gossip::Gossip::builder()
                .alpn(alpn)
                .max_message_size(crate::topic::TOPIC_MESSAGE_MAX)
                .spawn(endpoint.clone());
            Arc::new(crate::fleet_topic::FleetTopic::new(gossip, lookup))
        });
        // A file left by an earlier run lists no live connection.
        if let Some(status) = &gate.status {
            status.write();
        }
        let peers = Peers::new(
            LinkConnector {
                endpoint: endpoint.clone(),
                reach: reach.clone(),
                gate: gate.clone(),
            },
            gate.limits.clone(),
            tokio::runtime::Handle::current(),
        );
        Ok(Self {
            together,
            topic,
            peers,
            endpoint,
            reach,
            home_relay,
            gate,
            local,
            messages,
            catch_up: Arc::default(),
            notices: Arc::new(Semaphore::new(8)),
        })
    }

    pub fn home_relay(&self) -> Option<iroh::RelayUrl> {
        self.home_relay
            .as_ref()
            .map(|current| current.borrow().clone())
    }

    pub(crate) fn reaches_network(&self) -> bool {
        match &self.reach {
            Reach::Personal(_) => false,
            Reach::Network { .. } => true,
        }
    }

    pub(crate) fn together_network(&self) -> Option<&str> {
        self.together
            .as_ref()
            .map(|together| together.network.as_str())
    }

    pub(crate) fn deliveries(&self) -> Option<&Arc<std::sync::Mutex<crate::fleet_db::FleetDb>>> {
        self.local.deliveries.as_ref()
    }

    pub fn together_allowed(&self) -> bool {
        self.together
            .as_ref()
            .is_some_and(|together| together.allowed())
    }

    pub(crate) fn check_app_together(&self) -> Result<(), &'static str> {
        if self.reaches_network() && !self.together_allowed() {
            Err(crate::node::NOT_TOGETHER)
        } else {
            Ok(())
        }
    }

    pub(crate) fn refresh_together(&self, db: &crate::fleet_db::FleetDb) {
        if let Some(together) = &self.together {
            together
                .on
                .store(db.works_together().unwrap_or(false), Ordering::Release);
            if !self.together_allowed() {
                self.peers.release_all();
            }
        }
    }

    pub(crate) fn refresh_together_from(&self, db: &std::sync::Mutex<crate::fleet_db::FleetDb>) {
        if self.together.is_none() {
            return;
        }
        match db.lock() {
            Ok(db) => self.refresh_together(&db),
            Err(_) => {
                if let Some(together) = &self.together {
                    together.on.store(false, Ordering::Release);
                    self.peers.release_all();
                }
            }
        }
    }

    pub(crate) async fn membership_changed(&self) {
        self.gate.membership_changed.notified().await;
    }

    /// Never call this with the store locked.
    pub(crate) fn refresh_membership(&self, db: &std::sync::Mutex<crate::fleet_db::FleetDb>) {
        self.refresh_together_from(db);
        self.gate.close_refused();
    }

    pub(crate) fn rooms_only(&self) -> bool {
        self.local.rooms_only
    }

    pub(crate) fn accepts_sections(&self, record: &ComputerRecord) -> bool {
        sections_allowed(self.local.rooms_only, self.together.as_deref(), record)
    }

    pub fn configure_fleet(&self, db: Arc<std::sync::Mutex<crate::fleet_db::FleetDb>>) {
        if let Some(topic) = &self.topic {
            topic.configure(db);
        }
    }

    pub async fn sync_topic(&self) -> Result<(), &'static str> {
        self.topic.as_ref().ok_or(NO_TOPIC)?.sync(self).await
    }

    /// Refreshes accepted members and their addresses from the fleet store.
    #[doc(hidden)]
    pub fn refresh_addresses(&self, db: &std::sync::Mutex<crate::fleet_db::FleetDb>) {
        self.refresh_together_from(db);
        if let Some(topic) = &self.topic {
            let _ = topic.refresh(db, self.id());
        }
    }

    pub async fn broadcast(
        &self,
        message: &crate::topic::TopicMessage,
    ) -> Result<(), &'static str> {
        self.topic
            .as_ref()
            .ok_or(NO_TOPIC)?
            .broadcast(message)
            .await
    }

    pub fn id(&self) -> EndpointId {
        self.endpoint.id()
    }

    pub fn name(&self) -> &str {
        &self.local.name
    }

    pub(crate) fn limits(&self) -> &Limits {
        &self.gate.limits
    }

    pub fn addrs(&self) -> Vec<SocketAddr> {
        if self.reach.relay_only() {
            Vec::new()
        } else {
            self.endpoint.bound_sockets()
        }
    }

    #[doc(hidden)]
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    pub fn serve(&self, events: mpsc::Sender<Event>) -> JoinHandle<()> {
        let endpoint = self.endpoint.clone();
        let gate = self.gate.clone();
        let local = self.local.clone();
        let messages = self.messages.clone();
        let gossip = self.topic.as_ref().map(|topic| topic.gossip.clone());
        let reach = self.reach.clone();
        let together = self.together.clone();
        let catch_up = self.catch_up.clone();
        tokio::spawn(async move {
            let permits = Arc::new(Semaphore::new(gate.limits.handshakes));
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    incoming = endpoint.accept() => {
                        let Some(incoming) = incoming else { break };
                        let Ok(permit) = permits.clone().try_acquire_owned() else {
                            incoming.refuse();
                            continue;
                        };
                        let gate = gate.clone();
                        let local = local.clone();
                        let messages = messages.clone();
                        let events = events.clone();
                        let gossip = gossip.clone();
                        let reach = reach.clone();
                        let together = together.clone();
                        let catch_up = catch_up.clone();
                        let id = endpoint.id();
                        connections.spawn(async move {
                            let Ok(accepting) = incoming.accept() else { return };
                            let result = timeout(gate.limits.handshake, accepting).await;
                            drop(permit);
                            let Ok(Ok(connection)) = result else { return };
                            if let Some(gossip) = gossip.filter(|_| Some(connection.alpn()) == gate.alpns.gossip) {
                                if gate.admission.standing(&connection.remote_id()) != Standing::Accepted {
                                    connection.close(REFUSED.into(), &[]);
                                    return;
                                }
                                let _ = gossip.handle_connection(connection).await;
                            } else if connection.alpn() == gate.alpns.join {
                                let Some(deadline) = gate.join_deadline(&connection) else { return };
                                let weak = connection.weak_handle();
                                let permit = tokio::select! {
                                    _ = connection.closed() => return,
                                    _ = tokio::time::sleep_until(deadline) => {
                                        connection.close(IDLE.into(), &[]);
                                        return;
                                    },
                                    permit = events.reserve() => {
                                        let Ok(permit) = permit else { return };
                                        permit
                                    },
                                };
                                if Instant::now() >= deadline {
                                    connection.close(IDLE.into(), &[]);
                                    return;
                                }
                                if !gate.join_allowed(&connection.remote_id(), iroh::endpoint::Side::Server) {
                                    connection.close(REFUSED.into(), &[]);
                                    return;
                                }
                                permit.send(Event::Join {
                                    from: connection.remote_id(), connection,
                                });
                                tokio::select! {
                                    _ = weak.closed() => return,
                                    _ = tokio::time::sleep_until(deadline) => {},
                                }
                                if let Some(connection) = weak.upgrade() {
                                    connection.close(IDLE.into(), &[]);
                                }
                            } else {
                                serve_connection(connection, gate, local, id, events, messages, (reach, together, catch_up)).await;
                            }
                        });
                    }
                    _ = connections.join_next(), if !connections.is_empty() => {},
                }
            }
        })
    }

    pub async fn dial(&self, peer: EndpointId, addrs: &[SocketAddr]) -> Result<Peer, &'static str> {
        let connection = dial(&self.endpoint, &self.gate, &self.reach, peer, addrs).await?;
        Ok(Peer {
            connection,
            gate: self.gate.clone(),
            _use: None,
        })
    }

    /// Asks for a heartbeat first so the other side finishes its handshake before the refusal.
    pub(crate) async fn tell_removed(&self, key: EndpointId) {
        let reason = self.gate.admission.refusal(&key);
        if reason.is_empty() {
            return;
        }
        let Ok(_permit) = self.notices.acquire().await else {
            return;
        };
        let addrs = self.gate.admission.addrs(&key);
        let Ok(addr) = self.reach.peer_addr(key, &addrs) else {
            return;
        };
        let Ok(Ok(connection)) = timeout(
            self.gate.limits.dial,
            self.endpoint.connect(addr, self.gate.alpns.main),
        )
        .await
        else {
            return;
        };
        let peer = Peer {
            connection,
            gate: self.gate.clone(),
            _use: None,
        };
        let _ = peer.request(&Request::Heartbeat {}).await;
        peer.connection.close(REFUSED.into(), &reason);
    }

    pub async fn peer(&self, id: EndpointId, addrs: &[SocketAddr]) -> Result<Peer, &'static str> {
        let peer = self.peer_without_fetch(id, addrs).await?;
        if let Some(db) = self.topic.as_ref().and_then(|topic| topic.db()) {
            self.want_fetch(db, id);
        }
        Ok(peer)
    }

    pub(crate) fn want_fetch(
        &self,
        db: Arc<std::sync::Mutex<crate::fleet_db::FleetDb>>,
        id: EndpointId,
    ) {
        if let Some(topic) = &self.topic {
            topic.want_fetch(self, db, id);
        }
    }

    #[doc(hidden)]
    pub fn fetch_counts(&self) -> (u64, u64) {
        self.topic
            .as_ref()
            .map_or((0, 0), |topic| topic.fetch_counts())
    }

    pub(crate) async fn peer_without_fetch(
        &self,
        id: EndpointId,
        addrs: &[SocketAddr],
    ) -> Result<Peer, &'static str> {
        if self.gate.admission.standing(&id) != Standing::Accepted {
            return Err("the computer is not let in");
        }
        let addrs = self.reach.peer_addrs(addrs)?;
        let (connection, guard) = self.peers.get(id, Some(addrs)).await?;
        Ok(Peer {
            connection,
            gate: self.gate.clone(),
            _use: Some(guard),
        })
    }

    pub fn keep(&self, app: &str, ids: Vec<EndpointId>) {
        self.peers.keep(app, ids);
    }

    pub fn kept(&self, app: &str) -> Vec<KeptPeer> {
        self.peers.kept(app)
    }

    /// Returns the topic's accepted members for tests.
    #[doc(hidden)]
    pub fn topic_accepted(&self) -> Vec<EndpointId> {
        self.topic
            .as_ref()
            .map_or_else(Vec::new, |topic| topic.accepted())
    }

    #[doc(hidden)]
    pub fn topic_neighbors(&self) -> Vec<EndpointId> {
        self.topic
            .as_ref()
            .map_or_else(Vec::new, |topic| topic.neighbors())
    }

    /// How many dials the topic has started, for tests.
    #[doc(hidden)]
    pub fn topic_dials(&self) -> u64 {
        self.gate.topic_dials.load(Ordering::Relaxed)
    }

    pub(crate) fn catch_up_round_done(&self) {
        self.catch_up.rounds.fetch_add(1, Ordering::Relaxed);
    }

    /// The rounds with a topic neighbour that are over, whether or not it answered.
    #[doc(hidden)]
    pub fn catch_up_rounds(&self) -> u64 {
        self.catch_up.rounds.load(Ordering::Relaxed)
    }

    pub(crate) fn moderation_round_done(&self) {
        self.catch_up
            .moderation_rounds
            .fetch_add(1, Ordering::Relaxed);
    }

    /// The moderation read rounds that are over, whether or not anyone answered.
    #[doc(hidden)]
    pub fn moderation_rounds(&self) -> u64 {
        self.catch_up.moderation_rounds.load(Ordering::Relaxed)
    }

    #[doc(hidden)]
    pub fn connected_to(&self, key: &EndpointId) -> bool {
        self.gate.connected_to(key)
    }

    #[doc(hidden)]
    pub fn live_connections(&self) -> usize {
        self.gate.live_connections()
    }

    pub async fn dial_join(
        &self,
        peer: EndpointId,
        addrs: &[SocketAddr],
    ) -> Result<Connection, &'static str> {
        if !self.gate.admission.join_dial_allowed(&peer) {
            return Err("the computer is not let in");
        }
        let addr = self.reach.peer_addr(peer, addrs)?;
        timeout(
            self.gate.limits.dial,
            self.endpoint.connect(addr, self.gate.alpns.join),
        )
        .await
        .map_err(|_| "the computer could not be reached")?
        .map_err(|_| "the computer could not be reached")
    }

    #[doc(hidden)]
    pub fn close_connections(&self) {
        self.gate.close_all();
    }

    pub fn close_all(&self) {
        if let Some(topic) = &self.topic {
            topic.clear();
        }
        self.gate.close_all();
    }

    pub fn close_key(&self, key: &EndpointId) {
        if let Some(topic) = &self.topic {
            topic.lookup.remove_endpoint_info(*key);
        }
        self.gate.close_key(key);
    }

    /// Must run inside a Tokio runtime because it spawns the deferred close.
    pub fn close_all_after(&self, keep: &Connection) {
        if let Some(topic) = &self.topic {
            topic.clear();
        }
        self.gate.close_all_except(keep);
    }

    /// Must run inside a Tokio runtime because it spawns the deferred close.
    pub fn close_key_after(&self, key: &EndpointId, keep: &Connection) {
        if let Some(topic) = &self.topic {
            topic.lookup.remove_endpoint_info(*key);
        }
        self.gate.close_key_except(key, keep);
    }

    /// Waits at most `Limits::close` for the other computers to answer.
    pub async fn close(&self) {
        if let Some(topic) = &self.topic {
            topic.close().await;
        }
        // Every connection is told of the close at once; only the wait for the answers is cut
        // short. What is left of the endpoint then ends with the runtime.
        let _ = timeout(self.gate.limits.close, self.endpoint.close()).await;
    }
}

async fn dial(
    endpoint: &Endpoint,
    gate: &Arc<Gate>,
    reach: &Reach,
    peer: EndpointId,
    addrs: &[SocketAddr],
) -> Result<Connection, &'static str> {
    if gate.admission.standing(&peer) != Standing::Accepted {
        return Err("the computer is not let in");
    }
    let addr = reach.peer_addr(peer, addrs)?;
    let connection = timeout(gate.limits.dial, endpoint.connect(addr, gate.alpns.main))
        .await
        .map_err(|_| "the computer could not be reached")?
        .map_err(|_| "the computer could not be reached")?;
    if gate.admission.standing(&peer) != Standing::Accepted {
        connection.close(REFUSED.into(), &gate.admission.refusal(&peer));
        return Err("the computer is not let in");
    }
    Ok(connection)
}

pub(crate) struct LinkConnector {
    endpoint: Endpoint,
    reach: Reach,
    gate: Arc<Gate>,
}

impl Connector for LinkConnector {
    type Conn = Connection;

    async fn connect(
        &self,
        id: EndpointId,
        addrs: Option<Vec<SocketAddr>>,
    ) -> Result<Connection, &'static str> {
        if self.gate.admission.standing(&id) != Standing::Accepted {
            return Err("the computer is not let in");
        }
        let addrs = addrs.unwrap_or_else(|| self.gate.admission.addrs(&id));
        let connection = dial(&self.endpoint, &self.gate, &self.reach, id, &addrs).await?;
        if let Some(addr) = crate::status::direct_addr(&connection) {
            self.gate.admission.used(&id, addr);
        }
        Ok(connection)
    }

    async fn heartbeat(&self, conn: &Connection) -> Result<(), &'static str> {
        let peer = Peer {
            connection: conn.clone(),
            gate: self.gate.clone(),
            _use: None,
        };
        // A peer one link minor older resets this unknown request. The minder then
        // fails the kept connection after 45 seconds and the keeper redials it.
        match peer.request(&Request::Heartbeat {}).await? {
            Answer::Ok => Ok(()),
            _ => Err(UNANSWERED),
        }
    }

    async fn closed(&self, conn: &Connection) {
        conn.closed().await;
    }

    fn is_live(&self, conn: &Connection) -> bool {
        conn.close_reason().is_none()
    }

    fn close_idle(&self, conn: &Connection) {
        conn.close(IDLE.into(), &[]);
    }

    fn name(&self, id: &EndpointId) -> Option<String> {
        self.gate.admission.name(id)
    }
}

async fn serve_connection(
    connection: Connection,
    gate: Arc<Gate>,
    local: Local,
    id: EndpointId,
    events: mpsc::Sender<Event>,
    messages: Arc<Messages>,
    context: (Reach, Option<Arc<Together>>, Arc<CatchUpWindow>),
) {
    let (reach, together, catch_up) = context;
    let permits = Arc::new(Semaphore::new(endpoint::STREAMS as usize));
    let mut streams = JoinSet::new();
    let mut idle_at = Instant::now() + gate.limits.idle;
    loop {
        tokio::select! {
            stream = connection.accept_bi() => {
                let Ok((mut send, mut recv)) = stream else { break };
                let started = Instant::now();
                if !gate.serving(&connection) {
                    let from = connection.remote_id();
                    let name = gate.admission.name(&from);
                    messages.audit(&from, name.as_deref(), "", "not_member");
                    if gate.refuse(&connection).is_err() {
                        let _ = recv.stop(REFUSED.into());
                        let _ = send.reset(REFUSED.into());
                        continue;
                    }
                    break;
                }
                let Ok(permit) = permits.clone().try_acquire_owned() else {
                    let _ = recv.stop(BAD_FRAME.into());
                    let _ = send.reset(BAD_FRAME.into());
                    continue;
                };
                let connection = connection.clone();
                let gate = gate.clone();
                let local = local.clone();
                let messages = messages.clone();
                let events = events.clone();
                let reach = reach.clone();
                let together = together.clone();
                let catch_up = catch_up.clone();
                streams.spawn(async move {
                    let _permit = permit;
                    serve_stream(connection, gate, local, id, events, (send, recv), (started, messages, reach, together, catch_up)).await;
                });
            }
            _ = streams.join_next(), if !streams.is_empty() => {
                if streams.is_empty() {
                    idle_at = Instant::now() + gate.limits.idle;
                }
            }
            _ = tokio::time::sleep_until(idle_at), if streams.is_empty() => {
                connection.close(IDLE.into(), &[]);
                break;
            }
        }
    }
}

async fn serve_stream(
    connection: Connection,
    gate: Arc<Gate>,
    local: Local,
    id: EndpointId,
    events: mpsc::Sender<Event>,
    stream: (SendStream, RecvStream),
    context: (
        Instant,
        Arc<Messages>,
        Reach,
        Option<Arc<Together>>,
        Arc<CatchUpWindow>,
    ),
) {
    let (started, messages, reach, together, catch_up) = context;
    let (mut send, mut recv) = stream;
    let head = timeout_at(
        started + gate.limits.frame.min(gate.limits.file),
        frame::read_head::<Request, _>(&mut recv, CONTROL_CAP),
    )
    .await;
    let Ok(Ok(request)) = head else {
        let _ = recv.stop(BAD_FRAME.into());
        let _ = send.reset(BAD_FRAME.into());
        return;
    };
    if let Request::File {
        to,
        app,
        name,
        size,
    } = request
    {
        let result = if together
            .as_ref()
            .is_some_and(|together| !together.allowed())
        {
            timeout(
                gate.limits.frame,
                refuse_file(&mut send, wire::NOT_TOGETHER),
            )
            .await
            .unwrap_or(Err(UNANSWERED))
        } else if wire::valid_file(&to, &app, &name, size, &id) {
            receive_file(
                &connection,
                &gate,
                &local,
                events,
                (&mut send, &mut recv),
                (app, name, size),
                (started + gate.limits.file, together),
            )
            .await
        } else {
            Err(UNANSWERED)
        };
        if result.is_err() {
            let _ = recv.stop(BAD_FRAME.into());
            let _ = send.reset(BAD_FRAME.into());
        }
        return;
    }
    let finished = timeout_at(started + gate.limits.frame, recv.read(&mut [0])).await;
    if !matches!(finished, Ok(Ok(None))) {
        let _ = recv.stop(BAD_FRAME.into());
        let _ = send.reset(BAD_FRAME.into());
        return;
    }
    let deadline = started + request_wait(&request, &gate.limits);
    let result = timeout_at(deadline, async {
        let from = connection.remote_id();
        match request {
            Request::File { .. } => unreachable!(),
            Request::Lifted { message } => {
                if unheard(&reach, &local) {
                    return Err(UNANSWERED);
                }
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                if !wire::valid_lifted_message(&message) {
                    return Err(UNANSWERED);
                }
                let answer = if let (Some(_), Some(cache)) =
                    (gate.admission.name(&from), local.room_cache.as_ref())
                {
                    let network = gate.admission.fleet().unwrap_or_default();
                    let cache = cache.clone();
                    match crate::room::deliver(local.shared.clone(), gate.limits.frame, move || {
                        cache.lifted(&crate::room::IncomingLifted {
                            from,
                            network: &network,
                            message: &message,
                        })
                    })
                    .await
                    {
                        Ok(()) => Answer::Ok,
                        Err(reason) => Answer::Refused {
                            reason: reason.into(),
                        },
                    }
                } else {
                    Answer::Refused {
                        reason: wire::NO_ROOM.into(),
                    }
                };
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                frame::write(&mut send, &answer, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::RoomCheck { check } => {
                if unheard(&reach, &local) {
                    return Err(UNANSWERED);
                }
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                if !wire::valid_room_check(&check) {
                    return Err(UNANSWERED);
                }
                let answer = if !catch_up.take_room_check(from, Instant::now()) {
                    Answer::Refused {
                        reason: wire::BUSY.into(),
                    }
                } else if let (Some(_), Some(cache)) =
                    (gate.admission.name(&from), local.room_cache.as_ref())
                {
                    let network = gate.admission.fleet().unwrap_or_default();
                    let cache = cache.clone();
                    match crate::room::deliver(local.shared.clone(), gate.limits.frame, move || {
                        cache.check(&crate::room::IncomingCheck {
                            from,
                            network: &network,
                            check: &check,
                        })
                    })
                    .await
                    {
                        Ok(proof) => Answer::RoomCheck { proof },
                        Err(reason) => Answer::Refused {
                            reason: reason.into(),
                        },
                    }
                } else {
                    Answer::Refused {
                        reason: wire::NO_ROOM.into(),
                    }
                };
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                frame::write(&mut send, &answer, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::RoomSecret { secret } => {
                if unheard(&reach, &local) {
                    return Err(UNANSWERED);
                }
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                if !wire::valid_room_secret(&secret) {
                    return Err(UNANSWERED);
                }
                let answer = if let (Some(_), Some(cache)) =
                    (gate.admission.name(&from), local.room_cache.as_ref())
                {
                    let network = gate.admission.fleet().unwrap_or_default();
                    let cache = cache.clone();
                    match crate::room::deliver(local.shared.clone(), gate.limits.frame, move || {
                        cache.secret(&crate::room::IncomingSecret {
                            from,
                            network: &network,
                            secret: &secret,
                        })
                    })
                    .await
                    {
                        Ok(()) => Answer::Ok,
                        Err(reason) => Answer::Refused {
                            reason: reason.into(),
                        },
                    }
                } else {
                    Answer::Refused {
                        reason: wire::NO_ROOM.into(),
                    }
                };
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                frame::write(&mut send, &answer, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::SharedModeration { moderation } => {
                if unheard(&reach, &local) {
                    return Err(UNANSWERED);
                }
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                if !wire::valid_shared_moderation(&moderation) {
                    return Err(UNANSWERED);
                }
                let answer = if let (Some(_), Some(cache)) =
                    (gate.admission.name(&from), local.room_cache.as_ref())
                {
                    let network = gate.admission.fleet().unwrap_or_default();
                    let cache = cache.clone();
                    match crate::room::deliver(local.shared.clone(), gate.limits.frame, move || {
                        cache.moderation(&crate::room::IncomingModeration {
                            from,
                            network: &network,
                            moderation: &moderation,
                        })
                    })
                    .await
                    {
                        Ok(()) => Answer::Ok,
                        Err(reason) => Answer::Refused {
                            reason: reason.into(),
                        },
                    }
                } else {
                    Answer::Refused {
                        reason: wire::NO_ROOM.into(),
                    }
                };
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                frame::write(&mut send, &answer, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::RoomPush { push } => {
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                let valid = match reach {
                    Reach::Personal(_) => wire::valid_personal_push(&push),
                    Reach::Network { .. } => wire::valid_network_push(&push),
                };
                if !valid {
                    return Err(UNANSWERED);
                }
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis()
                    .min(u64::MAX as u128) as u64;
                let answer = if push.at.abs_diff(now) > 120_000 {
                    Answer::Refused {
                        reason: wire::CLOCK.into(),
                    }
                } else if let (Some(from_name), Some(cache)) =
                    (gate.admission.name(&from), local.room_cache.as_ref())
                {
                    let network = gate.admission.fleet().unwrap_or_default();
                    let cache = cache.clone();
                    match crate::room::deliver(local.shared.clone(), gate.limits.frame, move || {
                        cache.push(&crate::room::IncomingPush {
                            from,
                            from_name: &from_name,
                            network: &network,
                            push: &push,
                        })
                    })
                    .await
                    {
                        Ok(held) => Answer::Cached {
                            through: held.through,
                            participants: held.participants,
                        },
                        Err(reason) => Answer::Refused {
                            reason: reason.into(),
                        },
                    }
                } else {
                    Answer::Refused {
                        reason: wire::NO_ROOM.into(),
                    }
                };
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                frame::write(&mut send, &answer, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::Room { post } => {
                // A network link takes room posts too: the home checks the room's network and
                // its participants.
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                if !wire::valid_room_post(&post) {
                    return Err(UNANSWERED);
                }
                let answer = if let Some(reason) = room_clock(post.sent, post.at) {
                    Answer::Refused {
                        reason: reason.into(),
                    }
                } else if let (Some(from_name), Some(home)) =
                    (gate.admission.name(&from), local.rooms.as_ref())
                {
                    let network = gate.admission.fleet().unwrap_or_default();
                    let home = home.clone();
                    match crate::room::deliver(local.shared.clone(), gate.limits.frame, move || {
                        home.post(&crate::room::Incoming {
                            from,
                            from_name: &from_name,
                            network: &network,
                            post: &post,
                        })
                    })
                    .await
                    {
                        Ok(seq) => Answer::Posted { seq },
                        Err(reason) => Answer::Refused {
                            reason: reason.into(),
                        },
                    }
                } else {
                    Answer::Refused {
                        reason: wire::NO_ROOM.into(),
                    }
                };
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                frame::write(&mut send, &answer, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::RoomStatus { edit } => {
                // On a network link the home checks the room's network and its participants, as for
                // a post.
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                if !wire::valid_room_status_edit(&edit) {
                    return Err(UNANSWERED);
                }
                let answer = if let Some(reason) = room_clock(edit.sent, edit.at) {
                    Answer::Refused {
                        reason: reason.into(),
                    }
                } else if let (Some(from_name), Some(home)) =
                    (gate.admission.name(&from), local.rooms.as_ref())
                {
                    let network = gate.admission.fleet().unwrap_or_default();
                    let home = home.clone();
                    match crate::room::deliver(local.shared.clone(), gate.limits.frame, move || {
                        home.status(&crate::room::IncomingStatus {
                            from,
                            from_name: &from_name,
                            network: &network,
                            edit: &edit,
                        })
                    })
                    .await
                    {
                        Ok(Some(seq)) => Answer::Posted { seq },
                        Ok(None) => Answer::Ok,
                        Err(reason) => Answer::Refused {
                            reason: reason.into(),
                        },
                    }
                } else {
                    Answer::Refused {
                        reason: wire::NO_ROOM.into(),
                    }
                };
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                frame::write(&mut send, &answer, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::Heartbeat {} => {
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                frame::write(&mut send, &Answer::Ok, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::Hello { hello } => {
                if !wire::valid_hello(&hello) {
                    return Err(UNANSWERED);
                }
                let fleet = gate.admission.fleet();
                let Some(fleet) = fleet.filter(|fleet| *fleet == hello.fleet) else {
                    connection.close(REFUSED.into(), &[]);
                    return Ok(());
                };
                // Another network's members learn the link's version, not this computer's build.
                let (sha, arch) = if matches!(reach, Reach::Personal(_)) {
                    (local.sha, std::env::consts::ARCH.into())
                } else {
                    made_up_build()
                };
                let answer = Answer::Hello {
                    hello: Hello {
                        protocol: Protocol {
                            major: LINK_MAJOR,
                            minor: LINK_MINOR,
                        },
                        fleet,
                        sha,
                        arch,
                        name: local.name,
                    },
                };
                let permit = events.reserve().await.map_err(|_| UNANSWERED)?;
                if !gate.serving(&connection) {
                    drop(permit);
                    return gate.refuse(&connection);
                }
                permit.send(Event::Hello { from, hello });
                frame::write(&mut send, &answer, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::App {
                to,
                app,
                body,
                id: message_id,
                sent,
            } => {
                let from_name = gate.admission.name(&from);
                let network = together
                    .as_ref()
                    .map(|together| together.network.clone())
                    .or_else(|| gate.admission.fleet())
                    .unwrap_or_default();
                let envelope = Envelope {
                    network: &network,
                    scope: envelope_scope(together.as_deref()),
                    app: &app,
                    from,
                    from_name: from_name.as_deref(),
                    id: &message_id,
                    body: &body,
                };
                if !gate.serving(&connection) {
                    messages.refused(&envelope, "not_member");
                    return gate.refuse(&connection);
                }
                if !wire::hex64(&to) || to != id.to_string() {
                    messages.refused(&envelope, "not_for_us");
                    return Err(UNANSWERED);
                }
                if !wire::app_name(&app) {
                    messages.refused(&envelope, "bad_app");
                    return Err(UNANSWERED);
                }
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis()
                    .min(u64::MAX as u128) as u64;
                let answer = if together
                    .as_ref()
                    .is_some_and(|together| !together.allowed())
                {
                    messages.refused(&envelope, wire::NOT_TOGETHER)
                } else {
                    match messages.check(&envelope, sent, now, Instant::now()) {
                        Err("bad_frame") => {
                            messages.refused(&envelope, "bad_frame");
                            return Err(UNANSWERED);
                        }
                        Err(reason) => messages.refused(&envelope, reason),
                        Ok(()) => run_handler(&messages, &envelope, gate.limits.handler).await,
                    }
                };
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                frame::write(&mut send, &answer, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::Fetch { key } => {
                let key = key.parse::<EndpointId>().map_err(|_| UNANSWERED)?;
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                let answer = match gate.admission.computer_record(&id, &key).filter(|record| {
                    sections_allowed(local.rooms_only, together.as_deref(), record)
                }) {
                    Some(record) => Answer::Computer { record },
                    None => Answer::Refused {
                        reason: "no such record".into(),
                    },
                };
                frame::write(&mut send, &answer, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::Record { record } => {
                if record.verify().is_err() {
                    return Err(UNANSWERED);
                }
                let permit = events.reserve().await.map_err(|_| UNANSWERED)?;
                if !gate.serving(&connection) {
                    drop(permit);
                    return gate.refuse(&connection);
                }
                permit.send(Event::Record {
                    from,
                    record,
                    connection: connection.clone(),
                });
                frame::write(&mut send, &Answer::Ok, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::Network { record } => {
                if record.verify().is_err() {
                    return Err(UNANSWERED);
                }
                let permit = events.reserve().await.map_err(|_| UNANSWERED)?;
                if !gate.serving(&connection) {
                    drop(permit);
                    return gate.refuse(&connection);
                }
                let (held, stored) = tokio::sync::oneshot::channel();
                permit.send(Event::Network { from, record, held });
                // A room's home sends its record before what that record allows, so the answer
                // waits until the record counts here.
                if !stored.await.unwrap_or(false) {
                    return Err(UNANSWERED);
                }
                frame::write(&mut send, &Answer::Ok, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::NetworkVersion {
                network,
                version,
                epoch,
            } => {
                if !wire::hex64(&network) {
                    return Err(UNANSWERED);
                }
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                // The personal network's rounds come about once a minute, the others' more rarely.
                let window = if matches!(reach, Reach::Personal(_)) {
                    crate::catch_up_link::window(gate.limits.topic_catch_up)
                } else {
                    gate.limits.catch_up
                };
                // One answer per member key per window, an up-to-date one included.
                let answer = if !catch_up.take(from, Instant::now(), window) {
                    Answer::Refused {
                        reason: wire::BUSY.into(),
                    }
                } else {
                    newer_network(gate.admission.as_ref(), &network, version, epoch)
                };
                frame::write(&mut send, &answer, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::CatchUp { .. }
            | Request::CatchUpEntries { .. }
            | Request::CatchUpRecords { .. } => {
                if !matches!(reach, Reach::Personal(_)) {
                    return Err(UNANSWERED);
                }
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                let answer = crate::catch_up_link::answer(
                    gate.admission.as_ref(),
                    &catch_up.turns,
                    &id,
                    &from,
                    crate::catch_up_link::window(gate.limits.topic_catch_up),
                    request,
                )
                .ok_or(UNANSWERED)?;
                frame::write(&mut send, &answer, RECORD_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::WorkTogether { record } => {
                if matches!(reach, Reach::Personal(_)) || record.verify().is_err() {
                    return Err(UNANSWERED);
                }
                let permit = events.reserve().await.map_err(|_| UNANSWERED)?;
                if !gate.serving(&connection) {
                    drop(permit);
                    return gate.refuse(&connection);
                }
                permit.send(Event::WorkTogether { from, record });
                frame::write(&mut send, &Answer::Ok, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::Moderation { record } => {
                if matches!(reach, Reach::Personal(_)) {
                    return Err(UNANSWERED);
                }
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                // Counted before the record is looked at: a refused or a known one costs work too.
                // The store checks the record's signature, after whether it is known and who may sign it.
                let allowance = if record.body.act.of_a_participant() {
                    &catch_up.moderation.people
                } else {
                    &catch_up.moderation.messages
                };
                let answer = if !allowance.take(
                    from,
                    Instant::now(),
                    crate::moderation_link::PUSH_WINDOW,
                    crate::moderation_link::PUSHES,
                ) {
                    Answer::Refused {
                        reason: wire::BUSY.into(),
                    }
                } else {
                    let permit = events.reserve().await.map_err(|_| UNANSWERED)?;
                    if !gate.serving(&connection) {
                        drop(permit);
                        return gate.refuse(&connection);
                    }
                    let (held, kept) = tokio::sync::oneshot::channel();
                    permit.send(Event::Moderation { from, record, held });
                    if kept.await.unwrap_or(false) {
                        Answer::Ok
                    } else {
                        Answer::Refused {
                            reason: wire::NOT_KEPT.into(),
                        }
                    }
                };
                frame::write(&mut send, &answer, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::ModerationAfter {
                after,
                linked_mutes,
            } => {
                if matches!(reach, Reach::Personal(_)) {
                    return Err(UNANSWERED);
                }
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                let answer = if !catch_up.moderation.pages.take(
                    from,
                    Instant::now(),
                    gate.limits.catch_up,
                    crate::moderation_link::PAGES,
                ) {
                    Answer::Refused {
                        reason: wire::BUSY.into(),
                    }
                } else {
                    Answer::Moderation {
                        page: gate
                            .admission
                            .moderation_page(after, linked_mutes)
                            .ok_or(UNANSWERED)?,
                    }
                };
                frame::write(&mut send, &answer, RECORD_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::Participant { record } => {
                if matches!(reach, Reach::Personal(_)) {
                    return Err(UNANSWERED);
                }
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                // Counted before the record is looked at, as a moderation record is.
                let answer = if !catch_up.participants.take(
                    from,
                    Instant::now(),
                    crate::moderation_link::PUSH_WINDOW,
                    crate::participant_link::PUSHES,
                ) {
                    Answer::Refused {
                        reason: wire::BUSY.into(),
                    }
                } else {
                    let permit = events.reserve().await.map_err(|_| UNANSWERED)?;
                    if !gate.serving(&connection) {
                        drop(permit);
                        return gate.refuse(&connection);
                    }
                    let (held, kept) = tokio::sync::oneshot::channel();
                    permit.send(Event::Participant { from, record, held });
                    if kept.await.unwrap_or(false) {
                        Answer::Ok
                    } else {
                        Answer::Refused {
                            reason: wire::NOT_KEPT.into(),
                        }
                    }
                };
                frame::write(&mut send, &answer, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::ParticipantsAfter { after } => {
                if matches!(reach, Reach::Personal(_)) {
                    return Err(UNANSWERED);
                }
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                let answer = if !catch_up.participant_pages.take(
                    from,
                    Instant::now(),
                    gate.limits.catch_up,
                    crate::participant_link::PAGES,
                ) {
                    Answer::Refused {
                        reason: wire::BUSY.into(),
                    }
                } else {
                    Answer::Participants {
                        page: gate.admission.participant_page(after).ok_or(UNANSWERED)?,
                    }
                };
                frame::write(&mut send, &answer, RECORD_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            request @ (Request::LinkAsk { .. }
            | Request::LinkAskBack { .. }
            | Request::Linked { .. }
            | Request::LinkedCopy { .. }
            | Request::MemberCards { .. }
            | Request::LinkedNames { .. }) => {
                let personal = matches!(reach, Reach::Personal(_));
                // A shared computer is told of no link.
                if personal && local.rooms_only {
                    return Err(UNANSWERED);
                }
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                let answer = crate::linked_link::answer(
                    gate.admission.as_ref(),
                    &catch_up.linked,
                    &from,
                    // Each asks as often as its own rounds run.
                    if personal {
                        crate::catch_up_link::window(gate.limits.topic_catch_up)
                    } else {
                        gate.limits.catch_up
                    },
                    request,
                )
                .ok_or(UNANSWERED)?;
                frame::write(&mut send, &answer, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::MemberCardsFor { keys } => {
                if matches!(reach, Reach::Personal(_)) && local.rooms_only {
                    return Err(UNANSWERED);
                }
                if !gate.serving(&connection) {
                    return gate.refuse(&connection);
                }
                let signs = catch_up.linked.signs(&from, gate.limits.catch_up, &keys);
                let answer = if signs.ok_or(UNANSWERED)? {
                    let permit = events.reserve().await.map_err(|_| UNANSWERED)?;
                    if !gate.serving(&connection) {
                        drop(permit);
                        return gate.refuse(&connection);
                    }
                    let (signed, cards) = tokio::sync::oneshot::channel();
                    permit.send(Event::MemberCardsFor { keys, signed });
                    match cards.await.ok().flatten() {
                        Some(cards) => Answer::MemberCards { cards },
                        None => Answer::Refused {
                            reason: wire::NOT_KEPT.into(),
                        },
                    }
                } else {
                    Answer::Refused {
                        reason: wire::BUSY.into(),
                    }
                };
                frame::write(&mut send, &answer, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
            Request::Computer { record } => {
                if record.verify().is_err()
                    || !sections_allowed(local.rooms_only, together.as_deref(), &record)
                {
                    return Err(UNANSWERED);
                }
                let permit = events.reserve().await.map_err(|_| UNANSWERED)?;
                if !gate.serving(&connection) {
                    drop(permit);
                    return gate.refuse(&connection);
                }
                permit.send(Event::Computer { from, record });
                frame::write(&mut send, &Answer::Ok, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
            }
        }
        Ok(())
    })
    .await;
    if !matches!(result, Ok(Ok(()))) {
        let _ = recv.stop(BAD_FRAME.into());
        let _ = send.reset(BAD_FRAME.into());
    }
}

async fn run_handler(
    messages: &Arc<Messages>,
    envelope: &Envelope<'_>,
    limit: std::time::Duration,
) -> Answer {
    let owned_messages = messages.clone();
    let (network, scope) = (envelope.network.to_owned(), envelope.scope.to_owned());
    let (app, from, from_name, id, body) = (
        envelope.app.to_owned(),
        envelope.from,
        envelope.from_name.map(str::to_owned),
        envelope.id.to_owned(),
        envelope.body.to_owned(),
    );
    // A closed stream drops its waiter; the supervisor still records the outcome.
    tokio::spawn(async move {
        execute_handler(
            &owned_messages,
            &Envelope {
                network: &network,
                scope: &scope,
                app: &app,
                from,
                from_name: from_name.as_deref(),
                id: &id,
                body: &body,
            },
            limit,
        )
        .await
    })
    .await
    .unwrap_or_else(|_| messages.refused(envelope, wire::BAD_REPLY))
}

async fn execute_handler(
    messages: &Arc<Messages>,
    envelope: &Envelope<'_>,
    limit: std::time::Duration,
) -> Answer {
    if !messages.handlers.has_handler(envelope.app) {
        return messages.refused(envelope, wire::NO_HANDLER);
    }
    let permits = match messages.reserve(envelope.from) {
        Ok(permits) => permits,
        Err(reason) => return messages.refused(envelope, reason),
    };
    let handlers = messages.handlers.clone();
    let (network, scope) = (envelope.network.to_owned(), envelope.scope.to_owned());
    let (app, from, from_name, id, body) = (
        envelope.app.to_owned(),
        envelope.from,
        envelope.from_name.map(str::to_owned),
        envelope.id.to_owned(),
        envelope.body.to_owned(),
    );
    let worker = tokio::task::spawn_blocking(move || {
        // A cancelled wait must not free slots while its blocking handler still runs.
        let _permits = permits;
        handlers.run(&Envelope {
            network: &network,
            scope: &scope,
            app: &app,
            from,
            from_name: from_name.as_deref(),
            id: &id,
            body: &body,
        })
    });
    match timeout(limit, worker).await {
        Ok(Ok(Ran::Reply { reply, exit })) => Answer::Reply { reply, exit },
        Ok(Ok(Ran::NoHandler)) => messages.refused(envelope, wire::NO_HANDLER),
        Ok(Ok(Ran::BadReply)) | Ok(Err(_)) => messages.refused(envelope, wire::BAD_REPLY),
        Ok(Ok(Ran::Timeout)) | Err(_) => messages.refused(envelope, wire::HANDLER_TIMEOUT),
    }
}

fn message_refusal(reason: &str) -> &'static str {
    match reason {
        wire::NO_HANDLER => "that app takes no messages on that computer",
        wire::BUSY => "that computer is busy; try again",
        wire::CLOCK => "the clocks on the two computers differ by more than 2 minutes",
        wire::REPLAY | wire::TOO_BIG | wire::NOT_TOGETHER => "that computer refused the message",
        wire::HANDLER_TIMEOUT => "that app's handler did not finish in time",
        wire::BAD_REPLY => "that app's handler gave an unusable reply",
        _ => UNANSWERED,
    }
}

async fn receive_file(
    connection: &Connection,
    gate: &Arc<Gate>,
    local: &Local,
    events: mpsc::Sender<Event>,
    stream: (&mut SendStream, &mut RecvStream),
    head: (String, String, u64),
    context: (Instant, Option<Arc<Together>>),
) -> Result<(), &'static str> {
    let (deadline, together) = context;
    let (send, recv) = stream;
    let (app, name, size) = head;
    let from = connection.remote_id();
    if !gate.serving(connection) {
        return gate.refuse(connection);
    }
    let reservation = timeout_at(deadline, {
        let gate = gate.clone();
        let clients = local.clients.clone();
        let deliveries = local.deliveries.clone();
        let network = together.is_some();
        let app = app.clone();
        let name = name.clone();
        tokio::task::spawn_blocking(move || {
            if !crate::delivery::installed(clients.as_deref(), &app) {
                return Err(wire::NO_FOLDER);
            }
            let folder =
                receive_file_folder(gate.admission.as_ref(), deliveries.as_ref(), network, &app)?;
            gate.reserve_delivery(from, &folder, &name, size)
        })
    })
    .await
    .map_err(|_| BAD_BODY)?
    .map_err(|_| BAD_BODY)?;
    let (dir, reservation) = match reservation {
        Ok(reservation) => reservation,
        Err(reason) => {
            return timeout(gate.limits.frame, refuse_file(send, reason))
                .await
                .map_err(|_| UNANSWERED)?;
        }
    };
    let event = timeout_at(deadline, events.reserve_owned())
        .await
        .map_err(|_| BAD_BODY)?
        .map_err(|_| UNANSWERED)?;
    if !gate.serving(connection) {
        return gate.refuse(connection);
    }
    let (sender, mut chunks) = mpsc::channel::<Vec<u8>>(2);
    let arrival = Event::Arrived {
        from,
        app,
        name: name.clone(),
        size,
    };
    let serving_gate = gate.clone();
    let connection = connection.clone();
    let worker = tokio::task::spawn_blocking(move || {
        let _reservation = reservation;
        let written = crate::delivery::write_open(&dir, &name, |file| {
            receive_file_body(
                file,
                &mut chunks,
                || serving_gate.serving(&connection),
                together.as_deref(),
            )
        });
        if written.is_ok() {
            event.send(arrival);
        }
        written
    });
    let written = finish_file(
        worker,
        feed_file(recv, sender, size, gate.limits.stall),
        deadline,
    )
    .await;
    timeout(gate.limits.frame, async {
        match written {
            Ok(()) => {
                frame::write(send, &Answer::Ok, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)
            }
            Err(BAD_BODY) => Err(BAD_BODY),
            Err(reason) => refuse_file(send, reason).await,
        }
    })
    .await
    .map_err(|_| UNANSWERED)?
}

fn receive_file_folder(
    admission: &dyn Admission,
    deliveries: Option<&Arc<std::sync::Mutex<crate::fleet_db::FleetDb>>>,
    network: bool,
    app: &str,
) -> Result<crate::fleet_db::DeliveryFolder, &'static str> {
    if network && deliveries.is_none() {
        return Err(wire::NO_FOLDER);
    }
    let folder = if let Some(deliveries) = deliveries {
        deliveries
            .lock()
            .ok()
            .and_then(|db| db.delivery_folder(app).ok().flatten())
    } else {
        admission.delivery_folder(app)
    };
    folder
        .filter(|folder| !(network && folder.personal_only))
        .ok_or(wire::NO_FOLDER)
}

fn receive_file_body(
    file: &mut std::fs::File,
    chunks: &mut mpsc::Receiver<Vec<u8>>,
    serving: impl FnOnce() -> bool,
    together: Option<&Together>,
) -> Result<(), &'static str> {
    use std::io::Write;
    loop {
        let bytes = chunks.blocking_recv().ok_or(BAD_BODY)?;
        if bytes.is_empty() {
            return if serving() && together.is_none_or(Together::allowed) {
                Ok(())
            } else {
                Err(BAD_BODY)
            };
        }
        file.write_all(&bytes).map_err(|_| wire::WRITE)?;
    }
}

async fn finish_file(
    mut worker: JoinHandle<Result<(), &'static str>>,
    feed: impl std::future::Future<Output = Result<(), &'static str>>,
    deadline: Instant,
) -> Result<(), &'static str> {
    tokio::select! {
        written = &mut worker => written.map_err(|_| UNANSWERED)?,
        fed = timeout_at(deadline, feed) => {
            let written = worker.await.map_err(|_| UNANSWERED)?;
            fed.map_err(|_| BAD_BODY)??;
            written
        }
    }
}

async fn feed_file<R: tokio::io::AsyncRead + Unpin>(
    recv: &mut R,
    sender: mpsc::Sender<Vec<u8>>,
    size: u64,
    stall: std::time::Duration,
) -> Result<(), &'static str> {
    use tokio::io::AsyncReadExt;
    let mut remaining = size;
    let mut buffer = vec![0; 64 * 1024];
    while remaining > 0 {
        let take = remaining.min(buffer.len() as u64) as usize;
        let count = timeout(stall, recv.read(&mut buffer[..take]))
            .await
            .map_err(|_| BAD_BODY)?
            .map_err(|_| BAD_BODY)?;
        if count == 0 {
            return Err(BAD_BODY);
        }
        remaining -= count as u64;
        sender
            .send(buffer[..count].to_vec())
            .await
            .map_err(|_| UNANSWERED)?;
    }
    if timeout(stall, recv.read(&mut [0]))
        .await
        .map_err(|_| BAD_BODY)?
        .map_err(|_| BAD_BODY)?
        != 0
    {
        return Err(BAD_BODY);
    }
    sender.send(Vec::new()).await.map_err(|_| UNANSWERED)?;
    Ok(())
}

async fn exchange_file<R, W, A>(
    file: &mut R,
    send: &mut W,
    recv: &mut A,
    size: u64,
    metadata: Option<&std::fs::File>,
    deadline: Instant,
    answer_wait: std::time::Duration,
) -> Result<(), &'static str>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
    A: tokio::io::AsyncRead + Unpin,
{
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let upload = async {
        let mut remaining = size;
        let mut buffer = vec![0; 64 * 1024];
        while remaining > 0 {
            let take = remaining.min(buffer.len() as u64) as usize;
            let count = file
                .read(&mut buffer[..take])
                .await
                .map_err(|_| "the file changed while it was sent")?;
            if count == 0 {
                return Err("the file changed while it was sent");
            }
            send.write_all(&buffer[..count])
                .await
                .map_err(|_| UNANSWERED)?;
            remaining -= count as u64;
        }
        if file
            .read(&mut [0])
            .await
            .map_err(|_| "the file changed while it was sent")?
            != 0
            || metadata.is_some_and(|file| file.metadata().map_or(true, |meta| meta.len() != size))
        {
            return Err("the file changed while it was sent");
        }
        send.shutdown().await.map_err(|_| UNANSWERED)
    };
    let upload = timeout_at(deadline, upload);
    let upload = async { upload.await.map_err(|_| UNANSWERED)? };
    let answer = frame::read::<Answer, _>(recv, CONTROL_CAP);
    tokio::pin!(upload, answer);
    let received = tokio::select! {
        biased;
        received = &mut answer => {
            match received.map_err(|_| UNANSWERED)? {
                Answer::Refused { reason } => return Err(file_refusal(&reason)),
                Answer::Ok => { upload.await?; return Ok(()); }
                _ => return Err(UNANSWERED),
            }
        }
        sent = &mut upload => {
            if let Err(error) = sent && error != UNANSWERED { return Err(error); }
            // A receiver refusing before the body stops its receive stream too.
            // Read its answer before turning that stop into a generic error.
            let received = timeout(answer_wait, answer).await.map_err(|_| UNANSWERED)?.map_err(|_| UNANSWERED)?;
            if sent.is_err() && !matches!(received, Answer::Refused { .. }) { return Err(UNANSWERED); }
            received
        }
    };
    match received {
        Answer::Ok => Ok(()),
        Answer::Refused { reason } => Err(file_refusal(&reason)),
        _ => Err(UNANSWERED),
    }
}

fn file_refusal(reason: &str) -> &'static str {
    match reason {
        wire::NOT_TOGETHER => "that computer refused the file",
        wire::NO_FOLDER => "that app takes no files on that computer",
        wire::EXISTS => "a file with that name is already there",
        wire::BUSY => "that computer is busy; try again",
        wire::FOLDER => "that app's folder on that computer is not usable",
        wire::WRITE => "that computer could not write the file",
        wire::FULL => "that app's folder on that computer is full",
        wire::SPACE => "that computer has no room for the file",
        _ => UNANSWERED,
    }
}

async fn refuse_file(send: &mut SendStream, reason: &str) -> Result<(), &'static str> {
    frame::write(
        send,
        &Answer::Refused {
            reason: reason.into(),
        },
        CONTROL_CAP,
    )
    .await?;
    send.finish().map_err(|_| UNANSWERED)
}

/// A member's newer record of the network, not checked yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewerNetwork {
    /// The one that began its epoch, when the asker's was an earlier one.
    pub recovery: Option<crate::fleet::FleetRecord>,
    pub record: crate::fleet::FleetRecord,
}

/// The answer to a member whose record of `network` has this version and epoch. An ask with no epoch
/// is from an older Radio.
fn newer_network(
    admission: &dyn Admission,
    network: &str,
    version: u64,
    epoch: Option<u64>,
) -> Answer {
    let Some(record) = admission
        .network_record()
        .filter(|record| record.body.id == network)
    else {
        return Answer::Ok;
    };
    let held = (record.body.epoch, record.body.version);
    if held <= (epoch.unwrap_or(held.0), version) {
        return Answer::Ok;
    }
    let missed =
        epoch.is_some_and(|epoch| epoch < held.0) && record.signer == crate::fleet::Signer::Founder;
    let recovery = missed
        .then(|| admission.recovery_record(held.0))
        .flatten()
        .map(Box::new);
    Answer::Network { record, recovery }
}

pub struct Peer {
    connection: Connection,
    gate: Arc<Gate>,
    _use: Option<Arc<Use>>,
}

impl Peer {
    pub fn id(&self) -> EndpointId {
        self.connection.remote_id()
    }

    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    pub async fn hello(&self, hello: &Hello) -> Result<Hello, &'static str> {
        match self
            .request(&Request::Hello {
                hello: hello.clone(),
            })
            .await?
        {
            Answer::Hello { hello }
                if wire::valid_hello(&hello)
                    && self
                        .gate
                        .admission
                        .fleet()
                        .is_some_and(|fleet| fleet == hello.fleet) =>
            {
                Ok(hello)
            }
            _ => Err(UNANSWERED),
        }
    }

    /// Whether the other computer's link is at this minor or a later one.
    pub(crate) async fn speaks(&self, minor: u32) -> Result<bool, &'static str> {
        Ok(self.minor().await? >= minor)
    }

    fn personal(&self) -> bool {
        self.gate.alpns.main == crate::endpoint::ALPN
    }

    /// The first link minor that takes over this link what a network's link takes since `since`: a
    /// shared room, or member cards.
    fn shared_since(&self, since: u32) -> u32 {
        if self.personal() {
            wire::PERSONAL_SHARED_ROOMS_SINCE
        } else {
            since
        }
    }

    /// Whether the other computer takes a room shared with a linked network over this link.
    pub(crate) async fn takes_shared_rooms(&self) -> Result<bool, &'static str> {
        self.speaks(self.shared_since(wire::SHARED_ROOMS_SINCE))
            .await
    }

    /// The other computer's link minor. Asking tells it nothing about this computer but the link's
    /// version: the name, build and processor are made up.
    async fn minor(&self) -> Result<u32, &'static str> {
        let (sha, arch) = made_up_build();
        let hello = Hello {
            protocol: Protocol {
                major: LINK_MAJOR,
                minor: LINK_MINOR,
            },
            fleet: self.gate.admission.fleet().ok_or(UNANSWERED)?,
            sha,
            arch,
            name: "member".into(),
        };
        Ok(self.hello(&hello).await?.protocol.minor)
    }

    pub async fn send_file(
        &self,
        app: &str,
        name: &str,
        file: std::fs::File,
        size: u64,
    ) -> Result<(), &'static str> {
        if !wire::file_name(name) {
            return Err("not a file name");
        }
        if size > wire::FILE_CAP {
            return Err("the file is larger than 64 MiB");
        }
        let deadline = Instant::now() + self.gate.limits.file;
        let (mut send, mut recv) = timeout_at(deadline, async {
            let (mut send, recv) = self.connection.open_bi().await.map_err(|_| UNANSWERED)?;
            frame::write(
                &mut send,
                &Request::File {
                    to: self.id().to_string(),
                    app: app.into(),
                    name: name.into(),
                    size,
                },
                CONTROL_CAP,
            )
            .await
            .map_err(|_| UNANSWERED)?;
            Ok::<_, &'static str>((send, recv))
        })
        .await
        .map_err(|_| UNANSWERED)??;
        let metadata = file
            .try_clone()
            .map_err(|_| "the file could not be opened")?;
        let mut file = tokio::fs::File::from_std(file);
        let result = exchange_file(
            &mut file,
            &mut send,
            &mut recv,
            size,
            Some(&metadata),
            deadline,
            self.gate.limits.frame,
        )
        .await;
        if result.is_err() {
            let _ = recv.stop(BAD_FRAME.into());
            let _ = send.reset(BAD_FRAME.into());
        }
        result
    }

    /// Sends one push. A computer whose link is older than [`wire::STATUS_KEYS_SINCE`] would refuse
    /// one that says which computer set a status line, so it is sent the lines without, and one older
    /// than [`wire::QUOTES_SINCE`] is sent its messages without what they quote. One older than
    /// [`wire::SHARED_ROOMS_SINCE`], or on the personal link [`wire::PERSONAL_SHARED_ROOMS_SINCE`], is
    /// sent nothing of a shared room, which counts as a refusal of that room alone.
    pub async fn send_room_push(
        &self,
        push: &wire::RoomPush,
    ) -> Result<crate::room::Cached, &'static str> {
        let mut push = push.clone();
        if push.shared.is_some()
            || push.status.iter().any(|line| line.set_by_key.is_some())
            || push.messages.iter().any(|message| message.quote.is_some())
        {
            let minor = self.minor().await?;
            if push.shared.is_some() && minor < self.shared_since(wire::SHARED_ROOMS_SINCE) {
                return Err(wire::BAD_POST);
            }
            if minor < wire::STATUS_KEYS_SINCE {
                for line in &mut push.status {
                    line.set_by_key = None;
                }
            }
            if minor < wire::QUOTES_SINCE {
                for message in &mut push.messages {
                    message.quote = None;
                }
            }
        }
        room_push_answer(self.request(&Request::RoomPush { push }).await?)
    }

    /// Sends a message a hide stood in for, without its quote to a computer that would refuse one. On the
    /// personal link this, a check, a secret and moderation records go to no computer whose link is older
    /// than [`wire::PERSONAL_SHARED_SECRETS_SINCE`].
    pub async fn send_lifted(&self, message: &wire::LiftedMessage) -> Result<(), &'static str> {
        self.hears_of_shared().await?;
        let mut message = message.clone();
        if message.quote.is_some() && !self.speaks(wire::QUOTES_SINCE).await? {
            message.quote = None;
        }
        match self.request(&Request::Lifted { message }).await? {
            Answer::Ok => Ok(()),
            other => room_refusal(other),
        }
    }

    pub async fn send_room_check(
        &self,
        check: &wire::RoomCheck,
    ) -> Result<wire::Proof, &'static str> {
        self.hears_of_shared().await?;
        room_check_answer(
            self.request(&Request::RoomCheck {
                check: check.clone(),
            })
            .await?,
        )
    }

    pub async fn send_room_secret(&self, secret: &wire::RoomSecret) -> Result<(), &'static str> {
        self.hears_of_shared().await?;
        match self
            .request(&Request::RoomSecret {
                secret: secret.clone(),
            })
            .await?
        {
            Answer::Ok => Ok(()),
            other => room_refusal(other),
        }
    }

    /// Hands over at most [`wire::SHARED_RECORDS_MAX`] records of a shared room. A computer whose link is
    /// older than [`wire::SHARED_MODERATION_SINCE`], or on the personal link
    /// [`wire::PERSONAL_SHARED_SECRETS_SINCE`], is sent none, which counts as not kept, and so do the
    /// mutes left out for one older than [`wire::LINKED_MUTES_SINCE`].
    pub async fn send_shared_moderation(
        &self,
        moderation: &wire::SharedModeration,
    ) -> Result<(), &'static str> {
        let since = match self.personal() {
            true => wire::PERSONAL_SHARED_SECRETS_SINCE,
            false => wire::SHARED_MODERATION_SINCE,
        };
        let minor = self.minor().await?;
        if minor < since {
            return Err(wire::NOT_KEPT);
        }
        let mut moderation = moderation.clone();
        let all = moderation.records.len();
        if minor < wire::LINKED_MUTES_SINCE {
            moderation.records.retain(|record| !is_linked_mute(record));
        }
        let whole = moderation.records.len() == all;
        if !whole && moderation.records.is_empty() && moderation.undone.is_empty() {
            return Err(wire::NOT_KEPT);
        }
        match self
            .request(&Request::SharedModeration { moderation })
            .await?
        {
            Answer::Ok => whole.then_some(()).ok_or(wire::NOT_KEPT),
            other => room_refusal(other),
        }
    }

    /// Sends a post to its room's home, without its quote to one that would refuse it: the room then
    /// keeps only the message that says there was one.
    pub async fn send_room_post(&self, post: &wire::RoomPost) -> Result<u64, &'static str> {
        let mut post = post.clone();
        if post.quote.is_some() && !self.speaks(wire::QUOTES_SINCE).await? {
            post.quote = None;
        }
        room_post_answer(self.request(&Request::Room { post }).await?)
    }

    pub async fn send_room_status(
        &self,
        edit: &wire::RoomStatusEdit,
    ) -> Result<Option<u64>, &'static str> {
        room_status_answer(
            self.request(&Request::RoomStatus { edit: edit.clone() })
                .await?,
        )
    }

    pub async fn send_app(&self, app: &str, body: &str) -> Result<Reply, &'static str> {
        let mut random = [0; 16];
        getrandom::fill(&mut random).map_err(|_| UNANSWERED)?;
        let request = Request::App {
            to: self.id().to_string(),
            app: app.into(),
            body: body.into(),
            id: random.iter().map(|byte| format!("{byte:02x}")).collect(),
            sent: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| UNANSWERED)?
                .as_millis()
                .try_into()
                .map_err(|_| UNANSWERED)?,
        };
        match self.request(&request).await? {
            Answer::Reply { reply, exit } if valid_reply(&reply) => Ok(Reply { reply, exit }),
            Answer::Refused { reason } => Err(message_refusal(&reason)),
            _ => Err(UNANSWERED),
        }
    }

    pub async fn send_record(&self, record: &SignedRecord) -> Result<(), &'static str> {
        match self
            .request(&Request::Record {
                record: record.clone(),
            })
            .await?
        {
            Answer::Ok => Ok(()),
            _ => Err(UNANSWERED),
        }
    }

    pub async fn send_computer(&self, record: &ComputerRecord) -> Result<(), &'static str> {
        match self
            .request(&Request::Computer {
                record: record.clone(),
            })
            .await?
        {
            Answer::Ok => Ok(()),
            _ => Err(UNANSWERED),
        }
    }

    pub async fn send_network(
        &self,
        record: &crate::fleet::FleetRecord,
    ) -> Result<(), &'static str> {
        match self
            .request(&Request::Network {
                record: record.clone(),
            })
            .await?
        {
            Answer::Ok => Ok(()),
            _ => Err(UNANSWERED),
        }
    }

    /// Hands over a network record. A member that missed the `recovery` it follows takes no record
    /// after that one, so one that doesn't take this is handed the recovery first.
    pub(crate) async fn send_network_after(
        &self,
        record: &crate::fleet::FleetRecord,
        recovery: Option<&crate::fleet::FleetRecord>,
    ) -> Result<(), &'static str> {
        let sent = self.send_network(record).await;
        let (Err(_), Some(recovery)) = (sent, recovery) else {
            return sent;
        };
        self.send_network(recovery).await?;
        self.send_network(record).await
    }

    /// Asks for the network record when it is newer than the one of this `epoch` and `version`:
    /// `None` when that one is current. A computer with an older Radio compares the version alone.
    pub async fn ask_network_version(
        &self,
        network: &str,
        epoch: u64,
        version: u64,
    ) -> Result<Option<NewerNetwork>, &'static str> {
        let epoch = self.speaks(wire::EPOCHS_SINCE).await?.then_some(epoch);
        match self
            .request(&Request::NetworkVersion {
                network: network.into(),
                version,
                epoch,
            })
            .await?
        {
            Answer::Network { record, recovery } => Ok(Some(NewerNetwork {
                recovery: recovery.map(|recovery| *recovery),
                record,
            })),
            Answer::Ok => Ok(None),
            Answer::Refused { reason } if reason == wire::BUSY => Err(wire::BUSY),
            _ => Err(UNANSWERED),
        }
    }

    /// The buckets where the other computer holds something else than `digest` says.
    pub async fn ask_catch_up(
        &self,
        digest: &crate::catch_up::Digest,
    ) -> Result<Vec<crate::catch_up::Differing>, &'static str> {
        match self
            .exchange(
                &Request::CatchUp {
                    digest: Box::new(digest.clone()),
                },
                RECORD_CAP,
            )
            .await?
        {
            Answer::CatchUp { differing } if crate::catch_up::valid_differing(&differing) => {
                Ok(differing)
            }
            other => Err(catch_up_refusal(other)),
        }
    }

    /// The other computer's entries in `buckets` after the key `after`, a page at a time.
    pub async fn catch_up_entries(
        &self,
        buckets: &[u8],
        after: Option<String>,
    ) -> Result<Vec<crate::catch_up::Entry>, &'static str> {
        match self
            .exchange(
                &Request::CatchUpEntries {
                    buckets: buckets.to_vec(),
                    after: after.clone(),
                },
                RECORD_CAP,
            )
            .await?
        {
            Answer::CatchUpEntries { entries }
                if crate::catch_up::valid_page(&entries, buckets, after.as_deref()) =>
            {
                Ok(entries)
            }
            other => Err(catch_up_refusal(other)),
        }
    }

    /// The signed records asked for, and no others. They are not checked yet.
    pub async fn catch_up_records(
        &self,
        wanted: &[crate::catch_up::Wanted],
    ) -> Result<crate::catch_up::Reply, &'static str> {
        match self
            .exchange(
                &Request::CatchUpRecords {
                    wanted: wanted.to_vec(),
                },
                RECORD_CAP,
            )
            .await?
        {
            Answer::CatchUpRecords { reply } => Ok(reply.only(wanted)),
            other => Err(catch_up_refusal(other)),
        }
    }

    pub async fn send_work_together(
        &self,
        record: &crate::work_together::WorkTogetherRecord,
    ) -> Result<(), &'static str> {
        match self
            .request(&Request::WorkTogether {
                record: record.clone(),
            })
            .await?
        {
            Answer::Ok => Ok(()),
            _ => Err(UNANSWERED),
        }
    }

    /// Hands over one moderation record: `NOT_KEPT` when the other computer refused it, or when its link is
    /// older than [`wire::LINKED_MUTES_SINCE`] and it could not read one of these.
    pub async fn send_moderation(
        &self,
        record: &crate::moderation::ModerationRecord,
    ) -> Result<(), &'static str> {
        if is_linked_mute(record) && !self.speaks(wire::LINKED_MUTES_SINCE).await? {
            return Err(wire::NOT_KEPT);
        }
        let record = record.clone();
        self.kept(&Request::Moderation { record }).await
    }

    /// The moderation records the other computer kept after place `after`. They are not checked yet.
    pub async fn moderation_after(
        &self,
        after: u64,
    ) -> Result<crate::moderation::Page, &'static str> {
        let linked_mutes = self.speaks(wire::LINKED_MUTES_SINCE).await?;
        match self
            .exchange(
                &Request::ModerationAfter {
                    after,
                    linked_mutes,
                },
                RECORD_CAP,
            )
            .await?
        {
            Answer::Moderation { page } if page.valid() => Ok(page),
            other => Err(catch_up_refusal(other)),
        }
    }

    /// Hands over one signed name or vouch: `NOT_KEPT` when the other computer refused it. Ask
    /// `speaks` first, as `participant_link` does: an older computer is sent none.
    pub async fn send_participant(
        &self,
        record: &crate::participant::Record,
    ) -> Result<(), &'static str> {
        match self
            .request(&Request::Participant {
                record: record.clone(),
            })
            .await?
        {
            Answer::Ok => Ok(()),
            Answer::Refused { reason } if reason == wire::NOT_KEPT => Err(wire::NOT_KEPT),
            other => Err(catch_up_refusal(other)),
        }
    }

    /// The names and vouches the other computer took after place `after`. They are not checked yet.
    pub async fn participants_after(
        &self,
        after: u64,
    ) -> Result<crate::participant::Page, &'static str> {
        match self
            .exchange(&Request::ParticipantsAfter { after }, RECORD_CAP)
            .await?
        {
            Answer::Participants { page } if page.valid() => Ok(page),
            other => Err(catch_up_refusal(other)),
        }
    }

    /// Hands this network's founder an ask to link with another: `NOT_KEPT` when it doesn't wait
    /// there now.
    pub async fn send_link_ask(&self, ask: &crate::link_ask::LinkAsk) -> Result<(), &'static str> {
        let ask = Box::new(ask.clone());
        self.kept(&Request::LinkAsk { ask }).await
    }

    /// Takes back what this computer asked for the network with the id `network`.
    pub async fn send_link_ask_back(&self, network: &str) -> Result<(), &'static str> {
        let network = network.to_owned();
        self.kept(&Request::LinkAskBack { network }).await
    }

    /// Hands over a copy of a linked network's record: `NOT_KEPT` when the other computer refused it.
    pub async fn send_linked(
        &self,
        copy: &crate::link_ask::LinkedCopy,
    ) -> Result<(), &'static str> {
        let copy = Box::new(copy.clone());
        self.kept(&Request::LinkedCopy { copy }).await
    }

    /// Asks how the other computer's copy for `entry` compares with this one's.
    pub async fn ask_linked(
        &self,
        entry: &str,
        place: Option<crate::link_ask::Place>,
    ) -> Result<crate::linked_link::Held, &'static str> {
        use crate::linked_link::Held;
        let entry = entry.to_owned();
        match self.request(&Request::Linked { entry, place }).await? {
            Answer::LinkedCopy { copy } => Ok(Held::Newer(copy)),
            Answer::LinkedOlder {} => Ok(Held::Older),
            Answer::Ok => Ok(Held::Same),
            other => Err(catch_up_refusal(other)),
        }
    }

    /// Has the other computer sign that `keys`, at most `CARDS_MAX`, are members of this network. The
    /// cards are for some of those keys alone, and by that computer; they are not checked further.
    pub async fn member_cards_for(
        &self,
        keys: &[String],
    ) -> Result<Vec<crate::member_card::MemberCard>, &'static str> {
        self.takes_cards().await?;
        let request = Request::MemberCardsFor {
            keys: keys.to_vec(),
        };
        match self.request(&request).await? {
            Answer::MemberCards { cards }
                if crate::linked_link::answers(&cards, &self.id(), keys) =>
            {
                Ok(cards)
            }
            other => Err(catch_up_refusal(other)),
        }
    }

    /// Hands over at most `CARDS_MAX` cards of a linked network's members: `NOT_KEPT` when the other
    /// computer refused some.
    pub async fn send_member_cards(
        &self,
        cards: &[crate::member_card::MemberCard],
    ) -> Result<(), &'static str> {
        self.takes_cards().await?;
        let cards = cards.to_vec();
        self.kept(&Request::MemberCards { cards }).await
    }

    /// Hands over at most `NAMES_MAX` names and vouches of a linked network's members: `NOT_KEPT` when the
    /// other computer refused some. An older one is sent none: ask `Peer::speaks` first.
    pub async fn send_linked_names(
        &self,
        records: &[crate::participant::Record],
    ) -> Result<(), &'static str> {
        let records = records.to_vec();
        self.kept(&Request::LinkedNames { records }).await
    }

    /// Refuses to ask on the personal link what the other computer's Radio would reset there: of a room
    /// shared with a linked network, an older one takes only the messages.
    async fn hears_of_shared(&self) -> Result<(), &'static str> {
        if !self.personal() || self.speaks(wire::PERSONAL_SHARED_SECRETS_SINCE).await? {
            return Ok(());
        }
        Err(OLDER)
    }

    /// An older computer is sent nothing about cards.
    async fn takes_cards(&self) -> Result<(), &'static str> {
        self.speaks(self.shared_since(wire::MEMBER_CARDS_SINCE))
            .await?
            .then_some(())
            .ok_or(OLDER)
    }

    async fn kept(&self, request: &Request) -> Result<(), &'static str> {
        match self.request(request).await? {
            Answer::Ok => Ok(()),
            Answer::Refused { reason } if reason == wire::NOT_KEPT => Err(wire::NOT_KEPT),
            other => Err(catch_up_refusal(other)),
        }
    }

    pub async fn fetch(&self, key: &EndpointId) -> Result<ComputerRecord, &'static str> {
        match self
            .request(&Request::Fetch {
                key: key.to_string(),
            })
            .await?
        {
            Answer::Computer { record }
                if record.body.key == key.to_string() && record.verify().is_ok() =>
            {
                Ok(record)
            }
            Answer::Refused { .. } => Err("no such record"),
            _ => Err(UNANSWERED),
        }
    }

    async fn request(&self, request: &Request) -> Result<Answer, &'static str> {
        self.exchange(request, CONTROL_CAP).await
    }

    /// Sends one request and reads its answer, of at most `cap` bytes.
    async fn exchange(&self, request: &Request, cap: usize) -> Result<Answer, &'static str> {
        let wait = request_wait(request, &self.gate.limits);
        timeout(wait, async {
            let (mut send, mut recv) = self.connection.open_bi().await.map_err(|_| UNANSWERED)?;
            let result = async {
                frame::write(&mut send, request, CONTROL_CAP).await?;
                send.finish().map_err(|_| UNANSWERED)?;
                frame::read(&mut recv, cap).await
            }
            .await;
            if result.is_err() {
                let _ = recv.stop(BAD_FRAME.into());
                let _ = send.reset(BAD_FRAME.into());
            }
            result
        })
        .await
        .map_err(|_| UNANSWERED)?
        .map_err(|_| UNANSWERED)
    }
}

/// Whether an older computer would refuse whatever has this record in it.
fn is_linked_mute(record: &crate::moderation::ModerationRecord) -> bool {
    matches!(record.body.act, crate::moderation::Act::MuteLinked { .. })
}

/// The build and processor a hello names on a network's link.
fn made_up_build() -> (String, String) {
    ("0".repeat(64), "any".into())
}

/// Whether a request about a room's secret, its hides or its mutes is reset on this link: on the personal
/// link of a shared computer, which holds no room shared with a linked network.
fn unheard(reach: &Reach, local: &Local) -> bool {
    matches!(reach, Reach::Personal(_)) && local.rooms_only
}

/// How long one request may take, the same on the serving and the asking side.
fn request_wait(request: &Request, limits: &Limits) -> std::time::Duration {
    match request {
        Request::App { .. } => limits.frame + limits.handler + limits.frame,
        Request::Room { .. }
        | Request::RoomStatus { .. }
        | Request::RoomPush { .. }
        | Request::RoomSecret { .. }
        | Request::SharedModeration { .. }
        | Request::RoomCheck { .. }
        | Request::Lifted { .. }
        | Request::CatchUp { .. }
        | Request::CatchUpEntries { .. }
        | Request::CatchUpRecords { .. }
        | Request::ModerationAfter { .. }
        | Request::ParticipantsAfter { .. } => limits.frame * 3,
        _ => limits.frame,
    }
}

fn catch_up_refusal(answer: Answer) -> &'static str {
    match answer {
        Answer::Refused { reason } if reason == wire::BUSY => wire::BUSY,
        _ => UNANSWERED,
    }
}

fn room_check_answer(answer: Answer) -> Result<wire::Proof, &'static str> {
    match answer {
        Answer::RoomCheck { proof } if wire::hex64(&proof.0) => Ok(proof),
        Answer::RoomCheck { .. } => Err(UNANSWERED),
        other => room_refusal(other),
    }
}

fn room_post_answer(answer: Answer) -> Result<u64, &'static str> {
    match answer {
        Answer::Posted { seq } => Ok(seq),
        other => room_refusal(other),
    }
}

fn room_status_answer(answer: Answer) -> Result<Option<u64>, &'static str> {
    match answer {
        Answer::Posted { seq } => Ok(Some(seq)),
        Answer::Ok => Ok(None),
        other => room_refusal(other),
    }
}

/// The refusal for a member's room write whose times the home will not take: the attempt
/// time within two minutes of this clock, and a sent time no more than two minutes ahead
/// or 25 hours behind.
fn room_clock(sent: u64, at: u64) -> Option<&'static str> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64;
    if at.abs_diff(now) > 120_000 {
        Some(wire::CLOCK)
    } else if sent.saturating_sub(now) > 120_000 || now.saturating_sub(sent) > 25 * 60 * 60 * 1000 {
        Some(wire::TOO_OLD)
    } else {
        None
    }
}

fn room_push_answer(answer: Answer) -> Result<crate::room::Cached, &'static str> {
    match answer {
        Answer::Cached {
            through,
            participants,
        } => Ok(crate::room::Cached {
            through,
            participants,
        }),
        other => room_refusal(other),
    }
}

fn room_refusal<T>(answer: Answer) -> Result<T, &'static str> {
    match answer {
        Answer::Refused { reason } => Err(match reason.as_str() {
            wire::NO_ROOM => wire::NO_ROOM,
            wire::ROOM_HELD => wire::ROOM_HELD,
            wire::BAD_POST => wire::BAD_POST,
            wire::ROOM_STORE => wire::ROOM_STORE,
            wire::NOT_KEPT => wire::NOT_KEPT,
            wire::TOO_OLD => wire::TOO_OLD,
            wire::CLOCK => wire::CLOCK,
            wire::NO_HANDLER => wire::NO_HANDLER,
            wire::REPLAY => wire::REPLAY,
            wire::TOO_BIG => wire::TOO_BIG,
            wire::HANDLER_TIMEOUT => wire::HANDLER_TIMEOUT,
            wire::BAD_REPLY => wire::BAD_REPLY,
            wire::NOT_TOGETHER => wire::NOT_TOGETHER,
            wire::NO_FOLDER => wire::NO_FOLDER,
            wire::EXISTS => wire::EXISTS,
            wire::BUSY => wire::BUSY,
            wire::FOLDER => wire::FOLDER,
            wire::WRITE => wire::WRITE,
            wire::FULL => wire::FULL,
            wire::SPACE => wire::SPACE,
            _ => wire::BAD_REPLY,
        }),
        _ => Err(wire::BAD_REPLY),
    }
}

#[cfg(test)]
mod notice_tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn dial_refuses_a_computer_removed_during_handshake() {
        removed_during_handshake(false).await;
    }

    #[tokio::test]
    async fn peer_refuses_a_computer_removed_during_handshake() {
        removed_during_handshake(true).await;
    }

    async fn removed_during_handshake(kept: bool) {
        struct Removing(std::sync::atomic::AtomicUsize);
        impl Admission for Removing {
            fn standing(&self, _: &EndpointId) -> Standing {
                if self
                    .0
                    .try_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                        left.checked_sub(1)
                    })
                    .is_ok()
                {
                    Standing::Accepted
                } else {
                    Standing::Refused
                }
            }
            fn refusal(&self, _: &EndpointId) -> Vec<u8> {
                b"notice".to_vec()
            }
            fn join_open(&self) -> bool {
                false
            }
            fn fleet(&self) -> Option<String> {
                None
            }
        }
        let server = endpoint::bind(
            SecretKey::generate(),
            &["127.0.0.1:0".parse().unwrap()],
            Arc::new(Gate::new(
                Arc::new(Book(Standing::Accepted, vec![])),
                Limits::default(),
            )),
        )
        .await
        .unwrap();
        // The peer path checks twice more before dialing. Refuse from the handshake on.
        let admission = Arc::new(Removing(std::sync::atomic::AtomicUsize::new(if kept {
            4
        } else {
            2
        })));
        let link = Link::bind(
            SecretKey::generate(),
            &["127.0.0.1:0".parse().unwrap()],
            admission,
            Limits::default(),
            Local {
                rooms: None,
                room_cache: None,
                rooms_only: false,
                shared: Arc::default(),
                deliveries: None,
                name: "maple".into(),
                sha: "a".repeat(64),
                clients: None,
            },
            Arc::new(crate::handler::NoHandlers),
        )
        .await
        .unwrap();
        let (incoming, result) = timeout(Duration::from_secs(5), async {
            tokio::join!(
                async { server.accept().await.unwrap().await.unwrap() },
                async {
                    if kept {
                        link.peer(server.id(), &server.bound_sockets()).await
                    } else {
                        link.dial(server.id(), &server.bound_sockets()).await
                    }
                }
            )
        })
        .await
        .unwrap();
        let no_stream = matches!(
            timeout(Duration::from_secs(1), incoming.accept_bi()).await,
            Ok(Err(_))
        );
        let refused = match incoming.close_reason() {
            Some(iroh::endpoint::ConnectionError::ApplicationClosed(close)) => {
                close.error_code == REFUSED.into() && close.reason.as_ref() == b"notice"
            }
            _ => false,
        };
        let error = result.err();
        link.close().await;
        server.close().await;
        assert_eq!(error, Some("the computer is not let in"));
        assert!(
            no_stream,
            "the removed computer received a stream or stayed open"
        );
        assert!(refused, "the close did not carry the removal");
    }

    struct Book(Standing, Vec<SocketAddr>);

    impl Admission for Book {
        fn standing(&self, _: &EndpointId) -> Standing {
            self.0
        }
        fn refusal(&self, _: &EndpointId) -> Vec<u8> {
            if self.0 == Standing::Refused {
                b"notice".to_vec()
            } else {
                Vec::new()
            }
        }
        fn addrs(&self, _: &EndpointId) -> Vec<SocketAddr> {
            self.1.clone()
        }
        fn join_open(&self) -> bool {
            false
        }
        fn fleet(&self) -> Option<String> {
            None
        }
    }

    #[tokio::test]
    async fn cloned_links_tell_at_most_eight_removed_computers_at_once() {
        let limits = Limits {
            per_key: 16,
            frame: Duration::from_secs(30),
            ..Limits::default()
        };
        let server = endpoint::bind(
            SecretKey::generate(),
            &["127.0.0.1:0".parse().unwrap()],
            Arc::new(Gate::new(
                Arc::new(Book(Standing::Accepted, vec![])),
                limits.clone(),
            )),
        )
        .await
        .unwrap();
        let key = server.id();
        let link = Link::bind(
            SecretKey::generate(),
            &["127.0.0.1:0".parse().unwrap()],
            Arc::new(Book(Standing::Refused, server.bound_sockets())),
            limits,
            Local {
                rooms: None,
                room_cache: None,
                rooms_only: false,
                shared: Arc::default(),
                deliveries: None,
                name: "maple".into(),
                sha: "a".repeat(64),
                clients: None,
            },
            Arc::new(crate::handler::NoHandlers),
        )
        .await
        .unwrap();
        let (sender, mut held) = mpsc::channel(16);
        let accepting = server.clone();
        let accept = tokio::spawn(async move {
            while let Some(incoming) = accepting.accept().await {
                let connection = incoming.await.unwrap();
                let (send, mut recv) = connection.accept_bi().await.unwrap();
                let request: Request = frame::read(&mut recv, CONTROL_CAP).await.unwrap();
                assert!(matches!(request, Request::Heartbeat {}));
                if sender.send((connection, send, recv)).await.is_err() {
                    break;
                }
            }
        });
        let mut notices = JoinSet::new();
        for _ in 0..9 {
            let link = link.clone();
            notices.spawn(async move { link.tell_removed(key).await });
        }
        let mut waiting = Vec::new();
        for _ in 0..8 {
            waiting.push(
                timeout(Duration::from_secs(5), held.recv())
                    .await
                    .unwrap()
                    .unwrap(),
            );
        }
        assert!(
            timeout(Duration::from_millis(500), held.recv())
                .await
                .is_err()
        );
        notices.abort_all();
        accept.abort();
        drop(waiting);
        link.close().await;
        server.close().await;
    }
}

#[cfg(test)]
mod file_tests {
    use super::*;

    #[test]
    fn a_network_file_without_a_personal_store_has_no_folder() {
        struct FolderAdmission(crate::fleet_db::DeliveryFolder);
        impl Admission for FolderAdmission {
            fn standing(&self, _: &EndpointId) -> Standing {
                Standing::Accepted
            }
            fn join_open(&self) -> bool {
                false
            }
            fn fleet(&self) -> Option<String> {
                Some("a".repeat(64))
            }
            fn delivery_folder(&self, app: &str) -> Option<crate::fleet_db::DeliveryFolder> {
                assert_eq!(app, "notes");
                Some(self.0.clone())
            }
        }
        let mut admission = FolderAdmission(crate::fleet_db::DeliveryFolder {
            path: "network-folder".into(),
            dev: 1,
            ino: 2,
            personal_only: false,
        });
        assert_eq!(
            receive_file_folder(&admission, None, false, "notes"),
            Ok(admission.0.clone())
        );
        assert_eq!(
            receive_file_folder(&admission, None, true, "notes"),
            Err(wire::NO_FOLDER)
        );
        // The person's own computers are not held to the choice.
        admission.0.personal_only = true;
        assert_eq!(
            receive_file_folder(&admission, None, false, "notes"),
            Ok(admission.0.clone())
        );
    }

    #[test]
    fn a_network_file_rechecks_scope_and_agreement_before_landing() {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        for scope_changes in [None, Some(false), Some(true)] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target")
                .join(format!(
                    "radio-file-recheck-{}",
                    SecretKey::generate().public()
                ));
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .unwrap();
            let metadata = std::fs::metadata(&path).unwrap();
            let folder = crate::fleet_db::DeliveryFolder {
                path: path.clone(),
                dev: metadata.dev(),
                ino: metadata.ino(),
                personal_only: false,
            };
            let together = Together::new("a".repeat(64), true);
            together.on.store(true, Ordering::Release);
            assert!(together.allowed());
            let (sender, mut chunks) = mpsc::channel(2);
            sender.blocking_send(b"hello".to_vec()).unwrap();
            sender.blocking_send(Vec::new()).unwrap();
            let result = crate::delivery::write(&folder, "letter", |file| {
                receive_file_body(
                    file,
                    &mut chunks,
                    || {
                        match scope_changes {
                            Some(true) => together.set_internal(false),
                            Some(false) => together.on.store(false, Ordering::Release),
                            None => {}
                        }
                        true
                    },
                    Some(&together),
                )
            });
            let entries = std::fs::read_dir(&path).unwrap().count();
            std::fs::remove_dir_all(&path).unwrap();
            if scope_changes.is_some() {
                assert_eq!(result, Err(BAD_BODY));
                assert_eq!(entries, 0);
            } else {
                assert_eq!(result, Ok(()));
                assert_eq!(entries, 1);
            }
        }
    }

    #[tokio::test]
    async fn only_an_exact_body_completes_the_writer() {
        for (bytes, size, expected) in [
            (b"abc".as_slice(), 3, Ok(())),
            (b"ab".as_slice(), 3, Err(BAD_BODY)),
            (b"abcd".as_slice(), 3, Err(BAD_BODY)),
            (b"".as_slice(), 0, Ok(())),
        ] {
            let (sender, mut receiver) = mpsc::channel(4);
            assert_eq!(
                feed_file(
                    &mut &bytes[..],
                    sender,
                    size,
                    std::time::Duration::from_secs(30)
                )
                .await,
                expected
            );
            let mut chunks = Vec::new();
            while let Some(chunk) = receiver.recv().await {
                chunks.push(chunk);
            }
            assert_eq!(chunks.last().is_some_and(Vec::is_empty), expected.is_ok());
        }
    }

    #[tokio::test]
    async fn a_large_upload_observes_refusal_without_body_consumption() {
        use tokio::io::{AsyncWriteExt, duplex};
        let (mut send, _unread_body) = duplex(1);
        let (mut answer, mut recv) = duplex(128);
        frame::write(
            &mut answer,
            &Answer::Refused {
                reason: wire::BUSY.into(),
            },
            CONTROL_CAP,
        )
        .await
        .unwrap();
        answer.shutdown().await.unwrap();
        let mut file = &vec![0u8; 1024 * 1024][..];
        assert_eq!(
            timeout(
                std::time::Duration::from_millis(100),
                exchange_file(
                    &mut file,
                    &mut send,
                    &mut recv,
                    1024 * 1024,
                    None,
                    Instant::now() + std::time::Duration::from_secs(5),
                    std::time::Duration::from_secs(5)
                )
            )
            .await,
            Ok(Err("that computer is busy; try again"))
        );
    }

    #[tokio::test]
    async fn an_invalid_file_answer_is_unanswered() {
        let mut answer = &b"\0\0\0\x01?"[..];
        assert_eq!(
            exchange_file(
                &mut &b"abc"[..],
                &mut tokio::io::sink(),
                &mut answer,
                3,
                None,
                Instant::now() + std::time::Duration::from_secs(1),
                std::time::Duration::from_secs(1),
            )
            .await,
            Err("the computer did not answer")
        );
    }

    #[tokio::test]
    async fn an_answer_eof_during_upload_is_unanswered() {
        let (mut send, _unread_body) = tokio::io::duplex(1);
        assert_eq!(
            exchange_file(
                &mut &b"abc"[..],
                &mut send,
                &mut tokio::io::empty(),
                3,
                None,
                Instant::now() + std::time::Duration::from_secs(1),
                std::time::Duration::from_secs(1),
            )
            .await,
            Err("the computer did not answer")
        );
    }

    #[tokio::test]
    async fn an_answer_eof_after_the_upload_is_unanswered() {
        let (answer, mut recv) = tokio::io::duplex(64);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            drop(answer);
        });
        assert_eq!(
            exchange_file(
                &mut &b"abc"[..],
                &mut tokio::io::sink(),
                &mut recv,
                3,
                None,
                Instant::now() + std::time::Duration::from_secs(1),
                std::time::Duration::from_secs(1),
            )
            .await,
            Err("the computer did not answer")
        );
    }

    #[tokio::test]
    async fn an_invalid_answer_after_the_upload_is_unanswered() {
        use tokio::io::AsyncWriteExt;
        let (mut answer, mut recv) = tokio::io::duplex(64);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            answer.write_all(b"\0\0\0\x01?").await.unwrap();
            drop(answer);
        });
        assert_eq!(
            exchange_file(
                &mut &b"abc"[..],
                &mut tokio::io::sink(),
                &mut recv,
                3,
                None,
                Instant::now() + std::time::Duration::from_secs(1),
                std::time::Duration::from_secs(1),
            )
            .await,
            Err("the computer did not answer")
        );
    }

    #[tokio::test]
    async fn a_short_source_reports_it_changed() {
        use tokio::io::duplex;
        let (mut send, _body) = duplex(128);
        let (_answer, mut recv) = duplex(128);
        assert_eq!(
            exchange_file(
                &mut &b"ab"[..],
                &mut send,
                &mut recv,
                3,
                None,
                Instant::now() + std::time::Duration::from_secs(5),
                std::time::Duration::from_secs(5)
            )
            .await,
            Err("the file changed while it was sent")
        );
    }

    #[tokio::test]
    async fn a_long_source_reports_it_changed() {
        use tokio::io::duplex;
        let (mut send, _body) = duplex(128);
        let (_answer, mut recv) = duplex(128);
        assert_eq!(
            timeout(
                std::time::Duration::from_millis(50),
                exchange_file(
                    &mut &b"abcd"[..],
                    &mut send,
                    &mut recv,
                    3,
                    None,
                    Instant::now() + std::time::Duration::from_secs(5),
                    std::time::Duration::from_secs(5)
                )
            )
            .await,
            Ok(Err("the file changed while it was sent"))
        );
    }

    #[tokio::test]
    async fn the_answer_has_its_own_budget_after_upload() {
        use tokio::io::{AsyncWriteExt, duplex};
        let (mut send, _body) = duplex(128);
        let (mut answer, mut recv) = duplex(128);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(70)).await;
            frame::write(&mut answer, &Answer::Ok, CONTROL_CAP)
                .await
                .unwrap();
            answer.shutdown().await.unwrap();
        });
        assert_eq!(
            exchange_file(
                &mut &b"abc"[..],
                &mut send,
                &mut recv,
                3,
                None,
                Instant::now() + std::time::Duration::from_millis(30),
                std::time::Duration::from_millis(150)
            )
            .await,
            Ok(())
        );
    }

    #[tokio::test]
    async fn a_complete_body_finishes_outside_the_file_deadline() {
        let worker = tokio::spawn(async {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            Ok(())
        });
        let feed = async {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            Ok(())
        };
        assert_eq!(
            finish_file(
                worker,
                feed,
                Instant::now() + std::time::Duration::from_millis(30)
            )
            .await,
            Ok(())
        );
    }

    #[tokio::test]
    async fn a_body_read_stall_is_bad_body() {
        let (_send, mut recv) = tokio::io::duplex(128);
        let (sender, _chunks) = mpsc::channel(2);
        assert_eq!(
            timeout(
                std::time::Duration::from_millis(200),
                feed_file(&mut recv, sender, 1, std::time::Duration::from_millis(20))
            )
            .await,
            Ok(Err(BAD_BODY))
        );
    }

    #[tokio::test]
    async fn a_timed_out_body_releases_the_blocking_writer() {
        let (sender, mut chunks) = mpsc::channel::<Vec<u8>>(2);
        let worker = tokio::task::spawn_blocking(move || {
            assert!(chunks.blocking_recv().is_none());
            Err(BAD_BODY)
        });
        let feed = async move {
            let _sender = sender;
            std::future::pending::<Result<(), &'static str>>().await
        };
        assert_eq!(
            timeout(
                std::time::Duration::from_millis(200),
                finish_file(
                    worker,
                    feed,
                    Instant::now() + std::time::Duration::from_millis(20)
                )
            )
            .await,
            Ok(Err(BAD_BODY))
        );
    }

    #[test]
    fn refusal_sentences_are_exact() {
        for (reason, expected) in [
            (wire::NOT_TOGETHER, "that computer refused the file"),
            ("no_folder", "that app takes no files on that computer"),
            ("exists", "a file with that name is already there"),
            ("busy", "that computer is busy; try again"),
            ("folder", "that app's folder on that computer is not usable"),
            ("write", "that computer could not write the file"),
            ("full", "that app's folder on that computer is full"),
            ("space", "that computer has no room for the file"),
            ("other", "the computer did not answer"),
        ] {
            assert_eq!(file_refusal(reason), expected);
        }
    }
}

#[cfg(test)]
#[path = "message_tests.rs"]
mod message_tests;

#[cfg(test)]
mod together_tests {
    use super::*;

    #[test]
    fn sections_allowed_obeys_rooms_only_and_together() {
        let key = SecretKey::generate();
        let mut record = crate::computer_record::sign(
            crate::computer_record::ComputerBody {
                fleet: "a".repeat(64),
                key: key.public().to_string(),
                version: 1,
                name: "garden".into(),
                roles: vec![],
                addrs: vec![],
                apps: Default::default(),
            },
            &key,
        );
        for sections in [false, true] {
            if sections {
                record.body.apps.insert("notes".into(), "opaque".into());
            }
            for rooms_only in [false, true] {
                assert_eq!(
                    sections_allowed(rooms_only, None, &record),
                    !sections || !rooms_only
                );
                for internal in [false, true] {
                    for on in [false, true] {
                        let together = Together::new("a".repeat(64), internal);
                        together.on.store(on, Ordering::Release);
                        assert_eq!(
                            sections_allowed(rooms_only, Some(&together), &record),
                            !sections || (!rooms_only && internal && on)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn an_external_network_refusal_records_its_real_scope() {
        struct Audit(std::sync::Mutex<Vec<String>>);
        impl Handlers for Audit {
            fn has_handler(&self, _: &str) -> bool {
                false
            }
            fn run(&self, _: &Envelope<'_>) -> Ran {
                panic!("a refusal ran a handler")
            }
            fn refused(&self, _: &EndpointId, _: Option<&str>, _: &str, _: &str) {}
            fn refused_message(&self, envelope: &Envelope<'_>, reason: &str) {
                assert_eq!(reason, wire::NOT_TOGETHER);
                self.0.lock().unwrap().push(envelope.scope.into());
            }
        }
        let together = Together::new("a".repeat(64), false);
        let audit = Arc::new(Audit(std::sync::Mutex::new(Vec::new())));
        let messages = Messages::new(audit.clone());
        let envelope = Envelope {
            network: &together.network,
            scope: envelope_scope(Some(&together)),
            app: "notes",
            from: SecretKey::generate().public(),
            from_name: Some("garden"),
            id: "0123456789abcdef0123456789abcdef",
            body: "opaque",
        };
        messages.refused(&envelope, wire::NOT_TOGETHER);
        assert_eq!(*audit.0.lock().unwrap(), vec!["external"]);
    }

    #[test]
    fn agreement_requires_both_internal_scope_and_current_member_consent() {
        let together = Together::new("a".repeat(64), true);
        assert!(!together.allowed());
        together.on.store(true, Ordering::Release);
        assert!(together.allowed());
        together.set_internal(false);
        assert!(!together.allowed());
        together.set_internal(true);
        assert!(together.allowed());
        together.on.store(false, Ordering::Release);
        assert!(!together.allowed());
    }
}

#[cfg(test)]
mod catch_up_tests {
    use super::*;
    use std::time::Duration;

    /// Holds the network's records from one epoch on, the newest last.
    struct Holds(Vec<crate::fleet::FleetRecord>);

    impl Admission for Holds {
        fn standing(&self, _key: &EndpointId) -> crate::admit::Standing {
            crate::admit::Standing::Refused
        }
        fn join_open(&self) -> bool {
            false
        }
        fn fleet(&self) -> Option<String> {
            None
        }
        fn network_record(&self) -> Option<crate::fleet::FleetRecord> {
            self.0.last().cloned()
        }
        fn recovery_record(&self, epoch: u64) -> Option<crate::fleet::FleetRecord> {
            let mut of = self.0.iter().filter(|record| record.body.epoch == epoch);
            of.next()
                .filter(|record| record.signer == crate::fleet::Signer::Recovery)
                .cloned()
        }
    }

    #[test]
    fn a_newer_network_record_is_told_by_epoch_first_and_brings_the_recovery_an_asker_missed() {
        use crate::fleet::{Signer, sign};
        let [old, new] = std::array::from_fn(|_| iroh::SecretKey::generate());
        let (founded, recovery_key) = crate::fleet::found(&old, "garden").unwrap();
        let id = founded.body.id.clone();
        let at = |epoch, version, signer, key: &iroh::SecretKey| {
            let mut body = founded.body.clone();
            (body.epoch, body.version) = (epoch, version);
            body.founder = new.public().to_string();
            sign(body, signer, key)
        };
        let recovered = at(2, 3, Signer::Recovery, &recovery_key);
        let newest = at(2, 4, Signer::Founder, &new);
        let answer = |held: &[&crate::fleet::FleetRecord], version, epoch| {
            let held = Holds(held.iter().map(|record| (*record).clone()).collect());
            newer_network(&held, &id, version, epoch)
        };
        let gives = |record: &crate::fleet::FleetRecord,
                     recovery: Option<&crate::fleet::FleetRecord>| {
            Answer::Network {
                record: record.clone(),
                recovery: recovery.cloned().map(Box::new),
            }
        };
        let both = [&recovered, &newest];
        // A thief can sign the highest version there is in the epoch before.
        for (version, epoch) in [(1, 0), (4, 1), (u64::MAX, 1)] {
            assert_eq!(
                answer(&both, version, Some(epoch)),
                gives(&newest, Some(&recovered))
            );
            assert_eq!(
                answer(&[&recovered], version, Some(epoch)),
                gives(&recovered, None)
            );
            // It joined after the recovery, so it has none to give.
            assert_eq!(
                answer(&[&newest], version, Some(epoch)),
                gives(&newest, None)
            );
        }
        assert_eq!(answer(&both, 3, Some(2)), gives(&newest, None));
        for (version, epoch) in [(4, 2), (5, 2), (1, 3)] {
            assert_eq!(answer(&both, version, Some(epoch)), Answer::Ok);
        }
        // An older Radio says no epoch, and would refuse an answer that brings a recovery.
        assert_eq!(answer(&both, 3, None), gives(&newest, None));
        assert_eq!(answer(&both, 4, None), Answer::Ok);
        assert_eq!(answer(&[], 0, Some(0)), Answer::Ok);
        let held = Holds(vec![newest]);
        assert_eq!(
            newer_network(&held, &"a".repeat(64), 0, Some(0)),
            Answer::Ok
        );
    }

    #[test]
    fn a_member_is_answered_once_per_window() {
        let window = CatchUpWindow::default();
        let (first, second) = (
            SecretKey::generate().public(),
            SecretKey::generate().public(),
        );
        let start = Instant::now();
        let period = Duration::from_secs(600);
        assert!(window.take(first, start, period));
        assert!(!window.take(first, start + Duration::from_secs(599), period));
        assert!(window.take(second, start + Duration::from_secs(1), period));
        assert!(window.take(first, start + period, period));
        assert!(!window.take(first, start + period, period));
    }

    #[test]
    fn answers_older_than_the_window_are_pruned() {
        let window = CatchUpWindow::default();
        let period = Duration::from_secs(600);
        let start = Instant::now();
        for _ in 0..3 {
            assert!(window.take(SecretKey::generate().public(), start, period));
        }
        assert_eq!(window.answered.lock().unwrap().len(), 3);
        let later = SecretKey::generate().public();
        assert!(window.take(later, start + period, period));
        assert_eq!(window.answered.lock().unwrap().len(), 1);
        assert!(window.answered.lock().unwrap().contains_key(&later));
    }
}

#[cfg(test)]
mod room_tests {
    use super::*;

    #[test]
    fn room_checks_have_their_own_per_member_minute_allowance() {
        let window = CatchUpWindow::default();
        let first = SecretKey::generate().public();
        let second = SecretKey::generate().public();
        let now = Instant::now();
        assert!(
            window
                .moderation
                .messages
                .take(first, now, std::time::Duration::from_secs(60), 1)
        );
        for _ in 0..240 {
            assert!(window.take_room_check(first, now));
        }
        assert!(!window.take_room_check(first, now));
        assert!(window.take_room_check(second, now));
        assert!(!window.take_room_check(first, now + std::time::Duration::from_secs(59)));
        assert!(window.take_room_check(first, now + std::time::Duration::from_secs(60)));
    }

    #[test]
    fn room_check_answers_validate_the_proof_and_fixed_refusals() {
        assert!(
            room_check_answer(Answer::RoomCheck {
                proof: wire::Proof("b".repeat(64))
            }) == Ok(wire::Proof("b".repeat(64)))
        );
        for proof in [
            String::new(),
            "b".repeat(63),
            "b".repeat(65),
            "B".repeat(64),
            "g".repeat(64),
        ] {
            assert!(
                room_check_answer(Answer::RoomCheck {
                    proof: wire::Proof(proof)
                }) == Err(UNANSWERED)
            );
        }
        for reason in [wire::NO_ROOM, wire::BAD_POST, wire::ROOM_STORE, wire::BUSY] {
            assert!(
                room_check_answer(Answer::Refused {
                    reason: reason.into()
                }) == Err(reason)
            );
        }
        assert!(
            room_check_answer(Answer::Refused {
                reason: "unknown".into()
            }) == Err(wire::BAD_REPLY)
        );
        assert!(room_check_answer(Answer::Ok) == Err(wire::BAD_REPLY));
    }

    #[test]
    fn room_request_wait_matches_server_budget() {
        let limits = Limits::default();
        let room: Request = serde_json::from_value(serde_json::json!({
            "type":"room", "post":{"room":"garden","id":"a".repeat(32),
            "author_kind":"human","author":"wren","body":"hello","sent":0,"at":0}
        }))
        .unwrap();
        assert_eq!(request_wait(&room, &limits), limits.frame * 3);
        let push = Request::RoomPush {
            push: wire::RoomPush {
                room: "garden".into(),
                title: "A shared room".into(),
                created: 0,
                after: 0,
                from_start: true,
                messages: vec![wire::PushedMessage {
                    seq: 1,
                    kind: "post".into(),
                    author_host: "garden".into(),
                    author_kind: "human".into(),
                    author: "wren".into(),
                    body: "hello".into(),
                    sent_at: 0,
                    delivered_at: None,
                    quote: None,
                }],
                status: vec![],
                at: 0,
                participants: None,
                shared: None,
            },
        };
        assert_eq!(request_wait(&push, &limits), limits.frame * 3);
        let secret = Request::RoomSecret {
            secret: wire::RoomSecret {
                room: "garden".into(),
                secret: "b".repeat(64),
                removed: vec![],
            },
        };
        assert_eq!(request_wait(&secret, &limits), limits.frame * 3);
        let check = Request::RoomCheck {
            check: wire::RoomCheck {
                room: "garden-1".into(),
                home: "a".repeat(64),
                proof: wire::Proof("b".repeat(64)),
            },
        };
        assert_eq!(request_wait(&check, &limits), limits.frame * 3);
        let lifted = Request::Lifted {
            message: wire::LiftedMessage {
                room: "garden".into(),
                seq: 1,
                author_kind: "helper".into(),
                author: "wren".into(),
                body: "hello".into(),
                quote: None,
            },
        };
        assert_eq!(request_wait(&lifted, &limits), limits.frame * 3);
        let app = Request::App {
            to: String::new(),
            app: String::new(),
            body: String::new(),
            id: String::new(),
            sent: 0,
        };
        assert_eq!(
            request_wait(&app, &limits),
            limits.frame + limits.handler + limits.frame
        );
        assert_eq!(request_wait(&Request::Heartbeat {}, &limits), limits.frame);
    }

    #[test]
    fn room_push_answers_keep_the_position_and_fixed_refusals() {
        assert_eq!(
            room_push_answer(Answer::Cached {
                through: 17,
                participants: Some(2),
            }),
            Ok(crate::room::Cached {
                through: 17,
                participants: Some(2),
            }),
            "the cached answer preserves the member's position"
        );
        for reason in [
            wire::NO_ROOM,
            wire::ROOM_HELD,
            wire::BAD_POST,
            wire::ROOM_STORE,
            wire::TOO_OLD,
            wire::CLOCK,
            wire::NO_HANDLER,
            wire::REPLAY,
            wire::TOO_BIG,
            wire::HANDLER_TIMEOUT,
            wire::BAD_REPLY,
            wire::NOT_TOGETHER,
            wire::NO_FOLDER,
            wire::EXISTS,
            wire::BUSY,
            wire::FOLDER,
            wire::WRITE,
            wire::FULL,
            wire::SPACE,
        ] {
            assert_eq!(
                room_push_answer(Answer::Refused {
                    reason: reason.into()
                }),
                Err(reason)
            );
        }
        for answer in [
            Answer::Ok,
            Answer::Posted { seq: 17 },
            Answer::Reply {
                reply: "opaque".into(),
                exit: 0,
            },
            Answer::Refused {
                reason: "unknown".into(),
            },
        ] {
            assert_eq!(room_push_answer(answer), Err(wire::BAD_REPLY));
        }
    }

    #[test]
    fn room_post_answers_keep_the_sequence_and_fixed_refusals() {
        assert_eq!(room_post_answer(Answer::Posted { seq: 17 }), Ok(17));
        for reason in [
            wire::NO_ROOM,
            wire::BAD_POST,
            wire::ROOM_STORE,
            wire::TOO_OLD,
            wire::CLOCK,
            wire::NO_HANDLER,
            wire::REPLAY,
            wire::TOO_BIG,
            wire::HANDLER_TIMEOUT,
            wire::BAD_REPLY,
            wire::NOT_TOGETHER,
            wire::NO_FOLDER,
            wire::EXISTS,
            wire::BUSY,
            wire::FOLDER,
            wire::WRITE,
            wire::FULL,
            wire::SPACE,
        ] {
            assert_eq!(
                room_post_answer(Answer::Refused {
                    reason: reason.into()
                }),
                Err(reason)
            );
        }
        assert_eq!(
            room_post_answer(Answer::Refused {
                reason: "unknown".into()
            }),
            Err(wire::BAD_REPLY)
        );
        assert_eq!(room_post_answer(Answer::Ok), Err(wire::BAD_REPLY));
        assert_eq!(
            room_post_answer(Answer::Reply {
                reply: "opaque".into(),
                exit: 0
            }),
            Err(wire::BAD_REPLY)
        );
    }
}
