use super::shared_links::SharedLinks;
use radio_link::{
    EndpointId,
    admit::Standing,
    fleet::FleetRecord,
    fleet_db::{FleetDb, RoomModeration, State},
    member_card::MemberCard,
    moderation::{Act, ModerationRecord},
    node::RoomPusher,
    participant::Record,
    room::Cached,
    wire::{
        BAD_POST, BAD_REPLY, LiftedMessage, NO_ROOM, NOT_KEPT, PushedMessage, PushedParticipants,
        PushedShare, PushedStatus, ROOM_HELD, ROOM_STORE, Request, RoomPost, RoomPush, RoomSecret,
        RoomStatusEdit, SHARED_RECORDS_MAX, SharedModeration, valid_network_push,
        valid_personal_push,
    },
};
use radio_rooms::{Batch, Over, Positions, RoomStore, millis};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

const TICK: Duration = Duration::from_secs(5);
const BATCHES: usize = 20;
const PRUNE: Duration = Duration::from_secs(3600);
const FIRST_BACKOFF: Duration = Duration::from_secs(30);
const MAX_BACKOFF: Duration = Duration::from_secs(300);
const FRAME_MAX: usize = 48 * 1024;
/// How long one participant's turn may last before the next has theirs, and each whole pass over lifted
/// messages, secrets and moderation records.
const TURN: Duration = Duration::from_secs(10);
/// A refusal slower than this backs off all of a member's secrets, and any answer slower than this
/// its lifted messages.
const SLOW: Duration = Duration::from_secs(2);
const FRAME_FAILED: &str = "the room push could not be framed";
/// How many turns in a row a connected participant may fail to take the network's record before it is
/// sent the rooms without it.
const TELLS: u32 = 3;
const START_FAILED: &str = "the room push worker could not start";

/// Who a worker sends this computer's rooms to.
pub(super) enum Audience {
    /// Every accepted computer of the personal network, and of a room shared with a linked one only its
    /// participants.
    Personal {
        /// The index, which is the personal network's own store too.
        fleet: Arc<Mutex<FleetDb>>,
        links: SharedLinks,
    },
    /// The participants of each room on this one network, and nobody else.
    Participants {
        network: String,
        /// The network's own store, for its record and membership.
        members: Arc<Mutex<FleetDb>>,
        /// Which rooms shared with a linked network go over this one's link.
        links: SharedLinks,
    },
}

impl Audience {
    /// The network's own store, and which rooms shared with a linked one go over its link.
    fn members(&self) -> (&Mutex<FleetDb>, &SharedLinks) {
        match self {
            Audience::Personal { fleet, links } => (fleet, links),
            Audience::Participants { members, links, .. } => (members, links),
        }
    }

    fn may_send(&self, own: &EndpointId, key: &EndpointId) -> bool {
        match self {
            Audience::Personal { .. } => true,
            Audience::Participants { members, .. } => may_send(members, own, key),
        }
    }

    /// The networks linked with `network` whose shared rooms go over its link now.
    fn linked(&self, network: &str) -> Vec<String> {
        let (members, links) = self.members();
        links.sent_with(members, network)
    }

    /// The networks whose link with `network` counts here now, whether this computer is in them or not.
    fn counted(&self, network: &str) -> Vec<String> {
        let (members, links) = self.members();
        links.counted(members, network)
    }

    /// Whether what waits for the rooms shared with `other` is held: the link between the two is known
    /// not to count here.
    fn stopped(&self, network: &str, other: &str) -> Result<bool, &'static str> {
        self.members().1.stopped(network, other, false)
    }

    /// Asks the moderation records that count in `room` (`SharedLinks::records`).
    fn records<T>(
        &self,
        store: &RoomStore,
        network: &str,
        room: &str,
        ask: impl FnOnce(&FleetDb, &str) -> Result<T, String>,
    ) -> Result<Option<T>, String> {
        let (members, links) = self.members();
        links.records(store, members, network, room, ask)
    }

    /// Whether `room` may go to `key` over this network's link now.
    fn carries(&self, store: &RoomStore, network: &str, room: &str, key: &EndpointId) -> bool {
        let (members, links) = self.members();
        links
            .carries(store, members, network, room, key)
            .unwrap_or(false)
    }
}

pub(super) fn may_send(members: &Mutex<FleetDb>, own: &EndpointId, key: &EndpointId) -> bool {
    members
        .lock()
        .ok()
        .and_then(|members| {
            if members.standing(own).ok()? == Standing::Refused {
                return None;
            }
            members.standing(key).ok()
        })
        .is_some_and(|standing| standing != Standing::Refused)
}

/// What a worker asks of its link.
trait Line: Send {
    fn running(&self) -> bool;
    fn connected(&self, key: &EndpointId) -> bool;
    fn record(&self, key: EndpointId, record: &FleetRecord) -> Result<(), &'static str>;
    fn push(&self, key: EndpointId, push: &RoomPush) -> Result<Cached, &'static str>;
    /// Hands over the cards of a linked network's members; whether the participant now holds them all.
    fn cards(&self, key: EndpointId, cards: &[MemberCard]) -> Result<bool, &'static str>;
    /// Hands over the names of a linked network's members; whether the participant now holds them all.
    fn names(&self, key: EndpointId, names: &[Record]) -> Result<bool, &'static str>;
    fn secret(&self, key: EndpointId, secret: &RoomSecret) -> Result<(), &'static str>;
    fn moderation(
        &self,
        key: EndpointId,
        moderation: &SharedModeration,
    ) -> Result<(), &'static str>;
    fn lifted(&self, key: EndpointId, message: &LiftedMessage) -> Result<(), &'static str>;
    fn post(&self, key: EndpointId, post: &RoomPost) -> Result<u64, &'static str>;
    fn status(&self, key: EndpointId, edit: &RoomStatusEdit) -> Result<Option<u64>, &'static str>;
}

impl Line for RoomPusher {
    fn running(&self) -> bool {
        self.running()
    }
    fn connected(&self, key: &EndpointId) -> bool {
        self.connected(key)
    }
    fn record(&self, key: EndpointId, record: &FleetRecord) -> Result<(), &'static str> {
        self.record(key, record)
    }
    fn push(&self, key: EndpointId, push: &RoomPush) -> Result<Cached, &'static str> {
        self.push(key, push)
    }
    fn cards(&self, key: EndpointId, cards: &[MemberCard]) -> Result<bool, &'static str> {
        self.cards(key, cards)
    }
    fn names(&self, key: EndpointId, names: &[Record]) -> Result<bool, &'static str> {
        self.names(key, names)
    }
    fn secret(&self, key: EndpointId, secret: &RoomSecret) -> Result<(), &'static str> {
        self.secret(key, secret)
    }
    fn moderation(
        &self,
        key: EndpointId,
        moderation: &SharedModeration,
    ) -> Result<(), &'static str> {
        self.moderation(key, moderation)
    }
    fn lifted(&self, key: EndpointId, message: &LiftedMessage) -> Result<(), &'static str> {
        self.lifted(key, message)
    }
    fn post(&self, key: EndpointId, post: &RoomPost) -> Result<u64, &'static str> {
        self.post(key, post)
    }
    fn status(&self, key: EndpointId, edit: &RoomStatusEdit) -> Result<Option<u64>, &'static str> {
        self.status(key, edit)
    }
}

pub(super) struct Worker {
    stop: Arc<AtomicBool>,
    wake: SyncSender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub(super) fn start(
        path: &Path,
        audience: Audience,
        host: String,
        own: EndpointId,
        link: RoomPusher,
        wake: SyncSender<()>,
        receiver: Receiver<()>,
    ) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let turn = matches!(audience, Audience::Participants { .. }).then_some(TURN);
        // A network's link stays up when the room store will not open, so its worker waits for it.
        let store = match (RoomStore::open(path), turn) {
            (Err(error), None) => return Err(error),
            (opened, _) => opened.ok(),
        };
        let path = path.to_owned();
        let stopped = stop.clone();
        let work = move || {
            let Some(store) = opened(store, &path, &receiver, || {
                stopped.load(Ordering::Acquire) || !link.running()
            }) else {
                return;
            };
            let pusher = Pusher {
                store,
                audience,
                host,
                own,
                link: Box::new(link),
                stop: stopped,
                receiver,
                failures: HashMap::new(),
                outbox: super::room_outbox::Outbox::default(),
                refused: HashMap::new(),
                secrets_refused: HashMap::new(),
                lifted_refused: HashMap::new(),
                lifted_rooms_refused: HashMap::new(),
                lifted_after: None,
                handed: HashMap::new(),
                handed_refused: HashMap::new(),
                forgot_secrets: false,
                went_back: HashMap::new(),
                told: HashMap::new(),
                carded: HashMap::new(),
                named: HashMap::new(),
                names_refused: HashMap::new(),
                linked: Vec::new(),
                pruned: Instant::now(),
                turn,
            };
            pusher.run();
        };
        let thread = std::thread::Builder::new()
            .spawn(work)
            .map_err(|_| START_FAILED.to_owned())?;
        Ok(Self {
            stop,
            wake,
            thread: Some(thread),
        })
    }

    pub(super) fn wake(&self) {
        let _ = self.wake.try_send(());
    }

    pub(super) fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.wake.try_send(());
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// `store`, or the one at `path` as soon as it opens; none once `stopped`.
pub(super) fn opened(
    mut store: Option<RoomStore>,
    path: &Path,
    receiver: &Receiver<()>,
    stopped: impl Fn() -> bool,
) -> Option<RoomStore> {
    while store.is_none() && !stopped() {
        let _ = receiver.recv_timeout(TICK);
        store = RoomStore::open(path).ok();
    }
    store
}

/// A record's epoch and version.
type Version = (u64, u64);

#[derive(Default)]
struct Told {
    /// The newest record the participant has said it holds.
    held: Option<Version>,
    /// The record it did not take although it was connected, how many turns in a row, and when last.
    refused: Option<(Version, u32, Instant)>,
}

/// How far a participant from the linked network has the records that count in a shared room.
#[derive(Clone, PartialEq, Eq)]
struct HandedOn {
    /// The place in the records of the room's own network to go on from.
    through: u64,
    /// Who moderated there, and how many had a place in the room: a change of either starts it over, since
    /// it may let a record go that was held back.
    moderators: Vec<String>,
    people: usize,
}

/// What a participant is sent next.
struct Owed {
    push: RoomPush,
    /// The messages in it that a hide stands in for.
    stand_ins: Vec<u64>,
    /// The cards that show it who in a shared room is of the other network.
    cards: Vec<MemberCard>,
    /// What those are called, and who vouches for it.
    names: Vec<Record>,
}

struct Pusher {
    store: RoomStore,
    audience: Audience,
    host: String,
    own: EndpointId,
    link: Box<dyn Line>,
    stop: Arc<AtomicBool>,
    receiver: Receiver<()>,
    failures: HashMap<EndpointId, Failure>,
    outbox: super::room_outbox::Outbox,
    /// Rooms a member refused, each backing off on its own.
    refused: HashMap<(EndpointId, String), Failure>,
    /// Secret refusals; a `None` room backs off every secret for that member.
    secrets_refused: HashMap<(EndpointId, Option<String>), Failure>,
    /// Refusals that back off only this participant's lifted messages.
    lifted_refused: HashMap<EndpointId, Failure>,
    /// The same for one room, which a participant answered it does not have.
    lifted_rooms_refused: HashMap<(EndpointId, String), Failure>,
    lifted_after: Option<(String, u64)>,
    /// How far each participant from the linked network has a shared room's moderation records.
    handed: HashMap<(EndpointId, String), HandedOn>,
    /// Refusals of those; a `None` room backs off all of that participant's.
    handed_refused: HashMap<(EndpointId, Option<String>), Failure>,
    /// Whether this link's start has made every secret owed again.
    forgot_secrets: bool,
    /// When a participant last held less of a room than it had said, as one that lost its cache does.
    went_back: HashMap<(EndpointId, String), Instant>,
    /// The network record each participant holds or could not take.
    told: HashMap<EndpointId, Told>,
    /// The cards each participant has said it holds, by their signatures.
    carded: HashMap<EndpointId, HashSet<String>>,
    /// The same for names, by the network's record then: a link that ended took them along, and this
    /// network's record is another one once it is linked again.
    named: HashMap<EndpointId, (Version, HashSet<String>)>,
    /// Who did not take the names it was handed: only those wait, and the rooms go without.
    names_refused: HashMap<EndpointId, Failure>,
    /// The networks linked with this one whose shared rooms went along when last asked.
    linked: Vec<String>,
    pruned: Instant,
    /// How long one participant's turn with the rooms may last; the person's own computers have no such limit.
    turn: Option<Duration>,
}

impl Pusher {
    fn running(&self) -> bool {
        !self.stop.load(Ordering::Acquire) && self.link.running()
    }

    fn run(mut self) {
        while self.running() {
            let more = self.cycle();
            if !self.running() {
                break;
            }
            if !more {
                let _ = self.receiver.recv_timeout(TICK);
            }
        }
    }

    /// Sends what is owed, answering whether another cycle must follow at once.
    fn cycle(&mut self) -> bool {
        if !self.audience.may_send(&self.own, &self.own) {
            if let Ok(now) = super::now() {
                let _ = self.store.expire_outbox(now);
            }
            return false;
        }
        let fleet = match &self.audience {
            Audience::Participants { network, .. } => {
                let network = network.clone();
                let rooms_more = self.participant_cycle(&network);
                let lifted_more = self.lifted_cycle(&network);
                let more = rooms_more || lifted_more;
                self.secret_cycle(&network);
                self.moderation_cycle(&network);
                return self.running() && (self.outbox_step(&network) || more);
            }
            Audience::Personal { fleet, .. } => fleet.clone(),
        };
        self.push_cycle(&fleet);
        let network = fleet
            .lock()
            .ok()
            .and_then(|fleet| fleet.personal_network().ok()?)
            .map(|network| network.id);
        // Only a room shared with a linked network has any of these: the person's own have no participants.
        let mut more = false;
        if let Some(network) = network.as_deref().filter(|_| !self.linked.is_empty()) {
            more = self.lifted_cycle(network);
            self.secret_cycle(network);
            self.moderation_cycle(network);
        }
        // With no network to send to, what waited too long is still given up.
        self.outbox_step(&network.unwrap_or_default());
        self.running() && more
    }

    /// Whether a pass over what follows the rooms, begun at `started`, has had its time. The personal link's
    /// too, so that what it owes of shared rooms can't hold up the person's own for long.
    fn passed(&self, started: Instant) -> bool {
        started.elapsed() >= self.turn.unwrap_or(TURN)
    }

    /// What is owed over `network`'s link: its own rooms, and those shared with the networks last found
    /// to count. Whether one still does is asked again before each room goes.
    fn over<'a>(&'a self, network: &'a str) -> Over<'a> {
        Over {
            network,
            links: &self.linked,
        }
    }

    /// Sends one network's rooms to the participants owed them, those already connected first. It
    /// ends at the first one that cannot be reached, so a computer that is off never keeps a new
    /// message from the others.
    fn participant_cycle(&mut self, network: &str) -> bool {
        let Ok(now) = super::now() else { return false };
        let own = self.own.to_string();
        self.linked = self.audience.linked(network);
        let over = self.over(network);
        let Ok(owed) = self.store.owed_participants(over, &self.host, &own, now) else {
            return false;
        };
        for (connected, key) in self.owed_members(owed.iter().filter_map(|key| key.parse().ok())) {
            if !self.running() {
                return false;
            }
            let sent = self.send_batches(key, network);
            if self.member_finished(key, connected, sent) {
                return true;
            }
        }
        false
    }

    fn owed_members(&self, keys: impl Iterator<Item = EndpointId>) -> Vec<(bool, EndpointId)> {
        let mut owed: Vec<_> = keys
            .filter(|key| *key != self.own)
            .map(|key| (self.link.connected(&key), key))
            .filter(|(connected, key)| {
                self.failures.get(key).is_none_or(|failure| {
                    Instant::now() >= failure.next || (*connected && !failure.tried_connected)
                })
            })
            .collect();
        owed.sort_by_key(|(connected, key)| (!connected, key.to_string()));
        owed
    }

    /// Records a failed send and asks for another cycle after the first offline member.
    fn member_finished(
        &mut self,
        key: EndpointId,
        connected: bool,
        sent: Result<(), String>,
    ) -> bool {
        if sent.is_ok() {
            self.failures.remove(&key);
            return false;
        }
        let now = Instant::now();
        let before = self.failures.get(&key);
        let mut failure = Failure::advance(before, now);
        // Connecting again is worth one early turn, not one each time.
        let early = before.is_some_and(|before| now < before.next);
        failure.tried_connected = early || self.link.connected(&key);
        self.failures.insert(key, failure);
        !connected
    }

    /// Sends lifted messages after every participant's rooms, sharing one turn for the pass. Over the
    /// personal link only to those connected, as secrets go.
    fn lifted_cycle(&mut self, network: &str) -> bool {
        let Ok(owed) = self.lifted_page(network) else {
            return false;
        };
        let started = Instant::now();
        let personal = matches!(self.audience, Audience::Personal { .. });
        for (connected, key) in self.owed_members(owed.keys().copied()) {
            // The connected come first; the rest aren't dialed on the personal link.
            if !self.running() || personal && !connected {
                return false;
            }
            if self.passed(started) {
                return true;
            }
            let sent = self.send_lifted(key, network, &owed[&key], started);
            if personal {
                // The person's own rooms go on to one whose connection ended here.
                if sent.is_err() {
                    let failure = Failure::advance(self.lifted_refused.get(&key), Instant::now());
                    self.lifted_refused.insert(key, failure);
                }
                continue;
            }
            if self.member_finished(key, connected, sent) {
                return true;
            }
        }
        self.passed(started)
    }

    /// Checks one page per cycle, including hidden numbers, so none hold up later rooms.
    fn lifted_page(
        &mut self,
        network: &str,
    ) -> Result<HashMap<EndpointId, Vec<(String, u64)>>, String> {
        self.linked = self.audience.linked(network);
        let page = self.store.stand_ins(
            self.over(network),
            &self.host,
            self.lifted_after
                .as_ref()
                .map(|(room, seq)| (room.as_str(), *seq)),
            128,
        )?;
        self.lifted_after = if page.len() < 128 {
            None
        } else {
            page.last().cloned()
        };
        let mut owed = HashMap::<EndpointId, Vec<(String, u64)>>::new();
        for room in page.chunk_by(|a, b| a.0 == b.0) {
            let numbers: Vec<_> = room.iter().map(|(_, seq)| *seq).collect();
            let Some(hidden) = self.hidden(network, &room[0].0, &numbers)? else {
                continue;
            };
            for (room, seq) in room {
                if hidden.iter().any(|(number, hide)| {
                    number == seq && matches!(hide, super::hides::Hide::Hidden)
                }) {
                    continue;
                }
                for member in self.store.stand_in_members(room, *seq)? {
                    let Ok(key) = member.parse::<EndpointId>() else {
                        continue;
                    };
                    if waited(self.lifted_refused.get(&key))
                        && waited(self.lifted_rooms_refused.get(&(key, room.clone())))
                    {
                        owed.entry(key).or_default().push((room.clone(), *seq));
                    }
                }
            }
        }
        Ok(owed)
    }

    /// Which of these messages of `room` are hidden. None when that can't be known now.
    fn hidden(
        &self,
        network: &str,
        room: &str,
        seqs: &[u64],
    ) -> Result<Option<Vec<(u64, super::hides::Hide)>>, String> {
        let store = &self.store;
        self.audience.records(store, network, room, |members, own| {
            super::hides::classify(store, members, own, room, seqs)
        })
    }

    fn send_lifted(
        &mut self,
        key: EndpointId,
        network: &str,
        owed: &[(String, u64)],
        started: Instant,
    ) -> Result<(), String> {
        if !waited(self.lifted_refused.get(&key)) {
            return Ok(());
        }
        let member = key.to_string();
        let personal = matches!(self.audience, Audience::Personal { .. });
        for (room, seq) in owed {
            let of_room = (key, room.clone());
            if !waited(self.lifted_rooms_refused.get(&of_room)) {
                continue;
            }
            if personal && !self.link.connected(&key) {
                break;
            }
            if !self.running() || !self.audience.may_send(&self.own, &key) || self.passed(started) {
                break;
            }
            let Some(message) = self
                .store
                .lifted_message(&member, network, &self.host, room, *seq)?
            else {
                continue;
            };
            let hidden = self.hidden(network, room, &[*seq])?.is_none_or(|hides| {
                let mut hides = hides.iter();
                hides.any(|(_, hide)| matches!(hide, super::hides::Hide::Hidden))
            });
            if hidden
                || !self.audience.carries(&self.store, network, room, &key)
                || !self.running()
                || !self.audience.may_send(&self.own, &key)
                || self.passed(started)
            {
                continue;
            }
            let message = LiftedMessage {
                room: room.clone(),
                seq: *seq,
                author_kind: message.author.kind,
                author: message.author.name,
                body: message.body,
                quote: self.store.quotes(room, *seq, *seq)?.remove(seq),
            };
            let sending = Instant::now();
            let answer = self.link.lifted(key, &message);
            if matches!(answer, Ok(()) | Err(BAD_POST)) {
                self.store.stand_in_replaced(&member, room, *seq)?;
            }
            if let Err(reason) = answer
                && !self.link.connected(&key)
                && reason != BAD_POST
            {
                return Err(reason.into());
            }
            // It has no such room, or its marks don't count the room's link: that says nothing of others.
            if answer == Err(NO_ROOM) {
                let before = self.lifted_rooms_refused.get(&of_room);
                let failure = Failure::advance(before, Instant::now());
                self.lifted_rooms_refused.insert(of_room, failure);
            } else {
                self.lifted_rooms_refused.remove(&of_room);
            }
            let whole = |reason| reason != BAD_POST && reason != NO_ROOM;
            if sending.elapsed() > SLOW || answer.is_err_and(whole) {
                let failure = Failure::advance(self.lifted_refused.get(&key), Instant::now());
                self.lifted_refused.insert(key, failure);
                break;
            }
            if answer.is_ok() {
                self.lifted_refused.remove(&key);
            }
        }
        Ok(())
    }

    /// Sends only to a computer with a connection open; the send may dial once if this computer
    /// did not open that connection or it closes meanwhile. Runs after rooms so a participant
    /// holds the room before its secret.
    fn secret_cycle(&mut self, network: &str) {
        if !self.forgot_secrets {
            if self.store.forget_sent_secrets(network).is_err() {
                return;
            }
            self.forgot_secrets = true;
        }
        let started = Instant::now();
        let own = self.own.to_string();
        self.linked = self.audience.linked(network);
        let over = self.over(network);
        let Ok(owed) = self.store.owed_secrets(over, &self.host, &own) else {
            return;
        };
        for member in owed {
            if !self.running() || self.passed(started) {
                return;
            }
            let Ok(key) = member.parse::<EndpointId>() else {
                continue;
            };
            if self.link.connected(&key) {
                self.send_secrets(key, network, started);
            }
        }
    }

    fn send_secrets(&mut self, key: EndpointId, network: &str, started: Instant) {
        if self
            .secrets_refused
            .get(&(key, None))
            .is_some_and(|failure| Instant::now() < failure.next)
        {
            return;
        }
        let member = key.to_string();
        let mut after_room = String::new();
        let mut sent = 0;
        while sent < BATCHES {
            let Ok(Some(owed)) =
                self.store
                    .secret_owed(&member, self.over(network), &self.host, &after_room)
            else {
                break;
            };
            if !self.running()
                || !self.audience.may_send(&self.own, &key)
                || !self.link.connected(&key)
                || self.passed(started)
            {
                break;
            }
            after_room = owed.room.clone();
            let room = (key, Some(owed.room));
            if self
                .secrets_refused
                .get(&room)
                .is_some_and(|failure| Instant::now() < failure.next)
                || !self
                    .audience
                    .carries(&self.store, network, &after_room, &key)
            {
                continue;
            }
            sent += 1;
            let secret = RoomSecret {
                room: after_room.clone(),
                secret: match owed.network == network {
                    true => owed.secret,
                    false => radio_link::moderation::linked_secret(&owed.secret, network),
                },
                removed: owed.removed,
            };
            let sending = Instant::now();
            match self.link.secret(key, &secret) {
                Ok(()) => {
                    // The secret goes again to one that may have lost its copy, and the records with it.
                    self.handed.remove(&(key, after_room.clone()));
                    self.secrets_refused.remove(&room);
                    self.secrets_refused.remove(&(key, None));
                    if self
                        .store
                        .secret_held(&member, &secret.room, &secret.removed)
                        .is_err()
                    {
                        break;
                    }
                }
                Err(reason) => {
                    let mut from = Instant::now();
                    let of_the_room = matches!(reason, NO_ROOM | BAD_POST);
                    let whole_member = !of_the_room || sending.elapsed() > SLOW;
                    if whole_member {
                        let member = (key, None);
                        let failure = Failure::advance(self.secrets_refused.get(&member), from);
                        from = failure.next;
                        self.secrets_refused.insert(member, failure);
                    }
                    if of_the_room {
                        // The room waits longer so another room gets the member's next turn.
                        let failure = Failure::advance(self.secrets_refused.get(&room), from);
                        self.secrets_refused.insert(room, failure);
                    }
                    if whole_member {
                        break;
                    }
                }
            }
        }
    }

    /// Hands the participants from `network` what was moderated in the rooms another network shares with
    /// it, once they hold the room and its secret. Only to those connected, as secrets go.
    fn moderation_cycle(&mut self, network: &str) {
        let started = Instant::now();
        let Ok(to) = self.store.handed_to(self.over(network), &self.host) else {
            return;
        };
        for people in to.chunk_by(|a, b| a.0 == b.0) {
            // Counted with who was shown them all: somebody who came in since is not among those.
            let (room, _, shown) = &people[0];
            let Ok(Some(now)) = self.moderated(network, room, *shown) else {
                continue;
            };
            for (_, member, _) in people {
                if !self.running() || self.passed(started) {
                    return;
                }
                if let Ok(key) = member.parse::<EndpointId>() {
                    self.hand_over(key, network, room, &now, started);
                }
            }
        }
    }

    /// Where the records that count in `room` stand now; none when they can't be read.
    fn moderated(
        &self,
        network: &str,
        room: &str,
        people: usize,
    ) -> Result<Option<HandedOn>, String> {
        self.audience
            .records(&self.store, network, room, |members, _| {
                Ok(HandedOn {
                    through: members.room_moderation("", u64::MAX, 0)?.through,
                    moderators: members.moderators()?,
                    people,
                })
            })
    }

    /// Hands `key` what it has not had yet of the records that count in `room`, while it is connected.
    fn hand_over(
        &mut self,
        key: EndpointId,
        network: &str,
        room: &str,
        now: &HandedOn,
        started: Instant,
    ) {
        let of_room = (key, room.to_owned());
        let before = self
            .handed
            .get(&of_room)
            .filter(|before| (&before.moderators, before.people) == (&now.moderators, now.people));
        let mut through = before.map_or(0, |before| before.through);
        let refused = (key, Some(of_room.1.clone()));
        if through >= now.through
            || !waited(self.handed_refused.get(&(key, None)))
            || !waited(self.handed_refused.get(&refused))
        {
            return;
        }
        let mut kept = true;
        for _ in 0..BATCHES {
            if !self.running()
                || !self.link.connected(&key)
                || !self.audience.may_send(&self.own, &key)
                || self.passed(started)
                || !self.audience.carries(&self.store, network, room, &key)
            {
                return;
            }
            let Ok(Some(page)) = self.handed_page(network, room, through, now) else {
                return;
            };
            let mut slow = false;
            if !(page.records.is_empty() && page.undone.is_empty()) {
                let moderation = SharedModeration {
                    room: room.to_owned(),
                    records: page.records,
                    undone: page.undone.iter().map(ModerationRecord::id).collect(),
                };
                let sending = Instant::now();
                let answer = self.link.moderation(key, &moderation);
                // A refusal of one room's says nothing of the others.
                let of_the_room = matches!(answer, Err(NO_ROOM | BAD_POST | NOT_KEPT));
                slow = sending.elapsed() > SLOW || answer.is_err() && !of_the_room;
                // The room waits longer so another room gets the participant's next turn.
                let from = self.handed_waits((key, None), slow, Instant::now());
                if kept {
                    self.handed_waits(refused.clone(), of_the_room, from);
                }
                // It kept those it could check, so what comes after goes too, and all of it again later.
                kept &= answer != Err(NOT_KEPT);
                if answer.is_err() && answer != Err(NOT_KEPT) {
                    return;
                }
            }
            through = page.through;
            if kept {
                let held = HandedOn {
                    through,
                    ..now.clone()
                };
                self.handed.insert(of_room.clone(), held);
            }
            if slow || !page.more {
                return;
            }
        }
    }

    /// Notes whether records for `at` wait after `from` before the next try, longer each time in a row, and
    /// answers until when.
    fn handed_waits(
        &mut self,
        at: (EndpointId, Option<String>),
        waits: bool,
        from: Instant,
    ) -> Instant {
        let before = self.handed_refused.remove(&at);
        if !waits {
            return from;
        }
        let failure = Failure::advance(before.as_ref(), from);
        let next = failure.next;
        self.handed_refused.insert(at, failure);
        next
    }

    /// What happened in `room` after `through`, for the linked network's participants. Left out: a hide or a
    /// mute by somebody who doesn't moderate any more, which nobody there could check; what has a key they
    /// don't know from the room, as signer or as the one muted, by hash too; and the same for the home's own key in the
    /// room's network. They are told of everyone else in the room, so its signature would show whose it is
    /// (D81).
    fn handed_page(
        &self,
        network: &str,
        room: &str,
        through: u64,
        now: &HandedOn,
    ) -> Result<Option<RoomModeration>, String> {
        let store = &self.store;
        let page = self
            .audience
            .records(store, network, room, |members, own| {
                let Some(moderated) = super::mutes::room_for_records(store, members, own, room)?
                else {
                    return Ok(None);
                };
                let mut page =
                    members.room_moderation(&moderated.name, through, SHARED_RECORDS_MAX)?;
                let mut known = store.everyone(room)?;
                if known.len() != now.people {
                    // Somebody came in since, whom the participant may not have been shown yet.
                    return Ok(None);
                }
                known.retain(|key| *key != moderated.home);
                let both = page.records.iter().chain(&page.undone);
                let by_hash = both.filter_map(|record| match &record.body.act {
                    Act::MuteLinked { subject, .. } => Some(subject.as_str()),
                    _ => None,
                });
                let linked = moderated.linked_people(store, room, by_hash)?;
                let told = |record: &ModerationRecord| {
                    known.contains(&record.body.signer)
                        && match &record.body.act {
                            Act::Mute { subject, .. } => known.contains(subject),
                            Act::MuteLinked { subject, .. } => {
                                linked.get(subject).is_some_and(|key| known.contains(key))
                            }
                            _ => true,
                        }
                };
                page.undone.retain(|record| told(record));
                page.records
                    .retain(|record| now.moderators.contains(&record.body.signer) && told(record));
                Ok(Some(page))
            })?;
        Ok(page.flatten())
    }

    /// Sends what waits for the homes of `network`'s rooms, answering whether another step must
    /// follow at once.
    fn outbox_step(&mut self, network: &str) -> bool {
        let Ok(now) = super::now() else { return false };
        let link = &self.link;
        let audience = &self.audience;
        let own = &self.own;
        let step = self.outbox.step(
            &mut self.store,
            &super::room_outbox::Homes {
                network,
                turn: self.turn,
                links: &|| audience.counted(network),
                stopped: &|other| audience.stopped(network, other),
            },
            now,
            Instant::now,
            |key, outgoing| {
                if !audience.may_send(own, &key) {
                    return Err(ROOM_STORE);
                }
                match outgoing {
                    super::room_outbox::Outgoing::Post(post) => link.post(key, post).map(Some),
                    super::room_outbox::Outgoing::Status(edit) => link.status(key, edit),
                }
            },
            |key| link.connected(key),
        );
        step.unwrap_or(false)
    }

    fn push_cycle(&mut self, fleet: &Mutex<FleetDb>) {
        self.linked.clear();
        let Ok(now) = super::now() else { return };
        if self.pruned.elapsed() >= PRUNE && self.store.prune_cache(now).is_ok() {
            self.pruned = Instant::now();
        }
        let peers = {
            let Ok(fleet) = fleet.lock() else { return };
            let Ok(Some(network)) = fleet.personal_network() else {
                return;
            };
            if network.state != "member" {
                return;
            }
            let Ok(computers) = fleet.computers() else {
                return;
            };
            (network.id, computers)
        };
        self.linked = self.audience.linked(&peers.0);
        for computer in peers.1 {
            if !self.running() {
                break;
            }
            if computer.state != State::Accepted {
                continue;
            }
            let Ok(key) = computer.key.parse::<EndpointId>() else {
                continue;
            };
            if key == self.own {
                continue;
            }
            let due = self
                .failures
                .get(&key)
                .is_none_or(|failure| Instant::now() >= failure.next)
                || self.link.connected(&key);
            if !due {
                continue;
            }
            if self.send_batches(key, &peers.0).is_err() {
                let failure = Failure::advance(self.failures.get(&key), Instant::now());
                self.failures.insert(key, failure);
            } else {
                self.failures.remove(&key);
            }
        }
    }

    fn send_batches(&mut self, key: EndpointId, network: &str) -> Result<(), String> {
        let started = Instant::now();
        let member = key.to_string();
        // Rooms are taken in id order; a room the member refuses is passed over, so it never holds back the rest.
        let mut after_room = String::new();
        let personal = matches!(self.audience, Audience::Personal { .. });
        let (mut sent, mut told) = (0, false);
        while sent < BATCHES
            && self.running()
            && self.audience.may_send(&self.own, &key)
            && ((sent == 0 && !told) || self.turn.is_none_or(|turn| started.elapsed() < turn))
        {
            let Some(Owed {
                push,
                stand_ins,
                cards,
                names,
            }) = self.next_push(&member, network, &after_room)?
            else {
                break;
            };
            let room = (key, push.room.clone());
            if self
                .refused
                .get(&room)
                .is_some_and(|failure| Instant::now() < failure.next)
            {
                after_room = push.room;
                continue;
            }
            // A frame its members would reset is refused here, so it backs off that room alone.
            let valid = match personal {
                true => valid_personal_push(&push),
                false => valid_network_push(&push),
            };
            if valid && self.tell_record(key)? {
                // The push is chosen again: its member may have been taken out of the room meanwhile.
                told = true;
                continue;
            }
            let cards = self.missing(&key, cards);
            if valid && !cards.is_empty() {
                // As with the record, the push is chosen again once the cards are there.
                told = true;
                if self.link.cards(key, &cards)? {
                    let held = self.carded.entry(key).or_default();
                    held.extend(cards.into_iter().map(|card| card.signature));
                } else {
                    let failure = Failure::advance(self.refused.get(&room), Instant::now());
                    self.refused.insert(room, failure);
                    after_room = push.room;
                }
                continue;
            }
            // After the cards, since a name counts only of whom one shows.
            if valid && self.tell_names(key, names)? {
                told = true;
                continue;
            }
            sent += 1;
            let answer = if valid {
                self.store
                    .stand_ins_sending(&member, &push.room, &stand_ins)?;
                self.link.push(key, &push)
            } else {
                Err(BAD_POST)
            };
            match answer {
                Ok(held) => {
                    self.refused.remove(&room);
                    self.record(key, &push, held)?;
                }
                Err(reason) if refuses_room(reason, personal && push.shared.is_some()) => {
                    // One that lost its store holds no card any more.
                    if push.shared.is_some() {
                        self.carded.remove(&key);
                        self.named.remove(&key);
                    }
                    let failure = Failure::advance(self.refused.get(&room), Instant::now());
                    self.refused.insert(room, failure);
                    after_room = push.room;
                }
                Err(reason) => return Err(reason.to_owned()),
            }
        }
        Ok(())
    }

    /// Hands a participant those of `names` that it has not said it holds, answering whether any were sent
    /// now, taken or not. One that takes none, as an older Radio, is sent the room all the same.
    fn tell_names(
        &mut self,
        key: EndpointId,
        mut names: Vec<Record>,
    ) -> Result<bool, &'static str> {
        if names.is_empty() {
            return Ok(false);
        }
        let (members, _) = self.audience.members();
        let record = members.lock().map_err(|_| ROOM_STORE)?.fleet()?;
        let version = record.map_or((0, 0), |record| (record.body.epoch, record.body.version));
        self.named.retain(|_, (held, _)| *held == version);
        if let Some((_, held)) = self.named.get(&key) {
            names.retain(|name| !held.contains(name.rank().1));
        }
        if names.is_empty() || !waited(self.names_refused.get(&key)) {
            return Ok(false);
        }
        match self.link.names(key, &names) {
            Ok(true) => {
                self.names_refused.remove(&key);
                let (_, held) = (self.named.entry(key)).or_insert((version, HashSet::new()));
                held.extend(names.iter().map(|name| name.rank().1.to_owned()));
            }
            // It would not get the room either.
            Err(reason) if !self.link.connected(&key) => return Err(reason),
            _ => {
                let failure = Failure::advance(self.names_refused.get(&key), Instant::now());
                self.names_refused.insert(key, failure);
            }
        }
        Ok(true)
    }

    /// Those of `cards` that the participant has not said it holds.
    fn missing(&self, key: &EndpointId, mut cards: Vec<MemberCard>) -> Vec<MemberCard> {
        if let Some(held) = self.carded.get(key) {
            cards.retain(|card| !held.contains(&card.signature));
        }
        cards
    }

    /// Sends a participant the network's record before what it allows, when a founder has set a rate:
    /// a participant that has not heard of a higher one would leave out what this home let through. The
    /// record is read after the push it goes ahead of was made, so it is never the older of the two.
    /// Answers whether it was sent now, taken or not.
    fn tell_record(&mut self, key: EndpointId) -> Result<bool, &'static str> {
        let Audience::Participants { members, .. } = &self.audience else {
            return Ok(false);
        };
        let record = members.lock().map_err(|_| ROOM_STORE)?.fleet()?;
        let Some(record) = record.filter(|record| record.body.rate.is_some()) else {
            return Ok(false);
        };
        let version = (record.body.epoch, record.body.version);
        let told = self.told.entry(key).or_default();
        let before = match told.refused {
            Some((refused, turns, last)) => {
                // It is asked again now and then, since it may be a newer Radio by now.
                if refused == version && turns >= TELLS && last.elapsed() < MAX_BACKOFF {
                    return Ok(false);
                }
                // One that could not take an older record has one try with this one.
                turns.min(TELLS - 1)
            }
            None => 0,
        };
        if told.held == Some(version) {
            return Ok(false);
        }
        let Err(reason) = self.link.record(key, &record) else {
            *told = Told {
                held: Some(version),
                refused: None,
            };
            return Ok(true);
        };
        if !self.link.connected(&key) {
            return Err(reason);
        }
        // A Radio older than the rate can't read the record. It is sent the rooms all the same.
        let turns = before + 1;
        told.refused = Some((version, turns, Instant::now()));
        if turns < TELLS { Err(reason) } else { Ok(true) }
    }

    /// The next push owed to `member`, from the first room after `after_room` that may go to it now.
    fn next_push(
        &self,
        member: &str,
        network: &str,
        after_room: &str,
    ) -> Result<Option<Owed>, String> {
        let now = super::now()?;
        if matches!(self.audience, Audience::Participants { .. }) {
            return self.next_to_participant(member, network, after_room, now);
        }
        let own = (self.store)
            .push_batch(member, network, &self.host, now, 32, after_room)?
            .map(|batch| {
                Ok::<_, String>(Owed {
                    push: frame(batch, None, None, millis(now))?,
                    stand_ins: Vec::new(),
                    cards: Vec::new(),
                    names: Vec::new(),
                })
            })
            .transpose()?;
        if self.linked.is_empty() {
            return Ok(own);
        }
        // Both go in one order, so that a room of either kind is passed over as any other. A shared one
        // that can't be read holds up none of the person's own.
        match (
            own,
            self.next_to_participant(member, network, after_room, now),
        ) {
            (Some(own), Ok(Some(shared))) if shared.push.room < own.push.room => Ok(Some(shared)),
            (Some(own), _) => Ok(Some(own)),
            (None, shared) => shared,
        }
    }

    /// The next push of a room that goes only to its participants.
    fn next_to_participant(
        &self,
        member: &str,
        network: &str,
        after_room: &str,
        now: f64,
    ) -> Result<Option<Owed>, String> {
        let (members, links) = self.audience.members();
        // Who is only in the other network of a shared room gets it over that one's link.
        let here = match member.parse() {
            Ok(key) => members.lock().map_err(|_| ROOM_STORE)?.standing(&key)?,
            Err(_) => Standing::Unknown,
        };
        let over = match here {
            Standing::Accepted => self.over(network),
            _ => network.into(),
        };
        let mut after_room = after_room.to_owned();
        let (store, started) = (&self.store, Instant::now());
        while let Some(mut push) =
            store.participant_batch(member, over, &self.host, now, 32, &after_room)?
        {
            if push.shared.is_some()
                && let Some(opener) = store.opener(&push.batch.room)?
            {
                push.from_home(&opener, &self.own.to_string());
            }
            // One that can't be read holds up no other room.
            let ready = links.ready(&mut push, members, network, &self.own);
            let cards = ready.ok().flatten();
            let room = push.batch.room.clone();
            let replaced = self
                .audience
                .records(store, network, &room, |members, own| {
                    super::hides::for_push(store, members, own, &mut push.batch)
                })?;
            let (Some(cards), Some(replaced)) = (cards, replaced) else {
                after_room = room;
                if !self.running() || self.turn.is_some_and(|turn| started.elapsed() >= turn) {
                    break;
                }
                continue;
            };
            let names = links.names(&push, &cards, members);
            let people = PushedParticipants {
                after: push.after,
                keys: push.keys,
            };
            let shared = push.shared.map(|shared| PushedShare {
                network: shared.network,
                theirs: shared.theirs,
                ended: shared.ended,
            });
            let push = frame(push.batch, Some(people), shared, millis(now))?;
            let numbers: HashSet<u64> = push.messages.iter().map(|message| message.seq).collect();
            return Ok(Some(Owed {
                push,
                stand_ins: (replaced.into_iter())
                    .filter(|seq| numbers.contains(seq))
                    .collect(),
                cards,
                names,
            }));
        }
        Ok(None)
    }

    /// Keeps what a member says it holds after `push`.
    fn record(&mut self, key: EndpointId, push: &RoomPush, held: Cached) -> Result<(), String> {
        let member = key.to_string();
        let Some(people) = &push.participants else {
            return self.store.pushed(&member, &push.room, held.through);
        };
        let held = Positions {
            through: held.through,
            participants: held.participants.ok_or(BAD_REPLY)?,
        };
        let before = Positions {
            through: if push.from_start { 0 } else { push.after },
            participants: people.after,
        };
        self.store.participant_pushed(&member, &push.room, held)?;
        // A member that took nothing ends its turn and backs off. One that holds less than it said
        // is sent the room again from there, once in a while for each room.
        if held == before {
            return Err(BAD_REPLY.into());
        }
        if held.through < before.through || held.participants < before.participants {
            self.secrets_refused.remove(&(key, Some(push.room.clone())));
            let now = Instant::now();
            self.went_back
                .retain(|_, at| now.duration_since(*at) < MAX_BACKOFF);
            let room = (key, push.room.clone());
            if self.went_back.contains_key(&room) {
                return Err(BAD_REPLY.into());
            }
            self.went_back.insert(room, now);
            // What it lost may hold the network's record too.
            if let Some(told) = self.told.get_mut(&key) {
                told.held = None;
            }
        }
        Ok(())
    }
}

/// A refusal about one room's content or id, which says nothing about the member's other rooms. Of a
/// room shared with the personal network neither does one about its space or the linked network's store.
fn refuses_room(reason: &str, shared_with_personal: bool) -> bool {
    matches!(reason, ROOM_HELD | BAD_POST)
        || shared_with_personal && matches!(reason, ROOM_STORE | NO_ROOM)
}

fn frame(
    mut batch: Batch,
    participants: Option<PushedParticipants>,
    shared: Option<PushedShare>,
    at: u64,
) -> Result<RoomPush, String> {
    let mut push = RoomPush {
        room: batch.room,
        title: batch.title,
        created: millis(batch.created),
        after: batch.after,
        from_start: batch.from_start,
        at,
        participants,
        shared,
        messages: batch
            .messages
            .into_iter()
            .map(|message| PushedMessage {
                seq: message.seq,
                kind: message.kind.word().into(),
                author_host: message.author_host,
                author_kind: message.author.kind,
                author: message.author.name,
                body: message.body,
                sent_at: millis(message.sent_at),
                delivered_at: message.delivered_at.map(millis),
                quote: batch.quotes.remove(&message.seq),
            })
            .collect(),
        status: batch
            .status
            .into_iter()
            .map(|line| PushedStatus {
                key: line.key,
                line: line.line,
                set_by_kind: line.set_by.kind,
                set_by: line.set_by.name,
                set_at: millis(line.set_at),
                expires_at: line.expires_at.map(millis),
                set_by_key: line.set_by_key,
            })
            .collect(),
    };
    loop {
        let bytes = serde_json::to_vec(&Request::RoomPush { push: push.clone() })
            .map_err(|_| FRAME_FAILED)?;
        if bytes.len() <= FRAME_MAX {
            return Ok(push);
        }
        if push.messages.len() <= 1 {
            return Err(FRAME_FAILED.into());
        }
        push.messages.pop();
    }
}

/// A computer that did not take what it was sent, and when it is tried again.
pub(super) struct Failure {
    pub(super) delay: Duration,
    pub(super) next: Instant,
    /// Whether it was already tried while connected since, so it waits for `next` like any other.
    pub(super) tried_connected: bool,
}

impl Failure {
    pub(super) fn advance(previous: Option<&Self>, now: Instant) -> Self {
        Self::with_backoff(previous, now, FIRST_BACKOFF, MAX_BACKOFF)
    }

    pub(super) fn with_backoff(
        previous: Option<&Self>,
        now: Instant,
        first: Duration,
        maximum: Duration,
    ) -> Self {
        let delay = previous.map_or(first, |failure| (failure.delay * 2).min(maximum));
        Self {
            delay,
            next: now + delay,
            tried_connected: false,
        }
    }
}

/// Whether what failed may be tried again now.
fn waited(failure: Option<&Failure>) -> bool {
    failure.is_none_or(|failure| Instant::now() >= failure.next)
}

#[cfg(test)]
#[path = "shared_push_tests.rs"]
mod shared_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use radio_link::wire::Request;
    use radio_rooms::{Author, Message, MessageKind, StatusLine};

    #[test]
    fn room_push_frames_fit_the_serialized_request_cap() {
        let messages = (1..=32)
            .map(|seq| Message {
                seq,
                kind: MessageKind::Post,
                author_host: "birch".into(),
                author: Author::human("wren"),
                body: "\\".repeat(4096),
                sent_at: 1.0,
                delivered_at: Some(2.0),
            })
            .collect();
        let batch = Batch {
            room: "garden".into(),
            title: "Garden".into(),
            created: 1.0,
            after: 0,
            from_start: true,
            messages,
            status: vec![StatusLine {
                key: "work".into(),
                line: "Ready".into(),
                set_by: Author::human("wren"),
                set_at: 1.0,
                expires_at: None,
                set_by_key: None,
            }],
            quotes: Default::default(),
        };
        let result = frame(batch, None, None, 3_000);
        assert!(
            result.is_ok(),
            "a valid batch must become a bounded room push"
        );
        let push = result.unwrap();
        assert!(!push.messages.is_empty());
        assert!(
            push.messages.len() < 32,
            "escaped message bytes must count toward the cap"
        );
        assert!(
            serde_json::to_vec(&Request::RoomPush { push: push.clone() })
                .unwrap()
                .len()
                <= 48 * 1024
        );
        assert_eq!(
            push.messages
                .iter()
                .map(|message| message.seq)
                .collect::<Vec<_>>(),
            (1..=push.messages.len() as u64).collect::<Vec<_>>()
        );
        assert_eq!(push.status[0].line, "Ready");
        assert_eq!(push.created, 1_000);
        assert_eq!(push.messages[0].sent_at, 1_000);
        assert_eq!(push.messages[0].delivered_at, Some(2_000));
    }

    const RATE: radio_rooms::Rate = radio_rooms::Rate {
        minute: 20,
        day: 600,
    };

    type Answers = dyn FnMut(EndpointId, &RoomPush) -> Result<Cached, &'static str> + Send;
    type Meanwhile = dyn FnMut(EndpointId) + Send;
    type SecretAnswers = dyn FnMut(EndpointId, &RoomSecret) -> Result<(), &'static str> + Send;
    type LiftedAnswers = dyn FnMut(EndpointId, &LiftedMessage) -> Result<(), &'static str> + Send;
    type SentSecret = (EndpointId, String, String, usize);
    /// A link that records every push and answers as told.
    #[derive(Clone)]
    struct FakeLine {
        connected: Arc<Mutex<Vec<EndpointId>>>,
        sent: Arc<Mutex<Vec<EndpointId>>>,
        /// The writes sent to a room's home, by what they say.
        written: Arc<Mutex<Vec<(EndpointId, String)>>>,
        answers: Arc<Mutex<Box<Answers>>>,
        secrets: Arc<Mutex<Vec<SentSecret>>>,
        lifted: Arc<Mutex<Vec<(EndpointId, LiftedMessage)>>>,
        lifted_answers: Arc<Mutex<Box<LiftedAnswers>>>,
        secret_answers: Arc<Mutex<Box<SecretAnswers>>>,
        /// The records sent, by version, and how many pushes had gone out before each.
        told: Arc<Mutex<Vec<(EndpointId, u64, usize)>>>,
        /// The participants that can't read a record.
        deaf: Arc<Mutex<Vec<EndpointId>>>,
        /// What happens at this home while a record is answered.
        meanwhile: Arc<Mutex<Box<Meanwhile>>>,
    }

    impl Line for FakeLine {
        fn running(&self) -> bool {
            true
        }
        fn connected(&self, key: &EndpointId) -> bool {
            self.connected.lock().unwrap().contains(key)
        }
        fn record(&self, key: EndpointId, record: &FleetRecord) -> Result<(), &'static str> {
            let sent = self
                .sent
                .lock()
                .unwrap()
                .iter()
                .filter(|to| **to == key)
                .count();
            let mut told = self.told.lock().unwrap();
            told.push((key, record.body.version, sent));
            self.meanwhile.lock().unwrap()(key);
            if self.deaf.lock().unwrap().contains(&key) {
                return Err(BAD_REPLY);
            }
            Ok(())
        }
        fn push(&self, key: EndpointId, push: &RoomPush) -> Result<Cached, &'static str> {
            self.sent.lock().unwrap().push(key);
            self.answers.lock().unwrap()(key, push)
        }
        fn cards(&self, _: EndpointId, _: &[MemberCard]) -> Result<bool, &'static str> {
            unreachable!("no room here is shared")
        }
        fn names(&self, _: EndpointId, _: &[Record]) -> Result<bool, &'static str> {
            unreachable!("no room here is shared")
        }
        fn secret(&self, key: EndpointId, secret: &RoomSecret) -> Result<(), &'static str> {
            let sent = self
                .sent
                .lock()
                .unwrap()
                .iter()
                .filter(|to| **to == key)
                .count();
            self.secrets.lock().unwrap().push((
                key,
                secret.room.clone(),
                secret.secret.clone(),
                sent,
            ));
            self.secret_answers.lock().unwrap()(key, secret)
        }
        fn moderation(&self, _: EndpointId, _: &SharedModeration) -> Result<(), &'static str> {
            unreachable!("no room here is shared")
        }
        fn lifted(&self, key: EndpointId, message: &LiftedMessage) -> Result<(), &'static str> {
            self.lifted.lock().unwrap().push((key, message.clone()));
            self.lifted_answers.lock().unwrap()(key, message)
        }
        fn post(&self, key: EndpointId, post: &RoomPost) -> Result<u64, &'static str> {
            let mut written = self.written.lock().unwrap();
            written.push((key, post.body.clone()));
            Ok(10 + written.len() as u64)
        }
        fn status(
            &self,
            key: EndpointId,
            edit: &RoomStatusEdit,
        ) -> Result<Option<u64>, &'static str> {
            let line = edit.line.clone().unwrap_or_default();
            self.written.lock().unwrap().push((key, line));
            Ok(Some(20))
        }
    }

    /// A worker for one network whose room `garden` has two participants besides this computer,
    /// answered by `answers`.
    fn network_worker(
        name: &str,
        answers: impl FnMut(EndpointId, &RoomPush) -> Result<Cached, &'static str> + Send + 'static,
    ) -> (std::path::PathBuf, Pusher, FakeLine, [EndpointId; 2]) {
        let folder = std::env::temp_dir().join(format!(
            "radio-room-worker-{name}-{}",
            radio_link::SecretKey::generate().public()
        ));
        let network = "ab".repeat(32);
        let mut keys: Vec<EndpointId> = (0..3)
            .map(|_| radio_link::SecretKey::generate().public())
            .collect();
        keys.sort_by_key(ToString::to_string);
        let [first, second, own] = keys.try_into().unwrap();
        let mut store = RoomStore::open(&folder.join("rooms.db")).unwrap();
        let now = crate::server::now().unwrap();
        store
            .create_room("garden", "maple", "Garden", now, &network)
            .unwrap();
        for key in [first, second] {
            store
                .add_participant(
                    "garden",
                    &network,
                    "maple",
                    &own.to_string(),
                    &key.to_string(),
                )
                .unwrap();
        }
        store
            .post("garden", "maple", &Author::human("wren"), "hello", now)
            .unwrap();
        let members = Arc::new(Mutex::new(
            FleetDb::open(&folder.join("members.db")).unwrap(),
        ));
        let line = FakeLine {
            told: Arc::default(),
            deaf: Arc::default(),
            meanwhile: Arc::new(Mutex::new(Box::new(|_| ()))),
            connected: Arc::default(),
            sent: Arc::default(),
            written: Arc::default(),
            answers: Arc::new(Mutex::new(Box::new(answers))),
            secrets: Arc::default(),
            lifted: Arc::default(),
            lifted_answers: Arc::new(Mutex::new(Box::new(|_, _| Ok(())))),
            secret_answers: Arc::new(Mutex::new(Box::new(|_, _| Ok(())))),
        };
        let pusher = Pusher {
            store,
            audience: Audience::Participants {
                network,
                members,
                links: SharedLinks::none(),
            },
            host: "maple".into(),
            own,
            link: Box::new(line.clone()),
            stop: Arc::default(),
            receiver: std::sync::mpsc::sync_channel(1).1,
            failures: HashMap::new(),
            outbox: super::super::room_outbox::Outbox::default(),
            refused: HashMap::new(),
            secrets_refused: HashMap::new(),
            lifted_refused: HashMap::new(),
            lifted_rooms_refused: HashMap::new(),
            lifted_after: None,
            handed: HashMap::new(),
            handed_refused: HashMap::new(),
            forgot_secrets: false,
            went_back: HashMap::new(),
            told: HashMap::new(),
            carded: HashMap::new(),
            named: HashMap::new(),
            names_refused: HashMap::new(),
            linked: Vec::new(),
            pruned: Instant::now(),
            turn: Some(TURN),
        };
        (folder, pusher, line, [first, second])
    }

    fn all(push: &RoomPush) -> Cached {
        let people = push.participants.as_ref().unwrap();
        Cached {
            through: push.after + push.messages.len() as u64,
            participants: Some(people.after + people.keys.len() as u64),
        }
    }

    #[test]
    fn a_removed_home_sends_nothing_until_named_a_moderator() {
        use radio_link::{
            fleet_db::Role,
            moderation::{self, Act, ModerationBody},
        };
        let (folder, mut worker, line, both) =
            network_worker("own-removed", |_, push| Ok(all(push)));
        let founder = found(&worker, &folder);
        let now = super::super::now().unwrap();
        let push = radio_rooms::ParticipantPush {
            batch: Batch {
                room: "meadow".into(),
                title: "Meadow".into(),
                created: now,
                after: 0,
                from_start: true,
                messages: Vec::new(),
                status: Vec::new(),
                quotes: Default::default(),
            },
            after: 0,
            keys: vec![both[0].to_string(), worker.own.to_string()],
            shared: None,
        };
        worker
            .store
            .cache_participant_push(
                &"ab".repeat(32),
                &worker.own.to_string(),
                "birch",
                &both[0].to_string(),
                &push,
                |_| None,
                RATE,
                now,
            )
            .unwrap();
        worker
            .store
            .queue_post(
                "meadow",
                "maple",
                &Author::human("wren"),
                "waiting",
                &"cd".repeat(16),
                now,
            )
            .unwrap();

        let signer = radio_link::SecretKey::generate();
        let record = moderation::sign(
            ModerationBody {
                network: "ab".repeat(32),
                signer: signer.public().to_string(),
                nonce: "ab".repeat(16),
                act: Act::Remove {
                    subject: worker.own.to_string(),
                },
            },
            &signer,
        );
        members_of(&worker)
            .apply_moderation(&record, &founder.public())
            .unwrap();
        line.connected.lock().unwrap().extend(both);
        worker.cycle();
        assert!(line.sent.lock().unwrap().is_empty());
        assert!(line.secrets.lock().unwrap().is_empty());
        assert!(line.told.lock().unwrap().is_empty());
        assert!(line.written.lock().unwrap().is_empty());
        let queued = worker.store.outbox("meadow").unwrap();
        assert_eq!(queued.len(), 1);
        assert!(queued[0].delivered_at.is_none());
        assert!(queued[0].failed_at.is_none());

        members_of(&worker)
            .change_role(&founder, &worker.own.to_string(), Role::Moderator, true)
            .unwrap();
        worker.cycle();
        assert_eq!(*line.sent.lock().unwrap(), both);
        assert_eq!(line.secrets.lock().unwrap().len(), 2);
        assert_eq!(
            *line.written.lock().unwrap(),
            [(both[0], "waiting".to_owned())]
        );
        assert!(
            worker.store.outbox("meadow").unwrap()[0]
                .delivered_at
                .is_some()
        );

        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_removed_participant_gets_nothing_until_named_a_moderator() {
        use radio_link::{
            fleet_db::Role,
            moderation::{self, Act, ModerationBody},
        };
        let (folder, mut worker, line, [removed, other]) =
            network_worker("removed", |_, push| Ok(all(push)));
        let founder = found(&worker, &folder);
        let network = "ab".repeat(32);
        let signer = radio_link::SecretKey::generate();
        let body = ModerationBody {
            network: network.clone(),
            signer: signer.public().to_string(),
            nonce: "ab".repeat(16),
            act: Act::Remove {
                subject: removed.to_string(),
            },
        };
        members_of(&worker)
            .apply_moderation(&moderation::sign(body, &signer), &founder.public())
            .unwrap();
        line.connected.lock().unwrap().push(other);
        worker.cycle();
        assert_eq!(*line.sent.lock().unwrap(), [other]);
        assert_eq!(
            line.secrets
                .lock()
                .unwrap()
                .iter()
                .map(|(key, ..)| *key)
                .collect::<Vec<_>>(),
            [other]
        );
        assert!(!worker.failures.contains_key(&removed));
        members_of(&worker)
            .change_role(&founder, &removed.to_string(), Role::Moderator, true)
            .unwrap();
        line.connected.lock().unwrap().push(removed);
        worker.cycle();
        assert_eq!(*line.sent.lock().unwrap(), [other, removed]);
        assert_eq!(
            line.secrets
                .lock()
                .unwrap()
                .iter()
                .map(|(key, ..)| *key)
                .collect::<Vec<_>>(),
            [other, removed]
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_members_store_that_cannot_be_read_sends_nothing() {
        let (folder, mut worker, line, both) =
            network_worker("members-unreadable", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        rusqlite::Connection::open(folder.join("members.db"))
            .unwrap()
            .execute_batch("DROP TABLE computers")
            .unwrap();
        worker.cycle();
        assert!(line.sent.lock().unwrap().is_empty());
        assert!(line.secrets.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_removal_during_a_turn_stops_its_next_batch() {
        use radio_link::moderation::Act;
        let (folder, mut worker, line, [removed, other]) =
            network_worker("removed-during-turn", |_, push| Ok(all(push)));
        let founder = found(&worker, &folder);
        for _ in 0..70 {
            say_more(&mut worker);
        }
        let Audience::Participants { members, .. } = &worker.audience else {
            unreachable!()
        };
        let members = members.clone();
        *line.answers.lock().unwrap() = Box::new(move |key, push| {
            if key == removed {
                members
                    .try_lock()
                    .unwrap()
                    .moderate(
                        &founder,
                        Act::Remove {
                            subject: removed.to_string(),
                        },
                    )
                    .unwrap();
            }
            Ok(all(push))
        });
        line.connected.lock().unwrap().extend([removed, other]);
        worker.cycle();
        assert_eq!(
            line.sent
                .lock()
                .unwrap()
                .iter()
                .filter(|key| **key == removed)
                .count(),
            1
        );
        assert!(
            line.sent
                .lock()
                .unwrap()
                .iter()
                .filter(|key| **key == other)
                .count()
                > 1
        );
        assert!(
            line.secrets
                .lock()
                .unwrap()
                .iter()
                .all(|(key, ..)| *key != removed)
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn an_own_removal_during_a_turn_stops_its_next_batch() {
        use radio_link::moderation::Act;
        let (folder, mut worker, line, [removed, other]) =
            network_worker("own-removed-during-turn", |_, push| Ok(all(push)));
        let founder = found(&worker, &folder);
        for _ in 0..70 {
            say_more(&mut worker);
        }
        let Audience::Participants { members, .. } = &worker.audience else {
            unreachable!()
        };
        let members = members.clone();
        let own = worker.own;
        *line.answers.lock().unwrap() = Box::new(move |key, push| {
            if key == removed {
                members
                    .try_lock()
                    .unwrap()
                    .moderate(
                        &founder,
                        Act::Remove {
                            subject: own.to_string(),
                        },
                    )
                    .unwrap();
            }
            Ok(all(push))
        });
        line.connected.lock().unwrap().extend([removed, other]);
        worker.cycle();
        assert_eq!(*line.sent.lock().unwrap(), [removed]);
        assert!(line.secrets.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_network_removal_while_answering_a_secret_stops_the_next_secret() {
        use radio_link::moderation::Act;
        let (folder, mut worker, line, both) =
            network_worker("removed-during-secret", |_, push| Ok(all(push)));
        let founder = found(&worker, &folder);
        add_secret_room(&mut worker, "birch", both);
        line.connected.lock().unwrap().extend(both);
        let Audience::Participants { members, .. } = &worker.audience else {
            unreachable!()
        };
        let members = members.clone();
        *line.secret_answers.lock().unwrap() = Box::new(move |key, _| {
            if key == both[0] {
                members
                    .try_lock()
                    .unwrap()
                    .moderate(
                        &founder,
                        Act::Remove {
                            subject: key.to_string(),
                        },
                    )
                    .unwrap();
            }
            Ok(())
        });
        worker.cycle();
        let secrets = line.secrets.lock().unwrap();
        assert_eq!(
            secrets.iter().filter(|(key, ..)| *key == both[0]).count(),
            1
        );
        assert_eq!(
            secrets.iter().filter(|(key, ..)| *key == both[1]).count(),
            2
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_participant_that_is_off_never_holds_back_a_connected_one() {
        let on = Arc::new(Mutex::new(None));
        let reached = on.clone();
        let (folder, mut worker, line, [off, there]) = network_worker("off", move |key, push| {
            if *reached.lock().unwrap() == Some(key) {
                Ok(all(push))
            } else {
                Err(radio_link::wire::ROOM_STORE)
            }
        });
        *on.lock().unwrap() = Some(there);
        line.connected.lock().unwrap().push(there);
        assert!(worker.cycle(), "a failed dial starts over at once");
        assert_eq!(*line.sent.lock().unwrap(), [there, off], "connected first");
        assert!(!worker.cycle(), "nothing is due");
        assert_eq!(
            line.sent.lock().unwrap().len(),
            2,
            "the one that is off backs off"
        );
        // It comes back before its time: one early turn.
        *on.lock().unwrap() = Some(off);
        line.connected.lock().unwrap().push(off);
        worker.cycle();
        assert_eq!(line.sent.lock().unwrap()[2..], [off]);
        assert!(worker.failures.is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_secret_reset_the_store_refuses_does_not_hold_back_rooms() {
        let (folder, mut worker, line, both) =
            network_worker("secret-reset-wait", |_, push| Ok(all(push)));
        let network = "ab".repeat(32);
        line.connected.lock().unwrap().extend(both);
        worker.participant_cycle(&network);
        say_more(&mut worker);
        worker.store.room_secret(&network, "garden").unwrap();
        let writer = rusqlite::Connection::open(folder.join("rooms.db")).unwrap();
        // A push moves a position; only the reset leaves them all as they are.
        writer
            .execute_batch(
                "CREATE TRIGGER refuse BEFORE UPDATE ON room_pushes WHEN NEW.through = OLD.through
                BEGIN SELECT RAISE(ABORT, 'refused'); END",
            )
            .unwrap();
        worker.cycle();
        assert_eq!(line.sent.lock().unwrap()[2..], both);
        assert!(line.secrets.lock().unwrap().is_empty());
        writer.execute_batch("DROP TRIGGER refuse").unwrap();
        worker.cycle();
        assert_eq!(line.secrets.lock().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn room_secrets_share_one_time_budget_across_members() {
        let (folder, mut worker, line, both) =
            network_worker("secret-cycle-budget", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        let network = "ab".repeat(32);
        worker.participant_cycle(&network);
        worker.store.room_secret(&network, "garden").unwrap();
        let turn = Duration::from_secs(1);
        worker.turn = Some(turn);
        *line.secret_answers.lock().unwrap() = Box::new(move |_, _| {
            std::thread::sleep(turn);
            Ok(())
        });
        worker.secret_cycle(&network);
        assert_eq!(
            line.secrets.lock().unwrap().len(),
            1,
            "one slow member uses the whole secret cycle's budget"
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_slow_room_secret_refusal_backs_off_the_whole_member() {
        for reason in [NO_ROOM, BAD_POST] {
            let (folder, mut worker, line, both) =
                network_worker("secret-slow-refusal", |_, push| Ok(all(push)));
            add_secret_room(&mut worker, "meadow", both);
            line.connected.lock().unwrap().extend(both);
            *line.secret_answers.lock().unwrap() = Box::new(move |key, secret| {
                if key == both[0] && secret.room == "garden" {
                    std::thread::sleep(Duration::from_millis(2100));
                    Err(reason)
                } else {
                    Ok(())
                }
            });
            worker.cycle();
            assert!(
                worker.secrets_refused.contains_key(&(both[0], None)),
                "a slow {reason} backs off the whole member"
            );
            let sent = line.secrets.lock().unwrap().len();
            worker.cycle();
            assert_eq!(line.secrets.lock().unwrap().len(), sent);
            assert_eq!(
                line.secrets
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(key, _, _, _)| *key == both[0])
                    .count(),
                1,
                "the slow member cannot refuse another room this cycle"
            );
            for failure in worker.secrets_refused.values_mut() {
                failure.next -= FIRST_BACKOFF;
            }
            worker.cycle();
            assert_eq!(line.secrets.lock().unwrap()[sent].1, "meadow");
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    #[test]
    fn a_started_network_worker_sends_held_secrets_again() {
        let (folder, mut worker, line, both) =
            network_worker("secret-restart", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        worker.cycle();
        assert_eq!(line.secrets.lock().unwrap().len(), 2);
        let secret = line.secrets.lock().unwrap()[0].2.clone();
        let mut worker = Pusher {
            store: RoomStore::open(&folder.join("rooms.db")).unwrap(),
            forgot_secrets: false,
            ..worker
        };
        let (wake, receiver) = std::sync::mpsc::sync_channel(1);
        worker.receiver = receiver;
        let (sent, received) = std::sync::mpsc::channel();
        *line.secret_answers.lock().unwrap() = Box::new(move |_, _| {
            sent.send(()).unwrap();
            Ok(())
        });
        let stop = worker.stop.clone();
        let running = std::thread::spawn(move || worker.run());
        let first = received.recv_timeout(Duration::from_secs(20));
        let second = received.recv_timeout(Duration::from_secs(20));
        stop.store(true, Ordering::Release);
        let _ = wake.try_send(());
        running.join().unwrap();
        assert!(
            first.is_ok() && second.is_ok(),
            "a started worker must resend both held secrets"
        );
        let sent = line.secrets.lock().unwrap();
        assert_eq!(sent.len(), 4, "each secret is sent once more");
        assert!(sent.iter().all(|(_, _, held, _)| *held == secret));
        drop(sent);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_connected_participant_gets_the_rooms_secret_after_the_room_once() {
        let (folder, mut worker, line, both) =
            network_worker("secret-once", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        worker.cycle();
        let secret = worker
            .store
            .room_secret(&"ab".repeat(32), "garden")
            .unwrap()
            .unwrap();
        assert_eq!(
            *line.secrets.lock().unwrap(),
            both.map(|key| (key, "garden".to_owned(), secret.clone(), 1)),
            "the room arrives before its secret"
        );
        say_more(&mut worker);
        worker.cycle();
        assert_eq!(
            line.secrets.lock().unwrap().len(),
            2,
            "each participant holds it already"
        );
        assert!(worker.secrets_refused.is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn removal_lists_reach_connected_participants_once_and_later_joiners() {
        let (folder, mut worker, line, [removed, other]) =
            network_worker("secret-removal-list", |_, push| Ok(all(push)));
        let another = radio_link::SecretKey::generate().public();
        worker
            .store
            .add_participant(
                "garden",
                &"ab".repeat(32),
                "maple",
                &worker.own.to_string(),
                &another.to_string(),
            )
            .unwrap();
        line.connected
            .lock()
            .unwrap()
            .extend([removed, other, another]);
        let frames = Arc::new(Mutex::new(Vec::new()));
        let received = frames.clone();
        *line.secret_answers.lock().unwrap() = Box::new(move |key, secret| {
            received
                .lock()
                .unwrap()
                .push((key, serde_json::to_value(secret).unwrap()));
            Ok(())
        });
        worker.cycle();
        assert_eq!(
            frames.lock().unwrap().len(),
            3,
            "all initial participants hold the frame"
        );
        frames.lock().unwrap().clear();
        worker
            .store
            .remove_participant(
                "garden",
                &"ab".repeat(32),
                "maple",
                &worker.own.to_string(),
                &removed.to_string(),
            )
            .unwrap();
        worker.cycle();
        {
            let sent = frames.lock().unwrap();
            assert_eq!(
                sent.len(),
                2,
                "each remaining participant is owed the frame again"
            );
            let mut keys = sent.iter().map(|(key, _)| *key).collect::<Vec<_>>();
            keys.sort_by_key(ToString::to_string);
            let mut expected = [other, another];
            expected.sort_by_key(ToString::to_string);
            assert_eq!(keys, expected);
            assert!(
                sent.iter()
                    .all(|(_, frame)| frame["removed"] == serde_json::json!([1]))
            );
        }
        worker.cycle();
        assert_eq!(
            frames.lock().unwrap().len(),
            2,
            "an acknowledged list is sent once"
        );
        let later = radio_link::SecretKey::generate().public();
        worker
            .store
            .add_participant(
                "garden",
                &"ab".repeat(32),
                "maple",
                &worker.own.to_string(),
                &later.to_string(),
            )
            .unwrap();
        line.connected.lock().unwrap().push(later);
        worker.cycle();
        {
            let sent = frames.lock().unwrap();
            assert_eq!(sent.len(), 3);
            assert_eq!(sent[2].0, later);
            assert_eq!(sent[2].1["removed"], serde_json::json!([1]));
        }
        worker.cycle();
        assert_eq!(frames.lock().unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_disconnected_participant_is_never_dialed_for_a_rooms_secret() {
        let (folder, mut worker, line, [there, _]) =
            network_worker("secret-off", |_, push| Ok(all(push)));
        worker.cycle();
        assert!(line.secrets.lock().unwrap().is_empty());
        assert!(
            !worker
                .store
                .owed_secrets(&"ab".repeat(32), "maple", &worker.own.to_string())
                .unwrap()
                .is_empty()
        );
        line.connected.lock().unwrap().push(there);
        worker.cycle();
        let keys: Vec<_> = line
            .secrets
            .lock()
            .unwrap()
            .iter()
            .map(|(key, _, _, _)| *key)
            .collect();
        assert_eq!(keys, [there], "only the connected computer gets a secret");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_reset_secret_frame_does_not_hold_back_room_messages() {
        let (folder, mut worker, line, [older, other]) =
            network_worker("secret-reset", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend([older, other]);
        *line.secret_answers.lock().unwrap() =
            Box::new(
                move |key, _| {
                    if key == older { Err(BAD_REPLY) } else { Ok(()) }
                },
            );
        worker.cycle();
        assert_eq!(line.secrets.lock().unwrap().len(), 2);
        let failure = &worker.secrets_refused[&(older, None)];
        assert_eq!(failure.delay, FIRST_BACKOFF);
        say_more(&mut worker);
        worker.cycle();
        assert_eq!(*line.sent.lock().unwrap(), [older, other, older, other]);
        assert_eq!(
            line.secrets.lock().unwrap().len(),
            2,
            "the old computer waits for its backoff"
        );
        assert!(worker.failures.is_empty());
        assert!(worker.refused.is_empty());
        worker.secrets_refused.get_mut(&(older, None)).unwrap().next = Instant::now();
        worker.cycle();
        assert_eq!(line.secrets.lock().unwrap().len(), 3);
        assert_eq!(
            worker.secrets_refused[&(older, None)].delay,
            FIRST_BACKOFF * 2
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_reset_removal_frame_still_allows_the_older_participants_rooms() {
        let (folder, mut worker, line, [older, removed]) =
            network_worker("secret-removal-reset", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend([older, removed]);
        worker.cycle();
        worker
            .store
            .remove_participant(
                "garden",
                &"ab".repeat(32),
                "maple",
                &worker.own.to_string(),
                &removed.to_string(),
            )
            .unwrap();
        let frames = Arc::new(Mutex::new(Vec::new()));
        let received = frames.clone();
        *line.secret_answers.lock().unwrap() = Box::new(move |key, secret| {
            received
                .lock()
                .unwrap()
                .push((key, serde_json::to_value(secret).unwrap()));
            Err(BAD_REPLY)
        });
        worker.cycle();
        {
            let sent = frames.lock().unwrap();
            assert_eq!(
                sent.len(),
                1,
                "the changed list reaches the older participant"
            );
            assert_eq!(sent[0].0, older);
            assert_eq!(sent[0].1["removed"], serde_json::json!([2]));
        }
        let before = line.sent.lock().unwrap().len();
        say_more(&mut worker);
        worker.cycle();
        assert_eq!(&line.sent.lock().unwrap()[before..], [older]);
        assert!(worker.failures.is_empty());
        assert!(worker.refused.is_empty());
        assert_eq!(frames.lock().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(folder);
    }

    fn add_secret_room(worker: &mut Pusher, room: &str, keys: [EndpointId; 2]) {
        let now = crate::server::now().unwrap();
        let network = "ab".repeat(32);
        worker
            .store
            .create_room(room, "maple", "Room", now, &network)
            .unwrap();
        for key in keys {
            worker
                .store
                .add_participant(
                    room,
                    &network,
                    "maple",
                    &worker.own.to_string(),
                    &key.to_string(),
                )
                .unwrap();
        }
    }

    #[test]
    fn a_refused_rooms_secret_does_not_hold_back_another_rooms_secret() {
        for reason in [NO_ROOM, BAD_POST] {
            let (folder, mut worker, line, both) =
                network_worker("secret-refused", |_, push| Ok(all(push)));
            add_secret_room(&mut worker, "meadow", both);
            line.connected.lock().unwrap().extend(both);
            *line.secret_answers.lock().unwrap() = Box::new(move |key, secret| {
                if key == both[0] && secret.room == "garden" {
                    Err(reason)
                } else {
                    Ok(())
                }
            });
            worker.cycle();
            let sent: Vec<_> = line
                .secrets
                .lock()
                .unwrap()
                .iter()
                .map(|(key, room, _, _)| (*key, room.clone()))
                .collect();
            assert_eq!(
                sent,
                both.into_iter()
                    .flat_map(|key| ["garden", "meadow"].map(|room| (key, room.to_owned())))
                    .collect::<Vec<_>>()
            );
            assert!(
                worker
                    .secrets_refused
                    .contains_key(&(both[0], Some("garden".into())))
            );
            assert!(!worker.secrets_refused.contains_key(&(both[0], None)));
            worker.cycle();
            assert_eq!(
                line.secrets.lock().unwrap().len(),
                4,
                "only the refused room still waits"
            );
            assert!(worker.failures.is_empty());
            assert!(worker.refused.is_empty());
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    #[test]
    fn a_room_store_error_holds_back_a_members_secrets_but_not_its_messages() {
        let (folder, mut worker, line, [waiting, other]) =
            network_worker("secret-store", |_, push| Ok(all(push)));
        add_secret_room(&mut worker, "meadow", [waiting, other]);
        line.connected.lock().unwrap().extend([waiting, other]);
        *line.secret_answers.lock().unwrap() = Box::new(move |key, secret| {
            if key == waiting && secret.room == "garden" {
                Err(ROOM_STORE)
            } else {
                Ok(())
            }
        });
        worker.cycle();
        let rooms_sent = || {
            line.secrets
                .lock()
                .unwrap()
                .iter()
                .filter(|(key, _, _, _)| *key == waiting)
                .map(|(_, room, _, _)| room.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            rooms_sent(),
            ["garden"],
            "ROOM_STORE backs off every secret for the member"
        );
        assert_eq!(line.secrets.lock().unwrap().len(), 3);
        assert_eq!(
            worker.secrets_refused[&(waiting, None)].delay,
            FIRST_BACKOFF
        );
        let messages = line.sent.lock().unwrap().len();
        say_more(&mut worker);
        worker.cycle();
        assert_eq!(
            &line.sent.lock().unwrap()[messages..],
            [waiting, other],
            "room messages still go out during the secret backoff"
        );
        assert_eq!(rooms_sent(), ["garden"]);
        assert_eq!(line.secrets.lock().unwrap().len(), 3);
        assert!(worker.failures.is_empty());
        assert!(worker.refused.is_empty());
        worker
            .secrets_refused
            .get_mut(&(waiting, None))
            .unwrap()
            .next = Instant::now();
        *line.secret_answers.lock().unwrap() = Box::new(|_, _| Ok(()));
        worker.cycle();
        assert_eq!(rooms_sent(), ["garden", "garden", "meadow"]);
        assert!(worker.secrets_refused.is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_removed_participant_gets_no_room_secret() {
        let (folder, mut worker, line, [removed, other]) =
            network_worker("secret-removed", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend([removed, other]);
        worker
            .store
            .remove_participant(
                "garden",
                &"ab".repeat(32),
                "maple",
                &worker.own.to_string(),
                &removed.to_string(),
            )
            .unwrap();
        worker.cycle();
        let keys: Vec<_> = line
            .secrets
            .lock()
            .unwrap()
            .iter()
            .map(|(key, _, _, _)| *key)
            .collect();
        assert_eq!(keys, [other]);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_participant_removed_while_answering_a_secret_gets_no_more_secrets() {
        let (folder, mut worker, line, both) =
            network_worker("secret-during", |_, push| Ok(all(push)));
        add_secret_room(&mut worker, "meadow", both);
        line.connected.lock().unwrap().extend(both);
        let rooms = folder.join("rooms.db");
        let own = worker.own.to_string();
        *line.secret_answers.lock().unwrap() = Box::new(move |key, secret| {
            if key == both[0] && secret.room == "garden" {
                RoomStore::open(&rooms)
                    .unwrap()
                    .remove_participant("meadow", &"ab".repeat(32), "maple", &own, &key.to_string())
                    .unwrap();
            }
            Ok(())
        });
        worker.cycle();
        let sent: Vec<_> = line
            .secrets
            .lock()
            .unwrap()
            .iter()
            .map(|(key, room, _, _)| (*key, room.clone()))
            .collect();
        assert_eq!(
            sent,
            [
                (both[0], "garden".into()),
                (both[1], "garden".into()),
                (both[1], "meadow".into())
            ]
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_lost_room_clears_its_secret_refusal() {
        let (folder, mut worker, line, [lost, other]) =
            network_worker("secret-lost", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend([lost, other]);
        *line.secret_answers.lock().unwrap() =
            Box::new(
                move |key, _| {
                    if key == lost { Err(BAD_POST) } else { Ok(()) }
                },
            );
        worker.cycle();
        let mut lost_once = false;
        *line.answers.lock().unwrap() = Box::new(move |key, push| {
            if key == lost && !lost_once {
                lost_once = true;
                Ok(Cached {
                    through: 0,
                    participants: Some(0),
                })
            } else {
                Ok(all(push))
            }
        });
        *line.secret_answers.lock().unwrap() = Box::new(|_, _| Ok(()));
        say_more(&mut worker);
        worker.cycle();
        assert_eq!(
            line.secrets
                .lock()
                .unwrap()
                .iter()
                .filter(|(key, _, _, _)| *key == lost)
                .count(),
            2,
            "losing the room gives its secret another try at once"
        );
        assert!(worker.secrets_refused.is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn sending_room_secrets_stops_at_the_turns_end() {
        let (folder, mut worker, line, both) =
            network_worker("secret-turn", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        worker.turn = Some(Duration::ZERO);
        worker.cycle();
        assert!(
            line.secrets.lock().unwrap().is_empty(),
            "the turn has ended before the first secret"
        );
        worker.turn = Some(TURN);
        worker.cycle();
        assert_eq!(line.secrets.lock().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_secret_waiting_for_the_store_is_not_sent_after_its_turn() {
        let (folder, mut worker, line, [there, other]) =
            network_worker("secret-store-wait", |_, push| Ok(all(push)));
        for key in [there, other] {
            worker
                .store
                .participant_pushed(
                    &key.to_string(),
                    "garden",
                    Positions {
                        through: 1,
                        participants: 3,
                    },
                )
                .unwrap();
        }
        line.connected.lock().unwrap().push(there);
        let turn = Duration::from_millis(50);
        worker.turn = Some(turn);
        let writer = rusqlite::Connection::open(folder.join("rooms.db")).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        let started = Instant::now();
        let release = std::thread::spawn(move || {
            std::thread::sleep((started + turn * 3).saturating_duration_since(Instant::now()));
            writer.execute_batch("COMMIT").unwrap();
        });
        worker.send_secrets(there, &"ab".repeat(32), started);
        release.join().unwrap();
        assert!(
            line.secrets.lock().unwrap().is_empty(),
            "waiting for the store used up the secret's turn"
        );
        worker.turn = Some(TURN);
        worker.cycle();
        let keys: Vec<_> = line
            .secrets
            .lock()
            .unwrap()
            .iter()
            .map(|(key, _, _, _)| *key)
            .collect();
        assert_eq!(keys, [there], "the next turn sends the secret");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn one_turn_sends_at_most_the_batch_limit_of_secrets_per_participant() {
        let (folder, mut worker, line, both) =
            network_worker("secret-batches", |_, push| Ok(all(push)));
        for index in 0..BATCHES {
            add_secret_room(&mut worker, &format!("meadow-{index:02}"), both);
        }
        let rooms: Vec<_> = std::iter::once("garden".to_owned())
            .chain((0..BATCHES).map(|index| format!("meadow-{index:02}")))
            .collect();
        for key in both {
            for room in &rooms {
                worker
                    .store
                    .participant_pushed(
                        &key.to_string(),
                        room,
                        Positions {
                            through: u64::from(room == "garden"),
                            participants: 3,
                        },
                    )
                    .unwrap();
            }
        }
        line.connected.lock().unwrap().extend(both);
        worker.cycle();
        for key in both {
            assert_eq!(
                line.secrets
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(to, _, _, _)| *to == key)
                    .count(),
                BATCHES
            );
        }
        worker.cycle();
        assert_eq!(
            line.secrets.lock().unwrap().len(),
            (BATCHES + 1) * both.len()
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_stopped_worker_sends_no_further_secrets() {
        let (folder, mut worker, line, both) =
            network_worker("secret-stop", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        let stop = worker.stop.clone();
        *line.secret_answers.lock().unwrap() = Box::new(move |_, _| {
            stop.store(true, Ordering::Release);
            Ok(())
        });
        worker.cycle();
        assert_eq!(line.secrets.lock().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(folder);
    }

    fn members_of(worker: &Pusher) -> std::sync::MutexGuard<'_, FleetDb> {
        let Audience::Participants { members, .. } = &worker.audience else {
            unreachable!()
        };
        members.lock().unwrap()
    }

    /// Gives the worker's network its first record, and answers its founder's key.
    fn found(worker: &Pusher, folder: &Path) -> radio_link::SecretKey {
        let key = radio_link::SecretKey::generate();
        members_of(worker)
            .found_network(&key, &"ab".repeat(32), "orchard", &folder.join("key"))
            .unwrap();
        key
    }

    /// Signs a record with `minute` writes a minute, and answers its version.
    fn sign_rate(worker: &Pusher, key: &radio_link::SecretKey, minute: u32) -> u64 {
        let rate = radio_link::fleet::Rate { minute, day: 600 };
        let record = members_of(worker).set_rate(key, rate).unwrap();
        record.body.version
    }

    /// Posts once more in the worker's room, so that every participant is owed a push.
    fn say_more(worker: &mut Pusher) {
        let now = crate::server::now().unwrap();
        worker
            .store
            .post("garden", "maple", &Author::human("wren"), "more", now)
            .unwrap();
    }

    fn hide_number(worker: &Pusher, founder: &radio_link::SecretKey, seq: u64) -> String {
        let network = "ab".repeat(32);
        let home = worker.own.to_string();
        let secret = worker
            .store
            .room_secret(&network, "garden")
            .unwrap()
            .unwrap();
        let held = worker
            .store
            .numbered(&network, &home, "garden", seq)
            .unwrap()
            .unwrap();
        let moderated =
            crate::server::mutes::ModeratedRoom::new(&network, &home, "garden", secret, None);
        members_of(worker)
            .moderate(
                founder,
                radio_link::moderation::Act::Hide {
                    room: moderated.name.clone(),
                    seq,
                    message: super::super::hides::message_hash(&moderated, "garden", seq, &held),
                },
            )
            .unwrap()
            .id()
    }

    #[test]
    fn a_lifted_message_is_sent_once_after_the_hide_is_undone() {
        let (folder, mut worker, line, both) =
            network_worker("lifted-once", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        let founder = found(&worker, &folder);
        let record = hide_number(&worker, &founder, 1);
        worker.cycle();
        worker.cycle();
        assert!(line.lifted.lock().unwrap().is_empty());
        members_of(&worker)
            .moderate(&founder, radio_link::moderation::Act::Lift { record })
            .unwrap();
        worker.cycle();
        let sent = line.lifted.lock().unwrap().clone();
        assert_eq!(sent.iter().map(|(key, _)| *key).collect::<Vec<_>>(), both);
        assert!(sent.iter().all(|(_, message)| message.room == "garden"
            && message.seq == 1
            && message.author_kind == "person"
            && message.author == "wren"
            && message.body == "hello"));
        worker.cycle();
        assert_eq!(line.lifted.lock().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn every_participants_rooms_precede_any_lifted_message() {
        let (folder, mut worker, line, both) =
            network_worker("lifted-after-rooms", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        let founder = found(&worker, &folder);
        let record = hide_number(&worker, &founder, 1);
        worker.cycle();
        members_of(&worker)
            .moderate(&founder, radio_link::moderation::Act::Lift { record })
            .unwrap();
        say_more(&mut worker);
        let sent = line.sent.clone();
        let before = sent.lock().unwrap().len();
        *line.lifted_answers.lock().unwrap() = Box::new(move |_, _| {
            assert_eq!(sent.lock().unwrap().len(), before + 2);
            Ok(())
        });
        worker.cycle();
        assert_eq!(line.lifted.lock().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_slow_lifted_answer_backs_off_the_participant_even_when_accepted() {
        for answer in [Ok(()), Err(BAD_POST), Err(BAD_REPLY)] {
            let (folder, mut worker, line, both) =
                network_worker("lifted-slow", |_, push| Ok(all(push)));
            line.connected.lock().unwrap().extend(both);
            let founder = found(&worker, &folder);
            let first = hide_number(&worker, &founder, 1);
            say_more(&mut worker);
            let second = hide_number(&worker, &founder, 2);
            worker.cycle();
            for record in [first, second] {
                members_of(&worker)
                    .moderate(&founder, radio_link::moderation::Act::Lift { record })
                    .unwrap();
            }
            *line.lifted_answers.lock().unwrap() = Box::new(move |key, _| {
                if key == both[0] {
                    std::thread::sleep(SLOW + Duration::from_millis(100));
                    answer
                } else {
                    Ok(())
                }
            });
            worker.cycle();
            assert_eq!(
                worker
                    .lifted_refused
                    .get(&both[0])
                    .map(|failure| failure.delay),
                Some(FIRST_BACKOFF)
            );
            assert_eq!(
                line.lifted
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|(key, message)| (*key, message.seq))
                    .collect::<Vec<_>>(),
                vec![(both[0], 1), (both[1], 1), (both[1], 2)]
            );
            assert_eq!(
                worker
                    .store
                    .stand_in_members("garden", 1)
                    .unwrap()
                    .contains(&both[0].to_string()),
                answer == Err(BAD_REPLY)
            );
            worker.cycle();
            assert_eq!(line.lifted.lock().unwrap().len(), 3);
            worker.lifted_refused.get_mut(&both[0]).unwrap().next = Instant::now();
            *line.lifted_answers.lock().unwrap() = Box::new(|_, _| Ok(()));
            worker.cycle();
            assert!(!worker.lifted_refused.contains_key(&both[0]));
            assert!(
                worker
                    .store
                    .stand_in_members("garden", 2)
                    .unwrap()
                    .is_empty()
            );
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    #[test]
    fn lifted_messages_share_one_turn_and_resume_in_the_next_cycle() {
        let (folder, mut worker, line, both) =
            network_worker("lifted-one-turn", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        let founder = found(&worker, &folder);
        let record = hide_number(&worker, &founder, 1);
        worker.cycle();
        members_of(&worker)
            .moderate(&founder, radio_link::moderation::Act::Lift { record })
            .unwrap();
        let turn = Duration::from_secs(1);
        worker.turn = Some(turn);
        *line.lifted_answers.lock().unwrap() = Box::new(move |key, _| {
            if key == both[0] {
                std::thread::sleep(turn);
            }
            Ok(())
        });
        assert!(worker.cycle());
        assert_eq!(
            line.lifted
                .lock()
                .unwrap()
                .iter()
                .map(|(key, _)| *key)
                .collect::<Vec<_>>(),
            both[..1]
        );
        assert!(!worker.cycle());
        assert_eq!(
            line.lifted
                .lock()
                .unwrap()
                .iter()
                .map(|(key, _)| *key)
                .collect::<Vec<_>>(),
            both
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn an_invalid_participant_key_does_not_block_lifted_messages() {
        let (folder, mut worker, line, both) =
            network_worker("lifted-invalid-key", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        let founder = found(&worker, &folder);
        let record = hide_number(&worker, &founder, 1);
        worker.cycle();
        assert!(line.lifted.lock().unwrap().is_empty());
        let invalid = "02".repeat(32);
        assert!(invalid.parse::<EndpointId>().is_err());
        worker
            .store
            .add_participant(
                "garden",
                &"ab".repeat(32),
                "maple",
                &worker.own.to_string(),
                &invalid,
            )
            .unwrap();
        worker
            .store
            .stand_ins_sending(&invalid, "garden", &[1])
            .unwrap();
        worker
            .store
            .participant_pushed(
                &invalid,
                "garden",
                Positions {
                    through: 1,
                    participants: 4,
                },
            )
            .unwrap();
        assert!(
            worker
                .store
                .stand_in_members("garden", 1)
                .unwrap()
                .contains(&invalid)
        );
        members_of(&worker)
            .moderate(&founder, radio_link::moderation::Act::Lift { record })
            .unwrap();
        worker.cycle();
        let sent = line.lifted.lock().unwrap().clone();
        assert_eq!(
            sent.iter()
                .map(|(key, message)| (*key, message.seq))
                .collect::<Vec<_>>(),
            both.map(|key| (key, 1))
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_network_removed_participant_gets_no_lifted_message_until_named_a_moderator() {
        use radio_link::{
            fleet_db::Role,
            moderation::{self, Act, ModerationBody},
        };
        let (folder, mut worker, line, [removed, other]) =
            network_worker("lifted-network-removed", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend([removed, other]);
        let founder = found(&worker, &folder);
        let record = hide_number(&worker, &founder, 1);
        worker.cycle();
        assert_eq!(*line.sent.lock().unwrap(), [removed, other]);
        assert!(line.lifted.lock().unwrap().is_empty());
        let signer = radio_link::SecretKey::generate();
        let body = ModerationBody {
            network: "ab".repeat(32),
            signer: signer.public().to_string(),
            nonce: "ab".repeat(16),
            act: Act::Remove {
                subject: removed.to_string(),
            },
        };
        members_of(&worker)
            .apply_moderation(&moderation::sign(body, &signer), &founder.public())
            .unwrap();
        members_of(&worker)
            .moderate(&founder, Act::Lift { record })
            .unwrap();
        worker.cycle();
        assert_eq!(
            line.lifted
                .lock()
                .unwrap()
                .iter()
                .map(|(key, message)| (*key, message.seq))
                .collect::<Vec<_>>(),
            [(other, 1)]
        );
        assert!(!worker.failures.contains_key(&removed));
        assert!(!worker.lifted_refused.contains_key(&removed));
        assert_eq!(
            worker.store.stand_in_members("garden", 1),
            Ok(vec![removed.to_string()])
        );
        members_of(&worker)
            .change_role(&founder, &removed.to_string(), Role::Moderator, true)
            .unwrap();
        worker.cycle();
        assert_eq!(
            line.lifted
                .lock()
                .unwrap()
                .iter()
                .map(|(key, message)| (*key, message.seq))
                .collect::<Vec<_>>(),
            [(other, 1), (removed, 1)]
        );
        assert_eq!(worker.store.stand_in_members("garden", 1), Ok(Vec::new()));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_network_removal_while_answering_a_lifted_message_stops_the_next_message() {
        use radio_link::moderation::Act;
        let (folder, mut worker, line, both) =
            network_worker("lifted-network-removal-during-answer", |_, push| {
                Ok(all(push))
            });
        line.connected.lock().unwrap().extend(both);
        let founder = found(&worker, &folder);
        say_more(&mut worker);
        let records = [1, 2].map(|seq| hide_number(&worker, &founder, seq));
        worker.cycle();
        assert_eq!(*line.sent.lock().unwrap(), both);
        assert!(line.lifted.lock().unwrap().is_empty());
        for record in records {
            members_of(&worker)
                .moderate(&founder, Act::Lift { record })
                .unwrap();
        }
        let Audience::Participants { members, .. } = &worker.audience else {
            unreachable!()
        };
        let members = members.clone();
        *line.lifted_answers.lock().unwrap() = Box::new(move |key, message| {
            if key == both[0] && message.seq == 1 {
                members
                    .try_lock()
                    .unwrap()
                    .moderate(
                        &founder,
                        Act::Remove {
                            subject: key.to_string(),
                        },
                    )
                    .unwrap();
            }
            Ok(())
        });
        worker.cycle();
        assert_eq!(
            line.lifted
                .lock()
                .unwrap()
                .iter()
                .map(|(key, message)| (*key, message.seq))
                .collect::<Vec<_>>(),
            [(both[0], 1), (both[1], 1), (both[1], 2)]
        );
        assert!(!worker.failures.contains_key(&both[0]));
        assert!(!worker.lifted_refused.contains_key(&both[0]));
        assert_eq!(
            worker.store.stand_in_members("garden", 2),
            Ok(vec![both[0].to_string()])
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_removed_participant_gets_no_lifted_message_even_when_removed_during_a_send() {
        for meanwhile in [false, true] {
            let (folder, mut worker, line, both) =
                network_worker("lifted-removed", |_, push| Ok(all(push)));
            line.connected.lock().unwrap().extend(both);
            let founder = found(&worker, &folder);
            let record = hide_number(&worker, &founder, 1);
            worker.cycle();
            members_of(&worker)
                .moderate(&founder, radio_link::moderation::Act::Lift { record })
                .unwrap();
            let path = folder.join("rooms.db");
            let own = worker.own.to_string();
            let remove = move || {
                RoomStore::open(&path)
                    .unwrap()
                    .remove_participant(
                        "garden",
                        &"ab".repeat(32),
                        "maple",
                        &own,
                        &both[1].to_string(),
                    )
                    .unwrap();
            };
            if meanwhile {
                *line.lifted_answers.lock().unwrap() = Box::new(move |_, _| {
                    remove();
                    Ok(())
                });
            } else {
                remove();
            }
            worker.cycle();
            assert_eq!(
                line.lifted
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|(key, _)| *key)
                    .collect::<Vec<_>>(),
                both[..1]
            );
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    #[test]
    fn a_message_hidden_again_while_rooms_are_sent_is_not_sent_lifted() {
        let (folder, mut worker, line, both) =
            network_worker("lifted-hidden-again", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        let founder = found(&worker, &folder);
        let record = hide_number(&worker, &founder, 1);
        let act = members_of(&worker).moderation_page(0).unwrap().records[0]
            .body
            .act
            .clone();
        worker.cycle();
        members_of(&worker)
            .moderate(&founder, radio_link::moderation::Act::Lift { record })
            .unwrap();
        say_more(&mut worker);
        let path = folder.join("members.db");
        *line.answers.lock().unwrap() = Box::new(move |_, push| {
            FleetDb::open(&path)
                .unwrap()
                .moderate(&founder, act.clone())
                .unwrap();
            Ok(all(push))
        });
        worker.cycle();
        assert!(
            line.lifted.lock().unwrap().is_empty(),
            "the page was chosen before the new hide"
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_message_hidden_again_during_a_lifted_answer_waits_for_another_undo() {
        let (folder, mut worker, line, both) =
            network_worker("lifted-hidden-during-answer", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        let founder = found(&worker, &folder);
        let record = hide_number(&worker, &founder, 1);
        let act = members_of(&worker).moderation_page(0).unwrap().records[0]
            .body
            .act
            .clone();
        worker.cycle();
        members_of(&worker)
            .moderate(&founder, radio_link::moderation::Act::Lift { record })
            .unwrap();
        let path = folder.join("members.db");
        let hiding_key = founder.clone();
        let hidden_again = Arc::new(Mutex::new(None));
        let hidden = hidden_again.clone();
        *line.lifted_answers.lock().unwrap() = Box::new(move |key, message| {
            assert_eq!(message.seq, 1);
            if key != both[0] {
                return Ok(());
            }
            *hidden.lock().unwrap() = Some(
                FleetDb::open(&path)
                    .unwrap()
                    .moderate(&hiding_key, act.clone())
                    .unwrap()
                    .id(),
            );
            Ok(())
        });
        worker.cycle();
        assert_eq!(
            line.lifted
                .lock()
                .unwrap()
                .iter()
                .map(|(key, _)| *key)
                .collect::<Vec<_>>(),
            both[..1],
            "the second participant must not get the message hidden during the first answer"
        );
        *line.lifted_answers.lock().unwrap() = Box::new(|_, _| Ok(()));
        worker.cycle();
        assert_eq!(line.lifted.lock().unwrap().len(), 1);
        let record = hidden_again.lock().unwrap().take().unwrap();
        members_of(&worker)
            .moderate(&founder, radio_link::moderation::Act::Lift { record })
            .unwrap();
        worker.cycle();
        assert_eq!(
            line.lifted
                .lock()
                .unwrap()
                .iter()
                .map(|(key, message)| (*key, message.seq))
                .collect::<Vec<_>>(),
            both.map(|key| (key, 1)),
            "another undo must deliver the message to the second participant"
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn one_participants_lifted_messages_resume_after_using_the_turn() {
        let (folder, mut worker, line, [there, other]) =
            network_worker("lifted-last-member-turn", |_, push| Ok(all(push)));
        worker
            .store
            .remove_participant(
                "garden",
                &"ab".repeat(32),
                "maple",
                &worker.own.to_string(),
                &other.to_string(),
            )
            .unwrap();
        line.connected.lock().unwrap().push(there);
        let founder = found(&worker, &folder);
        let first = hide_number(&worker, &founder, 1);
        say_more(&mut worker);
        let second = hide_number(&worker, &founder, 2);
        worker.cycle();
        for record in [first, second] {
            members_of(&worker)
                .moderate(&founder, radio_link::moderation::Act::Lift { record })
                .unwrap();
        }
        let turn = Duration::from_secs(1);
        worker.turn = Some(turn);
        *line.lifted_answers.lock().unwrap() = Box::new(move |key, message| {
            assert_eq!(key, there);
            if message.seq == 1 {
                std::thread::sleep(turn);
            }
            Ok(())
        });
        assert!(worker.cycle(), "the last participant used the lifted turn");
        assert_eq!(
            line.lifted
                .lock()
                .unwrap()
                .iter()
                .map(|(_, message)| message.seq)
                .collect::<Vec<_>>(),
            vec![1]
        );
        assert!(
            worker.lifted_refused.is_empty(),
            "the answer stayed under SLOW"
        );
        assert!(!worker.cycle());
        assert_eq!(
            line.lifted
                .lock()
                .unwrap()
                .iter()
                .map(|(key, message)| (*key, message.seq))
                .collect::<Vec<_>>(),
            vec![(there, 1), (there, 2)]
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_restarted_worker_sends_a_lifted_message_after_the_undo() {
        let (folder, mut worker, line, both) = network_worker("lifted-restart", |_, push| {
            assert_eq!(push.messages[0].body, "A moderator hid this message.");
            Ok(all(push))
        });
        line.connected.lock().unwrap().extend(both);
        let founder = found(&worker, &folder);
        let record = hide_number(&worker, &founder, 1);
        worker.cycle();
        assert_eq!(*line.sent.lock().unwrap(), both);
        assert!(line.lifted.lock().unwrap().is_empty());
        let mut worker = Pusher {
            store: RoomStore::open(&folder.join("rooms.db")).unwrap(),
            audience: Audience::Participants {
                network: "ab".repeat(32),
                members: Arc::new(Mutex::new(
                    FleetDb::open(&folder.join("members.db")).unwrap(),
                )),
                links: SharedLinks::none(),
            },
            forgot_secrets: false,
            ..worker
        };
        worker.cycle();
        assert!(
            line.lifted.lock().unwrap().is_empty(),
            "the hide survives reopening"
        );
        members_of(&worker)
            .moderate(&founder, radio_link::moderation::Act::Lift { record })
            .unwrap();
        worker.cycle();
        let sent = line.lifted.lock().unwrap();
        assert_eq!(
            sent.iter()
                .map(|(key, message)| (*key, message.seq, message.body.as_str()))
                .collect::<Vec<_>>(),
            both.map(|key| (key, 1, "hello")),
            "the reopened store remembers who received a stand-in"
        );
        drop(sent);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn an_older_lifted_receiver_still_gets_rooms_and_its_backoff_grows() {
        let (folder, mut worker, line, both) =
            network_worker("lifted-older", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        let founder = found(&worker, &folder);
        let record = hide_number(&worker, &founder, 1);
        worker.cycle();
        members_of(&worker)
            .moderate(&founder, radio_link::moderation::Act::Lift { record })
            .unwrap();
        *line.lifted_answers.lock().unwrap() = Box::new(move |key, _| {
            if key == both[0] {
                Err(BAD_REPLY)
            } else {
                Ok(())
            }
        });
        worker.cycle();
        assert_eq!(worker.lifted_refused[&both[0]].delay, FIRST_BACKOFF);
        assert!(worker.failures.is_empty());
        let before = line.sent.lock().unwrap().len();
        say_more(&mut worker);
        worker.cycle();
        assert_eq!(line.sent.lock().unwrap().len(), before + 2);
        assert_eq!(line.lifted.lock().unwrap().len(), 2);
        for delay in [60, 120, 240, 300, 300] {
            worker.lifted_refused.get_mut(&both[0]).unwrap().next = Instant::now();
            worker.cycle();
            assert_eq!(
                worker.lifted_refused[&both[0]].delay,
                Duration::from_secs(delay)
            );
        }
        line.connected.lock().unwrap().clear();
        let before = line.lifted.lock().unwrap().len();
        worker.cycle();
        assert_eq!(
            line.lifted.lock().unwrap().len(),
            before,
            "no dial during lifted-only backoff"
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_bad_post_lifted_answer_drops_the_stand_in_debt() {
        let (folder, mut worker, line, both) =
            network_worker("lifted-bad-post", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        let founder = found(&worker, &folder);
        let record = hide_number(&worker, &founder, 1);
        worker.cycle();
        members_of(&worker)
            .moderate(&founder, radio_link::moderation::Act::Lift { record })
            .unwrap();
        *line.lifted_answers.lock().unwrap() = Box::new(|_, _| Err(BAD_POST));
        worker.cycle();
        assert!(
            worker
                .store
                .stand_in_members("garden", 1)
                .unwrap()
                .is_empty()
        );
        worker.cycle();
        assert_eq!(line.lifted.lock().unwrap().len(), 2);
        assert!(worker.lifted_refused.is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn an_offline_lifted_receiver_is_dialed_once_then_backs_off_its_turn() {
        let (folder, mut worker, line, both) =
            network_worker("lifted-offline", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        let founder = found(&worker, &folder);
        let record = hide_number(&worker, &founder, 1);
        worker.cycle();
        members_of(&worker)
            .moderate(&founder, radio_link::moderation::Act::Lift { record })
            .unwrap();
        line.connected.lock().unwrap().clear();
        *line.lifted_answers.lock().unwrap() = Box::new(|_, _| Err(BAD_REPLY));
        assert!(worker.cycle());
        assert_eq!(line.lifted.lock().unwrap().len(), 1);
        assert_eq!(worker.failures[&both[0]].delay, FIRST_BACKOFF);
        assert!(worker.lifted_refused.is_empty());
        assert!(worker.cycle());
        assert_eq!(line.lifted.lock().unwrap().len(), 2);
        assert!(!worker.cycle());
        assert_eq!(line.lifted.lock().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_lifted_number_beyond_the_first_hidden_page_is_reached() {
        let (folder, mut worker, line, both) =
            network_worker("lifted-page", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        let founder = found(&worker, &folder);
        let mut last = String::new();
        for seq in 1..=130 {
            if seq > 1 {
                say_more(&mut worker);
            }
            last = hide_number(&worker, &founder, seq);
        }
        worker.cycle();
        assert!(line.lifted.lock().unwrap().is_empty());
        members_of(&worker)
            .moderate(&founder, radio_link::moderation::Act::Lift { record: last })
            .unwrap();
        assert_eq!(worker.lifted_after, Some(("garden".into(), 128)));
        worker.cycle();
        let sent = line.lifted.lock().unwrap().clone();
        assert_eq!(
            sent.iter()
                .map(|(key, message)| (*key, message.seq))
                .collect::<Vec<_>>(),
            both.map(|key| (key, 130))
        );
        assert!(worker.lifted_after.is_none());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_stand_in_is_remembered_before_its_push_even_when_the_answer_is_lost() {
        let (folder, mut worker, line, both) =
            network_worker("stand-in-before", |_, push| Ok(all(push)));
        let founder = found(&worker, &folder);
        let record = hide_number(&worker, &founder, 1);
        let path = folder.join("rooms.db");
        *line.answers.lock().unwrap() = Box::new(move |key, push| {
            assert_eq!(push.messages[0].author_kind, "hidden");
            let count: i64 = rusqlite::Connection::open(&path).unwrap().query_row(
                "SELECT COUNT(*) FROM room_stand_ins WHERE room = 'garden' AND seq = 1 AND member = ?1",
                [key.to_string()], |row| row.get(0),
            ).unwrap();
            assert_eq!(
                count, 1,
                "the stand-in must be remembered before the push leaves"
            );
            Err(BAD_REPLY)
        });
        worker.cycle();
        assert_eq!(*line.sent.lock().unwrap(), both[..1]);
        *line.answers.lock().unwrap() = Box::new(|_, push| Ok(all(push)));
        worker.failures.clear();
        members_of(&worker)
            .moderate(&founder, radio_link::moderation::Act::Lift { record })
            .unwrap();
        worker.cycle();
        worker.cycle();
        assert_eq!(
            line.lifted
                .lock()
                .unwrap()
                .iter()
                .map(|(key, _)| *key)
                .collect::<Vec<_>>(),
            both[..1]
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_hidden_message_is_pushed_as_a_stand_in_that_an_older_store_takes() {
        let (folder, mut worker, _, both) = network_worker("hidden", |_, push| Ok(all(push)));
        let founder = found(&worker, &folder);
        let network = "ab".repeat(32);
        let home = worker.own.to_string();
        let secret = worker
            .store
            .room_secret(&network, "garden")
            .unwrap()
            .unwrap();
        let held = worker
            .store
            .numbered(&network, &home, "garden", 1)
            .unwrap()
            .unwrap();
        let message = radio_link::moderation::SharedMessage {
            secret: &secret,
            home: &held.home,
            room: "garden",
            seq: 1,
            author: &held.author,
            kind: held.kind,
            sent_at: held.sent_at,
            body: &held.body,
        }
        .hash();
        members_of(&worker)
            .moderate(
                &founder,
                radio_link::moderation::Act::Hide {
                    room: radio_link::moderation::room_name(&secret, &network, &home, "garden"),
                    seq: 1,
                    message,
                },
            )
            .unwrap();
        let delivered_at = worker.store.since("garden", 0, 1).unwrap()[0].delivered_at;
        say_more(&mut worker);
        for participant in both {
            let push = worker
                .next_push(&participant.to_string(), &network, "")
                .unwrap()
                .unwrap()
                .push;
            assert_eq!(push.messages[0].author_kind, "hidden");
            assert_eq!(push.messages[0].author, "Hidden");
            assert_eq!(push.messages[0].body, "A moderator hid this message.");
            assert_eq!(push.messages[0].author_host, held.author);
            assert_eq!(push.messages[0].sent_at, held.sent_at);
            assert_eq!(push.messages[0].delivered_at, delivered_at.map(millis));
            assert_eq!(push.messages[0].kind, held.kind);
            assert_eq!(push.messages[1].seq, 2);
            assert_eq!(push.messages[1].body, "more");
            assert!(valid_network_push(&push));
            let people = push.participants.as_ref().unwrap();
            let cached = radio_rooms::ParticipantPush {
                batch: Batch {
                    room: push.room.clone(),
                    title: push.title.clone(),
                    created: push.created as f64 / 1000.0,
                    after: push.after,
                    from_start: push.from_start,
                    messages: push
                        .messages
                        .iter()
                        .map(|message| Message {
                            seq: message.seq,
                            kind: MessageKind::Post,
                            author_host: message.author_host.clone(),
                            author: Author::member(&message.author_kind, &message.author),
                            body: message.body.clone(),
                            sent_at: message.sent_at as f64 / 1000.0,
                            delivered_at: message.delivered_at.map(|at| at as f64 / 1000.0),
                        })
                        .collect(),
                    status: Vec::new(),
                    quotes: Default::default(),
                },
                after: people.after,
                keys: people.keys.clone(),
                shared: None,
            };
            let mut copy = RoomStore::open(&folder.join(format!("{}.db", participant))).unwrap();
            let at = crate::server::now().unwrap();
            let held = copy
                .cache_participant_push(
                    &network,
                    &participant.to_string(),
                    "maple",
                    &home,
                    &cached,
                    |_| None,
                    RATE,
                    at,
                )
                .unwrap();
            assert_eq!(held.through, 2);
            let messages = copy.since("garden", 0, 10).unwrap();
            assert_eq!(messages[0].author.kind, "hidden");
            assert_eq!(messages[0].body, "A moderator hid this message.");
            assert!(messages.iter().all(|message| message.body != "hello"));
            let path = folder.join(format!("{}.db", participant));
            let wal = path.with_extension("db-wal");
            for path in [&path, &wal] {
                if path == &wal && !path.exists() {
                    continue;
                }
                let bytes = std::fs::read(path).unwrap();
                assert!(!bytes.windows(5).any(|part| part == b"hello"));
            }
            worker.send_batches(participant, &network).unwrap();
        }
        let _ = std::fs::remove_dir_all(folder);
    }

    fn take_status_push(
        copy: &mut RoomStore,
        worker: &Pusher,
        participant: EndpointId,
        push: &RoomPush,
    ) {
        let people = push.participants.as_ref().unwrap();
        let cached = radio_rooms::ParticipantPush {
            batch: Batch {
                room: push.room.clone(),
                title: push.title.clone(),
                created: push.created as f64 / 1000.0,
                after: push.after,
                from_start: push.from_start,
                messages: push
                    .messages
                    .iter()
                    .map(|message| Message {
                        seq: message.seq,
                        kind: match message.kind.as_str() {
                            "post" => MessageKind::Post,
                            "status_set" => MessageKind::StatusSet,
                            "status_clear" => MessageKind::StatusClear,
                            _ => panic!("unexpected message kind"),
                        },
                        author_host: message.author_host.clone(),
                        author: Author::member(&message.author_kind, &message.author),
                        body: message.body.clone(),
                        sent_at: message.sent_at as f64 / 1000.0,
                        delivered_at: message.delivered_at.map(|at| at as f64 / 1000.0),
                    })
                    .collect(),
                status: push
                    .status
                    .iter()
                    .map(|line| radio_rooms::StatusLine {
                        key: line.key.clone(),
                        line: line.line.clone(),
                        set_by: Author::member(&line.set_by_kind, &line.set_by),
                        set_at: line.set_at as f64 / 1000.0,
                        expires_at: line.expires_at.map(|at| at as f64 / 1000.0),
                        set_by_key: None,
                    })
                    .collect(),
                quotes: Default::default(),
            },
            after: people.after,
            keys: people.keys.clone(),
            shared: None,
        };
        let held = copy
            .cache_participant_push(
                &"ab".repeat(32),
                &participant.to_string(),
                "maple",
                &worker.own.to_string(),
                &cached,
                |_| None,
                RATE,
                crate::server::now().unwrap(),
            )
            .unwrap();
        assert_eq!(held.through, push.after + push.messages.len() as u64);
    }

    #[test]
    fn a_hidden_status_push_removes_its_key_and_text_even_after_the_event_was_sent() {
        for sent_earlier in [false, true] {
            let (folder, mut worker, _, [participant, _]) =
                network_worker("hidden-status", |_, push| Ok(all(push)));
            let founder = found(&worker, &folder);
            let at = crate::server::now().unwrap() - 1.0;
            let by = Author::member("helper", "wren");
            let seq = worker
                .store
                .set_status(
                    "garden",
                    "birch",
                    "waiting: for the garden",
                    "maple",
                    &by,
                    Some(at + 3600.0),
                    at,
                )
                .unwrap();
            assert_eq!(seq, 2);
            for key in ["hidden-2", "hidden-2x"] {
                worker
                    .store
                    .set_status("garden", key, "ready", "maple", &by, None, at + 0.1)
                    .unwrap();
            }
            let original = worker.store.status("garden", at).unwrap();
            let mut copy = RoomStore::open(&folder.join("copy.db")).unwrap();
            if sent_earlier {
                let push = worker
                    .next_push(&participant.to_string(), &"ab".repeat(32), "")
                    .unwrap()
                    .unwrap()
                    .push;
                take_status_push(&mut copy, &worker, participant, &push);
                worker.record(participant, &push, all(&push)).unwrap();
                say_more(&mut worker);
            }
            hide_number(&worker, &founder, seq);
            let Owed {
                push,
                stand_ins: replaced,
                ..
            } = worker
                .next_push(&participant.to_string(), &"ab".repeat(32), "")
                .unwrap()
                .unwrap();
            let serialized = serde_json::to_string(&push).unwrap();
            assert!(!serialized.contains("waiting: for the garden"));
            assert!(!serialized.contains("birch"));
            assert_eq!(replaced, if sent_earlier { vec![] } else { vec![seq] });
            let stand_in = push
                .status
                .iter()
                .find(|line| line.key == "hidden-2xx")
                .unwrap();
            assert_eq!(stand_in.line, "A moderator hid this message.");
            assert_eq!(stand_in.set_by_kind, "hidden");
            assert_eq!(stand_in.set_by, "Hidden");
            assert_eq!(stand_in.set_at, millis(at));
            assert_eq!(stand_in.expires_at, Some(millis(at + 3600.0)));
            assert_eq!(push.status.len(), 3);
            assert!(
                push.status
                    .iter()
                    .filter(|line| line.key != "hidden-2xx")
                    .all(|line| line.line == "ready" && line.set_by == "wren")
            );
            assert!(valid_network_push(&push));
            take_status_push(&mut copy, &worker, participant, &push);
            assert_eq!(copy.status("garden", at).unwrap().len(), 3);
            assert_eq!(worker.store.status("garden", at).unwrap(), original);
            if !sent_earlier {
                for path in [folder.join("copy.db"), folder.join("copy.db-wal")] {
                    if !path.exists() {
                        continue;
                    }
                    let bytes = std::fs::read(path).unwrap();
                    for text in [b"waiting: for the garden".as_slice(), b"birch".as_slice()] {
                        assert!(!bytes.windows(text.len()).any(|part| part == text));
                    }
                }
            }
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    #[test]
    fn a_participant_the_home_blocks_changes_no_push() {
        let (folder, mut worker, _, [blocked, other]) =
            network_worker("blocked-push", |_, push| Ok(all(push)));
        found(&worker, &folder);
        say_more(&mut worker);
        let network = "ab".repeat(32);
        let pushes = |worker: &Pusher| {
            [blocked, other].map(|to| {
                let Owed {
                    mut push,
                    stand_ins: replaced,
                    ..
                } = worker
                    .next_push(&to.to_string(), &network, "")
                    .unwrap()
                    .unwrap();
                push.at = 0;
                (serde_json::to_string(&push).unwrap(), replaced)
            })
        };
        let before = pushes(&worker);
        assert!(before[0].0.contains("more"));
        members_of(&worker)
            .block_participant(&blocked.to_string(), true)
            .unwrap();
        assert_eq!(pushes(&worker), before);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn hidden_status_pushes_at_the_byte_limit_use_short_stand_ins() {
        let (folder, mut worker, _, [participant, _]) =
            network_worker("hidden-status-bytes", |_, push| Ok(all(push)));
        let founder = found(&worker, &folder);
        let at = crate::server::now().unwrap() - 1.0;
        let by = Author::member("helper", "wren");
        let mut hidden = Vec::new();
        for (key, line) in [("birch", "a"), ("maple", "ab")] {
            hidden.push(
                worker
                    .store
                    .set_status("garden", key, line, "maple", &by, None, at)
                    .unwrap(),
            );
        }
        for i in 0..11 {
            let line = "a".repeat(if i == 10 { 45 } else { 200 });
            worker
                .store
                .set_status(
                    "garden",
                    &format!("garden-{i}"),
                    &line,
                    "maple",
                    &by,
                    None,
                    at,
                )
                .unwrap();
        }
        let original = worker.store.status("garden", at).unwrap();
        assert_eq!(
            original.iter().map(|line| line.line.len()).sum::<usize>(),
            2048
        );
        for seq in &hidden {
            hide_number(&worker, &founder, *seq);
        }
        let Owed {
            push,
            stand_ins: replaced,
            ..
        } = worker
            .next_push(&participant.to_string(), &"ab".repeat(32), "")
            .unwrap()
            .unwrap();
        assert_eq!(replaced, hidden);
        let stand_ins: Vec<_> = push
            .status
            .iter()
            .filter(|line| line.set_by_kind == "hidden")
            .collect();
        assert_eq!(stand_ins.len(), 2);
        assert!(
            stand_ins
                .iter()
                .all(|line| line.line == "-" && line.set_by == "Hidden")
        );
        assert!(
            push.status
                .iter()
                .map(|line| line.line.len())
                .sum::<usize>()
                <= 2048
        );
        for line in push
            .status
            .iter()
            .filter(|line| line.set_by_kind != "hidden")
        {
            let before = original
                .iter()
                .find(|before| before.key == line.key)
                .unwrap();
            assert_eq!(line.line, before.line);
            assert_eq!(line.set_by_kind, before.set_by.kind);
            assert_eq!(line.set_by, before.set_by.name);
            assert_eq!(line.set_at, millis(before.set_at));
            assert_eq!(line.expires_at, before.expires_at.map(millis));
        }
        assert!(valid_network_push(&push));
        let mut copy = RoomStore::open(&folder.join("copy.db")).unwrap();
        take_status_push(&mut copy, &worker, participant, &push);
        assert_eq!(copy.status("garden", at).unwrap().len(), 13);
        assert_eq!(worker.store.status("garden", at).unwrap(), original);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_push_fails_when_the_moderation_store_cannot_be_read() {
        let (folder, worker, _, [participant, _]) =
            network_worker("hidden-unreadable", |_, push| Ok(all(push)));
        let network = "ab".repeat(32);
        worker.store.room_secret(&network, "garden").unwrap();
        rusqlite::Connection::open(folder.join("members.db"))
            .unwrap()
            .execute_batch("DROP TABLE moderation")
            .unwrap();
        assert!(
            worker
                .next_push(&participant.to_string(), &network, "")
                .is_err()
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_participant_is_sent_a_record_with_a_rate_before_its_next_rooms() {
        let (folder, mut worker, line, both) = network_worker("rate", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        let founder = found(&worker, &folder);
        worker.cycle();
        assert_eq!(line.sent.lock().unwrap().len(), 2);
        assert!(
            line.told.lock().unwrap().is_empty(),
            "no rate was set, so there is nothing to say first"
        );
        let mut expected = Vec::new();
        for (sent, minute) in [(1, 40), (3, 30)] {
            let version = sign_rate(&worker, &founder, minute);
            for _ in 0..2 {
                say_more(&mut worker);
                worker.cycle();
            }
            expected.extend(both.map(|key| (key, version, sent)));
            assert_eq!(
                *line.told.lock().unwrap(),
                expected,
                "each participant once for each record, before the rooms that follow it"
            );
        }
        assert_eq!(line.sent.lock().unwrap().len(), 10);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_participant_that_cannot_read_the_record_still_gets_its_rooms() {
        let (folder, mut worker, line, [old, new]) =
            network_worker("older", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend([old, new]);
        line.deaf.lock().unwrap().push(old);
        let founder = found(&worker, &folder);
        sign_rate(&worker, &founder, 40);
        let sent = || {
            let sent = line.sent.lock().unwrap();
            [old, new].map(|key| sent.iter().filter(|to| **to == key).count())
        };
        for turn in 1..=3 {
            // A new record each time starts nothing over.
            sign_rate(&worker, &founder, 40 + turn);
            worker.cycle();
            assert_eq!(sent(), [usize::from(turn == 3), 1], "turn {turn}");
            // Its wait is over.
            if let Some(failure) = worker.failures.get_mut(&old) {
                failure.next = Instant::now();
            }
        }
        say_more(&mut worker);
        worker.cycle();
        assert_eq!(sent(), [2, 2], "it waits no more for that record");
        assert_eq!(
            line.told.lock().unwrap().len(),
            5,
            "nor is it sent it each time"
        );
        sign_rate(&worker, &founder, 41);
        say_more(&mut worker);
        worker.cycle();
        assert_eq!(
            sent(),
            [3, 3],
            "nor does each new record hold its rooms back"
        );
        // Five minutes on it runs a newer Radio.
        line.deaf.lock().unwrap().clear();
        let refused = &mut worker.told.get_mut(&old).unwrap().refused;
        refused.as_mut().unwrap().2 = Instant::now().checked_sub(MAX_BACKOFF).unwrap();
        say_more(&mut worker);
        worker.cycle();
        assert_eq!(line.told.lock().unwrap().len(), 8);
        assert!(worker.told[&old].held.is_some());
        assert!(worker.failures.is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_participant_taken_out_while_it_answers_the_record_is_sent_nothing_more() {
        let (folder, mut worker, line, both) = network_worker("removed", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        let founder = found(&worker, &folder);
        sign_rate(&worker, &founder, 40);
        let (rooms, own) = (folder.join("rooms.db"), worker.own.to_string());
        // One takes the record and the other can't, on its last try.
        line.deaf.lock().unwrap().push(both[1]);
        worker.told.entry(both[1]).or_default().refused = Some(((1, 1), TELLS - 1, Instant::now()));
        *line.meanwhile.lock().unwrap() = Box::new(move |key| {
            RoomStore::open(&rooms)
                .unwrap()
                .remove_participant("garden", &"ab".repeat(32), "maple", &own, &key.to_string())
                .unwrap();
        });
        worker.cycle();
        assert_eq!(line.told.lock().unwrap().len(), 2);
        assert!(line.sent.lock().unwrap().is_empty());
        assert!(worker.failures.is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_turn_the_record_used_up_still_ends_and_the_next_sends_the_rooms() {
        let (folder, mut worker, line, both) = network_worker("used-up", |_, push| Ok(all(push)));
        line.connected.lock().unwrap().extend(both);
        let founder = found(&worker, &folder);
        sign_rate(&worker, &founder, 40);
        worker.turn = Some(Duration::ZERO);
        worker.cycle();
        assert_eq!(line.told.lock().unwrap().len(), 2);
        assert!(line.sent.lock().unwrap().is_empty());
        worker.cycle();
        assert_eq!(line.told.lock().unwrap().len(), 2);
        assert_eq!(*line.sent.lock().unwrap(), both);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_participant_that_is_off_is_not_counted_as_unable_to_read_the_record() {
        let (folder, mut worker, line, both) = network_worker("away", |_, push| Ok(all(push)));
        line.deaf.lock().unwrap().extend(both);
        let founder = found(&worker, &folder);
        sign_rate(&worker, &founder, 40);
        for _ in 0..10 {
            for failure in worker.failures.values_mut() {
                failure.next = Instant::now();
            }
            worker.cycle();
        }
        assert!(line.told.lock().unwrap().len() >= 6);
        assert!(line.sent.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_networks_worker_sends_what_waits_for_the_homes_of_its_rooms() {
        let (folder, mut worker, line, [home, _]) =
            network_worker("outbox", |_, push| Ok(all(push)));
        let Audience::Participants { network, .. } = &worker.audience else {
            unreachable!()
        };
        let (network, own) = (network.clone(), worker.own.to_string());
        let now = crate::server::now().unwrap();
        for (room, network) in [("meadow", network), ("porch", "cd".repeat(32))] {
            let store = &mut worker.store;
            let push = radio_rooms::ParticipantPush {
                batch: Batch {
                    room: room.into(),
                    title: "Room".into(),
                    created: now,
                    after: 0,
                    from_start: true,
                    messages: Vec::new(),
                    status: Vec::new(),
                    quotes: Default::default(),
                },
                after: 0,
                keys: vec![home.to_string(), own.clone()],
                shared: None,
            };
            store
                .cache_participant_push(
                    &network,
                    &own,
                    "birch",
                    &home.to_string(),
                    &push,
                    |_| None,
                    RATE,
                    now,
                )
                .unwrap();
            let wren = Author::human("wren");
            let id = |n: usize| format!("{:032x}", room.len() * 10 + n);
            store
                .queue_post(room, "maple", &wren, room, &id(1), now)
                .unwrap();
            store
                .queue_status_set(room, "maple", &wren, "work", "Digging", None, &id(2), now)
                .unwrap();
        }
        worker.cycle();
        assert_eq!(
            *line.written.lock().unwrap(),
            [(home, "meadow".to_owned()), (home, "Digging".to_owned())],
            "its own network's room only, in the order written"
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn the_personal_worker_gives_up_old_writes_with_no_network_to_send_to() {
        let (folder, mut worker, line, [home, own]) =
            network_worker("personal", |_, push| Ok(all(push)));
        let fleet = FleetDb::open(&folder.join("fleet.db")).unwrap();
        assert!(fleet.personal_network().unwrap().is_none());
        worker.audience = Audience::Personal {
            fleet: Arc::new(Mutex::new(fleet)),
            links: SharedLinks::none(),
        };
        worker.turn = None;
        let old = crate::server::now().unwrap() - 25.0 * 60.0 * 60.0;
        let push = radio_rooms::ParticipantPush {
            batch: Batch {
                room: "meadow".into(),
                title: "Meadow".into(),
                created: old,
                after: 0,
                from_start: true,
                messages: Vec::new(),
                status: Vec::new(),
                quotes: Default::default(),
            },
            after: 0,
            keys: vec![home.to_string(), own.to_string()],
            shared: None,
        };
        let store = &mut worker.store;
        store
            .cache_participant_push(
                &"cd".repeat(32),
                &own.to_string(),
                "birch",
                &home.to_string(),
                &push,
                |_| None,
                RATE,
                old,
            )
            .unwrap();
        let wren = Author::human("wren");
        store
            .queue_post("meadow", "maple", &wren, "hello", &"a".repeat(32), old)
            .unwrap();
        worker.cycle();
        assert!(
            worker.store.outbox("meadow").unwrap()[0]
                .failed_at
                .is_some()
        );
        assert!(line.written.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_worker_waits_for_a_room_store_that_does_not_open_yet() {
        let folder = std::env::temp_dir().join(format!(
            "radio-room-worker-closed-{}",
            radio_link::SecretKey::generate().public()
        ));
        let path = folder.join("rooms.db");
        std::fs::create_dir_all(&path).unwrap();
        assert!(RoomStore::open(&path).is_err());
        let (wake, receiver) = std::sync::mpsc::sync_channel(1);
        let tries = std::cell::Cell::new(0);
        let stopped = || {
            tries.set(tries.get() + 1);
            if tries.get() == 2 {
                std::fs::remove_dir(&path).unwrap();
            }
            wake.try_send(()).unwrap();
            false
        };
        assert!(opened(None, &path, &receiver, stopped).is_some());
        assert_eq!(tries.get(), 2);
        assert!(
            opened(None, &path, &receiver, || true).is_none(),
            "a stopped link's worker ends"
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn two_unreachable_participants_take_a_cycle_each() {
        let (folder, mut worker, line, both) =
            network_worker("two-off", |_, _| Err(radio_link::wire::ROOM_STORE));
        assert!(worker.cycle());
        assert_eq!(*line.sent.lock().unwrap(), both[..1]);
        assert!(worker.cycle());
        assert_eq!(*line.sent.lock().unwrap(), both);
        assert!(!worker.cycle());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_participant_that_takes_nothing_or_goes_back_is_sent_little() {
        let nothing = |push: &RoomPush| Cached {
            through: if push.from_start { 0 } else { push.after },
            participants: push.participants.as_ref().map(|people| people.after),
        };
        let forward_then_back = |push: &RoomPush| {
            let people = push.participants.as_ref().unwrap();
            Cached {
                through: 0,
                participants: Some(u64::from(people.after == 0)),
            }
        };
        let silent = |_: &RoomPush| Cached {
            through: 1,
            participants: None,
        };
        type Answer = fn(&RoomPush) -> Cached;
        for (name, answer, expected) in [
            ("nothing", nothing as Answer, 1),
            // One going back is let pass; the second within its window is not.
            ("back", forward_then_back, 4),
            ("no-people", silent, 1),
        ] {
            let bad = Arc::new(Mutex::new(None));
            let who = bad.clone();
            let (folder, mut worker, line, [first, other]) =
                network_worker(name, move |key, push| {
                    if *who.lock().unwrap() == Some(key) {
                        Ok(answer(push))
                    } else {
                        Ok(all(push))
                    }
                });
            *bad.lock().unwrap() = Some(first);
            line.connected.lock().unwrap().extend([first, other]);
            for _ in 0..5 {
                worker.cycle();
            }
            let sent = line.sent.lock().unwrap().clone();
            assert_eq!(
                sent.iter().filter(|key| **key == first).count(),
                expected,
                "{name}: it backs off though it stays connected"
            );
            assert_eq!(
                sent.iter().filter(|key| **key == other).count(),
                1,
                "{name}"
            );
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    #[test]
    fn a_participant_that_lost_its_cache_gets_every_room_back_in_one_turn() {
        let cache = Arc::new(Mutex::new(HashMap::<(EndpointId, String), Cached>::new()));
        let kept = cache.clone();
        // It takes a push only from the position it holds, as a real cache does.
        let (folder, mut worker, line, both) = network_worker("lost", move |key, push| {
            let mut kept = kept.lock().unwrap();
            let held = kept.entry((key, push.room.clone())).or_insert(Cached {
                through: 0,
                participants: Some(0),
            });
            let people = push.participants.as_ref().unwrap();
            let from = if push.from_start { 0 } else { push.after };
            if (from, Some(people.after)) == (held.through, held.participants) {
                *held = all(push);
            }
            Ok(*held)
        });
        let Audience::Participants { network, .. } = &worker.audience else {
            unreachable!()
        };
        let (network, own) = (network.clone(), worker.own.to_string());
        let now = crate::server::now().unwrap();
        let rooms = ["garden", "hearth", "orchard", "porch"];
        let wren = Author::human("wren");
        for room in &rooms[1..] {
            let store = &mut worker.store;
            store
                .create_room(room, "maple", "Room", now, &network)
                .unwrap();
            for key in both {
                store
                    .add_participant(room, &network, "maple", &own, &key.to_string())
                    .unwrap();
            }
            store.post(room, "maple", &wren, "hello", now).unwrap();
        }
        line.connected.lock().unwrap().extend(both);
        let founder = found(&worker, &folder);
        let version = sign_rate(&worker, &founder, 40);
        worker.cycle();
        let whole = cache.lock().unwrap().clone();
        assert_eq!(whole.len(), rooms.len() * both.len());
        cache.lock().unwrap().retain(|(key, _), _| *key != both[0]);
        for room in rooms {
            worker
                .store
                .post(room, "maple", &wren, "again", now)
                .unwrap();
        }
        line.told.lock().unwrap().clear();
        worker.cycle();
        // Its record may be gone with its cache, so it is sent that again before each room it lost.
        let told = [1, 3, 5, 7].map(|sent| (both[0], version, rooms.len() + sent));
        assert_eq!(*line.told.lock().unwrap(), told);
        let held = cache.lock().unwrap();
        for room in rooms {
            for key in both {
                assert_eq!(
                    held.get(&(key, room.to_owned())).map(|held| held.through),
                    Some(2),
                    "{room}"
                );
            }
        }
        assert!(worker.failures.is_empty());
        drop(held);
        // One that can't read the record, as was found before, gets them all back as fast.
        line.deaf.lock().unwrap().push(both[0]);
        let told = worker.told.get_mut(&both[0]).unwrap();
        *told = Told {
            held: None,
            refused: Some((told.held.unwrap(), TELLS, Instant::now())),
        };
        worker.went_back.clear();
        cache.lock().unwrap().retain(|(key, _), _| *key != both[0]);
        for room in rooms {
            let store = &mut worker.store;
            store.post(room, "maple", &wren, "once more", now).unwrap();
        }
        worker.cycle();
        let held = cache.lock().unwrap();
        for room in rooms {
            let held = held.get(&(both[0], room.to_owned()));
            assert_eq!(held.map(|held| held.through), Some(3), "{room}");
        }
        drop(held);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_slow_participant_keeps_only_its_turn() {
        let (folder, mut worker, line, [first, other]) =
            network_worker("slow", |_, push| Ok(all(push)));
        let Audience::Participants { network, .. } = &worker.audience else {
            unreachable!()
        };
        let (network, own) = (network.clone(), worker.own.to_string());
        // More people than one push carries, so each member is owed several.
        for _ in 0..200 {
            let key = radio_link::SecretKey::generate().public().to_string();
            worker
                .store
                .add_participant("garden", &network, "maple", &own, &key)
                .unwrap();
        }
        worker.turn = Some(Duration::ZERO);
        line.connected.lock().unwrap().extend([first, other]);
        worker.cycle();
        let sent = line.sent.lock().unwrap().clone();
        for key in [first, other] {
            assert_eq!(sent.iter().filter(|sent| **sent == key).count(), 1);
        }
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn connecting_again_and_again_earns_one_early_turn() {
        let (folder, mut worker, line, [first, _]) =
            network_worker("flap", |_, _| Err(radio_link::wire::ROOM_STORE));
        worker.cycle();
        worker.cycle();
        line.sent.lock().unwrap().clear();
        for _ in 0..5 {
            line.connected.lock().unwrap().push(first);
            let connected = line.connected.clone();
            // It drops the connection instead of answering.
            *line.answers.lock().unwrap() = Box::new(move |_, _| {
                connected.lock().unwrap().clear();
                Err(radio_link::wire::ROOM_STORE)
            });
            worker.cycle();
        }
        assert_eq!(*line.sent.lock().unwrap(), [first]);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn only_a_room_refusal_passes_over_that_room() {
        for reason in [ROOM_HELD, BAD_POST] {
            assert!(refuses_room(reason, false), "{reason} is about one room");
        }
        for reason in [
            radio_link::wire::NO_ROOM,
            radio_link::wire::ROOM_STORE,
            radio_link::wire::CLOCK,
            radio_link::wire::BAD_REPLY,
        ] {
            assert!(
                !refuses_room(reason, false),
                "{reason} is about the computer"
            );
        }
    }

    #[test]
    fn room_push_failures_back_off_from_thirty_to_three_hundred_seconds() {
        let now = Instant::now();
        let mut failure = None;
        for seconds in [30, 60, 120, 240, 300, 300] {
            let next = Failure::advance(failure.as_ref(), now);
            assert_eq!(
                next.delay,
                Duration::from_secs(seconds),
                "room push backoff must double up to its cap"
            );
            assert_eq!(next.next, now + Duration::from_secs(seconds));
            failure = Some(next);
        }
        assert_eq!(
            Failure::advance(None, now).delay,
            Duration::from_secs(30),
            "success clears failure history"
        );
    }
}
