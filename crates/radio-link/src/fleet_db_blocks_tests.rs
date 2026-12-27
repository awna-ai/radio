use super::*;

fn stranger() -> String {
    iroh::SecretKey::generate().public().to_string()
}

/// Every row of every table but the blocks themselves.
fn everything_else(db: &FleetDb) -> Vec<String> {
    let mut tables = db
        .conn
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
        .unwrap();
    let tables: Vec<String> = tables
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(tables.iter().any(|name| name == "blocked_participants"));
    let mut rows = Vec::new();
    for table in tables.iter().filter(|name| *name != "blocked_participants") {
        let mut stmt = db.conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let columns = stmt.column_count();
        let mut found = stmt.query([]).unwrap();
        while let Some(row) = found.next().unwrap() {
            let values: Vec<rusqlite::types::Value> =
                (0..columns).map(|index| row.get(index).unwrap()).collect();
            rows.push(format!("{table} {values:?}"));
        }
    }
    rows
}

#[test]
fn a_block_is_kept_until_it_is_lifted_and_writes_nothing_else() {
    let temp = Temp::new();
    let (mut db, _) = network_store(&temp);
    let mut keys = [stranger(), stranger()];
    keys.sort();
    let before = everything_else(&db);
    assert!(!before.is_empty());
    assert!(db.blocked_participants().unwrap().is_empty());
    for key in [&keys[1], &keys[0], &keys[0]] {
        db.block_participant(key, true).unwrap();
    }
    assert_eq!(db.blocked_participants().unwrap(), keys);
    drop(db);
    let mut db = temp.open();
    assert_eq!(db.blocked_participants().unwrap(), keys);
    assert_eq!(everything_else(&db), before);
    for _ in 0..2 {
        db.block_participant(&keys[0], false).unwrap();
        assert_eq!(db.blocked_participants().unwrap(), keys[1..]);
    }
}

#[test]
fn only_another_computers_key_is_blocked() {
    let temp = Temp::new();
    let (mut db, own) = network_store(&temp);
    let own = own.public().to_string();
    assert_eq!(
        db.block_participant(&own, true),
        Err("this computer can't block itself")
    );
    for key in ["cedar".to_owned(), "A".repeat(64), "a".repeat(63)] {
        for on in [true, false] {
            assert_eq!(db.block_participant(&key, on), Err("not a computer key"));
        }
    }
    assert!(db.blocked_participants().unwrap().is_empty());
}

#[test]
fn blocks_stop_at_their_cap_and_a_known_one_is_no_new_one() {
    let temp = Temp::new();
    let (mut db, _) = network_store(&temp);
    let known = stranger();
    db.block_participant(&known, true).unwrap();
    db.conn
        .execute(
            "WITH RECURSIVE n(i) AS (SELECT 2 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
            INSERT INTO blocked_participants (key) SELECT printf('%064x', i) FROM n",
            [BLOCKED_PARTICIPANTS_MAX],
        )
        .unwrap();
    assert_eq!(
        db.block_participant(&stranger(), true),
        Err("too many blocked participants")
    );
    db.block_participant(&known, true).unwrap();
    db.block_participant(&known, false).unwrap();
    db.block_participant(&stranger(), true).unwrap();
}

#[test]
fn version_28_adds_an_empty_block_list_and_forget_empties_it() {
    let temp = Temp::new();
    let (db, _) = network_store(&temp);
    let path = temp.path();
    db.conn
        .execute_batch("DROP TABLE linked_networks; DROP TABLE blocked_participants; PRAGMA user_version = 28;")
        .unwrap();
    drop(db);
    let mut db = FleetDb::open(&path).unwrap();
    assert_eq!(stored_version(&path).unwrap(), SCHEMA_VERSION);
    assert!(db.blocked_participants().unwrap().is_empty());
    db.block_participant(&stranger(), true).unwrap();
    db.forget().unwrap();
    assert!(db.blocked_participants().unwrap().is_empty());
}
