use radio_link::{
    EndpointId,
    fleet_db::{FleetDb, State},
    node::RoomPusher,
    room::Cached,
    wire::{
        BAD_POST, BAD_REPLY, PushedMessage, PushedParticipants, PushedStatus, ROOM_HELD, Request,
        RoomPush, valid_network_push, valid_room_push,
    },
};
use radio_rooms::{Batch, Positions, RoomStore};
use std::{
    collections::HashMap,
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
const FRAME_FAILED: &str = "the room push could not be framed";
const START_FAILED: &str = "the room push worker could not start";

/// Who a worker sends this computer's rooms to.
pub(super) enum Audience {
    /// Every accepted computer of the personal network.
    Personal(Arc<Mutex<FleetDb>>),
    /// The participants of each room on this one network, and nobody else.
    Participants(String),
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
        let pusher = Pusher {
            store: RoomStore::open(path)?,
            audience,
            host,
            own,
            link,
            stop: stop.clone(),
            receiver,
            failures: HashMap::new(),
            outbox: super::room_outbox::Outbox::default(),
            refused: HashMap::new(),
            pruned: Instant::now(),
        };
        let thread = std::thread::Builder::new()
            .spawn(move || pusher.run())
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

struct Pusher {
    store: RoomStore,
    audience: Audience,
    host: String,
    own: EndpointId,
    link: RoomPusher,
    stop: Arc<AtomicBool>,
    receiver: Receiver<()>,
    failures: HashMap<EndpointId, Failure>,
    outbox: super::room_outbox::Outbox,
    /// Rooms a member refused, each backing off on its own.
    refused: HashMap<(EndpointId, String), Failure>,
    pruned: Instant,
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
        let fleet = match &self.audience {
            Audience::Participants(network) => {
                let network = network.clone();
                return self.participant_cycle(&network);
            }
            Audience::Personal(fleet) => fleet.clone(),
        };
        self.push_cycle(&fleet);
        self.outbox_step();
        false
    }

    /// Sends one network's rooms to the participants owed them, those already connected first. It
    /// ends at the first one that cannot be reached, so a computer that is off never keeps a new
    /// message from the others.
    fn participant_cycle(&mut self, network: &str) -> bool {
        let Ok(now) = super::now() else { return false };
        let own = self.own.to_string();
        let Ok(owed) = self.store.owed_participants(network, &self.host, &own, now) else {
            return false;
        };
        let mut owed: Vec<(bool, EndpointId)> = owed
            .iter()
            .filter_map(|key| key.parse().ok())
            .map(|key| (self.link.connected(&key), key))
            .filter(|(connected, key)| {
                self.failures.get(key).is_none_or(|failure| {
                    Instant::now() >= failure.next || (*connected && !failure.connected)
                })
            })
            .collect();
        owed.sort_by_key(|(connected, _)| !connected);
        for (connected, key) in owed {
            if !self.running() {
                return false;
            }
            if self.send_batches(key, network).is_ok() {
                self.failures.remove(&key);
                continue;
            }
            let mut failure = Failure::advance(self.failures.get(&key), Instant::now());
            failure.connected = self.link.connected(&key);
            self.failures.insert(key, failure);
            if !connected {
                return true;
            }
        }
        false
    }

    fn outbox_step(&mut self) {
        let Ok(now) = super::now() else { return };
        let link = &self.link;
        let _ = self.outbox.step(
            &mut self.store,
            now,
            Instant::now,
            |key, outgoing| match outgoing {
                super::room_outbox::Outgoing::Post(post) => link.post(key, post).map(Some),
                super::room_outbox::Outgoing::Status(edit) => link.status(key, edit),
            },
            |key| link.connected(key),
        );
    }

    fn push_cycle(&mut self, fleet: &Mutex<FleetDb>) {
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
        let member = key.to_string();
        // Rooms are taken in id order; a room the member refuses is passed over, so it never holds back the rest.
        let mut after_room = String::new();
        let mut sent = 0;
        while sent < BATCHES && self.running() {
            let Some(push) = self.next_push(&member, network, &after_room)? else {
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
            sent += 1;
            // A frame its members would reset is refused here, so it backs off that room alone.
            let valid = match self.audience {
                Audience::Personal(_) => valid_room_push(&push),
                Audience::Participants(_) => valid_network_push(&push),
            };
            let answer = if valid {
                self.link.push(key, &push)
            } else {
                Err(BAD_POST)
            };
            match answer {
                Ok(held) => {
                    self.refused.remove(&room);
                    self.record(&member, &push, held)?;
                }
                Err(reason) if refuses_room(reason) => {
                    let failure = Failure::advance(self.refused.get(&room), Instant::now());
                    self.refused.insert(room, failure);
                    after_room = push.room;
                }
                Err(reason) => return Err(reason.to_owned()),
            }
        }
        Ok(())
    }

    /// The next push owed to `member`, from the first room after `after_room`.
    fn next_push(
        &self,
        member: &str,
        network: &str,
        after_room: &str,
    ) -> Result<Option<RoomPush>, String> {
        let now = super::now()?;
        match self.audience {
            Audience::Personal(_) => self
                .store
                .push_batch(member, network, &self.host, now, 32, after_room)?
                .map(|batch| frame(batch, None, millis(now))),
            Audience::Participants(_) => self
                .store
                .participant_batch(member, network, &self.host, now, 32, after_room)?
                .map(|push| {
                    let people = PushedParticipants {
                        after: push.after,
                        keys: push.keys,
                    };
                    frame(push.batch, Some(people), millis(now))
                }),
        }
        .transpose()
    }

    /// Keeps what a member says it holds after `push`.
    fn record(&mut self, member: &str, push: &RoomPush, held: Cached) -> Result<(), String> {
        let Some(people) = &push.participants else {
            return self.store.pushed(member, &push.room, held.through);
        };
        let held = Positions {
            through: held.through,
            participants: held.participants.ok_or(BAD_REPLY)?,
        };
        let before = Positions {
            through: if push.from_start { 0 } else { push.after },
            participants: people.after,
        };
        // A member that says it holds what the push followed, yet took none of it, backs off.
        if held == before {
            return Err(BAD_REPLY.into());
        }
        self.store.participant_pushed(member, &push.room, held)
    }
}

/// A refusal about one room's content or id, which says nothing about the member's other rooms.
fn refuses_room(reason: &str) -> bool {
    matches!(reason, ROOM_HELD | BAD_POST)
}

fn frame(
    batch: Batch,
    participants: Option<PushedParticipants>,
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

fn millis(at: f64) -> u64 {
    (at * 1000.0) as u64
}

struct Failure {
    delay: Duration,
    next: Instant,
    /// Whether the member was connected when it failed, so connecting again is news.
    connected: bool,
}

impl Failure {
    fn advance(previous: Option<&Self>, now: Instant) -> Self {
        let delay = previous.map_or(FIRST_BACKOFF, |failure| {
            (failure.delay * 2).min(MAX_BACKOFF)
        });
        Self {
            delay,
            next: now + delay,
            connected: false,
        }
    }
}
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
            }],
        };
        let result = frame(batch, None, 3_000);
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

    #[test]
    fn only_a_room_refusal_passes_over_that_room() {
        for reason in [ROOM_HELD, BAD_POST] {
            assert!(refuses_room(reason), "{reason} is about one room");
        }
        for reason in [
            radio_link::wire::NO_ROOM,
            radio_link::wire::ROOM_STORE,
            radio_link::wire::CLOCK,
            radio_link::wire::BAD_REPLY,
        ] {
            assert!(!refuses_room(reason), "{reason} is about the computer");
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
