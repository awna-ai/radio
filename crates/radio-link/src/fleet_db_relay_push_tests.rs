use super::*;
use crate::relay_client::{Fail, PushOutcome, PutAnswer, RecordAnswer};

const RELAY: &str = "https://first.example";
const OTHER: &str = "https://second.example";

fn attach(db: &mut FleetDb, founder: &iroh::SecretKey, relays: &[&str]) {
    let record = db
        .relay_record(founder, relays.iter().map(|s| (*s).into()).collect(), vec![])
        .unwrap();
    db.store_record(&record).unwrap();
}

fn count(db: &FleetDb, table: &str) -> i64 {
    assert!(["relay_outbox", "relay_push"].contains(&table));
    db.conn
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

fn schedule(db: &FleetDb, relay: &str) -> (bool, i64, f64) {
    db.conn
        .query_row(
            "SELECT record_due, failures, next_at FROM relay_push WHERE relay = ?1",
            [relay],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
}

fn kept_member(db: &mut FleetDb, founder: &iroh::SecretKey) -> iroh::SecretKey {
    let member = pending_network(db, founder);
    db.admit_accept(founder, &member.public().to_string(), 11.0)
        .unwrap();
    member
}

fn finish(db: &mut FleetDb, sent: &RelayPush, outcome: PushOutcome, now: f64) {
    db.relay_push_done(
        &sent.relay,
        sent,
        &outcome,
        now,
        0.0,
        RelayBackoff::default(),
    )
    .unwrap();
}

#[test]
fn founder_changes_queue_and_survive_reopening() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    attach(&mut db, &founder, &[RELAY]);
    let member = kept_member(&mut db, &founder);
    let (removed, _) = db
        .remove(&founder, &member.public().to_string(), 12.0)
        .unwrap();
    assert_eq!(count(&db, "relay_outbox"), 2);
    drop(db);
    let db = temp.open();
    let due = db.relay_push_due(20.0).unwrap();
    assert_eq!(due.len(), 1);
    assert!(
        due[0].record.is_none(),
        "registration already took the new record"
    );
    assert_eq!(due[0].records.len(), 2);
    assert_eq!(due[0].records[1].1, removed);
}

#[test]
fn member_changes_do_not_queue_and_stale_rows_are_not_drained() {
    let temp = Temp::new();
    let (mut db, member, founder) = joined_store(&temp);
    let record = db.relay_record(&founder, vec![RELAY.into()], vec![]).unwrap();
    db.store_record(&record).unwrap();
    db.leave(&member, 15.0).unwrap();
    assert_eq!(count(&db, "relay_outbox"), 0);
    assert_eq!(count(&db, "relay_push"), 0);
    db.conn
        .execute(
            "INSERT INTO relay_push (relay, record_due) VALUES (?1, 1)",
            [RELAY],
        )
        .unwrap();
    assert!(db.relay_push_due(20.0).unwrap().is_empty());
    assert_eq!(db.relay_push_next_at().unwrap(), None);
    struct NoSend;
    impl crate::relay_client::RelayTransport for NoSend {
        fn send(
            &self,
            _: crate::relay_client::RelayMethod,
            _: &str,
            _: Vec<u8>,
        ) -> Result<(u16, Vec<u8>), &'static str> {
            panic!("a member store must never dial a relay");
        }
    }
    crate::relay_push::push_once(
        &mut db,
        &record.body.id,
        &NoSend,
        20.0,
        &mut || 0.0,
        RelayBackoff::default(),
    )
    .unwrap();
}

#[test]
fn records_refused_by_a_relay_stay_until_taken() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    attach(&mut db, &founder, &[RELAY]);
    let member = kept_member(&mut db, &founder);
    db.remove(&founder, &member.public().to_string(), 12.0)
        .unwrap();
    let sent = db.relay_push_due(20.0).unwrap().remove(0);
    finish(
        &mut db,
        &sent,
        PushOutcome {
            put: None,
            post: Some(Ok(vec![RecordAnswer::Applied, RecordAnswer::Refused])),
        },
        20.0,
    );
    assert_eq!(count(&db, "relay_outbox"), 1);
    assert_eq!(schedule(&db, RELAY), (false, 0, 20.0));
    let sent = db.relay_push_due(20.0).unwrap().remove(0);
    finish(
        &mut db,
        &sent,
        PushOutcome {
            put: None,
            post: Some(Ok(vec![RecordAnswer::Refused])),
        },
        20.0,
    );
    assert_eq!(schedule(&db, RELAY), (false, 1, 21.0));
    assert!(db.relay_push_due(20.5).unwrap().is_empty());
    assert_eq!(db.relay_push_next_at().unwrap(), Some(21.0));
    let sent = db.relay_push_due(21.0).unwrap().remove(0);
    finish(
        &mut db,
        &sent,
        PushOutcome {
            put: None,
            post: Some(Ok(vec![RecordAnswer::Already])),
        },
        21.0,
    );
    assert_eq!(count(&db, "relay_outbox"), 0);
    assert_eq!(schedule(&db, RELAY), (false, 0, 21.0));
    assert_eq!(db.relay_push_next_at().unwrap(), None);
}

#[test]
fn unreachable_push_uses_backoff_then_progress_resets_it() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    attach(&mut db, &founder, &[RELAY]);
    kept_member(&mut db, &founder);
    let sent = db.relay_push_due(20.0).unwrap().remove(0);
    finish(
        &mut db,
        &sent,
        PushOutcome {
            put: None,
            post: Some(Err(Fail::Unreachable)),
        },
        20.0,
    );
    assert_eq!(count(&db, "relay_outbox"), 1);
    assert_eq!(schedule(&db, RELAY), (false, 1, 21.0));
    assert!(db.relay_push_due(20.9).unwrap().is_empty());
    let sent = db.relay_push_due(21.0).unwrap().remove(0);
    finish(
        &mut db,
        &sent,
        PushOutcome {
            put: None,
            post: Some(Ok(vec![RecordAnswer::Applied])),
        },
        21.0,
    );
    assert_eq!(schedule(&db, RELAY), (false, 0, 21.0));
    assert!(db.relay_push_due(21.0).unwrap().is_empty());
}

#[test]
fn removed_relays_are_deleted_and_only_current_relays_are_due() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    attach(&mut db, &founder, &[RELAY, OTHER]);
    kept_member(&mut db, &founder);
    attach(&mut db, &founder, &[OTHER]);
    assert_eq!(count(&db, "relay_outbox"), 1);
    assert_eq!(count(&db, "relay_push"), 1);
    db.conn
        .execute(
            "INSERT INTO relay_push (relay, record_due) VALUES (?1, 1)",
            [RELAY],
        )
        .unwrap();
    let due = db.relay_push_due(20.0).unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].relay, OTHER);
}

#[test]
fn a_record_answer_clears_only_the_version_it_sent() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    attach(&mut db, &founder, &[RELAY]);
    assert!(!schedule(&db, RELAY).0);
    db.add_admitter(&founder, &iroh::SecretKey::generate().public().to_string())
        .unwrap();
    let sent = db.relay_push_due(20.0).unwrap().remove(0);
    assert!(sent.record.is_some());
    db.add_admitter(&founder, &iroh::SecretKey::generate().public().to_string())
        .unwrap();
    finish(
        &mut db,
        &sent,
        PushOutcome {
            put: Some(Ok(PutAnswer::Taken)),
            post: None,
        },
        20.0,
    );
    assert!(schedule(&db, RELAY).0);
    let sent = db.relay_push_due(21.0).unwrap().remove(0);
    finish(
        &mut db,
        &sent,
        PushOutcome {
            put: Some(Ok(PutAnswer::NotNewer)),
            post: None,
        },
        21.0,
    );
    assert!(!schedule(&db, RELAY).0);
    db.add_admitter(&founder, &iroh::SecretKey::generate().public().to_string())
        .unwrap();
    let sent = db.relay_push_due(22.0).unwrap().remove(0);
    finish(
        &mut db,
        &sent,
        PushOutcome {
            put: Some(Ok(PutAnswer::Taken)),
            post: None,
        },
        22.0,
    );
    assert!(!schedule(&db, RELAY).0);
}

#[test]
fn adding_a_relay_backfills_kept_records_but_not_its_registration_record() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    kept_member(&mut db, &founder);
    attach(&mut db, &founder, &[RELAY]);
    attach(&mut db, &founder, &[RELAY, OTHER]);
    let due = db.relay_push_due(20.0).unwrap();
    assert_eq!(due.len(), 2);
    assert!(
        due.iter()
            .find(|p| p.relay == RELAY)
            .unwrap()
            .record
            .is_some()
    );
    let added = due.iter().find(|p| p.relay == OTHER).unwrap();
    assert!(added.record.is_none());
    assert_eq!(added.records.len(), 1);
}

#[test]
fn unregistered_answers_drop_all_rows_for_that_relay_only() {
    for put in [true, false] {
        let temp = Temp::new();
        let (mut db, founder) = network_store(&temp);
        attach(&mut db, &founder, &[RELAY, OTHER]);
        kept_member(&mut db, &founder);
        db.add_admitter(&founder, &iroh::SecretKey::generate().public().to_string())
            .unwrap();
        let sent = db
            .relay_push_due(20.0)
            .unwrap()
            .into_iter()
            .find(|p| p.relay == RELAY)
            .unwrap();
        let outcome = if put {
            PushOutcome {
                put: Some(Ok(PutAnswer::NotRegistered)),
                post: None,
            }
        } else {
            PushOutcome {
                put: None,
                post: Some(Err(Fail::NotRegistered)),
            }
        };
        finish(&mut db, &sent, outcome, 20.0);
        assert_eq!(schedule(&db, RELAY), (false, 0, 20.0));
        assert_eq!(count(&db, "relay_outbox"), 1);
        assert_eq!(db.relay_push_due(20.0).unwrap().len(), 1);
    }
}

#[test]
fn batches_are_capped_and_ordered_by_sequence() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    attach(&mut db, &founder, &[RELAY]);
    let record = db.fleet().unwrap().unwrap();
    let member = iroh::SecretKey::generate();
    let tx = db.conn.transaction().unwrap();
    for counter in 1..=300 {
        keep_record(
            &tx,
            &network_introduction(&record, &founder, &member, counter, vec![]),
            false,
        )
        .unwrap();
    }
    tx.commit().unwrap();
    let first = db.relay_push_due(20.0).unwrap().remove(0);
    assert_eq!(first.records.len(), 256);
    assert_eq!(
        first
            .records
            .iter()
            .map(|r| r.1.counter())
            .collect::<Vec<_>>(),
        (1..=256).collect::<Vec<_>>()
    );
    struct Batches(std::sync::Mutex<Vec<Vec<u64>>>);
    impl crate::relay_client::RelayTransport for Batches {
        fn send(
            &self,
            method: crate::relay_client::RelayMethod,
            url: &str,
            body: Vec<u8>,
        ) -> Result<(u16, Vec<u8>), &'static str> {
            assert!(matches!(method, crate::relay_client::RelayMethod::Post));
            assert!(url.starts_with(RELAY));
            #[derive(serde::Deserialize)]
            struct Batch {
                records: Vec<SignedRecord>,
            }
            let batch: Batch = serde_json::from_slice(&body).unwrap();
            self.0
                .lock()
                .unwrap()
                .push(batch.records.iter().map(SignedRecord::counter).collect());
            Ok((
                200,
                serde_json::to_vec(
                    &serde_json::json!({"results": vec!["applied"; batch.records.len()]}),
                )
                .unwrap(),
            ))
        }
    }
    let batches = Batches(std::sync::Mutex::new(vec![]));
    crate::relay_push::push_once(
        &mut db,
        &record.body.id,
        &batches,
        20.0,
        &mut || 0.0,
        RelayBackoff::default(),
    )
    .unwrap();
    let second = db.relay_push_due(20.0).unwrap().remove(0);
    assert_eq!(second.records.len(), 44);
    assert_eq!(
        second
            .records
            .iter()
            .map(|r| r.1.counter())
            .collect::<Vec<_>>(),
        (257..=300).collect::<Vec<_>>()
    );
    crate::relay_push::push_once(
        &mut db,
        &record.body.id,
        &batches,
        20.0,
        &mut || 0.0,
        RelayBackoff::default(),
    )
    .unwrap();
    assert_eq!(
        *batches.0.lock().unwrap(),
        vec![
            (1..=256).collect::<Vec<_>>(),
            (257..=300).collect::<Vec<_>>()
        ]
    );
    assert_eq!(count(&db, "relay_outbox"), 0);
}

#[test]
fn held_removals_queue_only_when_released_and_discarded_holds_never_queue() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let admitter = kept_member(&mut db, &founder);
    db.add_admitter(&founder, &admitter.public().to_string())
        .unwrap();
    attach(&mut db, &founder, &[RELAY]);
    let member = iroh::SecretKey::generate();
    let removed = removal(&db, &admitter, &member.public(), 1);
    db.apply(&founder.public(), "birch", &removed, 11.0)
        .unwrap();
    assert_eq!(count(&db, "relay_outbox"), 1);
    let intro = network_introduction(&db.fleet().unwrap().unwrap(), &admitter, &member, 2, vec![]);
    db.apply(&founder.public(), "birch", &intro, 12.0).unwrap();
    assert_eq!(count(&db, "relay_outbox"), 3);
    assert!(
        db.relay_push_due(20.0).unwrap()[0]
            .records
            .iter()
            .any(|r| r.1 == removed)
    );
    let unknown = iroh::SecretKey::generate();
    let leave = removal(&db, &unknown, &unknown.public(), 1);
    db.apply(&founder.public(), "birch", &leave, 13.0).unwrap();
    let code = db
        .create_network_code(&founder, None, None, None, 14.0)
        .unwrap()
        .0;
    network_ask(&mut db, &founder, &code, &unknown, "maple").unwrap();
    db.admit_accept(&founder, &waiter(&db, "maple"), 14.0).unwrap();
    let due = db.relay_push_due(20.0).unwrap();
    assert!(!due[0].records.iter().any(|r| r.1 == leave));
    assert_eq!(count(&db, "relay_outbox"), 4);
    db.forget().unwrap();
    assert_eq!(count(&db, "relay_outbox"), 0);
    assert_eq!(count(&db, "relay_push"), 0);
}

#[test]
fn backoff_jitter_stays_in_range_and_saturates() {
    let backoff = RelayBackoff::default();
    for failures in [1, 2, 5, 10, 1000] {
        let d = (2.0_f64 * 2.0_f64.powi((failures.min(1000) - 1) as i32)).min(600.0);
        for jitter in [0.0, 0.25, 0.999_999] {
            let actual = backoff.delay(failures, jitter);
            assert!(
                actual >= d / 2.0 && actual < d,
                "{failures}: {actual} outside [{}, {d})",
                d / 2.0
            );
        }
    }
    assert_eq!(backoff.delay(u64::MAX, 0.0), 300.0);
}

#[test]
fn new_removal_is_due_now_without_resetting_failures() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    attach(&mut db, &founder, &[RELAY]);
    let member = kept_member(&mut db, &founder);
    db.conn
        .execute("UPDATE relay_push SET failures = 3, next_at = 10000", [])
        .unwrap();
    db.remove(&founder, &member.public().to_string(), 12.0)
        .unwrap();
    assert_eq!(schedule(&db, RELAY), (false, 3, 0.0));
    let sent = db.relay_push_due(20.0).unwrap().remove(0);
    finish(
        &mut db,
        &sent,
        PushOutcome {
            put: None,
            post: Some(Err(Fail::Unreachable)),
        },
        20.0,
    );
    assert_eq!(schedule(&db, RELAY), (false, 4, 28.0));
}

#[test]
fn newer_network_record_is_due_now_without_resetting_failures() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    attach(&mut db, &founder, &[RELAY]);
    db.conn
        .execute("UPDATE relay_push SET failures = 3, next_at = 10000", [])
        .unwrap();
    let record = db.bumped_record(&founder, 1).unwrap();
    db.store_record(&record).unwrap();
    assert_eq!(schedule(&db, RELAY), (true, 3, 0.0));
    assert_eq!(db.relay_push_due(20.0).unwrap()[0].record, Some(record));
}

#[test]
fn open_existing_never_creates_a_missing_store() {
    let temp = Temp::new();
    let (db, _) = network_store(&temp);
    drop(db);
    let db = FleetDb::open_existing(&temp.path()).unwrap();
    assert!(db.fleet().unwrap().is_some());
    drop(db);
    let path = temp.0.join("missing.db");
    assert!(FleetDb::open_existing(&path).is_err());
    assert!(!path.exists());
}

fn recovery_for_push(db: &FleetDb, founder: &iroh::SecretKey, next: &iroh::SecretKey) -> FleetRecord {
    let recovery = iroh::SecretKey::generate();
    let mut record = db.fleet().unwrap().unwrap();
    record.body.recovery = recovery.public().to_string();
    record = fleet::sign(record.body, fleet::Signer::Founder, founder);
    set_network_record(db, &record);
    record.body.epoch += 1;
    record.body.founder = next.public().to_string();
    fleet::sign(record.body, fleet::Signer::Recovery, &recovery)
}

#[test]
fn recovery_new_founder_queues_the_record_for_every_relay() {
    let temp = Temp::new();
    let (mut db, member, founder) = joined_store(&temp);
    attach(&mut db, &founder, &[RELAY, OTHER]);
    assert_eq!(count(&db, "relay_push"), 0);
    let record = recovery_for_push(&db, &founder, &member);
    db.store_record(&record).unwrap();
    assert_eq!(count(&db, "relay_push"), 2);
    let due = db.relay_push_due(20.0).unwrap();
    assert_eq!(due.len(), 2);
    for relay in [RELAY, OTHER] {
        assert_eq!(schedule(&db, relay), (true, 0, 0.0));
        assert_eq!(
            due.iter().find(|push| push.relay == relay).unwrap().record,
            Some(record.clone())
        );
    }
}

#[test]
fn a_recovery_is_queued_for_a_relay_this_store_had_not_heard_of() {
    let temp = Temp::new();
    let (mut db, member, founder) = joined_store(&temp);
    attach(&mut db, &founder, &[RELAY]);
    let mut body = recovery_for_push(&db, &founder, &member).body;
    // The founder had registered another relay, and this member had missed that record.
    let recovery = iroh::SecretKey::generate();
    body.recovery = recovery.public().to_string();
    let mut before = db.fleet().unwrap().unwrap();
    before.body.recovery = body.recovery.clone();
    set_network_record(
        &db,
        &fleet::sign(before.body, fleet::Signer::Founder, &founder),
    );
    body.relays = vec![RELAY.into(), OTHER.into()];
    let record = fleet::sign(body, fleet::Signer::Recovery, &recovery);
    db.store_record(&record).unwrap();
    for relay in [RELAY, OTHER] {
        assert_eq!(schedule(&db, relay), (true, 0, 0.0));
    }
    let due = db.relay_push_due(20.0).unwrap();
    assert_eq!(due.len(), 2);
    assert!(due.iter().all(|push| push.record.as_ref() == Some(&record)));
}

#[test]
fn an_answer_about_an_earlier_epoch_leaves_the_recovery_due() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    attach(&mut db, &founder, &[RELAY]);
    let interim = iroh::SecretKey::generate();
    let taken = recovery_for_push(&db, &founder, &interim);
    db.store_record(&taken).unwrap();
    let returned = recovery_for_push(&db, &interim, &founder);
    db.store_record(&returned).unwrap();
    let sent = db.relay_push_due(20.0).unwrap().remove(0);
    assert_eq!(sent.record.as_ref(), Some(&returned));
    // Recovered again before the relay answered: a later epoch under the same version.
    let again = recovery_for_push(&db, &founder, &founder);
    assert_eq!(again.body.version, returned.body.version);
    db.store_record(&again).unwrap();
    let outcome = crate::relay_client::PushOutcome {
        put: Some(Ok(crate::relay_client::PutAnswer::Taken)),
        post: None,
    };
    db.relay_push_done(RELAY, &sent, &outcome, 20.0, 0.0, RelayBackoff::default())
        .unwrap();
    assert!(schedule(&db, RELAY).0);
    assert_eq!(db.relay_push_due(30.0).unwrap()[0].record, Some(again));
}

#[test]
fn recovery_new_founder_queues_existing_membership_for_every_relay() {
    let temp = Temp::new();
    let (mut db, member, founder) = joined_store(&temp);
    attach(&mut db, &founder, &[RELAY, OTHER]);
    let newcomer = iroh::SecretKey::generate();
    let intro = network_introduction(
        &db.fleet().unwrap().unwrap(),
        &founder,
        &newcomer,
        10,
        vec![],
    );
    db.apply(&member.public(), "birch", &intro, 13.0)
        .unwrap();
    let removed = removal(&db, &founder, &newcomer.public(), 11);
    db.apply(&member.public(), "birch", &removed, 14.0)
        .unwrap();
    assert_eq!(count(&db, "relay_outbox"), 0);
    let record = recovery_for_push(&db, &founder, &member);
    db.store_record(&record).unwrap();
    let due = db.relay_push_due(20.0).unwrap();
    assert_eq!(due.len(), 2);
    for relay in [RELAY, OTHER] {
        let push = due.iter().find(|push| push.relay == relay).unwrap();
        assert_eq!(
            push.records.iter().map(|r| &r.1).collect::<Vec<_>>(),
            vec![&intro, &removed]
        );
    }
    assert_eq!(count(&db, "relay_outbox"), 4);
}

#[test]
fn the_newest_records_from_before_a_recovery_go_first_and_no_more_than_the_most() {
    let temp = Temp::new();
    let (mut db, member, founder) = joined_store(&temp);
    attach(&mut db, &founder, &[RELAY]);
    let most = BEFORE_RECOVERY_MAX as u64;
    let gone = iroh::SecretKey::generate().public();
    let before: Vec<_> = (1..=most + 600)
        .map(|counter| removal(&db, &founder, &gone, counter))
        .collect();
    let tx = db.conn.transaction().unwrap();
    for record in &before {
        keep_record(&tx, record, false).unwrap();
    }
    tx.commit().unwrap();
    let recovery = recovery_for_push(&db, &founder, &member);
    db.store_record(&recovery).unwrap();
    db.remove(&member, &founder.public().to_string(), 14.0)
        .unwrap();
    let (mut asked, mut after) = (Vec::new(), Vec::new());
    // What is left out goes after the recovery, and what the new founder signed doesn't wait for a
    // retry behind it.
    while after.len() < 601 {
        let sent = db.relay_push_due(20.0).unwrap().remove(0);
        assert_eq!(sent.record.is_some(), !sent.earlier && after.is_empty());
        let answered = if sent.earlier { &mut asked } else { &mut after };
        answered.extend(
            sent.records
                .iter()
                .map(|(_, record)| (record.signer().to_owned(), record.counter())),
        );
        let outcome = PushOutcome {
            put: sent.record.as_ref().map(|_| Ok(PutAnswer::Taken)),
            post: Some(Ok(vec![RecordAnswer::Refused; sent.records.len()])),
        };
        finish(&mut db, &sent, outcome, 20.0);
    }
    let old = |counters: std::ops::RangeInclusive<u64>| {
        counters
            .map(|counter| (founder.public().to_string(), counter))
            .collect::<Vec<_>>()
    };
    assert_eq!(asked, old(601..=most + 600));
    let new = member.public().to_string();
    assert!(old(1..=600).iter().all(|record| after.contains(record)));
    assert!(after.iter().any(|(signer, _)| *signer == new));
}

#[test]
fn recovery_old_founder_does_not_queue_the_record() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    attach(&mut db, &founder, &[RELAY, OTHER]);
    let record = recovery_for_push(&db, &founder, &iroh::SecretKey::generate());
    db.store_record(&record).unwrap();
    for relay in [RELAY, OTHER] {
        assert!(!schedule(&db, relay).0);
    }
    assert!(db.relay_push_due(20.0).unwrap().is_empty());
}

#[test]
fn network_recipients_lists_accepted_members_but_self_and_newcomer() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let (code, _) = db
        .create_network_code(&founder, None, None, Some(4), 10.0)
        .unwrap();
    let mut keys = Vec::new();
    for name in ["maple", "cedar", "willow", "spruce"] {
        let key = iroh::SecretKey::generate();
        network_ask(&mut db, &founder, &code, &key, name).unwrap();
        if name != "willow" {
            db.admit_accept(&founder, &waiter(&db, name), 11.0).unwrap();
        }
        keys.push(key.public());
    }
    // Include self explicitly so the exclusion does not depend on how founders are stored.
    db.conn.execute("INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added) VALUES (?1, 'ash', 'accepted', NULL, 0, '[]', 10.0)", [founder.public().to_string()]).unwrap();
    // By name, which is by key here.
    let mut members = vec![(keys[0], vec![]), (keys[1], vec![])];
    members.sort_by_key(|(key, _)| key.to_string());
    assert_eq!(
        db.network_recipients(&founder.public(), &keys[3]).unwrap(),
        members
    );
    let personal = Temp::new();
    let (db, _) = personal.found();
    assert_eq!(
        db.network_recipients(&founder.public(), &keys[3])
            .unwrap_err(),
        "not a network store"
    );
}

#[test]
fn recovery_founder_is_true_only_for_a_joined_store_made_founder() {
    let temp = Temp::new();
    let (mut joined, member, founder) = joined_store(&temp);
    assert!(!joined.recovery_founder().unwrap());
    let recovered = recovery_for_push(&joined, &founder, &member);
    joined.store_record(&recovered).unwrap();
    assert!(joined.recovery_founder().unwrap());
    let temp = Temp::new();
    let (mut founding, founder) = network_store(&temp);
    assert!(!founding.recovery_founder().unwrap());
    let recovered = recovery_for_push(&founding, &founder, &member);
    founding.store_record(&recovered).unwrap();
    assert!(!founding.recovery_founder().unwrap());
    let temp = Temp::new();
    let (personal, _) = temp.found();
    assert!(!personal.recovery_founder().unwrap());
}

#[test]
fn relay_push_hold_moves_only_next_at() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    attach(&mut db, &founder, &[RELAY]);
    kept_member(&mut db, &founder);
    db.conn
        .execute("UPDATE relay_push SET failures = 3, record_due = 1", [])
        .unwrap();
    let before = db.relay_push_due(20.0).unwrap();
    db.relay_push_hold(RELAY, 30.0).unwrap();
    assert!(db.relay_push_due(20.0).unwrap().is_empty());
    assert_eq!(schedule(&db, RELAY), (true, 3, 30.0));
    let after = db.relay_push_due(30.0).unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].record, before[0].record);
    assert_eq!(after[0].records, before[0].records);
    assert_eq!(count(&db, "relay_outbox"), 1);
    db.relay_push_hold(OTHER, 30.0).unwrap();
    assert_eq!(count(&db, "relay_push"), 1);
}

struct Counting(std::sync::Mutex<Vec<String>>);
impl crate::relay_client::RelayTransport for Counting {
    fn send(
        &self,
        method: crate::relay_client::RelayMethod,
        url: &str,
        _: Vec<u8>,
    ) -> Result<(u16, Vec<u8>), &'static str> {
        assert!(matches!(method, crate::relay_client::RelayMethod::Put));
        self.0.lock().unwrap().push(url.into());
        Ok((200, br#"{"registered":true}"#.to_vec()))
    }
}

#[test]
fn push_marked_holds_a_recovery_founders_unmarked_relays() {
    let temp = Temp::new();
    let (mut db, member, founder) = joined_store(&temp);
    attach(&mut db, &founder, &[RELAY, OTHER]);
    let recovered = recovery_for_push(&db, &founder, &member);
    db.store_record(&recovered).unwrap();
    let mut index = FleetDb::open(&temp.0.join("index.db")).unwrap();
    index.mark_relay(RELAY, 20.0).unwrap();
    let transport = Counting(std::sync::Mutex::new(vec![]));
    let pass = crate::relay_push::push_marked(
        &mut db,
        &index,
        &recovered.body.id,
        &transport,
        20.0,
        30.0,
        &mut || 0.0,
        RelayBackoff::default(),
    )
    .unwrap();
    assert_eq!(pass.held, 1);
    assert_eq!(pass.unregistered, 0);
    assert_eq!(
        *transport.0.lock().unwrap(),
        vec![format!("{RELAY}/radio/v1/networks/{}", recovered.body.id)]
    );
    assert!(db.relay_push_due(20.0).unwrap().is_empty());
    assert_eq!(schedule(&db, OTHER), (true, 0, 30.0));
    assert_eq!(db.relay_push_due(30.0).unwrap()[0].relay, OTHER);
    index.mark_relay(OTHER, 30.0).unwrap();
    let pass = crate::relay_push::push_marked(
        &mut db,
        &index,
        &recovered.body.id,
        &transport,
        30.0,
        40.0,
        &mut || 0.0,
        RelayBackoff::default(),
    )
    .unwrap();
    assert_eq!(pass.held, 0);
    assert_eq!(pass.unregistered, 0);
    assert!(db.relay_push_due(30.0).unwrap().is_empty());
    assert_eq!(transport.0.lock().unwrap().len(), 2);
}

#[test]
fn push_marked_never_holds_a_founding_store() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    attach(&mut db, &founder, &[RELAY, OTHER]);
    let index = FleetDb::open(&temp.0.join("index.db")).unwrap();
    // A record-only batch lets the counting transport check every request is a PUT.
    let record = db.bumped_record(&founder, 1).unwrap();
    db.store_record(&record).unwrap();
    let transport = Counting(std::sync::Mutex::new(vec![]));
    let pass = crate::relay_push::push_marked(
        &mut db,
        &index,
        &record.body.id,
        &transport,
        20.0,
        30.0,
        &mut || 0.0,
        RelayBackoff::default(),
    )
    .unwrap();
    assert_eq!(pass.held, 0);
    assert_eq!(pass.unregistered, 0);
    let calls = transport.0.lock().unwrap();
    assert_eq!(
        *calls,
        vec![
            format!("{RELAY}/radio/v1/networks/{}", record.body.id),
            format!("{OTHER}/radio/v1/networks/{}", record.body.id)
        ]
    );
    assert!(db.relay_push_due(20.0).unwrap().is_empty());
}

#[test]
fn push_marked_skips_a_relay_made_due_again_mid_pass() {
    let temp = Temp::new();
    let (mut db, member, founder) = joined_store(&temp);
    attach(&mut db, &founder, &[RELAY, OTHER]);
    let recovered = recovery_for_push(&db, &founder, &member);
    db.store_record(&recovered).unwrap();
    assert_eq!(db.relay_push_due(20.0).unwrap().len(), 2);
    let mut index = FleetDb::open(&temp.0.join("index.db")).unwrap();
    index.mark_relay(RELAY, 20.0).unwrap();
    let transport = Counting(std::sync::Mutex::new(vec![]));
    let pass = crate::relay_push::push_marked(
        &mut db,
        &index,
        &recovered.body.id,
        &transport,
        20.0,
        20.0,
        &mut || 0.0,
        RelayBackoff::default(),
    )
    .unwrap();
    assert_eq!(pass.held, 1);
    assert_eq!(
        *transport.0.lock().unwrap(),
        vec![format!("{RELAY}/radio/v1/networks/{}", recovered.body.id)]
    );
    assert_eq!(schedule(&db, OTHER), (true, 0, 21.0));
}

#[test]
fn push_once_never_pushes_a_recovery_founders_store() {
    let temp = Temp::new();
    let (mut db, member, founder) = joined_store(&temp);
    attach(&mut db, &founder, &[RELAY, OTHER]);
    let recovered = recovery_for_push(&db, &founder, &member);
    db.store_record(&recovered).unwrap();
    let transport = Counting(std::sync::Mutex::new(vec![]));
    let answer = crate::relay_push::push_once(
        &mut db,
        &recovered.body.id,
        &transport,
        20.0,
        &mut || 0.0,
        RelayBackoff::default(),
    );
    assert!(transport.0.lock().unwrap().is_empty());
    assert_eq!(answer, Ok(0));
    assert_eq!(db.relay_push_due(20.0).unwrap().len(), 2);
}

#[test]
fn recovery_founder_is_true_after_the_founder_is_recovered_back() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    assert!(!db.recovery_founder().unwrap());
    let interim = iroh::SecretKey::generate();
    let recovered = recovery_for_push(&db, &founder, &interim);
    db.store_record(&recovered).unwrap();
    assert!(!db.recovery_founder().unwrap());
    let returned = recovery_for_push(&db, &interim, &founder);
    db.store_record(&returned).unwrap();
    assert!(db.recovery_founder().unwrap());
}
