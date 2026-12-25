use super::*;
use crate::{
    moderation::{self, Act, ModerationBody},
    relay_client::{Fail, OutAnswer, PushOutcome, RecordAnswer},
};

const RELAY: &str = "https://first.example";

fn attached() -> (Temp, FleetDb, iroh::SecretKey, iroh::SecretKey) {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let member = pending_network(&mut db, &founder);
    db.admit_accept(&founder, "cedar", 11.0).unwrap();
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
    db.admit_accept(&founder, "maple", 11.0).unwrap();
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
fn recovery_founder_resets_an_unknown_empty_list() {
    let (temp, mut db, _founder, _member) = attached();
    let recovery: iroh::SecretKey = fs::read_to_string(temp.link().join("network-recovery.key"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let mut record = db.fleet().unwrap().unwrap();
    record.body.epoch += 1;
    db.store_record(&fleet::sign(
        record.body,
        fleet::Signer::Recovery,
        &recovery,
    ))
    .unwrap();
    let sent = due(&db, 20.0);
    assert!(sent.out.is_empty());
    assert_eq!(sent.version, 1);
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
            put: None,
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
    db.conn
        .execute_batch("DROP TABLE IF EXISTS relay_out; PRAGMA user_version = 26;")
        .unwrap();
    drop(db);
    let db = temp.open();
    assert_eq!(stored_version(&temp.path()).unwrap(), 27);
    let count: i64 = db
        .conn
        .query_row("SELECT COUNT(*) FROM relay_out", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0);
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
    ).unwrap();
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
fn becoming_the_founder_discards_the_previous_founders_list_state() {
    let (temp, mut db, founder, member) = attached();
    remove(&mut db, &founder, &member);
    let sent = due(&db, 20.0);
    done(&mut db, &sent, Ok(OutAnswer::Taken(1)), 20.0);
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
    let sent = due(&db, 20.0);
    assert_eq!(sent.version, 1);
    assert!(sent.out.is_empty());
}
