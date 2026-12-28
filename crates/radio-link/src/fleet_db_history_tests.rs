use super::*;

#[test]
fn schema_twelve_backfills_only_the_founders_relay_outbox() {
    for founder_store in [true, false] {
        let temp = Temp::new();
        let (mut db, local, founder) = if founder_store {
            let (db, founder) = network_store(&temp);
            (db, founder.clone(), founder)
        } else {
            joined_store(&temp)
        };
        let mut record = db.fleet().unwrap().unwrap();
        record.body.relays = vec![
            "https://first.example".into(),
            "https://second.example".into(),
        ];
        let record = fleet::sign(record.body, fleet::Signer::Founder, &founder);
        set_network_record(&db, &record);
        let member = iroh::SecretKey::generate();
        let introduction = network_introduction(&record, &founder, &member, 100, vec![]);
        let held = removal(&db, &local, &iroh::SecretKey::generate().public(), 101);
        let tx = db.conn.transaction().unwrap();
        keep_record(&tx, &introduction, false).unwrap();
        keep_record(&tx, &held, true).unwrap();
        tx.commit().unwrap();
        db.conn
            .execute_batch("DROP TABLE linked_networks; DROP TABLE blocked_participants; DROP TABLE out_notice; DROP TABLE relay_out; DROP TABLE moderation; ALTER TABLE delivery_folders DROP COLUMN personal_only; ALTER TABLE computers DROP COLUMN last_seen; ALTER TABLE arrivals DROP COLUMN network; ALTER TABLE arrivals DROP COLUMN scope; DROP TABLE IF EXISTS later_personal; DROP TABLE IF EXISTS shared_computer; DROP TABLE work_together; DROP TABLE known_relays; DROP TABLE IF EXISTS relay_outbox; DROP TABLE IF EXISTS relay_push; ALTER TABLE membership_records DROP COLUMN under; DROP TABLE fleet_records; ALTER TABLE local DROP COLUMN own_key;")
            .unwrap();
        db.conn.pragma_update(None, "user_version", 12).unwrap();
        drop(db);
        let db = temp.open();
        let tables: i64 = db
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_schema WHERE name IN ('relay_outbox', 'relay_push')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 2, "the relay queue tables must be migrated");
        let pushes: i64 = db.conn.query_row("SELECT COUNT(*) FROM relay_push WHERE record_due = 1 AND failures = 0 AND next_at = 0", [], |r| r.get(0)).unwrap();
        assert_eq!(pushes, if founder_store { 2 } else { 0 });
        let queued: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM relay_outbox", [], |r| r.get(0))
            .unwrap();
        assert_eq!(queued, if founder_store { 2 } else { 0 });
        let held_queued: i64 = db.conn.query_row("SELECT COUNT(*) FROM relay_outbox o JOIN membership_records m ON m.seq = o.seq WHERE m.held = 1", [], |r| r.get(0)).unwrap();
        assert_eq!(held_queued, 0);
    }
}

#[test]
fn old_store_migrates_with_empty_history() {
    let temp = Temp::new();
    fs::create_dir_all(&temp.0).unwrap();
    let conn = Connection::open(temp.path()).unwrap();
    for schema in [
        SCHEMA_1, SCHEMA_2, SCHEMA_3, SCHEMA_4, SCHEMA_5, SCHEMA_6, SCHEMA_7, SCHEMA_8, SCHEMA_9,
        SCHEMA_10, SCHEMA_11,
    ] {
        conn.execute_batch(schema).unwrap();
    }
    conn.execute("INSERT INTO local VALUES (1, 7, NULL)", [])
        .unwrap();
    conn.execute(
        "INSERT INTO records VALUES (?1, 6, 'removal', 10.0)",
        ["b".repeat(64)],
    )
    .unwrap();
    conn.pragma_update(None, "user_version", 11).unwrap();
    drop(conn);
    let db = temp.open();
    assert!(db.relay_history().unwrap().history.is_empty());
    assert_eq!(
        db.conn
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
    assert_eq!(
        db.conn
            .query_row("SELECT COUNT(*) FROM membership_records", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        db.conn
            .query_row("SELECT next_counter FROM local", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        7
    );
    assert_eq!(
        db.conn
            .query_row("SELECT signer, counter, kind, at FROM records", [], |r| Ok(
                (
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, f64>(3)?
                )
            ))
            .unwrap(),
        ("b".repeat(64), 6, "removal".into(), 10.0)
    );
}

fn signed_json(records: &[SignedRecord]) -> Vec<String> {
    records
        .iter()
        .map(|record| serde_json::to_string(record).unwrap())
        .collect()
}

fn history_json(history: &network_rule::RelayHistory) -> Vec<String> {
    signed_json(
        &history
            .history
            .iter()
            .map(|e| e.record.clone())
            .collect::<Vec<_>>(),
    )
}

fn kept_count(db: &FleetDb) -> i64 {
    db.conn
        .query_row("SELECT COUNT(*) FROM membership_records", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn network_store_keeps_each_applied_record_once() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let observer = founder.public();
    let admitter = iroh::SecretKey::generate();
    db.add_admitter(&founder, &admitter.public().to_string())
        .unwrap();
    let (code, _) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    network_ask(&mut db, &founder, &code, &admitter, "maple").unwrap();
    let (_, admitted) = db.admit_accept(&founder, &waiter(&db, "maple"), 10.0).unwrap();
    let member = iroh::SecretKey::generate();
    let introduction =
        network_introduction(&db.fleet().unwrap().unwrap(), &admitter, &member, 1, vec![]);
    let removed = removal(&db, &admitter, &member.public(), 2);
    assert!(db.apply(&observer, "birch", &introduction, 10.0).is_ok());
    assert!(db.apply(&observer, "birch", &removed, 11.0).is_ok());
    assert_eq!(
        db.apply(&observer, "birch", &introduction, 12.0),
        Err("the record was already seen")
    );
    assert_eq!(kept_count(&db), 3);
    assert_eq!(
        history_json(&db.relay_history().unwrap()),
        signed_json(&[admitted, introduction, removed])
    );
}

#[test]
fn own_signed_records_are_kept() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let member = pending_network(&mut db, &founder);
    let (_, introduction) = db
        .admit_accept(&founder, &member.public().to_string(), 11.0)
        .unwrap();
    let (removed, _) = db
        .remove(&founder, &member.public().to_string(), 12.0)
        .unwrap();
    assert_eq!(
        history_json(&db.relay_history().unwrap()),
        signed_json(&[introduction, removed])
    );
    let (leave, _) = db.leave(&founder, 13.0).unwrap();
    assert_eq!(kept_count(&db), 3);
    assert!(
        !history_json(&db.relay_history().unwrap())
            .contains(&serde_json::to_string(&leave).unwrap())
    );
}

#[test]
fn held_removal_comes_out_after_its_introduction() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let observer = founder.public();
    let admitter = pending_network(&mut db, &founder);
    let (_, admitted) = db
        .admit_accept(&founder, &admitter.public().to_string(), 10.0)
        .unwrap();
    db.add_admitter(&founder, &admitter.public().to_string())
        .unwrap();
    let member = iroh::SecretKey::generate();
    let removed = removal(&db, &admitter, &member.public(), 1);
    assert_eq!(
        db.apply(&observer, "birch", &removed, 11.0),
        Ok(Applied::Held)
    );
    let introduction =
        network_introduction(&db.fleet().unwrap().unwrap(), &admitter, &member, 2, vec![]);
    assert_eq!(
        db.apply(&observer, "birch", &introduction, 12.0),
        Ok(Applied::Removed(member.public()))
    );
    assert_eq!(
        history_json(&db.relay_history().unwrap()),
        signed_json(&[admitted, introduction, removed])
    );
}

#[test]
fn held_self_leave_without_introduction_is_left_out() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let stranger = iroh::SecretKey::generate();
    let leave = removal(&db, &stranger, &stranger.public(), 1);
    assert_eq!(
        db.apply(&founder.public(), "birch", &leave, 10.0),
        Ok(Applied::Held)
    );
    assert_eq!(kept_count(&db), 1);
    assert!(db.relay_history().unwrap().history.is_empty());
}

#[test]
fn personal_store_keeps_its_records_and_returns_no_history() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let inviter = iroh::SecretKey::generate();
    computer(
        &db,
        &inviter.public(),
        "maple",
        State::Accepted,
        None,
        &addr(),
    );
    let member = iroh::SecretKey::generate();
    let introduction = intro(&db, &inviter, &member, "cedar", 1);
    let removed = removal(&db, &inviter, &member.public(), 2);
    db.apply(&node.public(), "birch", &introduction, 10.0)
        .unwrap();
    db.apply(&node.public(), "birch", &removed, 11.0).unwrap();
    assert_eq!(kept_count(&db), 2);
    assert!(db.relay_history().unwrap().history.is_empty());
    assert_eq!(
        db.conn
            .query_row("SELECT COUNT(*) FROM fleet_records", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(count(&db, "relay_outbox"), 0);
}

#[test]
fn forget_drops_kept_records() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let member = pending_network(&mut db, &founder);
    db.admit_accept(&founder, &member.public().to_string(), 11.0)
        .unwrap();
    assert_eq!(kept_count(&db), 1);
    db.forget().unwrap();
    assert_eq!(kept_count(&db), 0);
    assert!(db.relay_history().unwrap().history.is_empty());
}

#[test]
fn applied_tombstone_without_introduction_is_left_out() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let observer = iroh::SecretKey::generate().public();
    let unknown = iroh::SecretKey::generate();
    let removed = removal(&db, &founder, &unknown.public(), 1);
    db.apply(&observer, "birch", &removed, 10.0).unwrap();
    assert!(db.relay_history().unwrap().history.is_empty());
}

#[test]
fn damaged_history_is_a_read_error_even_when_held() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let stranger = iroh::SecretKey::generate();
    let mut leave = removal(&db, &stranger, &stranger.public(), 1);
    db.apply(&founder.public(), "birch", &leave, 10.0).unwrap();
    assert_eq!(kept_count(&db), 1);
    leave.signature = "00".repeat(64);
    for text in ["{}".to_owned(), serde_json::to_string(&leave).unwrap()] {
        db.conn
            .execute("UPDATE membership_records SET record = ?1", [text])
            .unwrap();
        assert_eq!(db.relay_history().unwrap_err(), READ);
    }
}

#[test]
fn a_discarded_self_leave_never_reaches_the_history() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let member = iroh::SecretKey::generate();
    let leave = removal(&db, &member, &member.public(), 1);
    assert_eq!(
        db.apply(&founder.public(), "birch", &leave, 10.0),
        Ok(Applied::Held)
    );
    let (code, _) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    network_ask(&mut db, &founder, &code, &member, "cedar").unwrap();
    let (_, introduction) = db.admit_accept(&founder, &waiter(&db, "cedar"), 11.0).unwrap();
    assert_eq!(db.computer(&waiter(&db, "cedar")).unwrap().state, State::Accepted);
    let history = db.relay_history().unwrap();
    assert_eq!(history_json(&history), signed_json(&[introduction]));
    assert_eq!(kept_count(&db), 1);
    #[cfg(feature = "relay")]
    {
        let url = "https://relay.example";
        let mut record = db.fleet().unwrap().unwrap();
        record.body.relays = vec![url.into()];
        record.body.version += 1;
        record = fleet::sign(record.body, fleet::Signer::Founder, &founder);
        let mut history = history;
        history.records.push(record.clone());
        let registry = crate::relay::Registry::open(&temp.0.join("registry")).unwrap();
        let token = registry.mint_token(60, 100, crate::relay::Limits::DEFAULT).unwrap();
        let proof = network_rule::registration_proof(&founder, url, &record.body.id, &token);
        assert_eq!(
            registry.register(url, &token, &record, &history, &proof, 100),
            Ok(2)
        );
        assert!(registry.allows(&member.public()));
        assert!(registry.allows(&founder.public()));
    }
}

#[test]
fn losing_held_removals_are_dropped_and_the_winner_is_sent_once() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let mut expected = Vec::new();
    let admitters = [iroh::SecretKey::generate(), iroh::SecretKey::generate()];
    for (admitter, name) in admitters.iter().zip(["maple", "oak"]) {
        let (code, _) = db
            .create_network_code(&founder, None, None, None, 10.0)
            .unwrap();
        network_ask(&mut db, &founder, &code, admitter, name).unwrap();
        expected.push(db.admit_accept(&founder, &waiter(&db, name), 11.0).unwrap().1);
        db.add_admitter(&founder, &admitter.public().to_string())
            .unwrap();
    }
    let member = iroh::SecretKey::generate();
    let removals: Vec<_> = admitters
        .iter()
        .map(|admitter| removal(&db, admitter, &member.public(), 1))
        .collect();
    for removed in &removals {
        assert_eq!(
            db.apply(&founder.public(), "birch", removed, 12.0),
            Ok(Applied::Held)
        );
    }
    let introduction = network_introduction(
        &db.fleet().unwrap().unwrap(),
        &admitters[0],
        &member,
        2,
        vec![],
    );
    assert_eq!(
        db.apply(&founder.public(), "birch", &introduction, 13.0),
        Ok(Applied::Removed(member.public()))
    );
    expected.extend([introduction, removals[0].clone()]);
    assert_eq!(
        history_json(&db.relay_history().unwrap()),
        signed_json(&expected)
    );
    assert_eq!(
        db.conn
            .query_row(
                "SELECT COUNT(*) FROM membership_records WHERE held = 1",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
}

#[test]
fn a_member_without_a_kept_introduction_makes_the_history_incomplete() {
    let temp = Temp::new();
    let (db, founder) = network_store(&temp);
    assert!(db.relay_history().unwrap().history.is_empty());
    let member = iroh::SecretKey::generate();
    computer(
        &db,
        &member.public(),
        "cedar",
        State::Accepted,
        Some(&founder.public()),
        &[],
    );
    assert_eq!(
        db.relay_history().unwrap_err(),
        "the network's history is incomplete"
    );
}

#[test]
fn a_pending_computers_own_leave_is_not_sent() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let accepted = iroh::SecretKey::generate();
    let (code, _) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    network_ask(&mut db, &founder, &code, &accepted, "maple").unwrap();
    let (_, introduction) = db.admit_accept(&founder, &waiter(&db, "maple"), 11.0).unwrap();
    let member = pending_network(&mut db, &founder);
    let leave = removal(&db, &member, &member.public(), 1);
    db.apply(&founder.public(), "birch", &leave, 12.0).unwrap();
    let history = db.relay_history().unwrap();
    assert_eq!(history_json(&history), signed_json(&[introduction]));
    assert_eq!(
        network_rule::replay(&history.records, &history.history)
            .unwrap()
            .members,
        std::collections::BTreeSet::from([
            founder.public().to_string(),
            accepted.public().to_string()
        ])
    );
}

fn demoted_admitter_history(removed: bool) {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let admitter = iroh::SecretKey::generate();
    let (code, _) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    network_ask(&mut db, &founder, &code, &admitter, "maple").unwrap();
    db.admit_accept(&founder, &admitter.public().to_string(), 11.0)
        .unwrap();
    db.add_admitter(&founder, &admitter.public().to_string())
        .unwrap();
    let member = iroh::SecretKey::generate();
    let introduction =
        network_introduction(&db.fleet().unwrap().unwrap(), &admitter, &member, 1, vec![]);
    db.apply(&founder.public(), "birch", &introduction, 12.0)
        .unwrap();
    if removed {
        let removal = removal(&db, &admitter, &member.public(), 2);
        db.apply(&founder.public(), "birch", &removal, 13.0)
            .unwrap();
    }
    db.remove_admitter(&founder, &admitter.public().to_string())
        .unwrap();
    assert!(
        db.relay_history().is_ok(),
        "earlier authority must survive demotion"
    );
    let before = history_json(&db.relay_history().unwrap());
    let later = network_introduction(
        &db.fleet().unwrap().unwrap(),
        &admitter,
        &iroh::SecretKey::generate(),
        3,
        vec![],
    );
    assert_eq!(
        db.apply(&founder.public(), "birch", &later, 14.0),
        Err("only the founder or an admitter introduces a computer to a network")
    );
    assert_eq!(history_json(&db.relay_history().unwrap()), before);
    #[cfg(feature = "relay")]
    {
        let url = "https://relay.example";
        let record = db.relay_record(&founder, vec![url.into()], vec![]).unwrap();
        let mut history = db.relay_history().unwrap();
        history.records.push(record.clone());
        let registry = crate::relay::Registry::open(&temp.0.join("registry")).unwrap();
        let token = registry.mint_token(60, 100, crate::relay::Limits::DEFAULT).unwrap();
        let proof = network_rule::registration_proof(&founder, url, &record.body.id, &token);
        assert_eq!(
            registry.register(url, &token, &record, &history, &proof, 100),
            Ok(if removed { 2 } else { 3 })
        );
        assert_eq!(registry.allows(&member.public()), !removed);
    }
}

#[test]
fn demoted_admitter_introduction_replays() {
    demoted_admitter_history(false);
}

#[test]
fn demoted_admitter_removal_replays() {
    demoted_admitter_history(true);
}

fn joined_store(temp: &Temp) -> (FleetDb, iroh::SecretKey, iroh::SecretKey) {
    let source = Temp::new();
    let (mut db, founder) = network_store(&source);
    let member = pending_network(&mut db, &founder);
    let (code, _) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    db.admit_accept(&founder, &member.public().to_string(), 11.0)
        .unwrap();
    let NetworkJoinAnswer::Admitted { view } =
        network_ask(&mut db, &founder, &code, &member, "cedar").unwrap()
    else {
        panic!("still waiting")
    };
    let mut joined = temp.open();
    joined
        .joined_network(&member.public(), &code, &view, 12.0)
        .unwrap();
    (joined, member, founder)
}

#[test]
fn a_joiners_store_gives_no_history() {
    let temp = Temp::new();
    let (db, _, _) = joined_store(&temp);
    assert_eq!(
        db.relay_history().unwrap_err(),
        "only the founder's store gives a relay history"
    );
}

#[test]
fn an_upgraded_store_with_an_unkept_tombstone_is_incomplete() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let tx = db.conn.transaction().unwrap();
    store_tombstone(
        &tx,
        &iroh::SecretKey::generate().public().to_string(),
        None,
        &founder.public().to_string(),
        10.0,
    )
    .unwrap();
    tx.commit().unwrap();
    assert_eq!(
        db.relay_history().unwrap_err(),
        "the network's history is incomplete"
    );
}

#[test]
fn an_upgraded_store_with_an_unkept_hold_is_incomplete() {
    let temp = Temp::new();
    let (db, founder) = network_store(&temp);
    db.conn
        .execute(
            "INSERT INTO held VALUES (?1, ?2, 10.0)",
            params![
                founder.public().to_string(),
                iroh::SecretKey::generate().public().to_string()
            ],
        )
        .unwrap();
    assert_eq!(kept_count(&db), 0);
    assert_eq!(
        db.relay_history().unwrap_err(),
        "the network's history is incomplete"
    );
}

#[test]
fn an_upgraded_blocked_member_makes_the_history_incomplete() {
    let temp = Temp::new();
    let (db, founder) = network_store(&temp);
    let member = iroh::SecretKey::generate();
    computer(
        &db,
        &member.public(),
        "cedar",
        State::Blocked,
        Some(&founder.public()),
        &[],
    );
    db.conn
        .execute(
            "INSERT INTO records VALUES (?1, 100, 'introduction', 10.0)",
            [founder.public().to_string()],
        )
        .unwrap();
    assert_eq!(kept_count(&db), 0);
    assert_eq!(
        db.relay_history().unwrap_err(),
        "the network's history is incomplete"
    );
}

#[test]
fn a_blocked_pending_computer_does_not_stop_the_history() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let member = pending_network(&mut db, &founder);
    assert_eq!(db.computer(&waiter(&db, "cedar")).unwrap().state, State::Pending);
    db.block(&member.public().to_string()).unwrap();
    assert!(db.relay_history().unwrap().history.is_empty());
}

#[test]
fn a_blocked_member_is_still_sent() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let member = pending_network(&mut db, &founder);
    let (_, introduction) = db
        .admit_accept(&founder, &member.public().to_string(), 11.0)
        .unwrap();
    db.block(&member.public().to_string()).unwrap();
    let history = db.relay_history().unwrap();
    assert_eq!(history_json(&history), signed_json(&[introduction]));
    assert_eq!(
        network_rule::replay(&history.records, &history.history)
            .unwrap()
            .members,
        std::collections::BTreeSet::from([
            founder.public().to_string(),
            member.public().to_string()
        ])
    );
}

#[test]
fn removing_this_computer_leaves_no_rows() {
    let temp = Temp::new();
    let (mut db, member, founder) = joined_store(&temp);
    let removed = removal(&db, &founder, &member.public(), 100);
    assert_eq!(
        db.apply(&member.public(), "cedar", &removed, 13.0),
        Ok(Applied::LeftFleet)
    );
    assert_eq!(kept_count(&db), 0);
}

mod push_tests {
    include!("fleet_db_relay_push_tests.rs");
}

#[test]
fn schema_thirteen_seeds_the_record_and_preserves_history() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let member = pending_network(&mut db, &founder);
    db.admit_accept(&founder, &member.public().to_string(), 11.0)
        .unwrap();
    let before = history_json(&db.relay_history().unwrap());
    db.conn.execute_batch("DROP TABLE linked_networks; DROP TABLE blocked_participants; DROP TABLE out_notice; DROP TABLE relay_out; ALTER TABLE relay_outbox DROP COLUMN answered; DROP TABLE moderation; ALTER TABLE delivery_folders DROP COLUMN personal_only; ALTER TABLE computers DROP COLUMN last_seen; ALTER TABLE arrivals DROP COLUMN network; ALTER TABLE arrivals DROP COLUMN scope; DROP TABLE IF EXISTS later_personal; DROP TABLE IF EXISTS shared_computer; DROP TABLE work_together; DROP TABLE known_relays; ALTER TABLE membership_records DROP COLUMN under; DROP TABLE fleet_records; ALTER TABLE local DROP COLUMN own_key; PRAGMA user_version = 13;").unwrap();
    drop(db);
    let db = temp.open();
    assert_eq!(
        db.conn
            .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
    assert_eq!(db.conn.query_row("SELECT COUNT(*) FROM membership_records WHERE under = (SELECT seq FROM fleet_records)", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    assert_eq!(
        db.conn
            .query_row("SELECT COUNT(*) FROM fleet_records", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(history_json(&db.relay_history().unwrap()), before);
}

#[test]
fn recovery_old_founders_store_is_no_longer_the_founder() {
    let temp = Temp::new();
    let (mut db, _) = network_store(&temp);
    let mut record = db.fleet().unwrap().unwrap();
    let recovery = fs::read_to_string(temp.link().join("network-recovery.key")).unwrap();
    let bytes: [u8; 32] = data_encoding::HEXLOWER
        .decode(recovery.trim().as_bytes())
        .unwrap()
        .try_into()
        .unwrap();
    record.body.epoch += 1;
    record.body.founder = iroh::SecretKey::generate().public().to_string();
    record = fleet::sign(
        record.body,
        fleet::Signer::Recovery,
        &iroh::SecretKey::from_bytes(&bytes),
    );
    db.store_record(&record).unwrap();
    assert_eq!(
        db.relay_history().unwrap_err(),
        "only the founder's store gives a relay history"
    );
}

#[test]
fn recovery_joined_founder_reaches_the_incomplete_history_guard() {
    let temp = Temp::new();
    let (mut db, member, founder) = joined_store(&temp);
    let recovery = iroh::SecretKey::generate();
    let mut record = db.fleet().unwrap().unwrap();
    record.body.recovery = recovery.public().to_string();
    record = fleet::sign(record.body, fleet::Signer::Founder, &founder);
    set_network_record(&db, &record);
    record.body.epoch += 1;
    record.body.founder = member.public().to_string();
    record = fleet::sign(record.body, fleet::Signer::Recovery, &recovery);
    db.store_record(&record).unwrap();
    assert_eq!(
        db.relay_history().unwrap_err(),
        "the network's history is incomplete"
    );
}

#[test]
fn winning_held_removal_is_retagged_after_a_record_change() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let admitter = pending_network(&mut db, &founder);
    db.admit_accept(&founder, &waiter(&db, "cedar"), 10.0).unwrap();
    db.add_admitter(&founder, &admitter.public().to_string())
        .unwrap();
    let member = iroh::SecretKey::generate();
    let held = removal(&db, &admitter, &member.public(), 1);
    db.apply(&founder.public(), "birch", &held, 11.0).unwrap();
    let next = db.bumped_record(&founder, 1).unwrap();
    db.store_record(&next).unwrap();
    let introduction = network_introduction(&next, &admitter, &member, 2, vec![]);
    db.apply(&founder.public(), "birch", &introduction, 12.0)
        .unwrap();
    let history = db.relay_history().unwrap();
    assert_eq!(history.history[1].under, history.history[2].under);
    assert_eq!(history.history[2].under, history.records.len() - 1);
    assert_eq!(history.history[2].record, held);
}

#[test]
fn migration_does_not_guess_the_local_founder_after_recovery() {
    let temp = Temp::new();
    let (mut db, _) = network_store(&temp);
    let mut record = db.fleet().unwrap().unwrap();
    let recovery = fs::read_to_string(temp.link().join("network-recovery.key")).unwrap();
    let bytes: [u8; 32] = data_encoding::HEXLOWER
        .decode(recovery.trim().as_bytes())
        .unwrap()
        .try_into()
        .unwrap();
    record.body.epoch += 1;
    record.body.founder = iroh::SecretKey::generate().public().to_string();
    record = fleet::sign(
        record.body,
        fleet::Signer::Recovery,
        &iroh::SecretKey::from_bytes(&bytes),
    );
    db.store_record(&record).unwrap();
    db.conn.execute_batch("DROP TABLE linked_networks; DROP TABLE blocked_participants; DROP TABLE out_notice; DROP TABLE relay_out; ALTER TABLE relay_outbox DROP COLUMN answered; DROP TABLE moderation; ALTER TABLE delivery_folders DROP COLUMN personal_only; ALTER TABLE computers DROP COLUMN last_seen; ALTER TABLE arrivals DROP COLUMN network; ALTER TABLE arrivals DROP COLUMN scope; DROP TABLE IF EXISTS later_personal; DROP TABLE IF EXISTS shared_computer; DROP TABLE work_together; DROP TABLE known_relays; ALTER TABLE membership_records DROP COLUMN under; DROP TABLE fleet_records; ALTER TABLE local DROP COLUMN own_key; PRAGMA user_version = 13;").unwrap();
    drop(db);
    let db = temp.open();
    assert_eq!(
        db.relay_history().err(),
        Some("only the founder's store gives a relay history")
    );
    assert!(db.relay_push_due(100.0).unwrap().is_empty());
}
