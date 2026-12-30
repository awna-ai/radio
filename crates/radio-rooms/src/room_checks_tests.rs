use super::*;
use crate::store::tests::{RATE, Store};

const NOW: f64 = 4_000_000.0;
fn key(letter: char) -> String {
    letter.to_string().repeat(64)
}
fn network() -> String {
    key('e')
}
fn copies(fixture: &Store) -> RoomStore {
    let source = Store::new("check-source");
    let mut home = source.open();
    for room in ["garden", "maple", "birch"] {
        home.create_room(room, "maple", room, NOW, &network())
            .unwrap();
        for member in ['b', 'c', 'd'] {
            home.add_participant(room, &network(), "maple", &key('a'), &key(member))
                .unwrap();
        }
    }
    let mut copy = fixture.open();
    let mut after = String::new();
    while let Some(push) = home
        .participant_batch(&key('b'), &network(), "maple", NOW, 32, &after)
        .unwrap()
    {
        after = push.batch.room.clone();
        copy.cache_participant_push(
            &network(),
            &key('b'),
            "maple",
            &key('a'),
            &push,
            |_| None,
            RATE,
            NOW,
        )
        .unwrap();
        copy.keep_secret(&network(), &key('a'), &after, &key('1'))
            .unwrap();
    }
    copy
}
fn rows(store: &RoomStore) -> i64 {
    store
        .conn
        .query_row("SELECT COUNT(*) FROM room_checks", [], |row| row.get(0))
        .unwrap()
}
fn next(store: &RoomStore, member: &str, network: &str, after: &str) -> Option<String> {
    store
        .next_unchecked(member, network, after)
        .unwrap()
        .map(|room| room.room)
}

#[test]
fn unchecked_members_exclude_own_and_home_and_sort_and_deduplicate() {
    let fixture = Store::new("check-members");
    let copy = copies(&fixture);
    assert_eq!(
        copy.unchecked_members(&network(), &key('b'), &accepted()),
        Ok(vec![key('c'), key('d')])
    );
    assert_eq!(
        copy.unchecked_members(&key('f'), &key('b'), &accepted()),
        Ok(vec![])
    );
    assert_eq!(
        copy.unchecked_members("local", &key('b'), &accepted()),
        Ok(vec![])
    );
}

#[test]
fn next_unchecked_orders_rooms_and_returns_the_home_and_secret() {
    let fixture = Store::new("check-order");
    let copy = copies(&fixture);
    assert_eq!(next(&copy, &key('c'), &network(), ""), Some("birch".into()));
    assert_eq!(
        next(&copy, &key('c'), &network(), "birch"),
        Some("garden".into())
    );
    assert_eq!(
        next(&copy, &key('c'), &network(), "garden"),
        Some("maple".into())
    );
    assert_eq!(next(&copy, &key('c'), &network(), "maple"), None);
    let room = copy
        .next_unchecked(&key('c'), &network(), "")
        .unwrap()
        .unwrap();
    assert_eq!(room.home, key('a'));
    assert!(room.secret == key('1'));
    for member in [key('a'), key('f')] {
        assert_eq!(next(&copy, &member, &network(), ""), None);
    }
    for network in [key('f'), "local".into()] {
        assert_eq!(next(&copy, &key('c'), &network, ""), None);
    }
}

#[test]
fn discovery_requires_a_copy_and_its_secret_and_an_active_participant() {
    let fixture = Store::new("check-scoped");
    let mut copy = copies(&fixture);
    copy.conn
        .execute("DELETE FROM room_secrets WHERE room = 'birch'", [])
        .unwrap();
    copy.conn
        .execute("DELETE FROM room_cache WHERE room = 'garden'", [])
        .unwrap();
    copy.conn
        .execute(
            "UPDATE room_participants SET removed = 1 WHERE room = 'maple' AND key = ?1",
            [key('c')],
        )
        .unwrap();
    assert_eq!(
        copy.unchecked_members(&network(), &key('b'), &accepted()),
        Ok(vec![key('d')])
    );
    assert_eq!(next(&copy, &key('c'), &network(), ""), None);
    assert_eq!(next(&copy, &key('d'), &network(), ""), Some("maple".into()));
    copy.checked("maple", &key('d'), false).unwrap();
    assert_eq!(
        copy.unchecked_members(&network(), &key('b'), &accepted()),
        Ok(vec![])
    );
    assert_eq!(next(&copy, &key('d'), &network(), ""), None);
}

#[test]
fn check_secret_refuses_every_wrong_scope_without_a_reason() {
    let fixture = Store::new("check-secret");
    let copy = copies(&fixture);
    let secret = copy
        .check_secret(&network(), &key('a'), "garden", &key('c'))
        .unwrap();
    assert!(secret.as_deref() == Some(key('1').as_str()));
    for (network, home, room, member) in [
        (key('f'), key('a'), "garden", key('c')),
        ("local".into(), key('a'), "garden", key('c')),
        (network(), key('f'), "garden", key('c')),
        (network(), key('a'), "wren", key('c')),
        (network(), key('a'), "garden", key('f')),
        (network(), key('a'), "garden", key('a')),
    ] {
        assert!(
            copy.check_secret(&network, &home, room, &member)
                .unwrap()
                .is_none()
        );
    }
    copy.conn
        .execute(
            "UPDATE room_participants SET removed = 1 WHERE room = 'garden' AND key = ?1",
            [key('c')],
        )
        .unwrap();
    assert!(
        copy.check_secret(&network(), &key('a'), "garden", &key('c'))
            .unwrap()
            .is_none()
    );
    copy.conn
        .execute("DELETE FROM room_secrets WHERE room = 'birch'", [])
        .unwrap();
    assert!(
        copy.check_secret(&network(), &key('a'), "birch", &key('c'))
            .unwrap()
            .is_none()
    );
    copy.conn
        .execute("DELETE FROM room_cache WHERE room = 'maple'", [])
        .unwrap();
    assert!(
        copy.check_secret(&network(), &key('a'), "maple", &key('c'))
            .unwrap()
            .is_none()
    );
    assert_eq!(rows(&copy), 0);
}

#[test]
fn checked_upserts_each_pair_and_any_difference_is_reported() {
    let fixture = Store::new("check-outcome");
    let mut copy = copies(&fixture);
    assert_eq!(
        copy.differing_members("garden")
            .map(|members| !members.is_empty()),
        Ok(false)
    );
    copy.checked("garden", &key('c'), false).unwrap();
    assert_eq!(rows(&copy), 1);
    assert_eq!(
        copy.differing_members("garden")
            .map(|members| !members.is_empty()),
        Ok(false)
    );
    copy.checked("garden", &key('d'), true).unwrap();
    assert_eq!(
        copy.differing_members("garden")
            .map(|members| !members.is_empty()),
        Ok(true)
    );
    assert_eq!(
        copy.differing_members("birch")
            .map(|members| !members.is_empty()),
        Ok(false)
    );
    assert_eq!(
        copy.differing_members("wren")
            .map(|members| !members.is_empty()),
        Ok(false)
    );
    copy.checked("garden", &key('d'), false).unwrap();
    assert_eq!(
        copy.differing_members("garden")
            .map(|members| !members.is_empty()),
        Ok(false)
    );
    assert_eq!(rows(&copy), 2);
    assert_eq!(
        next(&copy, &key('c'), &network(), "birch"),
        Some("maple".into())
    );
}

#[test]
fn an_unchanged_outcome_takes_no_write_lock() {
    let fixture = Store::new("check-no-write");
    let mut copy = copies(&fixture);
    copy.checked("garden", &key('c'), true).unwrap();
    assert_eq!(rows(&copy), 1);
    copy.conn.busy_timeout(Duration::ZERO).unwrap();
    let writer = fixture.open();
    writer.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert_eq!(copy.checked("garden", &key('c'), true), Ok(()));
    assert_eq!(
        copy.checked("garden", &key('c'), false),
        Err(UNWRITABLE.into())
    );
}

#[test]
fn checks_are_removed_with_the_room() {
    let fixture = Store::new("check-cascade");
    let mut copy = copies(&fixture);
    copy.checked("garden", &key('c'), true).unwrap();
    assert_eq!(rows(&copy), 1);
    copy.conn
        .execute("DELETE FROM rooms WHERE id = 'garden'", [])
        .unwrap();
    assert_eq!(rows(&copy), 0);
}

#[test]
fn a_store_from_before_checks_keeps_its_copy_and_secret() {
    let fixture = Store::new("check-upgrade");
    let copy = copies(&fixture);
    copy.conn
        .execute_batch(&format!(
            "DROP TABLE room_acts; DROP TRIGGER room_theirs_immutable; ALTER TABLE rooms DROP COLUMN theirs; DROP TRIGGER room_share_immutable; ALTER TABLE rooms DROP COLUMN shared_with; ALTER TABLE held DROP COLUMN shared_with; ALTER TABLE outbox DROP COLUMN quote; DROP TABLE room_quotes; DROP TABLE room_checks; UPDATE schema_version SET version = {};",
            MIGRATIONS.len() - 7,
        ))
        .unwrap();
    drop(copy);
    let copy = fixture.open();
    assert_eq!(schema_version(&copy.conn), Ok(MIGRATIONS.len()));
    assert_eq!(next(&copy, &key('c'), &network(), ""), Some("birch".into()));
    let held = copy
        .check_secret(&network(), &key('a'), "garden", &key('c'))
        .unwrap();
    assert!(held.as_deref() == Some(key('1').as_str()));
    assert_eq!(rows(&copy), 0);
}

#[test]
fn check_rows_require_a_room_a_key_and_a_boolean() {
    let fixture = Store::new("check-schema");
    let copy = copies(&fixture);
    for (room, member, differs) in [
        ("wren", key('c'), 0),
        ("garden", "c".repeat(63), 0),
        ("garden", "C".repeat(64), 0),
        ("garden", "g".repeat(64), 0),
        ("garden", key('c'), 2),
        ("garden", key('c'), -1),
    ] {
        assert!(
            copy.conn
                .execute(
                    "INSERT INTO room_checks (room, member, differs) VALUES (?1, ?2, ?3)",
                    params![room, member, differs],
                )
                .is_err()
        );
    }
    assert_eq!(rows(&copy), 0);
}

fn accepted() -> std::collections::HashSet<String> {
    [key('c'), key('d')].into()
}

#[test]
fn a_directly_stored_local_copy_is_never_listed_asked_or_answered() {
    let fixture = Store::new("check-local");
    let copy = copies(&fixture);
    copy.conn.execute_batch("INSERT INTO rooms (id, home, title, created, network)
        SELECT 'local-copy', home, title, created, 'local' FROM rooms WHERE id = 'garden';
        INSERT INTO room_cache (room, home_key, through, cached_at) SELECT 'local-copy', home_key, through, cached_at FROM room_cache WHERE room = 'garden';
        INSERT INTO room_secrets SELECT 'local-copy', secret FROM room_secrets WHERE room = 'garden';
        INSERT INTO room_participants SELECT 'local-copy', key, position, removed FROM room_participants WHERE room = 'garden';").unwrap();
    assert_eq!(
        copy.unchecked_members("local", &key('b'), &accepted())
            .unwrap(),
        Vec::<String>::new()
    );
    assert!(
        copy.next_unchecked(&key('c'), "local", "")
            .unwrap()
            .is_none()
    );
    assert!(
        copy.check_secret("local", &key('a'), "local-copy", &key('c'))
            .unwrap()
            .is_none()
    );
}
