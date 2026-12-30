//! Compares room secrets on its own thread so a dial to a computer that is off cannot hold back a room push.

use super::room_push::{Failure, may_send, opened};
use radio_link::{
    EndpointId,
    fleet_db::{FleetDb, State},
    node::{RoomChecks, RoomPusher},
    wire::{BAD_POST, BUSY, NO_ROOM, Proof, RoomCheck},
};
use radio_rooms::RoomStore;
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

pub(super) const NOTE: &str = "Another computer in this room was given a different secret: the room's home may have sent people different ones, so hiding a message or muting someone may not work for everyone here.";
/// How long to wait between comparison cycles.
const EVERY: Duration = Duration::from_secs(5 * 60);
/// How long one participant's turn may last before the next has theirs.
const TURN: Duration = Duration::from_secs(10);
/// The most computers to dial in one cycle.
const DIALS: usize = 32;
const FIRST_BACKOFF: Duration = Duration::from_secs(10 * 60);
const MAX_BACKOFF: Duration = Duration::from_secs(6 * 60 * 60);
const START_FAILED: &str = "the room check worker could not start";

trait Line: Send {
    fn running(&self) -> bool;
    fn connected(&self, key: &EndpointId) -> bool;
    fn checks(&self, key: EndpointId) -> Result<Box<dyn Checks>, &'static str>;
}

trait Checks {
    fn check(&self, check: &RoomCheck) -> Result<Proof, &'static str>;
}

impl Checks for RoomChecks {
    fn check(&self, check: &RoomCheck) -> Result<Proof, &'static str> {
        self.check(check)
    }
}

impl Line for RoomPusher {
    fn running(&self) -> bool {
        self.running()
    }
    fn connected(&self, key: &EndpointId) -> bool {
        self.connected(key)
    }
    fn checks(&self, key: EndpointId) -> Result<Box<dyn Checks>, &'static str> {
        self.checks(key)
            .map(|checks| Box::new(checks) as Box<dyn Checks>)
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
        network: Option<String>,
        members: Arc<Mutex<FleetDb>>,
        own: EndpointId,
        link: RoomPusher,
    ) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let (wake, receiver) = std::sync::mpsc::sync_channel(1);
        let path = path.to_owned();
        let stopped = stop.clone();
        let store = RoomStore::open(&path).ok();
        let thread = std::thread::Builder::new()
            .spawn(move || {
                let Some(store) = opened(store, &path, &receiver, || {
                    stopped.load(Ordering::Acquire) || !link.running()
                }) else {
                    return;
                };
                Checker {
                    store,
                    network,
                    members,
                    own,
                    link: Box::new(link),
                    stop: stopped,
                    receiver,
                    attempts: HashMap::new(),
                    clock: Box::new(Instant::now),
                }
                .run();
            })
            .map_err(|_| START_FAILED.to_owned())?;
        Ok(Self {
            stop,
            wake,
            thread: Some(thread),
        })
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

#[derive(Default)]
struct Attempt {
    failure: Option<Failure>,
    /// The last room checked in this participant's turn.
    after: String,
    /// When this participant last yielded a turn that needs to continue.
    continued: Option<Instant>,
}

struct Checker {
    store: RoomStore,
    /// None for the personal one, whose id `members` tells: that one comes and goes under its link.
    network: Option<String>,
    members: Arc<Mutex<FleetDb>>,
    own: EndpointId,
    link: Box<dyn Line>,
    stop: Arc<AtomicBool>,
    receiver: Receiver<()>,
    attempts: HashMap<EndpointId, Attempt>,
    clock: Box<dyn Fn() -> Instant + Send>,
}

impl Checker {
    fn running(&self) -> bool {
        !self.stop.load(Ordering::Acquire) && self.link.running()
    }

    fn run(mut self) {
        while self.running() {
            self.cycle();
            if !self.running() {
                break;
            }
            let _ = self.receiver.recv_timeout(EVERY);
        }
    }

    fn cycle(&mut self) {
        let Some((network, accepted)) = self.members() else {
            return;
        };
        let network = network.as_str();
        let Ok(members) = self
            .store
            .unchecked_members(network, &self.own.to_string(), &accepted)
        else {
            return;
        };
        let members: HashSet<EndpointId> = members
            .iter()
            .filter_map(|member| member.parse().ok())
            .collect();
        self.attempts.retain(|key, _| members.contains(key));
        let now = (self.clock)();
        let mut due: Vec<_> = members
            .into_iter()
            .map(|key| (self.link.connected(&key), key))
            .filter(|(connected, key)| {
                self.attempts.get(key).is_none_or(|attempt| {
                    attempt.continued.is_some()
                        || attempt.failure.as_ref().is_none_or(|failure| {
                            now >= failure.next || (*connected && !failure.tried_connected)
                        })
                })
            })
            .collect();
        due.sort_by_key(|(connected, key)| {
            let next = self.attempts.get(key).map(|attempt| {
                attempt
                    .continued
                    .or_else(|| attempt.failure.as_ref().map(|failure| failure.next))
                    .unwrap_or(now)
            });
            (!connected, next, *key <= self.own, *key)
        });
        let mut dials = 0;
        for (_, key) in due {
            if !self.running() || dials == DIALS {
                break;
            }
            if !may_send(&self.members, &self.own, &key) {
                continue;
            }
            let mut attempt = self.attempts.remove(&key).unwrap_or_default();
            if self
                .turn(key, network, &mut attempt, &mut dials)
                .unwrap_or(false)
            {
                attempt.continued = Some((self.clock)());
                self.attempts.insert(key, attempt);
                continue;
            }
            attempt.after.clear();
            attempt.continued = None;
            if self
                .store
                .next_unchecked(&key.to_string(), network, "")
                .is_ok_and(|room| room.is_none())
            {
                continue;
            }
            let now = (self.clock)();
            let early = attempt
                .failure
                .as_ref()
                .is_some_and(|failure| now < failure.next);
            let mut failure =
                Failure::with_backoff(attempt.failure.as_ref(), now, FIRST_BACKOFF, MAX_BACKOFF);
            failure.tried_connected = early || self.link.connected(&key);
            attempt.failure = Some(failure);
            self.attempts.insert(key, attempt);
        }
    }

    /// The network whose copies are compared, and the keys of the computers in it. None while there is
    /// no such network.
    fn members(&self) -> Option<(String, HashSet<String>)> {
        let members = self.members.lock().ok()?;
        let network = match &self.network {
            Some(network) => network.clone(),
            None => {
                let personal = members.personal_network().ok()??;
                (personal.state == "member").then_some(personal.id)?
            }
        };
        let accepted = members.computers().ok()?.into_iter();
        let accepted = accepted.filter(|computer| computer.state == State::Accepted);
        Some((network, accepted.map(|computer| computer.key).collect()))
    }

    /// Answers whether this turn needs to continue from its cursor next cycle.
    fn turn(
        &mut self,
        key: EndpointId,
        network: &str,
        attempt: &mut Attempt,
        dials: &mut usize,
    ) -> Result<bool, String> {
        let started = (self.clock)();
        let member = key.to_string();
        let own = self.own.to_string();
        let mut checks = None;
        let mut answered = false;
        loop {
            if !self.running() || !may_send(&self.members, &self.own, &key) {
                return Ok(false);
            }
            let Some(room) = self
                .store
                .next_unchecked(&member, network, &attempt.after)?
            else {
                return Ok(false);
            };
            let check = RoomCheck {
                proof: radio_link::room_check::proof(
                    &room.secret,
                    network,
                    &room.home,
                    &room.room,
                    &own,
                    &member,
                ),
                room: room.room.clone(),
                home: room.home.clone(),
            };
            if (self.clock)().saturating_duration_since(started) >= TURN {
                return Ok(true);
            }
            if !self.running() || !may_send(&self.members, &self.own, &key) {
                return Ok(false);
            }
            if checks.is_none() {
                *dials += 1;
                checks = Some(self.link.checks(key).map_err(String::from)?);
            }
            if !self.running() || !may_send(&self.members, &self.own, &key) {
                return Ok(false);
            }
            match checks.as_ref().unwrap().check(&check) {
                Ok(answer) => {
                    let expected = radio_link::room_check::proof(
                        &room.secret,
                        network,
                        &room.home,
                        &room.room,
                        &member,
                        &own,
                    );
                    self.store
                        .checked(&room.room, &member, answer != expected)?;
                }
                Err(NO_ROOM | BAD_POST) => (),
                Err(BUSY) if answered => return Ok(true),
                Err(reason) => return Err(reason.into()),
            }
            attempt.after = room.room;
            answered = true;
        }
    }
}

#[cfg(test)]
#[path = "room_checks_tests.rs"]
mod tests;
