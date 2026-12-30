use super::*;
use radio_link::{
    SecretKey,
    moderation::{Act, ModerationBody},
    wire::ROOM_STORE,
};
use radio_rooms::{Batch, ParticipantPush, Rate};
use std::{collections::HashSet, path::PathBuf};

type Answer = dyn FnMut(EndpointId, &RoomCheck) -> Result<Proof, &'static str> + Send;
#[derive(Clone)]
struct FakeLine {
    connected: Arc<Mutex<HashSet<EndpointId>>>,
    sent: Arc<Mutex<Vec<(EndpointId, String)>>>,
    answer: Arc<Mutex<Box<Answer>>>,
    running: Arc<AtomicBool>,
}
impl Line for FakeLine {
    fn running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }
    fn connected(&self, key: &EndpointId) -> bool {
        self.connected.lock().unwrap().contains(key)
    }
    fn checks(&self, key: EndpointId) -> Result<Box<dyn Checks>, &'static str> {
        Ok(Box::new(FakeChecks(self.clone(), key)))
    }
}
struct FakeChecks(FakeLine, EndpointId);
impl Checks for FakeChecks {
    fn check(&self, check: &RoomCheck) -> Result<Proof, &'static str> {
        self.0
            .sent
            .lock()
            .unwrap()
            .push((self.1, check.room.clone()));
        self.0.answer.lock().unwrap()(self.1, check)
    }
}

struct Fixture {
    path: PathBuf,
    network: String,
    checker: Checker,
    line: FakeLine,
    home: SecretKey,
    member: EndpointId,
    clock: Arc<Mutex<Instant>>,
}
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "radio-room-checks-{}",
            SecretKey::generate().public()
        ));
        let network = "ab".repeat(32);
        let own = SecretKey::generate().public();
        let home = SecretKey::generate();
        let member = SecretKey::generate().public();
        let store = RoomStore::open(&path.join("rooms.db")).unwrap();
        let members = Arc::new(Mutex::new(FleetDb::open(&path.join("members.db")).unwrap()));
        members
            .lock()
            .unwrap()
            .found_network(&home, &network, "garden", &path.join("recovery.key"))
            .unwrap();
        let home_id = home.public().to_string();
        let own_id = own.to_string();
        let answer_network = network.clone();
        let line = FakeLine {
            connected: Arc::default(),
            sent: Arc::default(),
            running: Arc::new(AtomicBool::new(true)),
            answer: Arc::new(Mutex::new(Box::new(move |key, check| {
                Ok(radio_link::room_check::proof(
                    &"cd".repeat(32),
                    &answer_network,
                    &home_id,
                    &check.room,
                    &key.to_string(),
                    &own_id,
                ))
            }))),
        };
        let clock = Arc::new(Mutex::new(Instant::now()));
        let time = clock.clone();
        let checker = Checker {
            store,
            network: Some(network.clone()),
            members,
            own,
            link: Box::new(line.clone()),
            stop: Arc::default(),
            receiver: std::sync::mpsc::sync_channel(1).1,
            attempts: HashMap::new(),
            clock: Box::new(move || *time.lock().unwrap()),
        };
        Self {
            path,
            network,
            checker,
            line,
            home,
            member,
            clock,
        }
    }
    fn room(&mut self, room: &str, keys: &[EndpointId], secret: bool) {
        self.accept(keys);
        let push = ParticipantPush {
            batch: Batch {
                room: room.into(),
                title: room.into(),
                created: 1.0,
                after: 0,
                from_start: true,
                messages: vec![],
                status: vec![],
                quotes: Default::default(),
            },
            after: 0,
            keys: [self.home.public().to_string(), self.checker.own.to_string()]
                .into_iter()
                .chain(keys.iter().map(ToString::to_string))
                .collect(),
            shared: None,
        };
        self.checker
            .store
            .cache_participant_push(
                &self.network,
                &self.checker.own.to_string(),
                "maple",
                &self.home.public().to_string(),
                &push,
                |_| None,
                Rate {
                    minute: 20,
                    day: 600,
                },
                1.0,
            )
            .unwrap();
        if secret {
            self.checker
                .store
                .keep_secret(
                    &self.network,
                    &self.home.public().to_string(),
                    room,
                    &"cd".repeat(32),
                )
                .unwrap();
        }
    }
    fn accept(&self, keys: &[EndpointId]) {
        let db = rusqlite::Connection::open(self.path.join("members.db")).unwrap();
        for key in keys {
            db.execute("INSERT OR IGNORE INTO computers (key, name, state, trusted, addrs, added) VALUES (?1, ?1, 'accepted', 0, '[]', 1)", [key.to_string()]).unwrap();
        }
    }
    fn sent(&self) -> Vec<(EndpointId, String)> {
        self.line.sent.lock().unwrap().clone()
    }
    fn advance(&self, duration: Duration) {
        *self.clock.lock().unwrap() += duration;
    }
    fn remove(&self, key: EndpointId) {
        let body = ModerationBody {
            network: self.network.clone(),
            signer: self.home.public().to_string(),
            nonce: "ab".repeat(16),
            act: Act::Remove {
                subject: key.to_string(),
            },
        };
        self.checker
            .members
            .lock()
            .unwrap()
            .apply_moderation(
                &radio_link::moderation::sign(body, &self.home),
                &self.home.public(),
            )
            .unwrap();
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[test]
fn same_secrets_settle_once_and_the_home_is_never_asked() {
    let mut f = Fixture::new();
    f.room("garden", &[f.member], true);
    f.checker.cycle();
    assert_eq!(f.sent(), [(f.member, "garden".into())]);
    assert!(
        !f.checker
            .store
            .differing_members("garden")
            .map(|members| !members.is_empty())
            .unwrap()
    );
    assert!(
        f.checker
            .store
            .unchecked_members(
                &f.network,
                &f.checker.own.to_string(),
                &HashSet::from([f.member.to_string()])
            )
            .unwrap()
            .is_empty()
    );
    f.checker.cycle();
    assert_eq!(f.sent().len(), 1);
    assert!(f.checker.attempts.is_empty());
}

/// The personal network's id isn't given to the worker, whose link is up without one too.
#[test]
fn the_persons_computers_compare_the_secrets_of_their_personal_network() {
    let mut f = Fixture::new();
    f.room("garden", &[f.member], true);
    let store = f.path.join("personal");
    let mut personal = FleetDb::open(&store.join("fleet.db")).unwrap();
    f.checker.network = None;
    std::mem::swap(&mut *f.checker.members.lock().unwrap(), &mut personal);
    f.checker.cycle();
    assert_eq!(f.sent(), [], "in no network");

    personal = FleetDb::open(&store.join("fleet.db")).unwrap();
    personal.found(&f.home, "maple", &store).unwrap();
    let network = personal.personal_network().unwrap().unwrap().id;
    let member = f.member;
    let accept = |state: &str| {
        let db = rusqlite::Connection::open(store.join("fleet.db")).unwrap();
        let key = member.to_string();
        db.execute("INSERT OR REPLACE INTO computers (key, name, state, trusted, addrs, added) VALUES (?1, 'birch', ?2, 0, '[]', 1)", [key.as_str(), state]).unwrap();
    };
    accept("pending");
    drop(personal);
    f.checker.cycle();
    f.network = network;
    f.room("porch", &[f.member], true);
    f.checker.cycle();
    assert_eq!(f.sent(), [], "a computer that isn't in it yet");
    accept("accepted");
    f.checker.cycle();
    assert_eq!(f.sent(), [(f.member, "porch".into())]);
}

#[test]
fn different_wrong_and_echoed_answers_are_mismatches() {
    for kind in 0..3 {
        let mut f = Fixture::new();
        f.room("garden", &[f.member], true);
        let network = f.network.clone();
        let own = f.checker.own.to_string();
        *f.line.answer.lock().unwrap() = Box::new(move |key, check| {
            Ok(match kind {
                0 => radio_link::room_check::proof(
                    &"ef".repeat(32),
                    &network,
                    &check.home,
                    &check.room,
                    &key.to_string(),
                    &own,
                ),
                1 => Proof("00".repeat(32)),
                _ => check.proof.clone(),
            })
        });
        f.checker.cycle();
        assert!(
            f.checker
                .store
                .differing_members("garden")
                .map(|members| !members.is_empty())
                .unwrap()
        );
        f.checker.cycle();
        assert_eq!(f.sent().len(), 1);
    }
}

#[test]
fn no_secret_no_running_or_no_standing_sends_nothing() {
    for kind in 0..4 {
        let mut f = Fixture::new();
        f.room("garden", &[f.member], kind != 0);
        match kind {
            1 => f.line.running.store(false, Ordering::Release),
            2 => f.remove(f.member),
            3 => f.remove(f.checker.own),
            _ => (),
        }
        f.checker.cycle();
        assert!(f.sent().is_empty());
    }
}

#[test]
fn refusal_goes_on_to_the_next_room_and_backs_off() {
    for refusal in [NO_ROOM, BAD_POST] {
        let mut f = Fixture::new();
        f.room("garden", &[f.member], true);
        f.room("maple", &[f.member], true);
        *f.line.answer.lock().unwrap() = Box::new(move |_, _| Err(refusal));
        f.checker.cycle();
        assert_eq!(
            f.sent(),
            [(f.member, "garden".into()), (f.member, "maple".into())]
        );
        assert_eq!(
            f.checker.attempts[&f.member]
                .failure
                .as_ref()
                .unwrap()
                .delay,
            FIRST_BACKOFF
        );
        f.checker.cycle();
        assert_eq!(f.sent().len(), 2);
    }
}

#[test]
fn other_errors_end_the_turn() {
    let mut f = Fixture::new();
    f.room("garden", &[f.member], true);
    f.room("maple", &[f.member], true);
    *f.line.answer.lock().unwrap() = Box::new(|_, _| Err(ROOM_STORE));
    f.checker.cycle();
    assert_eq!(f.sent(), [(f.member, "garden".into())]);
    assert_eq!(
        f.checker.attempts[&f.member]
            .failure
            .as_ref()
            .unwrap()
            .delay,
        FIRST_BACKOFF
    );
}

#[test]
fn slow_refusals_resume_after_the_room_reached() {
    let mut f = Fixture::new();
    for room in ["birch", "garden", "maple"] {
        f.room(room, &[f.member], true);
    }
    let clock = f.clock.clone();
    *f.line.answer.lock().unwrap() = Box::new(move |_, _| {
        *clock.lock().unwrap() += TURN;
        Err(NO_ROOM)
    });
    f.checker.cycle();
    assert_eq!(f.sent(), [(f.member, "birch".into())]);
    assert_eq!(f.checker.attempts[&f.member].after, "birch");
    f.advance(EVERY);
    f.checker.cycle();
    assert_eq!(f.sent().last().unwrap().1, "garden");
    f.advance(EVERY);
    f.checker.cycle();
    assert_eq!(f.sent().last().unwrap().1, "maple");
    f.advance(EVERY);
    f.checker.cycle();
    assert_eq!(f.sent().len(), 3);
    assert!(f.checker.attempts[&f.member].after.is_empty());
    assert!(f.checker.attempts[&f.member].failure.is_some());
}

#[test]
fn backoff_doubles_to_six_hours_with_one_early_connected_turn() {
    let mut f = Fixture::new();
    f.room("garden", &[f.member], true);
    *f.line.answer.lock().unwrap() = Box::new(|_, _| Err(NO_ROOM));
    f.checker.cycle();
    f.line.connected.lock().unwrap().insert(f.member);
    f.checker.cycle();
    assert_eq!(f.sent().len(), 2);
    f.checker.cycle();
    assert_eq!(f.sent().len(), 2);
    for seconds in [2400, 4800, 9600, 19200, 21600, 21600] {
        let due = f.checker.attempts[&f.member].failure.as_ref().unwrap().next;
        *f.clock.lock().unwrap() = due;
        f.checker.cycle();
        assert_eq!(
            f.checker.attempts[&f.member]
                .failure
                .as_ref()
                .unwrap()
                .delay,
            Duration::from_secs(seconds)
        );
    }
}

#[test]
fn connected_members_precede_dials_and_only_thirty_two_are_dialed() {
    let mut f = Fixture::new();
    let mut keys: Vec<_> = (0..40).map(|_| SecretKey::generate().public()).collect();
    keys.sort();
    f.member = *keys.last().unwrap();
    f.line.connected.lock().unwrap().insert(f.member);
    f.room("garden", &keys, true);
    *f.line.answer.lock().unwrap() = Box::new(|_, _| Err(NO_ROOM));
    f.checker.cycle();
    assert_eq!(f.sent().len(), 32);
    assert_eq!(f.sent()[0].0, f.member);
}

#[test]
fn membership_is_checked_again_between_rooms() {
    let mut f = Fixture::new();
    for room in ["garden", "maple"] {
        f.room(room, &[f.member], true);
    }
    let members = f.checker.members.clone();
    let home = f.home.clone();
    let network = f.network.clone();
    *f.line.answer.lock().unwrap() = Box::new(move |key, _| {
        let body = ModerationBody {
            network: network.clone(),
            signer: home.public().to_string(),
            nonce: "ab".repeat(16),
            act: Act::Remove {
                subject: key.to_string(),
            },
        };
        members
            .lock()
            .unwrap()
            .apply_moderation(&radio_link::moderation::sign(body, &home), &home.public())
            .unwrap();
        Err(NO_ROOM)
    });
    f.checker.cycle();
    assert_eq!(f.sent().len(), 1);
}

#[test]
fn never_tried_members_precede_the_longest_due_retry() {
    let mut f = Fixture::new();
    let first = SecretKey::generate().public();
    let later = SecretKey::generate().public();
    let never = f.member;
    f.room("garden", &[later, first, never], true);
    *f.line.answer.lock().unwrap() = Box::new(|_, _| Err(NO_ROOM));
    let now = *f.clock.lock().unwrap();
    for (key, before) in [(first, 120), (later, 60)] {
        let failure = Failure {
            delay: FIRST_BACKOFF,
            next: now - Duration::from_secs(before),
            tried_connected: false,
        };
        f.checker.attempts.insert(
            key,
            Attempt {
                failure: Some(failure),
                ..Attempt::default()
            },
        );
    }
    f.checker.cycle();
    assert_eq!(
        f.sent().iter().map(|(key, _)| *key).collect::<Vec<_>>(),
        [never, first, later]
    );
}

#[test]
fn stopping_during_a_turn_sends_no_more_rooms() {
    let mut f = Fixture::new();
    for room in ["garden", "maple"] {
        f.room(room, &[f.member], true);
    }
    let running = f.line.running.clone();
    *f.line.answer.lock().unwrap() = Box::new(move |_, _| {
        running.store(false, Ordering::Release);
        Err(NO_ROOM)
    });
    f.checker.cycle();
    assert_eq!(f.sent().len(), 1);
}

#[test]
fn a_read_failure_keeps_everything_unsettled() {
    let mut f = Fixture::new();
    f.room("garden", &[f.member], true);
    rusqlite::Connection::open(f.path.join("rooms.db"))
        .unwrap()
        .execute_batch("DROP TABLE room_checks")
        .unwrap();
    f.checker.cycle();
    assert!(f.sent().is_empty());
}

#[test]
fn timed_out_members_do_not_hold_back_never_tried_members() {
    let mut f = Fixture::new();
    let keys: Vec<_> = (0..40).map(|_| SecretKey::generate().public()).collect();
    for room in ["garden", "maple"] {
        f.room(room, &keys, true);
    }
    let clock = f.clock.clone();
    *f.line.answer.lock().unwrap() = Box::new(move |_, _| {
        *clock.lock().unwrap() += TURN;
        Err(NO_ROOM)
    });
    f.checker.cycle();
    let first: HashSet<_> = f.sent().iter().map(|(key, _)| *key).collect();
    assert_eq!(first.len(), DIALS);
    f.checker.cycle();
    assert!(
        f.sent()[DIALS..DIALS + 8]
            .iter()
            .all(|(key, _)| !first.contains(key))
    );
}

#[test]
fn a_slow_continuation_keeps_its_failure_history() {
    let mut f = Fixture::new();
    for room in ["garden", "maple"] {
        f.room(room, &[f.member], true);
    }
    *f.line.answer.lock().unwrap() = Box::new(|_, _| Err(ROOM_STORE));
    f.checker.cycle();
    *f.clock.lock().unwrap() = f.checker.attempts[&f.member].failure.as_ref().unwrap().next;
    let clock = f.clock.clone();
    *f.line.answer.lock().unwrap() = Box::new(move |_, _| {
        *clock.lock().unwrap() += TURN;
        Err(NO_ROOM)
    });
    f.checker.cycle();
    assert_eq!(f.checker.attempts[&f.member].after, "garden");
    f.advance(EVERY);
    f.checker.cycle();
    assert_eq!(
        f.checker.attempts[&f.member]
            .failure
            .as_ref()
            .unwrap()
            .delay,
        FIRST_BACKOFF * 2
    );
}

#[test]
fn unaccepted_keys_do_not_consume_the_first_cycle() {
    let mut f = Fixture::new();
    let mut keys: Vec<_> = (0..1001).map(|_| SecretKey::generate().public()).collect();
    keys.sort();
    let accepted = *keys.last().unwrap();
    f.room("garden", &[accepted], true);
    let rooms = rusqlite::Connection::open(f.path.join("rooms.db")).unwrap();
    for (position, key) in keys[..1000].iter().enumerate() {
        rooms.execute("INSERT INTO room_participants (room, key, removed, position) VALUES ('garden', ?1, 0, ?2)", rusqlite::params![key.to_string(), position as i64 + 3]).unwrap();
    }
    let db = rusqlite::Connection::open(f.path.join("members.db")).unwrap();
    db.execute(
        "DELETE FROM computers WHERE key <> ?1 AND key <> ?2",
        rusqlite::params![accepted.to_string(), f.home.public().to_string()],
    )
    .unwrap();
    f.checker.cycle();
    assert_eq!(f.sent(), [(accepted, "garden".into())]);
    assert!(f.checker.attempts.is_empty());
}

#[test]
fn busy_after_an_answer_resumes_at_the_refused_room_without_backoff() {
    let mut f = Fixture::new();
    for room in ["birch", "garden", "maple"] {
        f.room(room, &[f.member], true);
    }
    let mut asks = 0;
    *f.line.answer.lock().unwrap() = Box::new(move |_, _| {
        asks += 1;
        if asks == 2 {
            Err(radio_link::wire::BUSY)
        } else {
            Err(NO_ROOM)
        }
    });
    f.checker.cycle();
    assert_eq!(
        f.sent()
            .iter()
            .map(|(_, room)| room.as_str())
            .collect::<Vec<_>>(),
        ["birch", "garden"]
    );
    assert_eq!(f.checker.attempts[&f.member].after, "birch");
    assert!(f.checker.attempts[&f.member].failure.is_none());
    f.checker.cycle();
    assert_eq!(
        f.sent()
            .iter()
            .map(|(_, room)| room.as_str())
            .collect::<Vec<_>>(),
        ["birch", "garden", "garden", "maple"]
    );
}

#[test]
fn busy_on_the_first_room_backs_off() {
    let mut f = Fixture::new();
    f.room("garden", &[f.member], true);
    *f.line.answer.lock().unwrap() = Box::new(|_, _| Err(radio_link::wire::BUSY));
    f.checker.cycle();
    assert!(f.checker.attempts[&f.member].continued.is_none());
    assert!(f.checker.attempts[&f.member].failure.is_some());
    f.checker.cycle();
    assert_eq!(f.sent().len(), 1);
}

#[test]
fn never_tried_ties_start_after_own_key_and_wrap() {
    let mut f = Fixture::new();
    let mut keys: Vec<_> = (0..5).map(|_| SecretKey::generate().public()).collect();
    keys.sort();
    f.checker.own = keys.remove(2);
    f.room("garden", &keys, true);
    *f.line.answer.lock().unwrap() = Box::new(|_, _| Err(NO_ROOM));
    f.checker.cycle();
    assert_eq!(
        f.sent().iter().map(|(key, _)| *key).collect::<Vec<_>>(),
        [keys[2], keys[3], keys[0], keys[1]]
    );
}

#[test]
fn attempts_forget_a_failed_member_who_left_the_list() {
    let mut f = Fixture::new();
    f.room("garden", &[f.member], true);
    *f.line.answer.lock().unwrap() = Box::new(|_, _| Err(ROOM_STORE));
    f.checker.cycle();
    assert!(f.checker.attempts[&f.member].failure.is_some());
    let rooms = rusqlite::Connection::open(f.path.join("rooms.db")).unwrap();
    rooms
        .execute(
            "UPDATE room_participants SET removed = 1 WHERE key = ?1",
            [f.member.to_string()],
        )
        .unwrap();
    f.checker.cycle();
    assert!(f.checker.attempts.is_empty());
}

#[test]
fn a_continued_turn_ignores_an_earlier_failures_future_retry() {
    let mut f = Fixture::new();
    for room in ["garden", "maple"] {
        f.room(room, &[f.member], true);
    }
    *f.line.answer.lock().unwrap() = Box::new(|_, _| Err(ROOM_STORE));
    f.checker.cycle();
    let retry = f.checker.attempts[&f.member].failure.as_ref().unwrap().next;
    f.line.connected.lock().unwrap().insert(f.member);
    let clock = f.clock.clone();
    *f.line.answer.lock().unwrap() = Box::new(move |_, _| {
        *clock.lock().unwrap() += TURN;
        Err(NO_ROOM)
    });
    f.checker.cycle();
    assert!(f.checker.attempts[&f.member].continued.is_some());
    assert!(*f.clock.lock().unwrap() < retry);
    f.line.connected.lock().unwrap().remove(&f.member);
    f.checker.cycle();
    assert_eq!(f.sent().last().unwrap().1, "maple");
    assert_eq!(f.sent().len(), 3);
}

#[test]
fn stop_wakes_the_worker_waiting_between_cycles() {
    let mut f = Fixture::new();
    f.room("garden", &[f.member], true);
    let (asked, received) = std::sync::mpsc::sync_channel(1);
    *f.line.answer.lock().unwrap() = Box::new(move |_, _| {
        asked.send(()).unwrap();
        Err(NO_ROOM)
    });
    let (wake, receiver) = std::sync::mpsc::sync_channel(1);
    let (done, ended) = std::sync::mpsc::sync_channel(1);
    let stop = f.checker.stop.clone();
    let mut checker = Checker {
        store: RoomStore::open(&f.path.join("rooms.db")).unwrap(),
        network: Some(f.network.clone()),
        members: f.checker.members.clone(),
        own: f.checker.own,
        link: Box::new(f.line.clone()),
        stop: stop.clone(),
        receiver,
        attempts: HashMap::new(),
        clock: Box::new(Instant::now),
    };
    // A completed cycle signals that run is about to wait for the next one.
    checker.cycle();
    received.recv_timeout(Duration::from_secs(1)).unwrap();
    let thread = std::thread::spawn(move || {
        checker.run();
        done.send(()).unwrap();
    });
    let mut worker = Worker {
        stop,
        wake,
        thread: Some(thread),
    };
    std::thread::sleep(Duration::from_millis(50));
    assert!(!worker.thread.as_ref().unwrap().is_finished());
    worker.stop();
    let result = ended.recv_timeout(Duration::from_secs(1));
    // Always wake and join, including when the wake-up behavior is broken.
    let _ = worker.wake.try_send(());
    worker.thread.take().unwrap().join().unwrap();
    assert!(result.is_ok(), "stop did not wake the waiting thread");
}

#[test]
fn a_local_copy_is_never_asked() {
    let mut f = Fixture::new();
    f.room("garden", &[f.member], true);
    let rooms = rusqlite::Connection::open(f.path.join("rooms.db")).unwrap();
    rooms.execute_batch("INSERT INTO rooms (id, home, title, created, network)
        SELECT 'local-copy', home, title, created, 'local' FROM rooms WHERE id = 'garden';
        INSERT INTO room_cache (room, home_key, through, cached_at) SELECT 'local-copy', home_key, through, cached_at FROM room_cache WHERE room = 'garden';
        INSERT INTO room_secrets SELECT 'local-copy', secret FROM room_secrets WHERE room = 'garden';
        INSERT INTO room_participants SELECT 'local-copy', key, position, removed FROM room_participants WHERE room = 'garden';").unwrap();
    f.checker.network = Some("local".into());
    f.checker.cycle();
    assert!(f.sent().is_empty());
}

#[test]
fn checker_and_real_cache_agree_after_answers_and_a_lost_answer() {
    use radio_link::{
        fleet_db::Scope,
        room::{IncomingCheck, RoomCache},
    };
    for (secret, lose) in [
        ("cd".repeat(32), false),
        ("ef".repeat(32), false),
        ("ef".repeat(32), true),
    ] {
        let mut f = Fixture::new();
        f.room("garden", &[f.member], true);
        f.accept(&[f.checker.own]);
        let other_path = f.path.join("other.db");
        let mut other = RoomStore::open(&other_path).unwrap();
        let push = ParticipantPush {
            batch: Batch {
                room: "garden".into(),
                title: "Garden".into(),
                created: 1.0,
                after: 0,
                from_start: true,
                messages: vec![],
                status: vec![],
                quotes: Default::default(),
            },
            after: 0,
            keys: vec![
                f.home.public().to_string(),
                f.checker.own.to_string(),
                f.member.to_string(),
            ],
            shared: None,
        };
        other
            .cache_participant_push(
                &f.network,
                &f.member.to_string(),
                "birch",
                &f.home.public().to_string(),
                &push,
                |_| None,
                Rate {
                    minute: 20,
                    day: 600,
                },
                1.0,
            )
            .unwrap();
        other
            .keep_secret(&f.network, &f.home.public().to_string(), "garden", &secret)
            .unwrap();
        let index = Arc::new(Mutex::new(FleetDb::open(&f.path.join("index.db")).unwrap()));
        index
            .lock()
            .unwrap()
            .add_network(&f.network, "garden", Scope::Internal)
            .unwrap();
        let cache = super::super::room_cache::NetworkCache::open(
            &other_path,
            index,
            f.checker.members.clone(),
            f.network.clone(),
            (f.member.to_string(), "birch".into()),
            crate::server::shared_links::SharedLinks::none(),
        );
        let own = f.checker.own;
        let network = f.network.clone();
        let mut lost = lose;
        *f.line.answer.lock().unwrap() = Box::new(move |_, check| {
            let answer = cache.check(&IncomingCheck {
                from: own,
                network: &network,
                check,
            })?;
            if lost {
                lost = false;
                Err(ROOM_STORE)
            } else {
                Ok(answer)
            }
        });
        f.checker.cycle();
        if lose {
            assert!(
                f.checker
                    .store
                    .differing_members("garden")
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(
                other.differing_members("garden").unwrap(),
                [own.to_string()]
            );
            *f.clock.lock().unwrap() = f.checker.attempts[&f.member].failure.as_ref().unwrap().next;
            f.checker.cycle();
        }
        let differs = secret != "cd".repeat(32);
        assert_eq!(
            f.checker.store.differing_members("garden").unwrap(),
            if differs {
                vec![f.member.to_string()]
            } else {
                vec![]
            }
        );
        assert_eq!(
            other.differing_members("garden").unwrap(),
            if differs {
                vec![own.to_string()]
            } else {
                vec![]
            }
        );
        assert_eq!(f.sent().len(), if lose { 2 } else { 1 });
        f.checker.cycle();
        assert_eq!(f.sent().len(), if lose { 2 } else { 1 });
    }
}

#[test]
fn no_connection_is_opened_when_the_first_room_disappears() {
    struct DisappearingLine {
        path: PathBuf,
    }
    impl Line for DisappearingLine {
        fn running(&self) -> bool {
            true
        }
        fn connected(&self, _: &EndpointId) -> bool {
            rusqlite::Connection::open(&self.path)
                .unwrap()
                .execute("DELETE FROM room_secrets", [])
                .unwrap();
            false
        }
        fn checks(&self, _: EndpointId) -> Result<Box<dyn Checks>, &'static str> {
            panic!("dialed without a room to ask");
        }
    }
    let mut f = Fixture::new();
    f.room("garden", &[f.member], true);
    f.checker.link = Box::new(DisappearingLine {
        path: f.path.join("rooms.db"),
    });
    f.checker.cycle();
    assert!(f.checker.attempts.is_empty());
}
