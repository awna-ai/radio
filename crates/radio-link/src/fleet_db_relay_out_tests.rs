use super::*;
use crate::{
    moderation::{self, Act, ModerationBody},
    relay_client::{Fail, OutAnswer, PushOutcome, PutAnswer, RecordAnswer},
};

const RELAY: &str = "https://first.example";

fn attached() -> (Temp, FleetDb, iroh::SecretKey, iroh::SecretKey) {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let member = pending_network(&mut db, &founder);
    db.admit_accept(&founder, &waiter(&db, "cedar"), 11.0).unwrap();
    let record = db
        .relay_record(&founder, vec![RELAY.into()], vec![])
        .unwrap();
    db.store_record(&record).unwrap();
    (temp, db, founder, member)
}

fn remove(db: &mut FleetDb, founder: &iroh::SecretKey, member: &iroh::SecretKey) {
    db.moderate(
        founder,
        Act::Remove {
            subject: member.public().to_string(),
        },
    )
    .unwrap();
}

fn done(db: &mut FleetDb, sent: &RelayOut, answer: Result<OutAnswer, Fail>, now: f64) {
    db.relay_out_done(sent, &answer, now, 0.0, RelayBackoff::default())
        .unwrap();
}

fn records_taken(db: &mut FleetDb) {
    // What waits from before a recovery is asked about first.
    for sent in db.relay_push_due(20.0).unwrap() {
        if sent.earlier {
            let answers = vec![crate::relay_client::RecordAnswer::Already; sent.records.len()];
            db.relay_push_done(
                &sent.relay,
                &sent,
                &PushOutcome {
                    put: None,
                    post: Some(Ok(answers)),
                },
                20.0,
                0.0,
                RelayBackoff::default(),
            )
            .unwrap();
        }
    }
    for sent in db.relay_push_due(20.0).unwrap() {
        if sent.record.is_some() {
            db.relay_push_done(
                &sent.relay,
                &sent,
                &PushOutcome {
                    put: Some(Ok(crate::relay_client::PutAnswer::Taken)),
                    post: None,
                },
                20.0,
                0.0,
                RelayBackoff::default(),
            )
            .unwrap();
        }
    }
}

fn due(db: &FleetDb, now: f64) -> RelayOut {
    let mut due = db.relay_out_due(now).unwrap();
    assert_eq!(due.len(), 1);
    due.remove(0)
}

#[test]
fn moderator_removal_sends_the_current_accepted_list_once_and_reopens() {
    let (temp, mut db, founder, member) = attached();
    let moderator = iroh::SecretKey::generate();
    let (code, _) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    network_ask(&mut db, &founder, &code, &moderator, "maple").unwrap();
    db.admit_accept(&founder, &waiter(&db, "maple"), 11.0).unwrap();
    db.change_role(
        &founder,
        &moderator.public().to_string(),
        Role::Moderator,
        true,
    )
    .unwrap();
    let record = moderation::sign(
        ModerationBody::new(
            db.fleet().unwrap().unwrap().body.id,
            moderator.public().to_string(),
            Act::Remove {
                subject: member.public().to_string(),
            },
        )
        .unwrap(),
        &moderator,
    );
    db.apply_moderation(&record, &founder.public()).unwrap();
    records_taken(&mut db);
    let sent = due(&db, 20.0);
    assert_eq!(sent.relay, RELAY);
    assert_eq!(sent.version, 1);
    assert_eq!(sent.out, vec![member.public().to_string()]);
    done(&mut db, &sent, Ok(OutAnswer::Taken(1)), 20.0);
    drop(db);
    let mut db = temp.open();
    assert!(db.relay_out_due(20.0).unwrap().is_empty());
    assert_eq!(db.relay_out_next_at().unwrap(), None);
    db.change_role(
        &founder,
        &member.public().to_string(),
        Role::Moderator,
        true,
    )
    .unwrap();
    records_taken(&mut db);
    let sent = due(&db, 20.0);
    assert_eq!(sent.version, 2);
    assert!(sent.out.is_empty());
}

#[test]
fn ordinary_founder_without_an_accepted_removed_member_sends_nothing() {
    let (_temp, mut db, founder, member) = attached();
    assert!(db.relay_out_due(20.0).unwrap().is_empty());
    assert_eq!(db.relay_out_next_at().unwrap(), None);
    remove(&mut db, &founder, &iroh::SecretKey::generate());
    assert!(db.relay_out_due(20.0).unwrap().is_empty());
    remove(&mut db, &founder, &member);
    db.conn
        .execute("UPDATE computers SET state = 'pending'", [])
        .unwrap();
    assert!(db.relay_out_due(20.0).unwrap().is_empty());
}

#[test]
fn recovery_founder_with_an_unknown_empty_list_sends_nothing() {
    let (temp, mut db, _founder, member) = attached();
    let recovery: iroh::SecretKey = fs::read_to_string(temp.link().join("network-recovery.key"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let mut record = db.fleet().unwrap().unwrap();
    record.body.epoch += 1;
    record.body.founder = member.public().to_string();
    db.conn
        .execute(
            "UPDATE local SET own_key = ?1",
            [member.public().to_string()],
        )
        .unwrap();
    db.store_record(&fleet::sign(
        record.body,
        fleet::Signer::Recovery,
        &recovery,
    ))
    .unwrap();
    assert!(db.relay_out_due(20.0).unwrap().is_empty());
}

#[test]
fn not_newer_jumps_past_the_held_version_and_backs_off_repeated_conflicts() {
    let (_temp, mut db, founder, member) = attached();
    remove(&mut db, &founder, &member);
    let sent = due(&db, 20.0);
    done(&mut db, &sent, Ok(OutAnswer::NotNewer(40)), 20.0);
    let sent = due(&db, 20.0);
    assert_eq!(sent.version, 41);
    done(&mut db, &sent, Ok(OutAnswer::NotNewer(50)), 20.0);
    assert!(db.relay_out_due(20.0).unwrap().is_empty());
    assert_eq!(db.relay_out_next_at().unwrap(), Some(22.0));
    assert_eq!(due(&db, 22.0).version, 51);
}

#[test]
fn older_relay_waits_an_hour_unreachable_relay_backs_off_and_missing_is_forgotten() {
    let (_temp, mut db, founder, member) = attached();
    remove(&mut db, &founder, &member);
    let sent = due(&db, 20.0);
    done(&mut db, &sent, Ok(OutAnswer::NotUnderstood), 20.0);
    assert!(db.relay_out_due(3619.0).unwrap().is_empty());
    assert_eq!(db.relay_out_next_at().unwrap(), Some(3620.0));
    let sent = due(&db, 3620.0);
    done(&mut db, &sent, Err(Fail::Unreachable), 3620.0);
    assert!(db.relay_out_due(3621.0).unwrap().is_empty());
    let at = db.relay_out_next_at().unwrap().unwrap();
    let sent = due(&db, at);
    done(&mut db, &sent, Ok(OutAnswer::NotRegistered), at);
    assert!(db.relay_out_due(at).unwrap().is_empty());
    assert_eq!(db.relay_out_next_at().unwrap(), None);
}

#[test]
fn a_removed_admitters_queued_introduction_is_sent_before_the_list() {
    let (_temp, mut db, founder, admitter) = attached();
    db.change_role(
        &founder,
        &admitter.public().to_string(),
        Role::Admitter,
        true,
    )
    .unwrap();
    let newcomer = iroh::SecretKey::generate();
    let record = db.fleet().unwrap().unwrap();
    let introduction = membership::sign(
        RecordBody::Introduction {
            fleet: record.body.id.clone(),
            inviter: admitter.public().to_string(),
            counter: 100,
            newcomer: newcomer.public().to_string(),
            name: "maple".into(),
            addrs: vec![],
            consent: membership::consent(
                &newcomer,
                &record.body.id,
                &admitter.public().to_string(),
                "maple",
                &[],
            ),
        },
        &admitter,
    );
    db.apply(&founder.public(), "birch", &introduction, 12.0)
        .unwrap();
    remove(&mut db, &founder, &admitter);
    assert!(db.relay_out_due(20.0).unwrap().is_empty());
    assert_eq!(db.relay_out_next_at().unwrap(), None);
    let sent = db.relay_push_due(20.0).unwrap().remove(0);
    let answers = vec![RecordAnswer::Applied; sent.records.len()];
    db.relay_push_done(
        RELAY,
        &sent,
        &PushOutcome {
            put: Some(Ok(crate::relay_client::PutAnswer::Taken)),
            post: Some(Ok(answers)),
        },
        20.0,
        0.0,
        RelayBackoff::default(),
    )
    .unwrap();
    assert_eq!(due(&db, 20.0).out, vec![admitter.public().to_string()]);
}

#[test]
fn removing_then_adding_a_relay_starts_its_list_over_and_forgetting_clears_it() {
    let (_temp, mut db, founder, member) = attached();
    remove(&mut db, &founder, &member);
    let sent = due(&db, 20.0);
    done(&mut db, &sent, Ok(OutAnswer::Taken(1)), 20.0);
    for relays in [vec![], vec![RELAY.into()]] {
        let record = db.relay_record(&founder, relays, vec![]).unwrap();
        db.store_record(&record).unwrap();
    }
    assert_eq!(due(&db, 20.0).version, 1);
    db.forget().unwrap();
    let count: i64 = db
        .conn
        .query_row("SELECT COUNT(*) FROM relay_out", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn a_held_list_keeps_its_work_and_only_a_current_founder_records_answers() {
    let (temp, mut db, founder, member) = attached();
    remove(&mut db, &founder, &member);
    let sent = due(&db, 20.0);
    db.relay_out_hold(RELAY, 30.0).unwrap();
    assert!(db.relay_out_due(20.0).unwrap().is_empty());
    assert_eq!(db.relay_out_next_at().unwrap(), Some(30.0));
    assert_eq!(due(&db, 30.0).out, sent.out);
    let recovery: iroh::SecretKey = fs::read_to_string(temp.link().join("network-recovery.key"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let mut record = db.fleet().unwrap().unwrap();
    record.body.epoch += 1;
    record.body.founder = member.public().to_string();
    db.store_record(&fleet::sign(
        record.body,
        fleet::Signer::Recovery,
        &recovery,
    ))
    .unwrap();
    done(&mut db, &sent, Ok(OutAnswer::Taken(1)), 30.0);
    assert!(db.relay_out_due(30.0).unwrap().is_empty());
    assert_eq!(db.relay_out_next_at().unwrap(), None);
    let sent_hash: Option<String> = db
        .conn
        .query_row(
            "SELECT sent FROM relay_out WHERE relay = ?1",
            [RELAY],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(sent_hash, None);
}

#[test]
fn schema_twenty_seven_adds_the_out_list_table_without_changing_moderation() {
    let (temp, mut db, founder, member) = attached();
    remove(&mut db, &founder, &member);
    let queued = db.relay_push_due(20.0).unwrap()[0].records.clone();
    db.conn
        .execute_batch("DROP TABLE linked_networks; DROP TABLE IF EXISTS blocked_participants; DROP TABLE IF EXISTS out_notice; DROP TABLE IF EXISTS relay_out; ALTER TABLE relay_outbox DROP COLUMN answered; PRAGMA user_version = 26;")
        .unwrap();
    drop(db);
    let db = temp.open();
    assert_eq!(stored_version(&temp.path()).unwrap(), SCHEMA_VERSION);
    let count: i64 = db
        .conn
        .query_row("SELECT COUNT(*) FROM relay_out", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0);
    assert_eq!(db.relay_push_due(20.0).unwrap()[0].records, queued);
    let unanswered: i64 = db
        .conn
        .query_row(
            "SELECT COUNT(*) FROM relay_outbox WHERE answered = 0",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(unanswered as usize, queued.len());
    assert_eq!(due(&db, 20.0).out, vec![member.public().to_string()]);
    assert_eq!(db.moderation().unwrap().len(), 1);
}

#[test]
fn the_list_is_limited_to_the_lowest_keys_and_membership_records_stay_due() {
    let (_temp, mut db, _founder, _member) = attached();
    let queued = db.relay_push_due(20.0).unwrap();
    assert_eq!(queued.len(), 1);
    assert!(!queued[0].records.is_empty());
    let tx = db.conn.transaction().unwrap();
    tx.execute(
        "WITH RECURSIVE keys(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM keys WHERE n < ?1)
         INSERT INTO computers (key,name,state,invited_by,trusted,addrs,added)
         SELECT printf('%064x',n), 'computer-' || n, 'accepted', NULL, 0, '[]', 0 FROM keys",
        [(crate::relay_out::RELAY_OUT_MAX + 1) as i64],
    )
    .unwrap();
    tx.execute_batch("INSERT INTO moderation (id,kind,room,target,signer,record)
        SELECT key, 'remove', '', key, (SELECT json_extract(record,'$.body.founder') FROM fleet), '{}'
        FROM computers WHERE name LIKE 'computer-%';").unwrap();
    tx.commit().unwrap();
    let sent = due(&db, 20.0);
    let expected: Vec<_> = (1..=crate::relay_out::RELAY_OUT_MAX)
        .map(|key| format!("{key:064x}"))
        .collect();
    assert_eq!(sent.out.len(), crate::relay_out::RELAY_OUT_MAX);
    assert_eq!(sent.out, expected);
    assert_eq!(db.relay_out_next_at().unwrap(), Some(0.0));
    let still_queued = db.relay_push_due(20.0).unwrap();
    assert_eq!(still_queued.len(), 1);
    assert_eq!(still_queued[0].relay, queued[0].relay);
    assert_eq!(still_queued[0].records, queued[0].records);
}

#[test]
fn a_founder_recovered_back_clears_its_old_list_once() {
    let (temp, mut db, founder, member) = attached();
    remove(&mut db, &founder, &member);
    let sent = due(&db, 20.0);
    done(&mut db, &sent, Ok(OutAnswer::Taken(1)), 20.0);
    let recovery: iroh::SecretKey = fs::read_to_string(temp.link().join("network-recovery.key"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let mut body = db.fleet().unwrap().unwrap().body;
    body.epoch += 1;
    body.founder = member.public().to_string();
    db.store_record(&fleet::sign(
        body.clone(),
        fleet::Signer::Recovery,
        &recovery,
    ))
    .unwrap();
    body.epoch += 1;
    body.founder = founder.public().to_string();
    db.store_record(&fleet::sign(body, fleet::Signer::Recovery, &recovery))
        .unwrap();
    records_taken(&mut db);
    db.remove(&founder, &waiter(&db, "cedar"), 20.0).unwrap();
    let sent = due(&db, 20.0);
    assert_eq!(sent.version, 2);
    assert!(sent.out.is_empty());
    done(&mut db, &sent, Ok(OutAnswer::Taken(2)), 20.0);
    assert!(db.relay_out_due(20.0).unwrap().is_empty());
}

#[test]
fn a_recovery_that_names_this_founder_again_sends_the_list_again() {
    let (temp, mut db, founder, member) = attached();
    remove(&mut db, &founder, &member);
    let sent = due(&db, 20.0);
    done(&mut db, &sent, Ok(OutAnswer::Taken(1)), 20.0);
    assert!(db.relay_out_due(20.0).unwrap().is_empty());
    let recovery: iroh::SecretKey = fs::read_to_string(temp.link().join("network-recovery.key"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // The relay may have dropped the list for a founder this computer never heard of.
    let mut body = db.fleet().unwrap().unwrap().body;
    body.epoch += 2;
    db.store_record(&fleet::sign(body, fleet::Signer::Recovery, &recovery))
        .unwrap();
    records_taken(&mut db);
    let again = due(&db, 20.0);
    assert_eq!((again.version, again.out), (2, sent.out));
}

#[test]
fn an_exhausted_relay_does_not_stop_another_relays_changed_list() {
    let (_temp, mut db, founder, member) = attached();
    let other = "https://second.example";
    let record = db
        .relay_record(&founder, vec![RELAY.into(), other.into()], vec![])
        .unwrap();
    db.store_record(&record).unwrap();
    records_taken(&mut db);
    remove(&mut db, &founder, &member);
    let sent = db
        .relay_out_due(20.0)
        .unwrap()
        .into_iter()
        .find(|sent| sent.relay == RELAY)
        .unwrap();
    done(
        &mut db,
        &sent,
        Ok(OutAnswer::NotNewer((i64::MAX - 1) as u64)),
        20.0,
    );
    let sent = db
        .relay_out_due(20.0)
        .unwrap()
        .into_iter()
        .find(|sent| sent.relay == RELAY)
        .unwrap();
    assert_eq!(sent.version, i64::MAX as u64);
    done(&mut db, &sent, Ok(OutAnswer::NotRegistered), 20.0);
    // The other relay has already taken the nonempty list.
    let record = db.fleet().unwrap().unwrap();
    let sent = RelayOut {
        epoch: record.body.epoch,
        record: record.body.version,
        relay: other.into(),
        version: 1,
        out: vec![member.public().to_string()],
    };
    done(&mut db, &sent, Ok(OutAnswer::Taken(1)), 20.0);
    db.remove(&founder, &waiter(&db, "cedar"), 20.0).unwrap();
    let pending = db.relay_out_due(20.0).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].relay, other);
    assert!(pending[0].out.is_empty());
}
#[cfg(feature = "relay")]
#[test]
fn a_full_relays_refused_introduction_does_not_hold_the_list() {
    let (temp, mut db, founder, admitter) = attached();
    db.change_role(
        &founder,
        &admitter.public().to_string(),
        Role::Admitter,
        true,
    )
    .unwrap();
    let newcomer = iroh::SecretKey::generate();
    let record = db.fleet().unwrap().unwrap();
    let registry = crate::relay::Registry::open(&temp.0.join("registry")).unwrap();
    let token = registry
        .mint_token(
            600,
            100,
            crate::relay::Limits {
                members: 2,
                ..crate::relay::Limits::DEFAULT
            },
        )
        .unwrap();
    registry
        .register(
            RELAY,
            &token,
            &record,
            &db.relay_history().unwrap(),
            &crate::network_rule::registration_proof(&founder, RELAY, &record.body.id, &token),
            100,
        )
        .unwrap();
    records_taken(&mut db);
    let introduction = membership::sign(
        RecordBody::Introduction {
            fleet: record.body.id.clone(),
            inviter: admitter.public().to_string(),
            counter: 100,
            newcomer: newcomer.public().to_string(),
            name: "maple".into(),
            addrs: vec![],
            consent: membership::consent(
                &newcomer,
                &record.body.id,
                &admitter.public().to_string(),
                "maple",
                &[],
            ),
        },
        &admitter,
    );
    db.apply(&founder.public(), "birch", &introduction, 12.0)
        .unwrap();
    let sent = db.relay_push_due(20.0).unwrap().remove(0);
    let records: Vec<_> = sent
        .records
        .iter()
        .map(|(_, record)| record.clone())
        .collect();
    let outcomes = registry
        .apply_records(&record.body.id, &records, 101)
        .unwrap()
        .0;
    assert_eq!(
        outcomes.last(),
        Some(&crate::relay::RecordOutcome::Refused("the network is full"))
    );
    let answers = outcomes
        .into_iter()
        .map(|answer| match answer {
            crate::relay::RecordOutcome::Applied => RecordAnswer::Applied,
            crate::relay::RecordOutcome::Already => RecordAnswer::Already,
            crate::relay::RecordOutcome::Refused(_) => RecordAnswer::Refused,
        })
        .collect();
    db.relay_push_done(
        RELAY,
        &sent,
        &PushOutcome {
            put: None,
            post: Some(Ok(answers)),
        },
        20.0,
        0.0,
        RelayBackoff::default(),
    )
    .unwrap();
    remove(&mut db, &founder, &admitter);
    assert_eq!(due(&db, 20.0).out, vec![admitter.public().to_string()]);
}

#[test]
fn refused_batches_leave_room_for_new_records() {
    let (_temp, mut db, founder, admitter) = attached();
    db.change_role(
        &founder,
        &admitter.public().to_string(),
        Role::Admitter,
        true,
    )
    .unwrap();
    let sent = db.relay_push_due(20.0).unwrap().remove(0);
    db.relay_push_done(
        RELAY,
        &sent,
        &PushOutcome {
            put: None,
            post: Some(Ok(vec![RecordAnswer::Applied; sent.records.len()])),
        },
        20.0,
        0.0,
        RelayBackoff::default(),
    )
    .unwrap();
    let record = db.fleet().unwrap().unwrap();
    for counter in 1..=257 {
        if counter == 257 {
            let sent = db.relay_push_due(20.0).unwrap().remove(0);
            assert_eq!(sent.records.len(), 256);
            db.relay_push_done(
                RELAY,
                &sent,
                &PushOutcome {
                    put: None,
                    post: Some(Ok(vec![RecordAnswer::Refused; 256])),
                },
                20.0,
                0.0,
                RelayBackoff::default(),
            )
            .unwrap();
        }
        let newcomer = iroh::SecretKey::generate();
        let name = format!("computer-{counter}");
        let intro = membership::sign(
            RecordBody::Introduction {
                fleet: record.body.id.clone(),
                inviter: admitter.public().to_string(),
                counter,
                newcomer: newcomer.public().to_string(),
                name: name.clone(),
                addrs: vec![],
                consent: membership::consent(
                    &newcomer,
                    &record.body.id,
                    &admitter.public().to_string(),
                    &name,
                    &[],
                ),
            },
            &admitter,
        );
        db.apply(&founder.public(), "birch", &intro, 21.0).unwrap();
        if counter == 257 {
            let sent = db.relay_push_due(100.0).unwrap().remove(0);
            assert_eq!(sent.records.len(), 256);
            assert!(sent.records.iter().any(|(_, record)| record == &intro));
            assert!(sent.records.windows(2).all(|pair| pair[0].0 < pair[1].0));
        }
    }
}

#[test]
fn changed_record_holds_the_list_until_its_own_retry() {
    let (_temp, mut db, founder, member) = attached();
    remove(&mut db, &founder, &member);
    assert_eq!(due(&db, 20.0).out, vec![member.public().to_string()]);
    let record = db.bumped_record(&founder, 1).unwrap();
    db.store_record(&record).unwrap();
    db.relay_push_hold(RELAY, 40.0).unwrap();
    assert!(db.relay_out_due(20.0).unwrap().is_empty());
    assert!(db.relay_out_due(40.0).unwrap().is_empty());
    assert_eq!(db.relay_out_next_at().unwrap(), None);
    assert_eq!(db.relay_push_next_at().unwrap(), Some(40.0));
    let sent = db.relay_push_due(40.0).unwrap().remove(0);
    db.relay_push_done(
        RELAY,
        &sent,
        &PushOutcome {
            put: Some(Ok(crate::relay_client::PutAnswer::Taken)),
            post: None,
        },
        40.0,
        0.0,
        RelayBackoff::default(),
    )
    .unwrap();
    assert_eq!(due(&db, 40.0).out, vec![member.public().to_string()]);
    assert_eq!(db.relay_out_next_at().unwrap(), Some(0.0));
}

#[test]
fn changed_record_resends_a_nonempty_list_once_after_the_record() {
    let (_temp, mut db, founder, member) = attached();
    remove(&mut db, &founder, &member);
    records_taken(&mut db);
    let sent = due(&db, 20.0);
    done(&mut db, &sent, Ok(OutAnswer::Taken(sent.version)), 20.0);
    let record = db
        .relay_record(&founder, vec![RELAY.into()], vec![])
        .unwrap();
    db.store_record(&record).unwrap();
    assert!(db.relay_out_due(20.0).unwrap().is_empty());
    records_taken(&mut db);
    let sent = due(&db, 20.0);
    assert_eq!(sent.epoch, record.body.epoch);
    assert_eq!(sent.record, record.body.version);
    done(&mut db, &sent, Ok(OutAnswer::Taken(sent.version)), 20.0);
    assert!(db.relay_out_due(20.0).unwrap().is_empty());
}

#[test]
fn changed_record_does_not_resend_an_empty_list() {
    let (_temp, mut db, founder, member) = attached();
    remove(&mut db, &founder, &member);
    records_taken(&mut db);
    let sent = due(&db, 20.0);
    done(&mut db, &sent, Ok(OutAnswer::Taken(sent.version)), 20.0);
    db.remove(&founder, &waiter(&db, "cedar"), 20.0).unwrap();
    records_taken(&mut db);
    let sent = due(&db, 20.0);
    assert!(sent.out.is_empty());
    done(&mut db, &sent, Ok(OutAnswer::Taken(sent.version)), 20.0);
    let record = db
        .relay_record(&founder, vec![RELAY.into()], vec![])
        .unwrap();
    db.store_record(&record).unwrap();
    records_taken(&mut db);
    assert!(db.relay_out_due(20.0).unwrap().is_empty());
}

#[test]
fn a_relay_that_takes_a_recovery_is_asked_again_before_it_gets_the_list() {
    let (temp, mut db, founder, admitter) = attached();
    let key = admitter.public().to_string();
    db.change_role(&founder, &key, Role::Admitter, true).unwrap();
    let recovery: iroh::SecretKey = fs::read_to_string(temp.link().join("network-recovery.key"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let mut body = db.fleet().unwrap().unwrap().body;
    body.epoch += 1;
    let network = body.id.clone();
    db.store_record(&fleet::sign(body, fleet::Signer::Recovery, &recovery))
        .unwrap();
    let newcomer = iroh::SecretKey::generate();
    let introduction = membership::sign(
        RecordBody::Introduction {
            fleet: network.clone(),
            inviter: key.clone(),
            counter: 100,
            newcomer: newcomer.public().to_string(),
            name: "maple".into(),
            addrs: vec![],
            consent: membership::consent(&newcomer, &network, &key, "maple", &[]),
        },
        &admitter,
    );
    db.apply(&founder.public(), "birch", &introduction, 12.0)
        .unwrap();
    remove(&mut db, &founder, &admitter);
    let answer = |db: &mut FleetDb, sent: &RelayPush, put, refused: bool, now| {
        let refused = refused.then(|| vec![RecordAnswer::Refused; sent.records.len()]);
        let outcome = PushOutcome {
            put: sent.record.as_ref().map(|_| Ok(put)),
            post: Some(refused.ok_or(Fail::Unreachable)),
        };
        db.relay_push_done(RELAY, sent, &outcome, now, 0.0, RelayBackoff::default())
            .unwrap();
    };
    // It refuses the recovery, and what the admitter signed too.
    while let Some(sent) = db.relay_push_due(20.0).unwrap().pop() {
        answer(&mut db, &sent, PutAnswer::Full, true, 20.0);
    }
    let sent = db.relay_push_due(1000.0).unwrap().remove(0);
    assert!(sent.record.is_some());
    answer(&mut db, &sent, PutAnswer::Taken, false, 1000.0);
    // Once it has the list, it takes nothing that a computer on it signed.
    assert!(db.relay_out_due(1000.0).unwrap().is_empty());
    let sent = db.relay_push_due(1000.0).unwrap().remove(0);
    assert!(sent.records.iter().any(|(_, record)| *record == introduction));
    answer(&mut db, &sent, PutAnswer::Taken, true, 1000.0);
    assert_eq!(due(&db, 1000.0).out, vec![key]);
}
