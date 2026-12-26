use super::*;
use crate::store::tests::{RATE, Store};

const NOW: f64 = 4_000_000.0;
const BEFORE_SECRETS: &str = "DROP TABLE room_checks; DROP TABLE room_stand_ins; DROP TABLE room_secrets; ALTER TABLE room_pushes DROP COLUMN secret;";

fn key(letter: char) -> String {
    letter.to_string().repeat(64)
}
fn network() -> String {
    key('e')
}
fn home(fixture: &Store) -> RoomStore {
    let mut store = fixture.open();
    for room in ["garden", "orchard"] {
        store
            .create_room(room, "maple", room, NOW, &network())
            .unwrap();
        store
            .add_participant(room, &network(), "maple", &key('a'), &key('b'))
            .unwrap();
    }
    store
}
fn holds(store: &mut RoomStore, room: &str, through: u64, participants: u64) {
    store
        .participant_pushed(
            &key('b'),
            room,
            Positions {
                through,
                participants,
            },
        )
        .unwrap();
}
fn owed(store: &RoomStore, after: &str) -> Option<(String, String)> {
    store
        .secret_owed(&key('b'), &network(), "maple", after)
        .unwrap()
}
fn copy(store: &RoomStore, fixture: &Store) -> RoomStore {
    let mut cache = fixture.open();
    let push = store
        .participant_batch(&key('b'), &network(), "maple", NOW, 32, "")
        .unwrap()
        .unwrap();
    cache
        .cache_participant_push(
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
    cache
}

#[test]
fn a_homes_secret_is_random_and_survives_reopening_and_a_second_connection() {
    let fixture = Store::new("secret-home");
    let store = home(&fixture);
    let secret = store.room_secret(&network(), "garden").unwrap();
    assert!(secret.is_some(), "a home must make its room's secret");
    let secret = secret.unwrap();
    assert_eq!(secret.len(), 64);
    assert!(
        secret
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    let other = store.room_secret(&network(), "orchard").unwrap();
    assert!(other.is_some(), "the other room must have its own secret");
    assert_ne!(other, Some(secret.clone()));
    let second = fixture.open();
    assert_eq!(
        second.room_secret(&network(), "garden").unwrap(),
        Some(secret.clone())
    );
    drop(second);
    drop(store);
    assert_eq!(
        fixture.open().room_secret(&network(), "garden").unwrap(),
        Some(secret)
    );
}

#[test]
fn a_copy_keeps_its_first_secret_and_refuses_another() {
    let (home_dir, copy_dir) = (Store::new("secret-source"), Store::new("secret-copy"));
    let store = home(&home_dir);
    let secret = store.room_secret(&network(), "garden").unwrap().unwrap();
    let mut cache = copy(&store, &copy_dir);
    assert_eq!(cache.room_secret(&network(), "garden"), Ok(None));
    cache
        .keep_secret(&network(), &key('a'), "garden", &secret)
        .unwrap();
    assert_eq!(
        cache.room_secret(&network(), "garden"),
        Ok(Some(secret.clone()))
    );
    assert_eq!(
        cache.keep_secret(&network(), &key('a'), "garden", &secret),
        Ok(())
    );
    assert_eq!(
        cache.keep_secret(&network(), &key('a'), "garden", &key('2')),
        Err(SECRET_DIFFERS.into())
    );
    assert_eq!(
        cache.room_secret(&network(), "garden"),
        Ok(Some(secret.clone()))
    );
}

#[test]
fn keeping_a_secret_checks_the_copy_its_network_and_its_home() {
    let (home_dir, copy_dir) = (
        Store::new("secret-check-home"),
        Store::new("secret-check-copy"),
    );
    let mut store = home(&home_dir);
    let mut cache = copy(&store, &copy_dir);
    for (network, home, room) in [
        (network(), key('a'), "absent"),
        (network(), key('c'), "garden"),
        (key('f'), key('a'), "garden"),
        ("local".into(), key('a'), "garden"),
    ] {
        assert_eq!(
            cache.keep_secret(&network, &home, room, &key('1')),
            Err("no such room".into())
        );
    }
    assert_eq!(
        store.keep_secret(&network(), &key('a'), "garden", &key('1')),
        Err("no such room".into())
    );
    for malformed in ["A".repeat(64), "1".repeat(63), "g".repeat(64)] {
        assert_eq!(
            cache.keep_secret(&network(), &key('a'), "garden", &malformed),
            Err(MESSAGE_INVALID.into())
        );
    }
    assert_eq!(cache.room_secret(&network(), "garden"), Ok(None));
}

#[test]
fn local_and_unheld_rooms_never_make_a_secret() {
    let fixture = Store::new("secret-local");
    let mut store = fixture.open();
    store
        .create_room("garden", "maple", "Garden", NOW, "local")
        .unwrap();
    assert_eq!(store.room_secret("local", "garden"), Ok(None));
    assert_eq!(store.room_secret(&network(), "garden"), Ok(None));
    assert_eq!(store.room_secret(&network(), "orchard"), Ok(None));
    let count: i64 = store
        .conn
        .query_row("SELECT COUNT(*) FROM room_secrets", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn a_participant_is_owed_a_secret_only_after_holding_the_room_and_only_once() {
    let fixture = Store::new("secret-owed");
    let mut store = home(&fixture);
    assert_eq!(owed(&store, ""), None);
    assert!(
        store
            .owed_secrets(&network(), "maple", &key('a'))
            .unwrap()
            .is_empty()
    );
    holds(&mut store, "garden", 0, 2);
    let secret = owed(&store, "");
    assert!(
        secret.is_some(),
        "a participant holding the room is owed its secret"
    );
    let (room, secret) = secret.unwrap();
    assert_eq!(room, "garden");
    assert_eq!(Some(secret), store.room_secret(&network(), &room).unwrap());
    assert_eq!(
        store.owed_secrets(&network(), "maple", &key('a')),
        Ok(vec![key('b')])
    );
    assert_eq!(
        store.owed_secrets(&network(), "maple", &key('b')),
        Ok(Vec::new())
    );
    for (network, home) in [
        (key('f'), "maple"),
        (network(), "birch"),
        ("local".into(), "maple"),
    ] {
        assert_eq!(store.secret_owed(&key('b'), &network, home, ""), Ok(None));
        assert_eq!(
            store.owed_secrets(&network, home, &key('a')),
            Ok(Vec::new())
        );
    }
    assert_eq!(owed(&store, "garden"), None);
    store.secret_held(&key('b'), "garden").unwrap();
    assert_eq!(owed(&store, ""), None);
}

#[test]
fn removing_a_participant_stops_secrets_and_readmitting_it_restores_them() {
    let fixture = Store::new("secret-removed");
    let mut store = home(&fixture);
    holds(&mut store, "garden", 0, 2);
    assert!(
        owed(&store, "").is_some(),
        "a participant is owed the secret before removal"
    );
    store
        .remove_participant("garden", &network(), "maple", &key('a'), &key('b'))
        .unwrap();
    assert_eq!(owed(&store, ""), None);
    assert_eq!(
        store.owed_secrets(&network(), "maple", &key('a')),
        Ok(Vec::new())
    );
    store
        .add_participant("garden", &network(), "maple", &key('a'), &key('b'))
        .unwrap();
    assert!(owed(&store, "").is_some());
}

#[test]
fn a_participant_that_went_back_is_owed_the_secret_again() {
    let fixture = Store::new("secret-lost");
    let mut store = home(&fixture);
    store
        .post(
            "garden",
            "maple",
            &Author::member("helper", "wren"),
            "hello",
            NOW,
        )
        .unwrap();
    holds(&mut store, "garden", 1, 2);
    assert!(
        owed(&store, "").is_some(),
        "the room starts with a secret owed"
    );
    store.secret_held(&key('b'), "garden").unwrap();
    holds(&mut store, "garden", 1, 2);
    assert_eq!(
        owed(&store, ""),
        None,
        "an unchanged position keeps the acknowledgement"
    );
    holds(&mut store, "garden", 0, 2);
    assert!(
        owed(&store, "").is_some(),
        "a lower message position loses the secret acknowledgement"
    );
    store.secret_held(&key('b'), "garden").unwrap();
    holds(&mut store, "garden", 0, 1);
    assert!(
        owed(&store, "").is_some(),
        "a lower participant position loses it too"
    );
}

#[test]
fn a_store_from_before_secrets_keeps_rooms_and_owes_secrets_for_held_rooms() {
    let fixture = Store::new("secret-upgrade");
    let mut store = home(&fixture);
    holds(&mut store, "garden", 0, 2);
    store
        .conn
        .execute_batch(&format!(
            "{BEFORE_SECRETS} UPDATE schema_version SET version = {};",
            MIGRATIONS.len() - 3
        ))
        .unwrap();
    drop(store);
    let store = fixture.open();
    assert!(store.room("garden").unwrap().is_some());
    let next = owed(&store, "");
    assert!(
        next.is_some(),
        "a migrated room that is already held owes its secret"
    );
    assert_eq!(next.unwrap().0, "garden");
}

#[test]
fn two_connections_that_make_a_secret_together_read_the_same_one() {
    let fixture = Store::new("secret-race");
    let store = home(&fixture);
    let second = fixture.open();
    let ready = std::sync::Barrier::new(2);
    let (first, other) = std::thread::scope(|scope| {
        let ready = &ready;
        let read = scope.spawn(move || {
            ready.wait();
            second.room_secret(&network(), "garden").unwrap()
        });
        ready.wait();
        let first = store.room_secret(&network(), "garden").unwrap();
        (first, read.join().unwrap())
    });
    assert!(first.is_some(), "the racing connections must make a secret");
    assert_eq!(first, other);
}

#[test]
fn a_participant_holding_nothing_is_owed_no_secret_until_it_holds_the_room_again() {
    let fixture = Store::new("secret-holds-nothing");
    let mut store = home(&fixture);
    holds(&mut store, "garden", 0, 2);
    store.secret_held(&key('b'), "garden").unwrap();
    holds(&mut store, "garden", 0, 0);
    assert_eq!(owed(&store, ""), None);
    assert_eq!(
        store.owed_secrets(&network(), "maple", &key('a')),
        Ok(Vec::new())
    );
    holds(&mut store, "garden", 0, 2);
    assert!(
        owed(&store, "").is_some(),
        "holding the room again restores its secret debt"
    );
}

#[test]
fn a_copy_with_a_matching_home_name_and_push_row_is_never_owed_to_anyone() {
    let (home_dir, copy_dir) = (
        Store::new("secret-copy-home"),
        Store::new("secret-copy-owed"),
    );
    let store = home(&home_dir);
    let cache = copy(&store, &copy_dir);
    cache.conn.execute(
        "INSERT INTO room_pushes (member, room, through, participants) VALUES (?1, 'garden', 0, 2)",
        [key('b')],
    ).unwrap();
    assert_eq!(owed(&cache, ""), None);
    assert_eq!(
        cache.owed_secrets(&network(), "maple", &key('a')),
        Ok(Vec::new())
    );
}

#[test]
fn a_pruned_copy_gets_its_room_and_secret_back_through_the_home() {
    let (home_dir, copy_dir) = (
        Store::new("secret-prune-home"),
        Store::new("secret-prune-copy"),
    );
    let mut store = home(&home_dir);
    let author = Author::member("helper", "wren");
    store
        .post("garden", "maple", &author, "hello", NOW)
        .unwrap();
    let mut cache = copy(&store, &copy_dir);
    holds(&mut store, "garden", 1, 2);
    let (room, secret) = owed(&store, "").unwrap();
    cache
        .keep_secret(&network(), &key('a'), &room, &secret)
        .unwrap();
    store.secret_held(&key('b'), &room).unwrap();
    assert_eq!(owed(&store, ""), None);
    assert_eq!(
        cache.room_secret(&network(), &room),
        Ok(Some(secret.clone()))
    );

    let later = NOW + 31.0 * 86400.0;
    assert_eq!(cache.prune_cache(later), Ok(1));
    assert_eq!(cache.room(&room), Ok(None));
    assert_eq!(cache.room_secret(&network(), &room), Ok(None));
    let secrets: i64 = cache
        .conn
        .query_row(
            "SELECT COUNT(*) FROM room_secrets WHERE room = ?1",
            [&room],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(secrets, 0, "pruning the room removes the secret itself");
    store.post(&room, "maple", &author, "again", later).unwrap();

    // The first push starts where the home last heard; the empty cache reports its loss.
    let push = store
        .participant_batch(&key('b'), &network(), "maple", later, 32, "")
        .unwrap()
        .unwrap();
    let held = cache
        .cache_participant_push(
            &network(),
            &key('b'),
            "maple",
            &key('a'),
            &push,
            |_| None,
            RATE,
            later,
        )
        .unwrap();
    assert_eq!(
        held,
        Positions {
            through: 0,
            participants: 0
        }
    );
    store.participant_pushed(&key('b'), &room, held).unwrap();
    assert_eq!(
        owed(&store, ""),
        None,
        "the room must arrive before its secret"
    );

    let push = store
        .participant_batch(&key('b'), &network(), "maple", later, 32, "")
        .unwrap()
        .unwrap();
    assert_eq!(push.batch.room, room);
    let held = cache
        .cache_participant_push(
            &network(),
            &key('b'),
            "maple",
            &key('a'),
            &push,
            |_| None,
            RATE,
            later,
        )
        .unwrap();
    assert_eq!(
        held,
        Positions {
            through: 2,
            participants: 2
        }
    );
    store.participant_pushed(&key('b'), &room, held).unwrap();
    assert_eq!(owed(&store, ""), Some((room.clone(), secret.clone())));
    cache
        .keep_secret(&network(), &key('a'), &room, &secret)
        .unwrap();
    store.secret_held(&key('b'), &room).unwrap();
    assert_eq!(cache.room_secret(&network(), &room), Ok(Some(secret)));
    assert_eq!(owed(&store, ""), None);
}

fn secret_answer_while_write_locked(room: &str, secret: &str, expected: Result<(), String>) {
    let (home_dir, copy_dir) = (
        Store::new("secret-lock-home"),
        Store::new("secret-lock-copy"),
    );
    let store = home(&home_dir);
    let mut cache = copy(&store, &copy_dir);
    cache
        .keep_secret(&network(), &key('a'), "garden", &key('1'))
        .unwrap();
    cache.conn.busy_timeout(std::time::Duration::ZERO).unwrap();
    let writer = copy_dir.open();
    writer.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert_eq!(
        cache.keep_secret(&network(), &key('a'), room, secret),
        expected,
        "the answer must not wait for or take the write lock"
    );
}

#[test]
fn an_absent_rooms_secret_never_waits_for_the_write_lock() {
    secret_answer_while_write_locked("absent", &key('1'), Err("no such room".into()));
}

#[test]
fn a_malformed_secret_never_waits_for_the_write_lock() {
    secret_answer_while_write_locked("garden", "malformed", Err(MESSAGE_INVALID.into()));
}

#[test]
fn the_same_secret_never_waits_for_the_write_lock() {
    secret_answer_while_write_locked("garden", &key('1'), Ok(()));
}

#[test]
fn a_different_secret_never_waits_for_the_write_lock() {
    secret_answer_while_write_locked("garden", &key('2'), Err(SECRET_DIFFERS.into()));
}

#[test]
fn forgetting_sent_secrets_owes_only_that_networks_held_rooms_again() {
    let fixture = Store::new("secret-forget");
    let mut store = home(&fixture);
    let other = key('f');
    store
        .create_room("meadow", "maple", "Meadow", NOW, &other)
        .unwrap();
    store
        .add_participant("meadow", &other, "maple", &key('a'), &key('b'))
        .unwrap();
    for room in ["garden", "meadow"] {
        holds(&mut store, room, 0, 2);
        store.secret_held(&key('b'), room).unwrap();
    }
    let secret = store.room_secret(&network(), "garden").unwrap();
    store.forget_sent_secrets(&network()).unwrap();
    assert!(
        owed(&store, "").is_some(),
        "the restarted network owes its held rooms' secrets again"
    );
    assert_eq!(
        owed(&store, "garden"),
        None,
        "an unheld room is still not owed"
    );
    assert_eq!(store.secret_owed(&key('b'), &other, "maple", ""), Ok(None));
    assert_eq!(
        store.owed_secrets(&other, "maple", &key('a')),
        Ok(Vec::new())
    );
    assert_eq!(store.room_secret(&network(), "garden").unwrap(), secret);
}

#[test]
fn held_secret_never_makes_a_homes_secret() {
    let fixture = Store::new("secret-held");
    let store = home(&fixture);
    assert_eq!(store.held_secret(&network(), "garden"), Ok(None));
    assert_eq!(
        store
            .conn
            .query_row("SELECT COUNT(*) FROM room_secrets", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    let secret = store.room_secret(&network(), "garden").unwrap();
    assert_eq!(store.held_secret(&network(), "garden").unwrap(), secret);
}

#[test]
fn last_number_counts_home_messages_and_empty_rooms() {
    let fixture = Store::new("last-number");
    let mut store = home(&fixture);
    assert_eq!(store.last_number("garden"), Ok(0));
    store
        .post(
            "garden",
            "maple",
            &Author::member("helper", "wren"),
            "hello",
            NOW,
        )
        .unwrap();
    assert_eq!(store.last_number("garden"), Ok(1));
}
