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
    fn check(&self, key: EndpointId, check: &RoomCheck) -> Result<Proof, &'static str> {
        self.sent.lock().unwrap().push((key, check.room.clone()));
        self.answer.lock().unwrap()(key, check)
    }
}

struct Fixture {
    path: PathBuf,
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
            network,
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
            checker,
            line,
            home,
            member,
            clock,
        }
    }
    fn room(&mut self, room: &str, keys: &[EndpointId], secret: bool) {
        let push = ParticipantPush {
            batch: Batch {
                room: room.into(),
                title: room.into(),
                created: 1.0,
                after: 0,
                from_start: true,
                messages: vec![],
                status: vec![],
            },
            after: 0,
            keys: [self.home.public().to_string(), self.checker.own.to_string()]
                .into_iter()
                .chain(keys.iter().map(ToString::to_string))
                .collect(),
        };
        self.checker
            .store
            .cache_participant_push(
                &self.checker.network,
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
                    &self.checker.network,
                    &self.home.public().to_string(),
                    room,
                    &"cd".repeat(32),
                )
                .unwrap();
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
            network: self.checker.network.clone(),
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
    assert!(!f.checker.store.secrets_differ("garden").unwrap());
    assert!(
        f.checker
            .store
            .unchecked_members(&f.checker.network, &f.checker.own.to_string())
            .unwrap()
            .is_empty()
    );
    f.checker.cycle();
    assert_eq!(f.sent().len(), 1);
    assert!(f.checker.attempts.is_empty());
}

#[test]
fn different_wrong_and_echoed_answers_are_mismatches() {
    for kind in 0..3 {
        let mut f = Fixture::new();
        f.room("garden", &[f.member], true);
        let network = f.checker.network.clone();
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
        assert!(f.checker.store.secrets_differ("garden").unwrap());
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
    assert_eq!(f.sent().len(), 33);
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
    let network = f.checker.network.clone();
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
