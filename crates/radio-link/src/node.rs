use crate::{
    EndpointId, SecretKey,
    admit::{Admission, Limits},
    code::JoinCode,
    computer_record::ComputerRecord,
    fleet_db::{Computer, FleetDb, State},
    join,
    link::{Event, Link, Local, Together},
};
use std::{
    net::SocketAddr,
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, RecvTimeoutError, sync_channel},
    },
    thread::JoinHandle,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    runtime::Runtime,
    sync::{mpsc, oneshot, watch},
    task::JoinSet,
};

/// The first pause before retrying a topic with no neighbours.
const REJOIN_FIRST: Duration = Duration::from_secs(1);
/// The longest pause between attempts to re-join a topic with no neighbours.
const REJOIN_MAX: Duration = Duration::from_secs(60);

pub(crate) const WAIT: Duration = Duration::from_secs(110);
pub const STILL_TELLING: &str = "still telling the other computers; check computer_list later";
pub const NOT_TOGETHER: &str = "that network does not work together";

struct Closed {
    inviter: EndpointId,
}

impl Admission for Closed {
    fn standing(&self, _key: &EndpointId) -> crate::admit::Standing {
        crate::admit::Standing::Refused
    }

    fn join_dial_allowed(&self, key: &EndpointId) -> bool {
        *key == self.inviter
    }

    fn join_open(&self) -> bool {
        false
    }

    fn fleet(&self) -> Option<String> {
        None
    }
}

/// Asks to join once, without storing a membership or running a member link.
pub fn ask_network(
    key: SecretKey,
    relays: &[iroh::RelayUrl],
    code: &crate::code::NetworkCode,
    chosen: Option<&crate::participant::NameRecord>,
    sha: String,
    limits: Limits,
) -> Result<join::NetworkAsk, &'static str> {
    if relays.is_empty() {
        return Err("the network names no relay");
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "the link could not start")?;
    let relays = crate::endpoint::NetworkRelays::unpinned(
        &relays.iter().map(ToString::to_string).collect::<Vec<_>>(),
    )?;
    runtime.block_on(async {
        let link = Link::bind_network(
            key.clone(),
            relays,
            None,
            Arc::new(Closed {
                inviter: code.inviter,
            }),
            limits,
            Local {
                rooms: None,
                room_cache: None,
                rooms_only: false,
                shared: Arc::default(),
                deliveries: None,
                name: crate::wire::short_name(&key.public().to_string()),
                sha,
                clients: None,
            },
            Arc::new(crate::handler::NoHandlers),
            Arc::new(Together::new(code.network.clone(), false)),
        )
        .await?;
        let answer = join::ask_network(&link, &key, code, &[], chosen).await;
        link.close().await;
        answer
    })
}

/// Call from outside the runtime, without holding the fleet store's lock.
pub struct Node {
    runtime: Arc<Runtime>,
    link: Arc<Link>,
    key: SecretKey,
    db: Arc<Mutex<FleetDb>>,
    limits: Limits,
    publish: watch::Sender<Option<ComputerRecord>>,
    published: Arc<AtomicU64>,
    ended: Arc<AtomicBool>,
    stop: Option<oneshot::Sender<()>>,
    driver: Option<JoinHandle<()>>,
}

impl Node {
    #[allow(clippy::too_many_arguments)]
    pub fn start_network(
        key: SecretKey,
        relays: crate::endpoint::NetworkRelays,
        direct: Option<Vec<SocketAddr>>,
        db: Arc<Mutex<FleetDb>>,
        sha: String,
        limits: Limits,
        together: Arc<Together>,
        handlers: Arc<dyn crate::handler::Handlers>,
        deliveries: Option<Arc<Mutex<FleetDb>>>,
        clients: Option<std::path::PathBuf>,
        shared: Arc<crate::admit::Shared>,
        on_record: Option<Arc<dyn Fn() + Send + Sync>>,
        rooms: Option<Arc<dyn crate::room::RoomHome>>,
        room_cache: Option<Arc<dyn crate::room::RoomCache>>,
        signs: Option<Signs>,
    ) -> Result<Self, &'static str> {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|_| "the link could not start")?,
        );
        let link = Arc::new(runtime.block_on(Link::bind_network(
            key.clone(),
            relays,
            direct,
            db.clone() as Arc<dyn Admission>,
            limits.clone(),
            Local {
                rooms,
                room_cache,
                rooms_only: false,
                shared,
                deliveries,
                name: crate::wire::short_name(&key.public().to_string()),
                sha,
                clients,
            },
            handlers,
            together,
        ))?);
        Ok(Self::drive_link(
            runtime, link, key, db, limits, false, on_record, signs,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start(
        key: SecretKey,
        addrs: &[SocketAddr],
        db: Arc<Mutex<FleetDb>>,
        local: Local,
        limits: Limits,
        handlers: Arc<dyn crate::handler::Handlers>,
        on_record: Option<Arc<dyn Fn() + Send + Sync>>,
        signs: Option<Signs>,
    ) -> Result<Self, &'static str> {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|_| "the link could not start")?,
        );
        let link = Arc::new(runtime.block_on(Link::bind(
            key.clone(),
            addrs,
            db.clone() as Arc<dyn Admission>,
            limits.clone(),
            local,
            handlers,
        ))?);
        link.configure_fleet(db.clone());
        // One that joined with a Radio that couldn't say so says it now.
        let _ = join::say_shared(&link, &key, &db, now());
        let _ = runtime.block_on(link.sync_topic());
        Ok(Self::drive_link(
            runtime, link, key, db, limits, true, on_record, signs,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn drive_link(
        runtime: Arc<Runtime>,
        link: Arc<Link>,
        key: SecretKey,
        db: Arc<Mutex<FleetDb>>,
        limits: Limits,
        topics: bool,
        on_record: Option<Arc<dyn Fn() + Send + Sync>>,
        signs: Option<Signs>,
    ) -> Self {
        link.refresh_together_from(&db);
        let (stop, stopped) = oneshot::channel();
        let (publish, records) = watch::channel::<Option<ComputerRecord>>(None);
        let ended = Arc::new(AtomicBool::new(false));
        let published = Arc::new(AtomicU64::new(0));
        let (driver_ended, driver_published) = (ended.clone(), published.clone());
        let (driver_runtime, driver_link, driver_key, driver_db) =
            (runtime.clone(), link.clone(), key.clone(), db.clone());
        let driver_catch_up = limits.catch_up;
        let driver = std::thread::spawn(move || {
            driver_runtime.block_on(drive(
                driver_link,
                driver_key,
                driver_db,
                stopped,
                topics.then_some(records),
                driver_ended.clone(),
                driver_published,
                on_record,
                signs,
                driver_catch_up,
            ));
            driver_ended.store(true, Ordering::Release);
        });
        Self {
            runtime,
            link,
            key,
            db,
            limits,
            publish,
            published,
            ended,
            stop: Some(stop),
            driver: Some(driver),
        }
    }

    pub fn together_allowed(&self) -> bool {
        self.link.together_allowed()
    }

    /// Re-reads agreement after the daemon changes the membership store.
    pub fn refresh_together(&self) {
        self.link.refresh_together_from(&self.db);
    }

    /// Re-reads membership and closes refused links after the daemon changes the store.
    pub fn refresh_membership(&self) {
        self.link.refresh_membership(&self.db);
    }

    /// What passes a network's links on, for a worker that may outlive this node.
    pub fn linking(&self) -> Linking {
        Linking {
            runtime: self.runtime.handle().clone(),
            link: Arc::downgrade(&self.link),
            db: self.db.clone(),
            ended: self.ended.clone(),
        }
    }

    pub fn room_pusher(&self) -> RoomPusher {
        RoomPusher {
            runtime: self.runtime.handle().clone(),
            link: self.link.clone(),
            db: self.db.clone(),
            ended: self.ended.clone(),
            timeout: self.limits.dial + self.limits.frame * 3 + Duration::from_secs(5),
        }
    }

    pub fn running(&self) -> bool {
        !self.ended.load(Ordering::Acquire)
            && self
                .driver
                .as_ref()
                .is_some_and(|driver| !driver.is_finished())
    }

    pub fn home_relay(&self) -> Option<iroh::RelayUrl> {
        self.link.home_relay()
    }

    pub fn id(&self) -> EndpointId {
        self.link.id()
    }

    pub fn addrs(&self) -> Vec<SocketAddr> {
        self.link.addrs()
    }

    #[doc(hidden)]
    pub fn link(&self) -> &Link {
        &self.link
    }

    /// Runs a bounded link probe from outside a runtime, on this node's live driver.
    #[doc(hidden)]
    #[cfg(feature = "test-probe")]
    pub fn probe<F: std::future::Future>(&self, future: F) -> Result<F::Output, &'static str> {
        self.runtime.handle().block_on(async {
            tokio::time::timeout(Duration::from_secs(30), future)
                .await
                .map_err(|_| "the link probe timed out")
        })
    }

    pub fn join(&self, code: JoinCode, now: f64) -> Result<(), &'static str> {
        if !self.running() {
            return Err("the link stopped");
        }
        let (link, key, db) = (self.link.clone(), self.key.clone(), self.db.clone());
        let (sender, receiver) = sync_channel(1);
        self.runtime.handle().spawn(async move {
            let result = join::join(&link, &key, &db, &code, now).await;
            let shared = result
                .is_ok()
                .then(|| join::say_shared(&link, &key, &db, now))
                .flatten();
            let _ = sender.send(result);
            // The one that let it in needn't wait for a catch-up round, nor the join for this.
            if let Some(record) = shared
                && let Ok(peer) = link
                    .peer_without_fetch(code.inviter, &code.hints.direct)
                    .await
            {
                let _ = peer.send_computer(&record).await;
            }
        });
        wait(receiver, WAIT, STILL_TELLING)?
    }

    /// Stores the accept before returning; waiting sends its introduction to the other members.
    pub fn admit_accept(&self, target: &str, now: f64) -> Result<PendingAccept, &'static str> {
        if !self.running() {
            return Err("the link stopped");
        }
        let (computer, record) = join::admit_accept(&self.link, &self.key, &self.db, target, now)?;
        let newcomer =
            crate::fleet::public_key(&computer.key).ok_or("fleet.db could not be read")?;
        let to = self
            .db
            .lock()
            .map_err(|_| "fleet.db could not be read")?
            .network_recipients(&self.link.id(), &newcomer)?;
        Ok(PendingAccept {
            computer,
            runtime: self.runtime.handle().clone(),
            link: self.link.clone(),
            record,
            to,
        })
    }

    /// Hands records this computer keeps to every other member, what is against a participant first,
    /// so a long list of messages never holds up a removal; waiting counts the members that hold them
    /// all. One that is off reads them later, in a catch-up round.
    pub fn push_moderation(
        &self,
        mut records: Vec<crate::moderation::ModerationRecord>,
    ) -> Result<PendingModeration, &'static str> {
        if !self.running() {
            return Err("the link stopped");
        }
        records.sort_by_key(|record| !record.body.act.of_a_participant());
        let to = self
            .db
            .lock()
            .map_err(|_| "fleet.db could not be read")?
            .network_peers(&self.link.id())?;
        let removed: Vec<EndpointId> = records
            .iter()
            .filter_map(|record| match &record.body.act {
                crate::moderation::Act::Remove { subject } => subject.parse().ok(),
                _ => None,
            })
            .collect();
        let link = self.link.clone();
        self.runtime.handle().spawn(async move {
            let mut notices = JoinSet::new();
            for key in removed {
                let link = link.clone();
                notices.spawn(async move { link.tell_removed(key).await });
            }
            while notices.join_next().await.is_some() {}
        });
        Ok(PendingModeration {
            records: records.into(),
            runtime: self.runtime.handle().clone(),
            link: self.link.clone(),
            to,
        })
    }

    /// Hands names and vouches this computer keeps to every other member it can reach; waiting counts
    /// the members that hold them all. One that is off, or that has not heard of a computer they
    /// name, reads them later, in a catch-up round.
    pub fn push_participants(
        &self,
        records: Vec<crate::participant::Record>,
    ) -> Result<PendingParticipants, &'static str> {
        if !self.running() {
            return Err("the link stopped");
        }
        let to = self
            .db
            .lock()
            .map_err(|_| "fleet.db could not be read")?
            .network_peers(&self.link.id())?;
        Ok(PendingParticipants {
            records: records.into(),
            runtime: self.runtime.handle().clone(),
            link: self.link.clone(),
            to,
        })
    }

    /// Has a card signed for each of `keys`, members of this network, to show a network linked with
    /// it. Waiting gives those there are.
    pub fn member_cards(&self, keys: Vec<String>, now: f64) -> Result<PendingCards, &'static str> {
        if !self.running() {
            return Err("the link stopped");
        }
        self.linking().member_cards(&self.key, keys, now)
    }

    /// Hands cards of a linked network's members to those of `to` that are members of this one;
    /// waiting counts the ones that hold them all.
    pub fn pass_member_cards(
        &self,
        cards: Vec<crate::member_card::MemberCard>,
        to: &[String],
    ) -> Result<PendingCardsPassed, &'static str> {
        if !self.running() {
            return Err("the link stopped");
        }
        let peers = self
            .db
            .lock()
            .map_err(|_| "fleet.db could not be read")?
            .network_peers(&self.link.id())?;
        Ok(PendingCardsPassed {
            cards: cards.into(),
            runtime: self.runtime.handle().clone(),
            link: self.link.clone(),
            to: ask_order(to, &self.link.id(), &peers),
        })
    }

    /// Signs, stores and sends this computer's choice. With `asked`, only while those are
    /// exactly the network's members.
    pub fn set_work_together(
        &self,
        on: bool,
        now: f64,
        asked: Option<&[String]>,
    ) -> Result<PendingWorkTogether, &'static str> {
        if !self.running() {
            return Err("the link stopped");
        }
        let mut db = self.db.lock().map_err(|_| "fleet.db could not be read")?;
        let (record, _) = db.set_work_together_with(&self.key, on, now, asked)?;
        self.link.refresh_together(&db);
        let to = db.network_peers(&self.link.id())?;
        Ok(PendingWorkTogether {
            record,
            runtime: self.runtime.handle().clone(),
            link: self.link.clone(),
            to,
        })
    }

    pub fn remove(&self, target: &str, now: f64) -> Result<usize, &'static str> {
        if !self.running() {
            return Err("the link stopped");
        }
        let (link, key, db) = (self.link.clone(), self.key.clone(), self.db.clone());
        let target = target.to_owned();
        let (sender, receiver) = sync_channel(1);
        self.runtime.handle().spawn(async move {
            let result = join::remove(&link, &key, &db, &target, now).await;
            let _ = sender.send(result);
        });
        wait(receiver, WAIT, STILL_TELLING)?
    }

    pub fn leave(&self, now: f64) -> Result<usize, &'static str> {
        if !self.running() {
            return Err("the link stopped");
        }
        let (link, key, db) = (self.link.clone(), self.key.clone(), self.db.clone());
        let (sender, receiver) = sync_channel(1);
        self.runtime.handle().spawn(async move {
            let result = join::leave(&link, &key, &db, now).await;
            let _ = sender.send(result);
        });
        wait(receiver, WAIT, STILL_TELLING)?
    }

    pub fn start_send(
        &self,
        computer: &str,
        app: &str,
        name: &str,
        path: &Path,
    ) -> Result<PendingSend, &'static str> {
        self.link.check_app_together()?;
        let (file, size) = open_file(name, path)?;
        let computer = self
            .db
            .lock()
            .map_err(|_| "the fleet store is busy")?
            .computer(computer)?;
        if computer.state != State::Accepted {
            return Err("the computer is not let in");
        }
        if computer.addrs.is_empty() && !self.link.reaches_network() {
            return Err(crate::endpoint::NO_ADDRESS);
        }
        let id: EndpointId = computer.key.parse().map_err(|_| "not a computer key")?;
        if !self.running() {
            return Err("the link stopped");
        }
        Ok(PendingSend {
            runtime: self.runtime.handle().clone(),
            link: self.link.clone(),
            id,
            addrs: computer.addrs,
            app: app.to_owned(),
            name: name.to_owned(),
            file,
            size,
            timeout: self.limits.file
                + self.limits.dial
                + self.limits.frame
                + Duration::from_secs(5),
        })
    }

    pub fn send_file(
        &self,
        computer: &str,
        app: &str,
        name: &str,
        path: &Path,
    ) -> Result<u64, &'static str> {
        self.start_send(computer, app, name, path)?.wait()
    }

    pub fn start_message(
        &self,
        computer: &str,
        app: &str,
        body: &str,
    ) -> Result<PendingMessage, &'static str> {
        self.link.check_app_together()?;
        let computer = self
            .db
            .lock()
            .map_err(|_| "the fleet store is busy")?
            .computer(computer)?;
        if computer.state != State::Accepted {
            return Err("the computer is not let in");
        }
        if computer.addrs.is_empty() && !self.link.reaches_network() {
            return Err(crate::endpoint::NO_ADDRESS);
        }
        let id: EndpointId = computer.key.parse().map_err(|_| "not a computer key")?;
        if !self.running() {
            return Err("the link stopped");
        }
        Ok(PendingMessage {
            runtime: self.runtime.handle().clone(),
            link: self.link.clone(),
            id,
            addrs: computer.addrs,
            app: app.to_owned(),
            body: body.to_owned(),
            timeout: self.limits.dial
                + 2 * self.limits.frame
                + self.limits.handler
                + Duration::from_secs(5),
        })
    }

    pub fn message(
        &self,
        computer: &str,
        app: &str,
        body: &str,
    ) -> Result<crate::handler::Reply, &'static str> {
        self.start_message(computer, app, body)?.wait()
    }

    pub fn keep(
        &self,
        app: &str,
        computers: &[String],
    ) -> Result<Vec<crate::KeptPeer>, &'static str> {
        if !computers.is_empty() {
            self.link.check_app_together()?;
        }
        if !self.running() {
            return Err("the link stopped");
        }
        if computers.len() > 64 {
            return Err("too many computers to keep; at most 64");
        }
        let ids = {
            let db = self.db.lock().map_err(|_| "the fleet store is busy")?;
            computers
                .iter()
                .map(|name| {
                    let computer = db.computer(name)?;
                    if computer.state != State::Accepted {
                        return Err("the computer is not let in");
                    }
                    computer.key.parse().map_err(|_| "not a computer key")
                })
                .collect::<Result<Vec<EndpointId>, &'static str>>()?
        };
        self.link.keep(app, ids);
        // A refresh may have released all lists while we waited for the store lock.
        if !computers.is_empty()
            && let Err(error) = self.link.check_app_together()
        {
            self.link.keep(app, Vec::new());
            return Err(error);
        }
        Ok(self.link.kept(app))
    }

    pub fn kept(&self, app: &str) -> Vec<crate::KeptPeer> {
        self.link.kept(app)
    }

    pub fn fetch_records(&self) {
        if !self.running() {
            return;
        }
        let (link, db) = (self.link.clone(), self.db.clone());
        self.runtime.handle().spawn(async move {
            let keys = {
                let Ok(db) = db.lock() else { return };
                let Ok(computers) = db.computers() else {
                    return;
                };
                computers
                    .into_iter()
                    .filter_map(|computer| {
                        let key: EndpointId = computer.key.parse().ok()?;
                        db.fetch_wanted(&key).ok().flatten().map(|_| key)
                    })
                    .collect::<Vec<_>>()
            };
            for key in keys {
                link.want_fetch(db.clone(), key);
            }
        });
    }

    pub fn accept(&self, target: &str) -> Result<Computer, &'static str> {
        let computer = self
            .db
            .lock()
            .map_err(|_| "the fleet store is busy")?
            .accept(target)?;
        self.link.refresh_addresses(&self.db);
        let link = self.link.clone();
        self.runtime.handle().spawn(async move {
            let _ = link.sync_topic().await;
        });
        Ok(computer)
    }

    pub fn block(&self, target: &str) -> Result<Computer, &'static str> {
        join::block(&self.link, &self.db, target)
    }

    /// Refuses a computer that waits to join, on this computer only.
    pub fn refuse_join(&self, target: &str) -> Result<Computer, &'static str> {
        join::refuse_join(&self.link, &self.db, target)
    }

    #[doc(hidden)]
    pub fn published(&self) -> u64 {
        self.published.load(Ordering::Relaxed)
    }

    pub fn publish(&self, record: ComputerRecord) {
        let _ = self.publish.send(Some(record));
    }
}

/// The parts of a node that a network's links go over: its record, the asks and the records of the
/// networks linked with it. Call from outside the runtime, without holding the fleet store's lock. It
/// keeps no link open: a node that starts again in place of a stopped one takes the same port.
#[derive(Clone)]
pub struct Linking {
    runtime: tokio::runtime::Handle,
    link: Weak<Link>,
    db: Arc<Mutex<FleetDb>>,
    ended: Arc<AtomicBool>,
}

impl Linking {
    /// Whether the node runs, and in the network `id`.
    pub fn runs(&self, id: &str) -> bool {
        self.link().is_ok()
            && self
                .db
                .lock()
                .ok()
                .and_then(|db| db.fleet().ok().flatten())
                .is_some_and(|record| record.body.id == id)
    }

    fn link(&self) -> Result<Arc<Link>, &'static str> {
        let link = self.link.upgrade();
        link.filter(|_| !self.ended.load(Ordering::Acquire))
            .ok_or("the link stopped")
    }

    /// Hands a changed record of this network, the personal one too, to every member it can reach.
    /// One that is off asks for it later, in a catch-up round.
    pub fn push_network_record(
        &self,
        record: crate::fleet::FleetRecord,
    ) -> Result<PendingNetworkRecord, &'static str> {
        let link = self.link()?;
        let (to, recovery) = {
            let db = self.db.lock().map_err(|_| "fleet.db could not be read")?;
            (db.peers(&link.id())?, db.recovery_before(&record)?)
        };
        Ok(PendingNetworkRecord {
            record,
            recovery,
            runtime: self.runtime.clone(),
            link,
            to,
        })
    }

    /// Hands an ask to link, from `FleetDb::ask_to_link`, to this network's founder. An error, here or
    /// while waiting, leaves it open: it may be handed over again, and may have arrived.
    pub fn ask_to_link(
        &self,
        ask: &crate::link_ask::LinkAsk,
    ) -> Result<PendingFounder, &'static str> {
        let ask = ask.clone();
        self.tell_founder(move |peer| async move { peer.send_link_ask(&ask).await })
    }

    /// Tells this network's founder that what this computer asked for `network` is taken back. Close
    /// the ask first, with `FleetDb::close_link_ask`: then nothing links, even if this isn't heard.
    pub fn take_back_link_ask(&self, network: &str) -> Result<PendingFounder, &'static str> {
        let network = network.to_owned();
        self.tell_founder(move |peer| async move { peer.send_link_ask_back(&network).await })
    }

    fn tell_founder<F>(
        &self,
        tell: impl FnOnce(crate::link::Peer) -> F + Send + 'static,
    ) -> Result<PendingFounder, &'static str>
    where
        F: Future<Output = Result<(), &'static str>> + Send,
    {
        const NO_FOUNDER: &str = "the network's founder isn't a computer this one can ask";
        let link = self.link()?;
        let (key, addrs) = {
            let db = self.db.lock().map_err(|_| "fleet.db could not be read")?;
            let body = db.fleet()?.ok_or("not in a fleet")?.body;
            let peers = db.peers(&link.id())?;
            ask_order([&body.founder], &link.id(), &peers)
                .pop()
                .ok_or(NO_FOUNDER)?
        };
        let (sender, receiver) = sync_channel(1);
        self.runtime.spawn(async move {
            let told = async { tell(link.peer(key, &addrs).await?).await }.await;
            let _ = sender.send(told);
        });
        Ok(PendingFounder { receiver })
    }

    /// Has a card signed for each of `keys`, members of this network, to show a network linked with
    /// it. `key` is this computer's own here, which signs them when it may. Waiting gives those there are.
    pub fn member_cards(
        &self,
        key: &crate::SecretKey,
        keys: Vec<String>,
        now: f64,
    ) -> Result<PendingCards, &'static str> {
        let (link, key, db) = (self.link()?, key.clone(), self.db.clone());
        let (sender, receiver) = sync_channel(1);
        self.runtime.spawn(async move {
            let _ = sender.send(crate::linked_link::gather(&link, &db, &key, keys, now).await);
        });
        Ok(PendingCards { receiver })
    }

    /// Shows this network, when it links with the network whose store is `from`, that network's
    /// newest record. None when nothing in it is new here; waiting on the rest hands it to every other
    /// member and counts those that hold it. One that is off reads it later, in a catch-up round.
    pub fn bring_linked(
        &self,
        from: &Mutex<FleetDb>,
    ) -> Result<Option<PendingLinked>, &'static str> {
        self.link()?;
        crate::linked_link::bring(from, &self.db)?
            .map(|copy| self.pass_linked(copy))
            .transpose()
    }

    /// Hands every other member a copy that `linked_link::bring` found new in this network's store.
    pub fn pass_linked(
        &self,
        copy: crate::link_ask::LinkedCopy,
    ) -> Result<PendingLinked, &'static str> {
        let link = self.link()?;
        let to = self
            .db
            .lock()
            .map_err(|_| "fleet.db could not be read")?
            .peers(&link.id())?;
        Ok(PendingLinked {
            copy: Arc::new(copy),
            runtime: self.runtime.clone(),
            link,
            to,
        })
    }
}

/// Whether this computer signs cards for the members that ask it now. Without one it goes by the two
/// networks' records alone.
pub type Signs = Arc<dyn Fn() -> bool + Send + Sync>;

/// A blocking room sender for a worker outside the link's runtime.
#[derive(Clone)]
pub struct RoomPusher {
    runtime: tokio::runtime::Handle,
    link: Arc<Link>,
    db: Arc<Mutex<FleetDb>>,
    ended: Arc<AtomicBool>,
    timeout: Duration,
}

impl RoomPusher {
    pub fn push(
        &self,
        key: EndpointId,
        push: &crate::wire::RoomPush,
    ) -> Result<crate::room::Cached, &'static str> {
        let push = push.clone();
        self.request(
            key,
            move |peer| async move { peer.send_room_push(&push).await },
        )
    }

    /// Hands a participant the cards of a linked network's members; whether it now holds them all. One
    /// whose link is too old for a shared room has no use for them, and is handed none.
    pub fn cards(
        &self,
        key: EndpointId,
        cards: &[crate::member_card::MemberCard],
    ) -> Result<bool, &'static str> {
        let cards = cards.to_vec();
        self.request(key, move |peer| async move {
            Ok(peer.takes_shared_rooms().await?
                && crate::linked_link::hand_cards(&peer, &cards).await)
        })
    }

    /// Hands a participant names and vouches of a linked network's members; whether it refused none.
    /// One whose Radio is older is handed none.
    pub fn names(
        &self,
        key: EndpointId,
        names: &[crate::participant::Record],
    ) -> Result<bool, &'static str> {
        let names = names.to_vec();
        self.request(key, move |peer| async move {
            Ok(peer.speaks(crate::wire::LINKED_NAMES_SINCE).await?
                && crate::linked_link::hand_names(&peer, &names).await?)
        })
    }

    pub fn lifted(
        &self,
        key: EndpointId,
        message: &crate::wire::LiftedMessage,
    ) -> Result<(), &'static str> {
        let message = message.clone();
        self.request(
            key,
            move |peer| async move { peer.send_lifted(&message).await },
        )
    }

    /// Opens one connection for a participant's comparison turn.
    pub fn checks(&self, key: EndpointId) -> Result<RoomChecks, &'static str> {
        let addrs = self.accepted_addrs(key)?;
        let link = self.link.clone();
        let pusher = self.clone();
        self.bounded(async move {
            let peer = link.dial(key, &addrs).await?;
            Ok(RoomChecks {
                pusher,
                peer: Arc::new(peer),
            })
        })
    }

    pub fn secret(
        &self,
        key: EndpointId,
        secret: &crate::wire::RoomSecret,
    ) -> Result<(), &'static str> {
        let secret = secret.clone();
        self.request(key, move |peer| async move {
            peer.send_room_secret(&secret).await
        })
    }

    /// Hands a participant from the linked network what was moderated in a shared room homed here.
    pub fn moderation(
        &self,
        key: EndpointId,
        moderation: &crate::wire::SharedModeration,
    ) -> Result<(), &'static str> {
        let moderation = moderation.clone();
        self.request(key, move |peer| async move {
            peer.send_shared_moderation(&moderation).await
        })
    }

    pub fn post(&self, key: EndpointId, post: &crate::wire::RoomPost) -> Result<u64, &'static str> {
        let post = post.clone();
        self.request(
            key,
            move |peer| async move { peer.send_room_post(&post).await },
        )
    }

    pub fn status(
        &self,
        key: EndpointId,
        edit: &crate::wire::RoomStatusEdit,
    ) -> Result<Option<u64>, &'static str> {
        let edit = edit.clone();
        self.request(key, move |peer| async move {
            peer.send_room_status(&edit).await
        })
    }

    /// Sends a room's participant the network's record, answered once that computer holds one at
    /// least as new.
    pub fn record(
        &self,
        key: EndpointId,
        record: &crate::fleet::FleetRecord,
    ) -> Result<(), &'static str> {
        let recovery = self
            .db
            .lock()
            .map_err(|_| crate::wire::ROOM_STORE)?
            .recovery_before(record)?;
        let record = record.clone();
        self.request(key, move |peer| async move {
            peer.send_network_after(&record, recovery.as_ref()).await
        })
    }

    /// Dials an accepted computer at its stored addresses and waits, bounded, for one room answer.
    fn request<T, F, Fut>(&self, key: EndpointId, send: F) -> Result<T, &'static str>
    where
        T: Send + 'static,
        F: FnOnce(crate::link::Peer) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<T, &'static str>> + Send,
    {
        let addrs = self.accepted_addrs(key)?;
        let link = self.link.clone();
        self.bounded(async move {
            let peer = link.peer(key, &addrs).await?;
            send(peer).await
        })
    }

    fn accepted_addrs(&self, key: EndpointId) -> Result<Vec<SocketAddr>, &'static str> {
        if !self.running() {
            return Err("the link stopped");
        }
        let db = self.db.lock().map_err(|_| crate::wire::ROOM_STORE)?;
        let computer = db.computer(&key.to_string())?;
        if computer.state != State::Accepted {
            return Err("the computer is not let in");
        }
        Ok(computer.addrs)
    }

    fn bounded<T: Send + 'static>(
        &self,
        work: impl std::future::Future<Output = Result<T, &'static str>> + Send + 'static,
    ) -> Result<T, &'static str> {
        let (sender, receiver) = sync_channel(1);
        let timeout = self.timeout;
        let task = self.runtime.spawn(async move {
            let result = tokio::time::timeout(timeout, work)
                .await
                .unwrap_or(Err(crate::wire::ROOM_STORE));
            let _ = sender.send(result);
        });
        let result = wait(receiver, timeout, crate::wire::ROOM_STORE);
        if result.is_err() {
            task.abort();
        }
        result?
    }

    pub fn connected(&self, key: &EndpointId) -> bool {
        self.link.connected_to(key)
    }

    pub fn running(&self) -> bool {
        !self.ended.load(Ordering::Acquire)
    }
}

/// A comparison turn's connection, closed as soon as the turn ends.
pub struct RoomChecks {
    pusher: RoomPusher,
    peer: Arc<crate::link::Peer>,
}

impl RoomChecks {
    pub fn check(
        &self,
        check: &crate::wire::RoomCheck,
    ) -> Result<crate::wire::Proof, &'static str> {
        let peer = self.peer.clone();
        let check = check.clone();
        self.pusher
            .bounded(async move { peer.send_room_check(&check).await })
    }
}

impl Drop for RoomChecks {
    fn drop(&mut self) {
        self.peer.connection().close(crate::link::IDLE.into(), &[]);
    }
}

pub struct PendingMessage {
    runtime: tokio::runtime::Handle,
    link: Arc<Link>,
    id: EndpointId,
    addrs: Vec<SocketAddr>,
    app: String,
    body: String,
    timeout: Duration,
}

impl PendingMessage {
    pub fn wait(self) -> Result<crate::handler::Reply, &'static str> {
        let timeout = self.timeout;
        self.wait_timeout(timeout)
    }

    pub fn wait_timeout(self, timeout: Duration) -> Result<crate::handler::Reply, &'static str> {
        let (sender, receiver) = sync_channel(1);
        self.runtime.spawn(async move {
            let result = async {
                let peer = self.link.peer(self.id, &self.addrs).await?;
                self.link.check_app_together()?;
                peer.send_app(&self.app, &self.body).await
            }
            .await;
            let _ = sender.send(result);
        });
        wait(receiver, timeout, "the message did not finish in time")?
    }
}

pub struct PendingAccept {
    pub computer: Computer,
    runtime: tokio::runtime::Handle,
    link: Arc<Link>,
    record: crate::membership::SignedRecord,
    to: Vec<crate::fleet_db::Recipient>,
}

impl PendingAccept {
    pub fn wait(self) -> Result<usize, &'static str> {
        let (sender, receiver) = sync_channel(1);
        self.runtime.spawn(async move {
            let delivered = join::deliver(&self.link, &self.record, &self.to).await;
            let _ = sender.send(delivered);
        });
        wait(receiver, WAIT, STILL_TELLING)
    }
}

pub struct PendingNetworkRecord {
    record: crate::fleet::FleetRecord,
    /// The one that began its epoch, for a member that missed it.
    recovery: Option<crate::fleet::FleetRecord>,
    runtime: tokio::runtime::Handle,
    link: Arc<Link>,
    to: Vec<crate::fleet_db::Recipient>,
}

impl PendingNetworkRecord {
    pub fn wait(self) -> Result<usize, &'static str> {
        let (sender, receiver) = sync_channel(1);
        self.runtime.spawn(async move {
            let sent = Arc::new((self.record, self.recovery));
            let delivered = tell_each(&self.link, self.to, move |peer| {
                let sent = sent.clone();
                async move {
                    let (record, recovery) = &*sent;
                    peer.send_network_after(record, recovery.as_ref())
                        .await
                        .is_ok()
                }
            })
            .await;
            let _ = sender.send(delivered);
        });
        wait(receiver, WAIT, STILL_TELLING)
    }
}

pub struct PendingModeration {
    records: Arc<[crate::moderation::ModerationRecord]>,
    runtime: tokio::runtime::Handle,
    link: Arc<Link>,
    to: Vec<crate::fleet_db::Recipient>,
}

impl PendingModeration {
    pub fn wait(self) -> Result<usize, &'static str> {
        let (sender, receiver) = sync_channel(1);
        self.runtime.spawn(async move {
            let sent = self.records;
            let delivered = tell_each(&self.link, self.to, move |peer| {
                let records = sent.clone();
                async move { crate::moderation_link::hand_over(&peer, &records).await }
            })
            .await;
            let _ = sender.send(delivered);
        });
        wait(receiver, WAIT, STILL_TELLING)
    }
}

pub struct PendingParticipants {
    records: Arc<[crate::participant::Record]>,
    runtime: tokio::runtime::Handle,
    link: Arc<Link>,
    to: Vec<crate::fleet_db::Recipient>,
}

impl PendingParticipants {
    pub fn wait(self) -> Result<usize, &'static str> {
        let (sender, receiver) = sync_channel(1);
        self.runtime.spawn(async move {
            let sent = self.records;
            let delivered = tell_each(&self.link, self.to, move |peer| {
                let records = sent.clone();
                async move { crate::participant_link::hand_over(&peer, &records).await }
            })
            .await;
            let _ = sender.send(delivered);
        });
        wait(receiver, WAIT, STILL_TELLING)
    }
}

/// What a network's founder is being told; it goes on whether or not anyone waits.
pub struct PendingFounder {
    receiver: Receiver<Result<(), &'static str>>,
}

impl PendingFounder {
    pub fn wait(self) -> Result<(), &'static str> {
        wait(self.receiver, WAIT, "the computer did not answer")?
    }
}

pub struct PendingLinked {
    copy: Arc<crate::link_ask::LinkedCopy>,
    runtime: tokio::runtime::Handle,
    link: Arc<Link>,
    to: Vec<crate::fleet_db::Recipient>,
}

impl PendingLinked {
    pub fn wait(self) -> Result<usize, &'static str> {
        let (sender, receiver) = sync_channel(1);
        self.runtime.spawn(async move {
            let sent = self.copy;
            let delivered = tell_each(&self.link, self.to, move |peer| {
                let copy = sent.clone();
                async move { peer.send_linked(&copy).await.is_ok() }
            })
            .await;
            let _ = sender.send(delivered);
        });
        wait(receiver, WAIT, STILL_TELLING)
    }
}

/// Cards being signed; it goes on whether or not anyone waits.
pub struct PendingCards {
    receiver: Receiver<Result<Vec<crate::member_card::MemberCard>, &'static str>>,
}

impl PendingCards {
    pub fn wait(self) -> Result<Vec<crate::member_card::MemberCard>, &'static str> {
        wait(self.receiver, WAIT, "still asking the network's admitters")?
    }
}

pub struct PendingCardsPassed {
    cards: Arc<[crate::member_card::MemberCard]>,
    runtime: tokio::runtime::Handle,
    link: Arc<Link>,
    to: Vec<crate::fleet_db::Recipient>,
}

impl PendingCardsPassed {
    pub fn wait(self) -> Result<usize, &'static str> {
        let (sender, receiver) = sync_channel(1);
        self.runtime.spawn(async move {
            let sent = self.cards;
            let delivered = tell_each(&self.link, self.to, move |peer| {
                let cards = sent.clone();
                async move { crate::linked_link::hand_cards(&peer, &cards).await }
            })
            .await;
            let _ = sender.send(delivered);
        });
        wait(receiver, WAIT, STILL_TELLING)
    }
}

/// Runs `tell` with each member it can reach, eight at once, and counts those it was true for.
async fn tell_each<F>(
    link: &Arc<Link>,
    to: Vec<crate::fleet_db::Recipient>,
    tell: impl Fn(crate::link::Peer) -> F + Clone + Send + 'static,
) -> usize
where
    F: Future<Output = bool> + Send + 'static,
{
    let mut sends = JoinSet::new();
    let mut told = 0;
    for (key, addrs) in to {
        // Drain before spawning so no more than eight sends (or tasks) are live.
        if sends.len() == 8 && matches!(sends.join_next().await, Some(Ok(true))) {
            told += 1;
        }
        let (link, tell) = (link.clone(), tell.clone());
        sends.spawn(async move {
            match link.peer(key, &addrs).await {
                Ok(peer) => tell(peer).await,
                Err(_) => false,
            }
        });
    }
    while let Some(result) = sends.join_next().await {
        told += usize::from(matches!(result, Ok(true)));
    }
    told
}

pub struct PendingWorkTogether {
    pub record: crate::work_together::WorkTogetherRecord,
    runtime: tokio::runtime::Handle,
    link: Arc<Link>,
    to: Vec<crate::fleet_db::Recipient>,
}

impl PendingWorkTogether {
    pub fn wait(self) -> Result<usize, &'static str> {
        let (sender, receiver) = sync_channel(1);
        self.runtime.spawn(async move {
            let mut delivered = 0;
            for (key, addrs) in self.to {
                if let Ok(peer) = self.link.peer(key, &addrs).await
                    && peer.send_work_together(&self.record).await.is_ok()
                {
                    delivered += 1;
                }
            }
            let _ = sender.send(delivered);
        });
        wait(receiver, WAIT, STILL_TELLING)
    }
}

pub struct PendingSend {
    runtime: tokio::runtime::Handle,
    link: Arc<Link>,
    id: EndpointId,
    addrs: Vec<SocketAddr>,
    app: String,
    name: String,
    file: std::fs::File,
    size: u64,
    timeout: Duration,
}

impl PendingSend {
    pub fn wait(self) -> Result<u64, &'static str> {
        let (sender, receiver) = sync_channel(1);
        self.runtime.spawn(async move {
            let result = async {
                let peer = self.link.peer(self.id, &self.addrs).await?;
                self.link.check_app_together()?;
                peer.send_file(&self.app, &self.name, self.file, self.size)
                    .await?;
                Ok(self.size)
            }
            .await;
            let _ = sender.send(result);
        });
        wait(receiver, self.timeout, "the send did not finish in time")?
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(driver) = self.driver.take() {
            let _ = driver.join();
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn drive(
    link: Arc<Link>,
    key: SecretKey,
    db: Arc<Mutex<FleetDb>>,
    mut stop: oneshot::Receiver<()>,
    records: Option<watch::Receiver<Option<ComputerRecord>>>,
    ended: Arc<AtomicBool>,
    published: Arc<AtomicU64>,
    on_record: Option<Arc<dyn Fn() + Send + Sync>>,
    signs: Option<Signs>,
    catch_up: Duration,
) {
    let (sender, mut events) = mpsc::channel(64);
    let server = link.serve(sender);
    let mut joins = JoinSet::new();
    let topics = records.is_some();
    if let Some(mut records) = records {
        let rejoin_link = link.clone();
        joins.spawn(async move {
            let mut wait = REJOIN_FIRST;
            let mut synced = tokio::time::Instant::now();
            loop {
                tokio::time::sleep(wait).await;
                let neighbors = rejoin_link.topic_neighbors().len();
                let full = neighbors >= crate::fleet_topic::FIRST_CONTACTS;
                // A few neighbours may be a small group that formed apart from the others.
                let refill = !full && synced.elapsed() >= rejoin_link.limits().topic_refill;
                if neighbors == 0 || refill {
                    let _ = rejoin_link.sync_topic().await;
                }
                // Gossip replaces a lost neighbour itself, so a full set starts the wait again.
                if neighbors == 0 || refill || full {
                    synced = tokio::time::Instant::now();
                }
                wait = if neighbors == 0 {
                    (wait * 2).min(REJOIN_MAX)
                } else {
                    REJOIN_FIRST
                };
            }
        });
        let (asker_link, asker_db, asker_hook) = (link.clone(), db.clone(), on_record.clone());
        joins.spawn(async move {
            crate::catch_up_link::run(&asker_link, &asker_db, asker_hook.as_ref()).await
        });
        let (publisher_link, publisher_key) = (link.clone(), key.clone());
        joins.spawn(async move {
            let mut announcer = crate::topic::Announcer::new();
            loop {
                let current = now();
                if let Some(record) = announcer.due(current) {
                    let announcement = crate::topic::announce(&record, &publisher_key);
                    let _ = publisher_link
                        .broadcast(&crate::topic::TopicMessage::Announcement(announcement))
                        .await;
                }
                let delay = announcer
                    .next_due(now())
                    .map(|due| Duration::from_secs_f64((due - now()).max(0.0)));
                tokio::select! {
                    changed = records.changed() => {
                        if changed.is_err() { break; }
                        let record = records.borrow_and_update().clone();
                        if let Some(record) = record {
                            published.fetch_add(1, Ordering::Relaxed);
                            announcer.changed(record);
                        }
                    }
                    _ = async {
                        match delay {
                            Some(delay) => tokio::time::sleep(delay).await,
                            None => std::future::pending().await,
                        }
                    } => {}
                }
            }
        });
    } else {
        let (teller_link, teller_db) = (link.clone(), db.clone());
        joins.spawn(async move { tell_work_together(&teller_link, &teller_db).await });
        let (asker_link, asker_db, asker_hook) = (link.clone(), db.clone(), on_record.clone());
        joins.spawn(async move {
            let last = Mutex::default();
            catch_up_in_turn(
                || catch_up_round(&asker_link, &asker_db, asker_hook.as_ref()),
                || crate::linked_link::round(&asker_link, &asker_db, &last),
                catch_up_pause(catch_up),
            )
            .await;
        });
        // Apart from the two above: a member that is slow to hand over its records never delays a
        // newer network record.
        let (reader_link, reader_db) = (link.clone(), db.clone());
        joins.spawn(async move {
            let moderation = crate::moderation_link::Reading::default();
            let names = crate::participant_link::Reading::default();
            catch_up_in_turn(
                || async {
                    crate::moderation_link::round(&reader_link, &reader_db, &moderation).await;
                    reader_link.moderation_round_done();
                },
                || crate::participant_link::round(&reader_link, &reader_db, &names),
                catch_up_pause(catch_up),
            )
            .await;
        });
    }
    let stopped = loop {
        tokio::select! {
            _ = &mut stop => break true,
            _ = link.membership_changed() => link.refresh_membership(&db),
            event = events.recv() => match event {
                Some(Event::Join { connection, .. }) => {
                    let (link, key, db) = (link.clone(), key.clone(), db.clone());
                    joins.spawn(async move {
                        if let Ok(Some(record)) = join::answer(&link, &key, &db, connection, now()).await {
                            let _ = link.broadcast(&crate::topic::TopicMessage::Record(record)).await;
                        }
                    });
                }
                Some(Event::Record { record, connection, .. }) => {
                    let applied = join::apply_arrived(&link, &db, &record, now(), &connection);
                    link.refresh_together_from(&db);
                    if !topics && matches!(applied, Ok(crate::fleet_db::Applied::LeftFleet)) {
                        break true;
                    }
                }
                Some(Event::Computer { record, .. }) => {
                    let _ = join::apply_computer(&link, &db, &record);
                    link.refresh_together_from(&db);
                }
                Some(Event::Network { record, held, .. }) => {
                    let stored = store_network_record(&db, &record);
                    let _ = held.send(stored || !newer_than_held(&db, &record));
                    if stored {
                        link.refresh_membership(&db);
                    }
                    if stored && let Some(hook) = &on_record {
                        hook();
                    }
                }
                Some(Event::WorkTogether { from, record }) => {
                    if record.body.key == from.to_string()
                        && let Ok(mut db) = db.lock()
                    {
                        let _ = db.apply_work_together(&record, &from);
                        link.refresh_together(&db);
                    }
                    link.refresh_together_from(&db);
                }
                Some(Event::Moderation { from, record, held }) => {
                    let applied = db
                        .lock()
                        .ok()
                        .and_then(|mut db| db.apply_moderation(&record, &from).ok());
                    let _ = held.send(applied.is_some());
                    if applied == Some(true)
                        && matches!(record.body.act, crate::moderation::Act::Remove { .. })
                    {
                        link.refresh_membership(&db);
                    }
                }
                Some(Event::Participant { from, record, held }) => {
                    let applied = db
                        .lock()
                        .ok()
                        .and_then(|mut db| db.apply_participant(&record, &from).ok());
                    let _ = held.send(applied.is_some());
                }
                Some(Event::MemberCardsFor { keys, signed }) => {
                    // Asked before the store is locked: it reads that store too.
                    let cards = signs
                        .as_ref()
                        .is_none_or(|signs| signs())
                        .then(|| db.lock().ok())
                        .flatten()
                        .and_then(|db| db.sign_member_cards(&key, &keys, now()).ok());
                    let _ = signed.send(cards);
                }
                Some(Event::Arrived { from, app, name, size }) => {
                    let key = from.to_string();
                    if let Some(network) = link.together_network() {
                        let computer = db.lock().ok().and_then(|db| db.computer(&key).ok())
                            .and_then(|computer| computer.name).unwrap_or_else(|| key.clone());
                        if let Some(deliveries) = link.deliveries()
                            && let Ok(mut db) = deliveries.lock()
                        {
                            let _ = db.add_arrival(&app, &name, size, &computer, &key, now(), network, "internal");
                        }
                    } else if let Ok(mut db) = db.lock() {
                        let computer = db.computer(&key).ok()
                            .and_then(|computer| computer.name).unwrap_or_else(|| key.clone());
                        let network = db.fleet().ok().flatten().map(|record| record.body.id).unwrap_or_default();
                        let _ = db.add_arrival(&app, &name, size, &computer, &key, now(), &network, "personal");
                    }
                }
                Some(_) => {},
                None => break false,
            },
            _ = joins.join_next(), if !joins.is_empty() => {},
        }
    };
    ended.store(true, Ordering::Release);
    if !stopped {
        let _ = (&mut stop).await;
    }
    server.abort();
    joins.abort_all();
    let _ = tokio::time::timeout(Duration::from_secs(1), link.close()).await;
}

/// Stores a network record another member sent, when `fleet::accept` takes it.
pub(crate) fn store_network_record(
    db: &Mutex<FleetDb>,
    record: &crate::fleet::FleetRecord,
) -> bool {
    let Ok(mut db) = db.lock() else {
        return false;
    };
    if db.store_record(record).is_err() {
        return false;
    }
    true
}

/// Asks a member for a newer record of the network than the one stored here.
pub(crate) async fn ask_newer(
    db: &Mutex<FleetDb>,
    peer: &crate::link::Peer,
) -> Result<Option<crate::link::NewerNetwork>, &'static str> {
    let held = db
        .lock()
        .map_err(|_| "fleet.db could not be read")?
        .fleet()?;
    let body = held.ok_or("not in a fleet")?.body;
    peer.ask_network_version(&body.id, body.epoch, body.version)
        .await
}

/// Stores what a member answered, a recovery before the record that follows it. Whether either was
/// kept.
pub(crate) fn store_newer(db: &Mutex<FleetDb>, newer: &crate::link::NewerNetwork) -> bool {
    let recovered = newer
        .recovery
        .as_ref()
        .is_some_and(|recovery| store_network_record(db, recovery));
    store_network_record(db, &newer.record) || recovered
}

/// Whether `record` is this network's and newer than the one held, or that can't be told.
fn newer_than_held(db: &Mutex<FleetDb>, record: &crate::fleet::FleetRecord) -> bool {
    let held = db.lock().ok().and_then(|db| db.fleet().ok().flatten());
    held.is_none_or(|held| {
        held.body.id == record.body.id
            && (held.body.epoch, held.body.version) < (record.body.epoch, record.body.version)
    })
}

/// Sends this computer's stored working-together choice to each other member once, as the link
/// starts: the choice may have been signed while Radio was stopped. A member that holds it
/// already ignores it, and one that is off now hears it at the next start.
async fn tell_work_together(link: &Link, db: &Mutex<FleetDb>) {
    // Read again for each member: the choice may change while an earlier one is dialed.
    let stored = || {
        let db = db.lock().ok()?;
        db.own_work_together().ok().flatten()
    };
    if stored().is_none() {
        return;
    }
    let peers = db
        .lock()
        .ok()
        .and_then(|db| db.network_peers(&link.id()).ok());
    for (key, addrs) in peers.unwrap_or_default() {
        // As in a catch-up round, a pooled connection would keep the member's inbound slot.
        if let Ok(peer) = link.dial(key, &addrs).await {
            if let Some(record) = stored() {
                let _ = peer.send_work_together(&record).await;
            }
            peer.connection().close(crate::link::IDLE.into(), &[]);
        }
    }
}

/// The members to ask, in the order of `keys` and once each, leaving out this computer and any key
/// that is not an accepted computer here.
pub(crate) fn ask_order<'a>(
    keys: impl IntoIterator<Item = &'a String>,
    own: &EndpointId,
    peers: &[crate::fleet_db::Recipient],
) -> Vec<crate::fleet_db::Recipient> {
    let mut order: Vec<crate::fleet_db::Recipient> = Vec::new();
    for key in keys {
        let Some(key) = crate::fleet::public_key(key) else {
            continue;
        };
        if key == *own || order.iter().any(|(asked, _)| *asked == key) {
            continue;
        }
        if let Some(peer) = peers.iter().find(|(peer, _)| *peer == key) {
            order.push(peer.clone());
        }
    }
    order
}

/// Begins `order` after the one that was done last. A round may be cut off, and those at the end
/// would otherwise never have their turn.
pub(crate) fn begin_after(order: &mut [crate::fleet_db::Recipient], last: Option<EndpointId>) {
    if let Some(at) = order.iter().position(|(key, _)| Some(*key) == last) {
        order.rotate_left(at + 1);
    }
}

/// Asks the founder, then each admitter, for a network record newer than the stored one, and
/// stores the first newer answer. Any failure moves on to the next one. Then it asks one other member,
/// an admitter too, whatever these said: once the recovery key has replaced the founder this computer knows, that one
/// may be gone, or a thief who answers that nothing is newer. So a recovery goes from member to member.
async fn catch_up_round(
    link: &Link,
    db: &Mutex<FleetDb>,
    on_record: Option<&Arc<dyn Fn() + Send + Sync>>,
) {
    let own = link.id();
    let Some((order, others)) = db.lock().ok().and_then(|db| {
        let body = db.fleet().ok().flatten()?.body;
        let mut others = db.network_peers(&own).ok()?;
        let keys = std::iter::once(&body.founder).chain(&body.admitters);
        let order = ask_order(keys, &own, &others);
        // The first of these is always asked, and may be the last that is.
        others.retain(|peer| Some(peer) != order.first());
        Some((order, others))
    }) else {
        return;
    };
    for order in [order, one_of(others, crate::catch_up_link::random())] {
        ask_in_order(
            order,
            |key, addrs| async move {
                // A pooled connection would occupy an answerer's inbound slot between rounds.
                let peer = link.dial(key, &addrs).await?;
                let answer = ask_newer(db, &peer).await;
                peer.connection().close(crate::link::IDLE.into(), &[]);
                answer
            },
            |newer| {
                let stored = store_newer(db, newer);
                if stored {
                    link.refresh_membership(db);
                }
                if stored && let Some(hook) = on_record {
                    hook();
                }
                stored
            },
        )
        .await;
    }
}

/// The one of `peers` that `random` falls on, and none of none.
fn one_of(
    mut peers: Vec<crate::fleet_db::Recipient>,
    random: u64,
) -> Vec<crate::fleet_db::Recipient> {
    if peers.is_empty() {
        return peers;
    }
    let at = (random % peers.len() as u64) as usize;
    vec![peers.swap_remove(at)]
}

async fn ask_in_order<T, A, F>(
    order: Vec<crate::fleet_db::Recipient>,
    mut ask: A,
    mut store: impl FnMut(&T) -> bool,
) where
    A: FnMut(EndpointId, Vec<SocketAddr>) -> F,
    F: Future<Output = Result<Option<T>, &'static str>>,
{
    for (key, addrs) in order {
        match ask(key, addrs).await {
            // An answer this computer cannot store is no answer: ask the next one.
            Ok(Some(newer)) => {
                if store(&newer) {
                    return;
                }
            }
            Ok(None) => return,
            Err(_) => {}
        }
    }
}

fn catch_up_pause(window: Duration) -> Duration {
    let window = window.max(Duration::from_secs(1));
    window + window / 20
}

/// Runs `first` at once and again after each `pause`, and `second` in the pause. The next `first` is
/// never late: it cuts off a `second` that is still running. The two take turns because one member
/// may hold only `Limits::per_key` of another's inbound places, and each round dials its own.
async fn catch_up_in_turn<F, S>(
    mut first: impl FnMut() -> F,
    mut second: impl FnMut() -> S,
    pause: Duration,
) where
    F: Future<Output = ()>,
    S: Future<Output = ()>,
{
    loop {
        first().await;
        let second = tokio::time::timeout(pause, second());
        let _ = tokio::join!(tokio::time::sleep(pause), second);
    }
}

pub(crate) fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn open_file(name: &str, path: &Path) -> Result<(std::fs::File, u64), &'static str> {
    if !crate::wire::file_name(name) {
        return Err("not a file name");
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| "the file could not be opened")?;
    let metadata = file
        .metadata()
        .map_err(|_| "the file could not be opened")?;
    if !metadata.is_file() {
        return Err("not a regular file");
    }
    if metadata.len() > crate::wire::FILE_CAP {
        return Err("the file is larger than 64 MiB");
    }
    Ok((file, metadata.len()))
}

fn wait<T>(
    receiver: Receiver<T>,
    timeout: Duration,
    message: &'static str,
) -> Result<T, &'static str> {
    receiver.recv_timeout(timeout).map_err(|error| match error {
        RecvTimeoutError::Timeout => message,
        RecvTimeoutError::Disconnected => "the link stopped",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn a_one_shot_join_gate_allows_only_the_inviter_outbound() {
        use crate::{
            admit::Gate,
            endpoint::{Alpns, NET_ALPN, NET_JOIN_ALPN},
        };
        use iroh::{
            EndpointAddr,
            endpoint::{BeforeConnectOutcome, EndpointHooks, Side},
        };
        let inviter = SecretKey::generate().public();
        let other = SecretKey::generate().public();
        let admission = Arc::new(Closed { inviter });
        assert_eq!(
            admission.standing(&inviter),
            crate::admit::Standing::Refused
        );
        assert_eq!(admission.standing(&other), crate::admit::Standing::Refused);
        assert!(!admission.join_open());
        assert_eq!(admission.fleet(), None);
        let gate = Gate::new(admission, Limits::default()).with_alpns(Alpns::NETWORK);
        assert!(!gate.join_allowed(&inviter, Side::Server));
        assert!(!gate.join_allowed(&other, Side::Server));
        assert!(!gate.join_allowed(&other, Side::Client));
        assert!(gate.join_allowed(&inviter, Side::Client));
        for (key, allowed) in [(inviter, true), (other, false)] {
            let remote = EndpointAddr::from(key);
            assert_eq!(
                matches!(
                    gate.before_connect(&remote, NET_JOIN_ALPN).await,
                    BeforeConnectOutcome::Accept
                ),
                allowed,
            );
            assert!(matches!(
                gate.before_connect(&remote, NET_ALPN).await,
                BeforeConnectOutcome::Reject
            ));
            for alpn in [crate::endpoint::JOIN_ALPN, crate::endpoint::GOSSIP_ALPN] {
                assert!(matches!(
                    gate.before_connect(&remote, alpn).await,
                    BeforeConnectOutcome::Reject
                ));
            }
        }
    }

    #[test]
    fn a_file_wait_uses_its_timeout_sentence() {
        let (_sender, receiver) = sync_channel::<()>(1);
        assert_eq!(
            wait(receiver, Duration::ZERO, "the send did not finish in time"),
            Err("the send did not finish in time")
        );
    }

    #[test]
    fn a_source_fifo_open_does_not_wait_for_a_writer() {
        use std::os::unix::ffi::OsStrExt;
        let path = std::env::temp_dir().join(format!("radio-node-pipe-{}", std::process::id()));
        let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: the path is NUL-terminated and valid for the call.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        let (sent, received) = sync_channel(1);
        let worker_path = path.clone();
        let worker = std::thread::spawn(move || {
            let _ = sent.send(open_file("letter", &worker_path).err());
        });
        let result = received.recv_timeout(Duration::from_secs(2));
        std::fs::remove_file(path).unwrap();
        assert_eq!(result, Ok(Some("not a regular file")));
        worker.join().unwrap();
    }

    #[test]
    fn file_prechecks_reject_invalid_names_sources_and_size() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("radio-node-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("source");
        std::fs::write(&path, b"hello").unwrap();
        for name in ["../x", "a/b", ".hidden", "", &"x".repeat(256), "line\nfeed"] {
            assert_eq!(open_file(name, &path).err(), Some("not a file name"));
        }
        let link = dir.join("link");
        symlink(&path, &link).unwrap();
        assert_eq!(
            open_file("letter", &link).err(),
            Some("the file could not be opened")
        );
        assert_eq!(open_file("letter", &dir).err(), Some("not a regular file"));
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(crate::wire::FILE_CAP + 1)
            .unwrap();
        assert_eq!(
            open_file("letter", &path).err(),
            Some("the file is larger than 64 MiB")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_wait_times_out_with_the_delivery_phrase() {
        let (sender, receiver) = sync_channel::<()>(1);
        assert_eq!(
            wait(receiver, Duration::ZERO, STILL_TELLING),
            Err(STILL_TELLING)
        );
        assert!(sender.send(()).is_err());
        assert_eq!(WAIT, Duration::from_secs(110));
    }

    #[test]
    fn a_send_spawned_after_runtime_shutdown_reports_the_link_stopped() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let handle = runtime.handle().clone();
        drop(runtime);
        let (sender, receiver) = sync_channel(1);
        handle.spawn(async move {
            let _ = sender.send(Ok::<_, &'static str>(0u64));
        });
        assert_eq!(
            wait(
                receiver,
                Duration::from_secs(1),
                "the send did not finish in time"
            ),
            Err("the link stopped")
        );
    }

    #[test]
    fn a_disconnected_wait_reports_the_link_stopped() {
        let (sender, receiver) = sync_channel::<()>(1);
        drop(sender);
        assert_eq!(wait(receiver, WAIT, STILL_TELLING), Err("the link stopped"));
    }

    async fn check_round(
        answers: impl IntoIterator<Item = Result<Option<crate::fleet::FleetRecord>, &'static str>>,
        stores: &[bool],
        expected: usize,
    ) {
        let keys: [EndpointId; 3] = std::array::from_fn(|_| SecretKey::generate().public());
        let mut asked = Vec::new();
        let mut answers = answers.into_iter();
        let mut stores = stores.iter();
        ask_in_order(
            keys.map(|key| (key, vec![])).into(),
            |key, _| {
                asked.push(key);
                std::future::ready(answers.next().unwrap_or(Err("no answer")))
            },
            |_| *stores.next().unwrap(),
        )
        .await;
        assert_eq!(asked, &keys[..expected]);
        assert_eq!(stores.len(), 0);
    }

    #[test]
    fn one_other_member_is_asked_and_each_has_its_turn() {
        let peers: Vec<_> = (0..3)
            .map(|_| (SecretKey::generate().public(), vec![]))
            .collect();
        for (random, at) in [(0, 0), (1, 1), (5, 2), (u64::MAX, 0)] {
            assert_eq!(one_of(peers.clone(), random), [peers[at].clone()]);
        }
        assert_eq!(one_of(vec![], 7), []);
    }

    #[tokio::test]
    async fn catch_up_skips_an_error() {
        check_round([Err("unreachable"), Ok(None)], &[], 2).await;
    }

    #[tokio::test]
    async fn catch_up_stops_when_current() {
        check_round([Ok(None)], &[], 1).await;
    }

    #[tokio::test]
    async fn catch_up_stops_after_storing() {
        let (record, _) = crate::fleet::found(&SecretKey::generate(), "garden").unwrap();
        check_round([Ok(Some(record))], &[true], 1).await;
    }

    #[tokio::test]
    async fn catch_up_skips_a_refused_record() {
        let (record, _) = crate::fleet::found(&SecretKey::generate(), "garden").unwrap();
        check_round(
            [Ok(Some(record.clone())), Ok(Some(record))],
            &[false, true],
            2,
        )
        .await;
    }

    #[tokio::test]
    async fn catch_up_tries_every_key_on_errors() {
        check_round([Err("unreachable"), Err("busy"), Err("reset")], &[], 3).await;
    }

    #[test]
    fn catch_up_pause_leaves_room_after_the_window() {
        assert_eq!(
            catch_up_pause(Duration::from_secs(600)),
            Duration::from_secs(630)
        );
        assert_eq!(
            catch_up_pause(Duration::from_secs(2)),
            Duration::from_millis(2100)
        );
        assert_eq!(catch_up_pause(Duration::ZERO), Duration::from_millis(1050));
    }

    #[tokio::test(start_paused = true)]
    async fn rounds_in_turn_never_overlap_and_the_first_is_never_late() {
        // How long the second one takes, and whether it ends before it is cut off.
        for (seconds, ends) in [(5, true), (5_000, false)] {
            let log = Arc::new(Mutex::new(Vec::new()));
            let start = tokio::time::Instant::now();
            let note = |what: &'static str| {
                let log = log.clone();
                move || log.lock().unwrap().push((what, start.elapsed().as_secs()))
            };
            let first = || {
                let (begins, ends) = (note("first"), note("first ends"));
                async move {
                    begins();
                    tokio::time::sleep(Duration::from_secs(10)).await;
                    ends();
                }
            };
            let second = || {
                let (begins, ends) = (note("second"), note("second ends"));
                async move {
                    begins();
                    tokio::time::sleep(Duration::from_secs(seconds)).await;
                    ends();
                }
            };
            let rounds = catch_up_in_turn(first, second, Duration::from_secs(600));
            let _ = tokio::time::timeout(Duration::from_secs(615), rounds).await;
            let mut expected = vec![("first", 0), ("first ends", 10), ("second", 10)];
            if ends {
                expected.push(("second ends", 15));
            }
            expected.push(("first", 610));
            assert_eq!(*log.lock().unwrap(), expected);
        }
    }

    #[test]
    fn a_catch_up_asks_each_key_it_can_reach_once_and_in_order() {
        let [own, founder, first, second, stranger] =
            std::array::from_fn(|_| SecretKey::generate().public());
        let keys =
            [founder, second, own, first, founder, stranger, second].map(|key| key.to_string());
        let near: Vec<SocketAddr> = vec!["127.0.0.1:7000".parse().unwrap()];
        let peers = vec![
            (first, near.clone()),
            (own, vec![]),
            (second, vec![]),
            (founder, near.clone()),
        ];
        assert_eq!(
            ask_order(&keys, &own, &peers),
            vec![(founder, near.clone()), (second, vec![]), (first, near)]
        );
        assert!(ask_order(&keys, &own, &[]).is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_catch_up_stores_only_a_newer_record_of_the_same_network() {
        let dir = std::env::temp_dir().join(format!(
            "radio-node-catch-up-{}-{}",
            std::process::id(),
            SecretKey::generate().public()
        ));
        let founder = SecretKey::generate();
        let network = crate::fleet::new_network_id().unwrap();
        let db = Arc::new(Mutex::new(FleetDb::open(&dir.join("fleet.db")).unwrap()));
        let (original, newer) = {
            let mut db = db.lock().unwrap();
            db.found_network(&founder, &network, "garden", &dir.join("recovery.key"))
                .unwrap();
            let original = db
                .relay_record(&founder, vec!["https://relay.example/".into()], vec![])
                .unwrap();
            db.store_record(&original).unwrap();
            let newer = db
                .relay_record(&founder, original.body.relays.clone(), vec![7])
                .unwrap();
            (original, newer)
        };
        let link = Link::bind(
            SecretKey::generate(),
            &["127.0.0.1:0".parse().unwrap()],
            db.clone() as Arc<dyn Admission>,
            Limits::default(),
            Local {
                rooms: None,
                room_cache: None,
                rooms_only: false,
                shared: Arc::default(),
                deliveries: None,
                name: "garden".into(),
                sha: "b".repeat(64),
                clients: None,
            },
            Arc::new(crate::handler::NoHandlers),
        )
        .await
        .unwrap();
        let (foreign, _) = crate::fleet::found(&founder, "orchard").unwrap();
        let mut forged = newer.clone();
        forged.body.version += 1;
        let stranger = crate::fleet::sign(
            newer.body.clone(),
            crate::fleet::Signer::Founder,
            &SecretKey::generate(),
        );
        for refused in [&foreign, &forged, &stranger, &original] {
            assert!(!store_network_record(&db, refused));
            assert_eq!(db.lock().unwrap().fleet().unwrap(), Some(original.clone()));
        }
        assert!(store_network_record(&db, &newer));
        assert_eq!(db.lock().unwrap().fleet().unwrap(), Some(newer.clone()));
        assert!(!store_network_record(&db, &newer));
        link.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
