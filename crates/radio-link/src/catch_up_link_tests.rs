use super::*;
use crate::{SecretKey, admit::Standing, catch_up::*};

const WINDOW: Duration = Duration::from_secs(30);

fn key() -> EndpointId {
    SecretKey::generate().public()
}

#[test]
fn a_computer_opens_one_turn_per_window() {
    let turns = Turns::default();
    let (first, second, start) = (key(), key(), Instant::now());
    assert!(turns.open(first, start, WINDOW));
    assert!(!turns.open(first, start + Duration::from_secs(29), WINDOW));
    assert!(turns.open(second, start + Duration::from_secs(1), WINDOW));
    assert!(turns.open(first, start + WINDOW, WINDOW));
    assert!(!turns.open(first, start + WINDOW, WINDOW));
}

#[test]
fn a_turn_allows_one_rounds_requests_and_outlives_its_window() {
    let turns = Turns::default();
    let (asker, start) = (key(), Instant::now());
    assert!(!turns.follow_up(&asker, start), "no digest came first");
    assert!(turns.open(asker, start, WINDOW));
    assert!(!turns.follow_up(&key(), start), "another computer's turn");
    for _ in 0..FOLLOW_UPS {
        assert!(turns.follow_up(&asker, start + WINDOW));
    }
    assert!(!turns.follow_up(&asker, start + WINDOW));
    assert!(turns.open(asker, start + WINDOW, WINDOW));
    assert!(turns.follow_up(&asker, start + WINDOW));
    assert!(!turns.follow_up(&asker, start + WINDOW + ROUND_MAX));
}

#[test]
fn turns_no_round_can_use_are_forgotten() {
    let turns = Turns::default();
    let start = Instant::now();
    for _ in 0..3 {
        assert!(turns.open(key(), start, WINDOW));
    }
    assert_eq!(turns.open.lock().unwrap().len(), 3);
    assert!(turns.open(key(), start + ROUND_MAX, WINDOW));
    assert_eq!(turns.open.lock().unwrap().len(), 1);
}

#[test]
fn a_round_never_comes_before_the_last_ones_window_ends() {
    let every = Duration::from_secs(60);
    assert_eq!(pause(every, 0), Duration::from_secs(45));
    assert!(pause(every, 1023) < Duration::from_secs(75));
    assert!(pause(every, 1023) > Duration::from_secs(74));
    assert!(window(every) < pause(every, 0));
}

#[test]
fn a_round_lists_as_many_buckets_as_it_reads_from_a_random_one_on() {
    let differing = |counts: &[(u8, u32)]| -> Vec<_> {
        counts
            .iter()
            .map(|&(bucket, count)| Differing { bucket, count })
            .collect()
    };
    let small = differing(&[(1, 5), (4, 5), (9, 5)]);
    for random in 0..3 {
        assert_eq!(chosen(&small, random), [1, 4, 9]);
    }
    let half = ENTRIES_ROUND as u32 / 2;
    let large = differing(&[(1, half), (4, half), (9, half)]);
    assert_eq!(chosen(&large, 0), [1, 4]);
    assert_eq!(chosen(&large, 1), [4, 9]);
    assert_eq!(chosen(&large, 2), [1, 9]);
    let huge = differing(&[(1, u32::MAX), (4, 1)]);
    assert_eq!(chosen(&huge, 0), [1]);
    assert_eq!(chosen(&huge, 1), [4]);
}

/// Holds two entries, and answers as a store would.
struct Holds(bool);
impl Holds {
    fn entries() -> Vec<Entry> {
        ["1", "a"]
            .map(|first| Entry {
                key: first.repeat(64),
                membership: None,
                version: 1,
                sections: false,
            })
            .into()
    }
}
impl Admission for Holds {
    fn standing(&self, _: &EndpointId) -> Standing {
        Standing::Accepted
    }
    fn join_open(&self) -> bool {
        false
    }
    fn fleet(&self) -> Option<String> {
        None
    }
    fn catch_up_digest(&self, _: &EndpointId) -> Option<Digest> {
        self.0.then(|| Digest::of(&Self::entries()))
    }
    fn catch_up_entries(&self, _: &EndpointId) -> Option<Vec<Entry>> {
        self.0.then(Self::entries)
    }
    fn catch_up_reply(&self, _: &EndpointId, _: &[Wanted]) -> Option<Reply> {
        self.0.then(Reply::default)
    }
}

#[test]
fn requests_are_answered_on_a_turn_and_malformed_ones_spend_nothing() {
    let (own, from, turns) = (key(), key(), Turns::default());
    let ask = |request| answer(&Holds(true), &turns, &own, &from, WINDOW, request);
    let digest = || Request::CatchUp {
        digest: Box::new(Digest::of(&Holds::entries()[..1])),
    };
    let list = |buckets: &[u8], after: Option<&str>| Request::CatchUpEntries {
        buckets: buckets.into(),
        after: after.map(Into::into),
    };
    let pull = |key: &str| Request::CatchUpRecords {
        wanted: vec![Wanted {
            key: key.into(),
            introduction: true,
            removal: false,
            record: false,
        }],
    };
    let busy = || {
        Some(Answer::Refused {
            reason: wire::BUSY.into(),
        })
    };
    assert_eq!(ask(list(&[10], None)), busy());
    assert_eq!(ask(pull(&"a".repeat(64))), busy());
    assert_eq!(
        ask(digest()),
        Some(Answer::CatchUp {
            differing: vec![Differing {
                bucket: 10,
                count: 1
            }]
        })
    );
    assert_eq!(ask(digest()), busy());
    for _ in 0..FOLLOW_UPS {
        assert_eq!(ask(list(&[], None)), None);
        assert_eq!(ask(list(&[10], Some("a"))), None);
        assert_eq!(ask(pull("a")), None);
    }
    for _ in 0..FOLLOW_UPS - 1 {
        assert_eq!(
            ask(list(&[10], None)),
            Some(Answer::CatchUpEntries {
                entries: Holds::entries()[1..].to_vec()
            })
        );
    }
    assert_eq!(
        ask(pull(&"a".repeat(64))),
        Some(Answer::CatchUpRecords {
            reply: Reply::default()
        })
    );
    assert_eq!(ask(pull(&"a".repeat(64))), busy());
    assert_eq!(ask(list(&[10], None)), busy());
    assert_eq!(ask(Request::Heartbeat {}), None);
}

#[test]
fn a_store_without_a_personal_network_answers_nothing() {
    let (own, from, turns) = (key(), key(), Turns::default());
    for request in [
        Request::CatchUp {
            digest: Box::new(Digest::of(&[])),
        },
        Request::CatchUpEntries {
            buckets: vec![1],
            after: None,
        },
    ] {
        assert_eq!(
            answer(&Holds(false), &turns, &own, &from, WINDOW, request),
            None
        );
    }
}
