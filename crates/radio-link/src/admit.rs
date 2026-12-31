use std::{
    collections::{HashMap, HashSet},
    fmt,
    os::fd::OwnedFd,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use iroh::{
    EndpointAddr, EndpointId,
    endpoint::{
        AfterHandshakeOutcome, BeforeConnectOutcome, Connection, EndpointHooks, Side, VarInt,
        WeakConnectionHandle,
    },
};

use tokio::time::Instant;

use crate::{
    endpoint::Alpns,
    fleet_db::FleetDb,
    link::REFUSED,
    topic_rate::{self, TopicRates},
};

/// The most bytes read from a refusal's close reason.
pub const REFUSAL_MAX: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Accepted,
    Refused,
    Unknown,
}

/// Never call `close_key` while holding a lock used by `standing`, `refusal` or `join_open`; apply the change, release the lock, then close the key.
pub trait Admission: Send + Sync + 'static {
    fn standing(&self, key: &EndpointId) -> Standing;
    /// What a refused computer is told in the close reason: the one signed record about it,
    /// or nothing.
    fn refusal(&self, _key: &EndpointId) -> Vec<u8> {
        Vec::new()
    }
    /// Whether the refusal newly kept a record.
    fn refused(&self, _from: &EndpointId, _reason: &[u8]) -> bool {
        false
    }
    fn refused_by_relay(&self, _reason: &str) -> bool {
        false
    }
    /// An outbound join permission grants no inbound or member access.
    fn join_dial_allowed(&self, key: &EndpointId) -> bool {
        self.standing(key) != Standing::Refused
    }
    fn join_open(&self) -> bool;
    fn waiting(&self, _key: &EndpointId) -> bool {
        false
    }
    fn fleet(&self) -> Option<String>;
    fn name(&self, _key: &EndpointId) -> Option<String> {
        None
    }
    fn addrs(&self, _key: &EndpointId) -> Vec<std::net::SocketAddr> {
        Vec::new()
    }
    fn computer_record(
        &self,
        _own: &EndpointId,
        _key: &EndpointId,
    ) -> Option<crate::computer_record::ComputerRecord> {
        None
    }
    fn delivery_folder(&self, _app: &str) -> Option<crate::fleet_db::DeliveryFolder> {
        None
    }
    /// A dial to `key` worked over `addr`.
    fn used(&self, _key: &EndpointId, _addr: std::net::SocketAddr) {}
    /// A local member connection began or ended now.
    fn seen(&self, _key: &EndpointId) {}
    fn status_file(&self) -> Option<std::path::PathBuf> {
        None
    }
    /// The network record this computer stores, for a member's catch-up.
    fn network_record(&self) -> Option<crate::fleet::FleetRecord> {
        None
    }
    /// The record with which the recovery key began `epoch`, when this computer kept it.
    fn recovery_record(&self, _epoch: u64) -> Option<crate::fleet::FleetRecord> {
        None
    }
    /// What this computer holds of the personal network, for another computer's catch-up.
    fn catch_up_digest(&self, _own: &EndpointId) -> Option<crate::catch_up::Digest> {
        None
    }
    fn catch_up_entries(&self, _own: &EndpointId) -> Option<Vec<crate::catch_up::Entry>> {
        None
    }
    fn catch_up_reply(
        &self,
        _own: &EndpointId,
        _wanted: &[crate::catch_up::Wanted],
    ) -> Option<crate::catch_up::Reply> {
        None
    }
    /// The moderation records this computer kept after place `after`, for another member.
    /// Without the mutes of linked networks' members unless `_linked_mutes`.
    fn moderation_page(&self, _after: u64, _linked_mutes: bool) -> Option<crate::moderation::Page> {
        None
    }
    /// The names and vouches this computer took after place `after`, for another member.
    fn participant_page(&self, _after: u64) -> Option<crate::participant::Page> {
        None
    }
    /// Whether an ask to link with this network now waits for its founder here.
    fn link_ask(&self, _from: &EndpointId, _ask: &crate::link_ask::LinkAsk) -> bool {
        false
    }
    /// Whether no ask of `from`'s for `network` waits here any more.
    fn link_ask_back(&self, _from: &EndpointId, _network: &str) -> bool {
        false
    }
    /// How this computer's copy of a linked network's record compares with a member's.
    fn linked(
        &self,
        _entry: &str,
        _place: Option<crate::link_ask::Place>,
    ) -> Option<crate::linked_link::Held> {
        None
    }
    /// Whether this computer now holds a copy at least as new.
    fn linked_copy(&self, _copy: &crate::link_ask::LinkedCopy) -> bool {
        false
    }
    /// Whether this computer now holds each of these cards, or one at least as new.
    fn member_cards(&self, _cards: &[crate::member_card::MemberCard]) -> bool {
        false
    }
    /// Whether none of these names and vouches of a linked network's members was refused.
    fn linked_names(&self, _records: &[crate::participant::Record]) -> bool {
        false
    }
}

impl Admission for Mutex<FleetDb> {
    fn refusal(&self, key: &EndpointId) -> Vec<u8> {
        self.lock()
            .ok()
            .and_then(|db| db.removal_notice(&key.to_string()).ok().flatten())
            .and_then(|record| serde_json::to_vec(&record).ok())
            .unwrap_or_default()
    }

    fn refused(&self, from: &EndpointId, reason: &[u8]) -> bool {
        if reason.len() > REFUSAL_MAX {
            return false;
        }
        if let Ok(record) = serde_json::from_slice(reason)
            && let Ok(mut db) = self.lock()
        {
            return db.take_notice(&record, from).unwrap_or(false);
        }
        false
    }

    fn refused_by_relay(&self, reason: &str) -> bool {
        if reason.len() > REFUSAL_MAX {
            return false;
        }
        if let Ok(notice) = serde_json::from_str(reason)
            && let Ok(mut db) = self.lock()
        {
            return db.take_relay_notice(&notice).unwrap_or(false);
        }
        false
    }

    fn waiting(&self, key: &EndpointId) -> bool {
        self.lock()
            .ok()
            .and_then(|db| db.waiting(key).ok())
            .unwrap_or(false)
    }

    fn computer_record(
        &self,
        own: &EndpointId,
        key: &EndpointId,
    ) -> Option<crate::computer_record::ComputerRecord> {
        self.lock()
            .ok()
            .and_then(|db| db.served_record(own, key).ok().flatten())
    }

    fn network_record(&self) -> Option<crate::fleet::FleetRecord> {
        self.lock().ok().and_then(|db| db.fleet().ok().flatten())
    }

    fn recovery_record(&self, epoch: u64) -> Option<crate::fleet::FleetRecord> {
        self.lock().ok()?.recovery_record(epoch).ok().flatten()
    }

    fn catch_up_digest(&self, own: &EndpointId) -> Option<crate::catch_up::Digest> {
        self.lock().ok()?.catch_up_digest(own).ok()
    }

    fn catch_up_entries(&self, own: &EndpointId) -> Option<Vec<crate::catch_up::Entry>> {
        self.lock().ok()?.catch_up_entries(own).ok()
    }

    fn catch_up_reply(
        &self,
        own: &EndpointId,
        wanted: &[crate::catch_up::Wanted],
    ) -> Option<crate::catch_up::Reply> {
        self.lock().ok()?.catch_up_reply(own, wanted).ok()
    }

    fn moderation_page(&self, after: u64, linked_mutes: bool) -> Option<crate::moderation::Page> {
        self.lock()
            .ok()?
            .moderation_page_for(after, linked_mutes)
            .ok()
    }

    fn participant_page(&self, after: u64) -> Option<crate::participant::Page> {
        self.lock().ok()?.participant_page(after).ok()
    }

    fn link_ask(&self, from: &EndpointId, ask: &crate::link_ask::LinkAsk) -> bool {
        self.lock()
            .is_ok_and(|mut db| db.take_link_ask(ask, from).is_ok())
    }

    fn link_ask_back(&self, from: &EndpointId, network: &str) -> bool {
        self.lock()
            .is_ok_and(|mut db| db.take_back_link_ask(from, network).is_ok())
    }

    fn linked(
        &self,
        entry: &str,
        place: Option<crate::link_ask::Place>,
    ) -> Option<crate::linked_link::Held> {
        crate::linked_link::held(&*self.lock().ok()?, entry, place).ok()
    }

    fn linked_copy(&self, copy: &crate::link_ask::LinkedCopy) -> bool {
        self.lock()
            .is_ok_and(|mut db| db.apply_linked(copy).is_ok())
    }

    fn member_cards(&self, cards: &[crate::member_card::MemberCard]) -> bool {
        let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            return false;
        };
        self.lock()
            .is_ok_and(|mut db| db.apply_member_cards(cards, now.as_secs_f64()) == Ok(true))
    }

    fn linked_names(&self, records: &[crate::participant::Record]) -> bool {
        let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            return false;
        };
        self.lock()
            .is_ok_and(|mut db| db.apply_linked_names(records, now.as_secs_f64()) == Ok(true))
    }

    fn used(&self, key: &EndpointId, addr: std::net::SocketAddr) {
        if let Ok(mut db) = self.lock() {
            let _ = db.used(&key.to_string(), addr);
        }
    }

    fn seen(&self, key: &EndpointId) {
        let Ok(at) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            return;
        };
        if let Ok(mut db) = self.lock() {
            let _ = db.seen(&key.to_string(), at.as_secs());
        }
    }

    fn status_file(&self) -> Option<std::path::PathBuf> {
        self.lock().ok().map(|db| db.status_path())
    }

    fn addrs(&self, key: &EndpointId) -> Vec<std::net::SocketAddr> {
        self.lock()
            .ok()
            .and_then(|db| db.computer(&key.to_string()).ok())
            .map(|computer| computer.addrs)
            .unwrap_or_default()
    }

    fn name(&self, key: &EndpointId) -> Option<String> {
        self.lock()
            .ok()
            .and_then(|db| db.computer(&key.to_string()).ok())
            .and_then(|computer| computer.name)
    }

    fn delivery_folder(&self, app: &str) -> Option<crate::fleet_db::DeliveryFolder> {
        self.lock()
            .ok()
            .and_then(|db| db.delivery_folder(app).ok().flatten())
    }
    fn standing(&self, key: &iroh::EndpointId) -> Standing {
        self.lock()
            .ok()
            .and_then(|db| db.standing(key).ok())
            .unwrap_or(Standing::Refused)
    }
    fn join_open(&self) -> bool {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|now| {
                self.lock()
                    .ok()
                    .and_then(|db| db.join_open(now.as_secs_f64()).ok())
            })
            .unwrap_or(false)
    }
    fn fleet(&self) -> Option<String> {
        self.lock()
            .ok()
            .and_then(|db| db.fleet().ok().flatten())
            .map(|record| record.body.id)
    }
}

#[derive(Clone)]
pub struct Limits {
    pub handler: Duration,
    pub file: Duration,
    pub stall: Duration,
    pub deliveries: usize,
    pub connections: usize,
    pub dialed: usize,
    pub per_key: usize,
    pub joins: usize,
    pub handshakes: usize,
    pub idle: Duration,
    pub unused: Duration,
    pub heartbeat: Duration,
    pub failed: Duration,
    pub backoff_min: Duration,
    pub backoff_max: Duration,
    pub frame: Duration,
    pub dial: Duration,
    pub handshake: Duration,
    /// How long a closing link waits for the other computers to answer the close. QUIC alone
    /// waits three times its probe timeout, which the other computer can stretch by answering
    /// slowly or by naming a long acknowledgement delay.
    pub close: Duration,
    /// How often a member asks for a newer network record, and how often each answerer
    /// answers one member.
    pub catch_up: Duration,
    /// How often a computer with some topic neighbours, but fewer than five, dials a few more.
    pub topic_refill: Duration,
    /// About how often a computer compares what it holds of the personal network with one of its
    /// topic neighbours. Each computer answers one other at most once in half this time.
    pub topic_catch_up: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            handler: Duration::from_secs(30),
            file: Duration::from_secs(120),
            deliveries: 4,
            stall: Duration::from_secs(30),
            connections: 32,
            dialed: 64,
            per_key: 4,
            joins: 4,
            handshakes: 32,
            idle: Duration::from_secs(660),
            unused: Duration::from_secs(600),
            heartbeat: Duration::from_secs(15),
            failed: Duration::from_secs(45),
            backoff_min: Duration::from_secs(1),
            backoff_max: Duration::from_secs(60),
            frame: Duration::from_secs(5),
            dial: Duration::from_secs(5),
            handshake: Duration::from_secs(5),
            close: Duration::from_secs(5),
            catch_up: Duration::from_secs_f64(crate::topic::ANNOUNCEMENT_SEND_WINDOW),
            topic_refill: Duration::from_secs(300),
            topic_catch_up: Duration::from_secs(60),
        }
    }
}

struct Live {
    key: EndpointId,
    join: bool,
    dialed: bool,
    closing: bool,
    connection: WeakConnectionHandle,
    admitted_at: Instant,
}

/// Delivery reservations, handler limits and room work shared by every link on this computer.
pub struct Shared {
    files: Arc<Mutex<Files>>,
    deliveries: Arc<tokio::sync::Semaphore>,
    pub(crate) handler_slots: Arc<tokio::sync::Semaphore>,
    pub(crate) room_slots: Arc<tokio::sync::Semaphore>,
    pub(crate) handler_senders: Arc<Mutex<HashMap<EndpointId, crate::handler::Sender>>>,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            files: Arc::default(),
            deliveries: Arc::new(tokio::sync::Semaphore::new(4)),
            handler_slots: Arc::new(tokio::sync::Semaphore::new(4)),
            room_slots: Arc::new(tokio::sync::Semaphore::new(4)),
            handler_senders: Arc::default(),
        }
    }
}

pub struct Gate {
    pub(crate) alpns: Alpns,
    pub(crate) admission: Arc<dyn Admission>,
    pub(crate) limits: Limits,
    pub(crate) messages: Arc<crate::handler::Messages>,
    pub(crate) membership_changed: Arc<tokio::sync::Notify>,
    live: Mutex<Vec<Live>>,
    files: Arc<Mutex<Files>>,
    pub(crate) deliveries: Arc<tokio::sync::Semaphore>,
    pub(crate) status: Option<Arc<crate::status::Status>>,
    /// Gossip dials started, answered or not.
    pub(crate) topic_dials: AtomicU64,
    topic_rates: Arc<Mutex<TopicRates>>,
}

#[derive(Default)]
struct Files {
    keys: HashSet<EndpointId>,
    folders: HashMap<(u64, u64), (usize, u64)>,
}

pub(crate) struct DeliveryReservation {
    state: Arc<Mutex<Files>>,
    key: EndpointId,
    folder: (u64, u64),
    size: u64,
    _permit: tokio::sync::OwnedSemaphorePermit,
}

impl Drop for DeliveryReservation {
    fn drop(&mut self) {
        if let Ok(mut files) = self.state.lock() {
            files.keys.remove(&self.key);
            if let Some((count, bytes)) = files.folders.get_mut(&self.folder) {
                *count -= 1;
                *bytes -= self.size;
                if *count == 0 {
                    files.folders.remove(&self.folder);
                }
            }
        }
    }
}

impl fmt::Debug for Gate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Gate").finish_non_exhaustive()
    }
}

impl Gate {
    pub(crate) fn connected_to(&self, key: &EndpointId) -> bool {
        self.live.lock().unwrap().iter().any(|entry| {
            entry.key == *key
                && !entry.closing
                && entry
                    .connection
                    .upgrade()
                    .is_some_and(|c| c.close_reason().is_none())
        })
    }

    pub(crate) fn serving(&self, connection: &Connection) -> bool {
        self.admission.standing(&connection.remote_id()) == Standing::Accepted
            && connection.close_reason().is_none()
            && self.live.lock().unwrap().iter().any(|entry| {
                !entry.closing
                    && entry
                        .connection
                        .upgrade()
                        .is_some_and(|live| live.stable_id() == connection.stable_id())
            })
    }

    pub(crate) fn refuse(&self, connection: &Connection) -> Result<(), &'static str> {
        if self.live.lock().unwrap().iter().any(|entry| {
            entry.closing
                && entry
                    .connection
                    .upgrade()
                    .is_some_and(|live| live.stable_id() == connection.stable_id())
        }) {
            return Err(crate::link::UNANSWERED);
        }
        if connection.close_reason().is_none() {
            connection.close(
                REFUSED.into(),
                &self.admission.refusal(&connection.remote_id()),
            );
        }
        Ok(())
    }

    pub(crate) fn live_connections(&self) -> usize {
        self.live
            .lock()
            .unwrap()
            .iter()
            .filter(|entry| {
                entry
                    .connection
                    .upgrade()
                    .is_some_and(|connection| connection.close_reason().is_none())
            })
            .count()
    }

    pub(crate) fn reserve_delivery(
        &self,
        key: EndpointId,
        folder: &crate::fleet_db::DeliveryFolder,
        name: &str,
        size: u64,
    ) -> Result<(OwnedFd, DeliveryReservation), &'static str> {
        let mut files = self.files.lock().map_err(|_| crate::wire::BUSY)?;
        if files.keys.contains(&key) || files.keys.len() >= self.limits.deliveries {
            return Err(crate::wire::BUSY);
        }
        let permit = self
            .deliveries
            .clone()
            .try_acquire_owned()
            .map_err(|_| crate::wire::BUSY)?;
        let dir = crate::delivery::prepare(folder, name)?;
        let (entries, bytes) = crate::delivery::scan(&dir)?;
        let available = crate::delivery::available(&dir)?;
        let id = (folder.dev, folder.ino);
        let (reserved, reserved_bytes) = files.folders.get(&id).copied().unwrap_or_default();
        let reserved_all = files
            .folders
            .values()
            .fold(0u64, |total, (_, bytes)| total.saturating_add(*bytes));
        crate::delivery::fits(
            entries,
            bytes,
            reserved,
            reserved_bytes,
            reserved_all,
            size,
            available,
        )?;
        files.keys.insert(key);
        files
            .folders
            .insert(id, (reserved + 1, reserved_bytes + size));
        Ok((
            dir,
            DeliveryReservation {
                state: self.files.clone(),
                key,
                folder: id,
                size,
                _permit: permit,
            },
        ))
    }

    pub fn new(admission: Arc<dyn Admission>, limits: Limits) -> Self {
        Self::with_handlers(admission, limits, Arc::new(crate::handler::NoHandlers))
    }

    pub(crate) fn with_handlers(
        admission: Arc<dyn Admission>,
        limits: Limits,
        handlers: Arc<dyn crate::handler::Handlers>,
    ) -> Self {
        let status = admission
            .status_file()
            .map(|path| crate::status::Status::new(path, admission.clone()));
        Self {
            alpns: Alpns::PERSONAL,
            status,
            admission,
            messages: Arc::new(crate::handler::Messages::new(handlers)),
            deliveries: Arc::new(tokio::sync::Semaphore::new(limits.deliveries)),
            limits,
            membership_changed: Arc::default(),
            live: Mutex::new(Vec::new()),
            files: Arc::new(Mutex::new(Files::default())),
            topic_dials: AtomicU64::new(0),
            topic_rates: Arc::default(),
        }
    }

    /// Whether this topic connection may stay, for what its computer sent there lately. One that
    /// may is held to the rate from here on.
    fn topic_opened(&self, connection: &Connection) -> bool {
        let mut rates = self.topic_rates.lock().unwrap();
        let idle = rates.is_empty();
        let stays = rates.opened(
            connection.remote_id(),
            connection.weak_handle(),
            Instant::now(),
        );
        if idle {
            let rates = self.topic_rates.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(topic_rate::EVERY).await;
                    if !rates.lock().unwrap().turn(Instant::now()) {
                        return;
                    }
                }
            });
        }
        stays
    }

    pub fn with_shared(mut self, shared: &Arc<Shared>) -> Self {
        self.files = shared.files.clone();
        self.deliveries = shared.deliveries.clone();
        self.messages = Arc::new(crate::handler::Messages::with_shared(
            self.messages.handlers.clone(),
            shared,
        ));
        self
    }

    pub fn with_alpns(mut self, alpns: Alpns) -> Self {
        self.alpns = alpns;
        self
    }

    fn audited_member(&self, key: &EndpointId, standing: Standing) -> bool {
        if standing == Standing::Accepted {
            return true;
        }
        self.messages.audit(key, None, "", "not_member");
        false
    }

    pub(crate) fn join_allowed(&self, key: &EndpointId, side: Side) -> bool {
        if side == Side::Client {
            self.admission.join_dial_allowed(key)
        } else {
            self.admission.standing(key) != Standing::Refused
                && (self.admission.join_open() || self.admission.waiting(key))
        }
    }

    fn member_protocol(&self, alpn: &[u8], key: &EndpointId, standing: Standing) -> bool {
        (alpn == self.alpns.main || Some(alpn) == self.alpns.gossip)
            && self.audited_member(key, standing)
    }

    /// Release the admission lock before calling this, as for `close_key`.
    pub fn close_all(&self) {
        for entry in self.live.lock().unwrap().drain(..) {
            if let Some(connection) = entry.connection.upgrade() {
                connection.close(REFUSED.into(), &[]);
            }
        }
    }

    /// Release the admission lock before calling this, as for `close_key`.
    /// Must run inside a Tokio runtime because it spawns the deferred close.
    pub fn close_all_except(&self, keep: &Connection) {
        self.live.lock().unwrap().retain_mut(|entry| {
            if let Some(connection) = entry.connection.upgrade() {
                if connection.stable_id() == keep.stable_id() {
                    entry.closing = true;
                    return true;
                }
                connection.close(REFUSED.into(), &[]);
            }
            false
        });
        self.close_after(keep);
    }

    fn close_after(&self, keep: &Connection) {
        let keep = keep.clone();
        let frame = self.limits.frame;
        tokio::spawn(async move {
            if tokio::time::timeout(frame, keep.closed()).await.is_err() {
                keep.close(REFUSED.into(), &[]);
            }
        });
    }

    pub(crate) fn join_deadline(&self, connection: &Connection) -> Option<Instant> {
        self.live.lock().unwrap().iter().find_map(|entry| {
            entry.connection.upgrade().and_then(|live| {
                (entry.join && live.stable_id() == connection.stable_id())
                    .then_some(entry.admitted_at + self.limits.frame)
            })
        })
    }

    /// Never call while holding a lock used by your `standing` or `join_open`; apply the change, release the lock, then close the key.
    /// Must run inside a Tokio runtime because it spawns the deferred close.
    pub fn close_key_except(&self, key: &EndpointId, keep: &Connection) {
        let mut live = self.live.lock().unwrap();
        live.retain_mut(|entry| {
            if entry.key == *key {
                if let Some(connection) = entry.connection.upgrade() {
                    if connection.stable_id() == keep.stable_id() {
                        entry.closing = true;
                        return true;
                    }
                    connection.close(REFUSED.into(), &[]);
                }
                false
            } else {
                true
            }
        });
        drop(live);
        self.close_after(keep);
    }

    /// Never call while holding a lock used by your `standing` or `join_open`; apply the change, release the lock, then close the key.
    pub fn close_key(&self, key: &EndpointId) {
        let reason = self.admission.refusal(key);
        let mut live = self.live.lock().unwrap();
        live.retain(|entry| {
            if entry.key == *key {
                if let Some(connection) = entry.connection.upgrade() {
                    connection.close(REFUSED.into(), if entry.join { &[] } else { &reason });
                }
                false
            } else {
                true
            }
        });
    }

    /// Release the admission lock before calling this, as for `close_key`.
    pub fn close_refused(&self) {
        let keys: HashSet<_> = self
            .live
            .lock()
            .unwrap()
            .iter()
            .map(|entry| entry.key)
            .collect();
        for key in keys {
            if self.admission.standing(&key) == Standing::Refused {
                self.close_key(&key);
            }
        }
    }
}

impl EndpointHooks for Gate {
    async fn before_connect(&self, remote: &EndpointAddr, alpn: &[u8]) -> BeforeConnectOutcome {
        if Some(alpn) == self.alpns.gossip {
            self.topic_dials.fetch_add(1, Ordering::Relaxed);
        }
        let standing = self.admission.standing(&remote.id);
        if ((alpn == self.alpns.main || Some(alpn) == self.alpns.gossip)
            && standing == Standing::Accepted)
            || (alpn == self.alpns.main
                && standing == Standing::Refused
                && !self.admission.refusal(&remote.id).is_empty())
            || (alpn == self.alpns.join && self.admission.join_dial_allowed(&remote.id))
        {
            BeforeConnectOutcome::Accept
        } else {
            BeforeConnectOutcome::Reject
        }
    }

    async fn after_handshake(&self, conn: &Connection) -> AfterHandshakeOutcome {
        let mut live = self.live.lock().unwrap();
        let key = conn.remote_id();
        let standing = self.admission.standing(&key);
        let reason = if conn.alpn() == self.alpns.main && standing == Standing::Refused {
            self.admission.refusal(&key)
        } else {
            Vec::new()
        };
        let closing = conn.side() == Side::Client && !reason.is_empty();
        let refuse = || AfterHandshakeOutcome::Reject {
            error_code: REFUSED.into(),
            reason: reason.clone(),
        };
        let join = if closing {
            false
        } else {
            match conn.alpn() {
                alpn if self.member_protocol(alpn, &key, standing) => false,
                alpn if alpn == self.alpns.join && self.join_allowed(&key, conn.side()) => true,
                _ => return refuse(),
            }
        };
        live.retain(|entry| {
            entry
                .connection
                .upgrade()
                .is_some_and(|conn| conn.close_reason().is_none())
        });
        // Connections this side dialed have their own cap, so kept peers never use up the places
        // other members need to reach us.
        let dialed = conn.side() == Side::Client;
        let cap = if dialed {
            self.limits.dialed
        } else {
            self.limits.connections
        };
        let side = |entry: &&Live| entry.dialed == dialed;
        if live.iter().filter(side).count() >= cap
            || live
                .iter()
                .filter(side)
                .filter(|entry| entry.key == key)
                .count()
                >= self.limits.per_key
            || (join && live.iter().filter(|entry| entry.join).count() >= self.limits.joins)
        {
            return refuse();
        }
        if Some(conn.alpn()) == self.alpns.gossip {
            if !self.topic_opened(conn) {
                return refuse();
            }
        } else {
            // Every connection starts at the topic's window; no other one is held to it.
            conn.set_receive_window(VarInt::MAX);
        }
        live.push(Live {
            key,
            join,
            dialed,
            closing,
            connection: conn.weak_handle(),
            admitted_at: Instant::now(),
        });
        if !join && !closing {
            if let Some(status) = &self.status {
                status.track(key, conn);
            }
            let closed = conn.weak_handle().closed();
            let admission = self.admission.clone();
            let changed = self.membership_changed.clone();
            tokio::spawn(async move {
                if let Some(closed) = closed.await
                    && let iroh::endpoint::ConnectionError::ApplicationClosed(close) = closed.reason
                    && close.error_code == REFUSED.into()
                    && !close.reason.is_empty()
                    && close.reason.len() <= REFUSAL_MAX
                    && admission.refused(&key, &close.reason)
                {
                    changed.notify_one();
                }
            });
        }
        AfterHandshakeOutcome::Accept
    }
}

#[derive(Debug)]
pub(crate) struct Hooks(pub(crate) Arc<Gate>);

impl EndpointHooks for Hooks {
    async fn before_connect(&self, remote: &EndpointAddr, alpn: &[u8]) -> BeforeConnectOutcome {
        self.0.before_connect(remote, alpn).await
    }

    async fn after_handshake(&self, conn: &Connection) -> AfterHandshakeOutcome {
        self.0.after_handshake(conn).await
    }
}

#[cfg(test)]
#[path = "admit_tests.rs"]
mod tests;
