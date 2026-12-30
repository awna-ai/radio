use super::*;
use crate::store::tests::{RATE, Store};

const NOW: f64 = 4_000_000.0;
fn key(letter: char) -> String {
    letter.to_string().repeat(64)
}
fn network() -> String {
    key('e')
}
fn home(fixture: &Store) -> RoomStore {
    let mut store = fixture.open();
    store
        .create_room("garden", "maple", "Garden", NOW, &network())
        .unwrap();
    store
        .add_participant("garden", &network(), "maple", &key('a'), &key('b'))
        .unwrap();
    store
        .post(
            "garden",
            "maple",
            &Author::member("helper", "wren"),
            "hello",
            NOW,
        )
        .unwrap();
    store
}
fn holds(store: &mut RoomStore, member: &str, through: u64) {
    store
        .participant_pushed(
            member,
            "garden",
            Positions {
                through,
                participants: 2,
            },
        )
        .unwrap();
}
#[test]
fn a_store_from_before_stand_ins_keeps_its_messages_and_owes_only_new_stand_ins() {
    let fixture = Store::new("stand-in-upgrade");
    let mut store = home(&fixture);
    holds(&mut store, &key('b'), 1);
    let messages = store.tail("garden", 10).unwrap();
    store
        .conn
        .execute_batch(&format!(
            "DROP TABLE room_acts; DROP TRIGGER room_theirs_immutable; ALTER TABLE rooms DROP COLUMN theirs; DROP TRIGGER room_share_immutable; ALTER TABLE rooms DROP COLUMN shared_with; ALTER TABLE held DROP COLUMN shared_with; ALTER TABLE outbox DROP COLUMN quote; DROP TABLE room_quotes; DROP TABLE room_checks; DROP TABLE room_stand_ins; UPDATE schema_version SET version = {};",
            MIGRATIONS.len() - 8
        ))
        .unwrap();
    drop(store);
    let mut store = fixture.open();
    assert_eq!(schema_version(store.conn()), Ok(MIGRATIONS.len()));
    assert!(store.room("garden").unwrap().is_some());
    assert_eq!(store.tail("garden", 10), Ok(messages));
    assert_eq!(
        store
            .conn
            .query_row("SELECT COUNT(*) FROM room_stand_ins", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        store.stand_ins(&network(), "maple", None, 128),
        Ok(Vec::new())
    );
    assert_eq!(store.stand_in_members("garden", 1), Ok(Vec::new()));
    store.stand_ins_sending(&key('b'), "garden", &[1]).unwrap();
    assert_eq!(
        store.stand_ins(&network(), "maple", None, 128),
        Ok(vec![("garden".into(), 1)])
    );
    assert_eq!(store.stand_in_members("garden", 1), Ok(vec![key('b')]));
}

#[test]
fn a_stand_in_is_owed_only_once_the_participant_has_its_number() {
    let fixture = Store::new("stand-in-owed");
    let mut store = home(&fixture);
    store
        .stand_ins_sending(&key('b'), "garden", &[1, 1])
        .unwrap();
    holds(&mut store, &key('b'), 0);
    assert_eq!(
        store.stand_ins(&network(), "maple", None, 128),
        Ok(Vec::new())
    );
    holds(&mut store, &key('b'), 1);
    assert_eq!(
        store.stand_ins(&network(), "maple", None, 128),
        Ok(vec![("garden".into(), 1)])
    );
    assert_eq!(store.stand_in_members("garden", 1), Ok(vec![key('b')]));
}

#[test]
fn the_lifted_message_uses_the_push_author_and_person_mapping() {
    let fixture = Store::new("stand-in-author");
    let mut store = home(&fixture);
    store
        .post("garden", "maple", &Author::human("maple"), "from home", NOW)
        .unwrap();
    store.stand_ins_sending(&key('b'), "garden", &[2]).unwrap();
    holds(&mut store, &key('b'), 2);
    let message = store
        .lifted_message(&key('b'), &network(), "maple", "garden", 2)
        .unwrap();
    assert!(message.is_some(), "the held stand-in is owed its message");
    let message = message.unwrap();
    assert_eq!(message.author_host, key('a'));
    assert_eq!(message.author, Author::member(PERSON, PERSON));
    assert_eq!(message.body, "from home");
    store
        .conn
        .execute(
            "UPDATE messages SET author_key = ?1 WHERE seq = 1",
            [key('b')],
        )
        .unwrap();
    store.stand_ins_sending(&key('b'), "garden", &[1]).unwrap();
    let message = store
        .lifted_message(&key('b'), &network(), "maple", "garden", 1)
        .unwrap()
        .unwrap();
    assert_eq!(message.author_host, key('b'));
    assert_eq!(message.author, Author::member("helper", "wren"));
}

fn is_stand_in(message: &Message) -> bool {
    message.author == Author::member("hidden", "Hidden")
        && message.body == "A moderator hid this message."
}
fn copy(fixture: &Store, store: &RoomStore) -> RoomStore {
    let mut cache = fixture.open();
    let mut push = store
        .participant_batch(&key('b'), &network(), "maple", NOW, 32, "")
        .unwrap()
        .unwrap();
    for message in &mut push.batch.messages {
        message.author = Author::member("hidden", "Hidden");
        message.body = "A moderator hid this message.".into();
    }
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
fn replace(store: &mut RoomStore, author: &Author, body: &str) -> Result<(), String> {
    store.replace_stand_in(
        &network(),
        &key('a'),
        "garden",
        1,
        author,
        body,
        is_stand_in,
        RATE,
        NOW,
    )
}
#[test]
fn replacement_changes_only_the_author_and_body() {
    let (home_dir, copy_dir) = (Store::new("stand-in-home"), Store::new("stand-in-copy"));
    let store = home(&home_dir);
    store.conn.execute("UPDATE messages SET kind = 'status_set', author_host = 'birch', author_key = ?1, sent_at = ?2, delivered_at = ?3", params![key('b'), NOW - 3.0, NOW - 1.0]).unwrap();
    let mut cache = copy(&copy_dir, &store);
    let mut expected = cache.tail("garden", 10).unwrap().remove(0);
    expected.author = Author::member("helper", "wren");
    expected.body = "original text".into();
    let author_key: String = cache
        .conn
        .query_row("SELECT author_key FROM messages", [], |row| row.get(0))
        .unwrap();
    replace(&mut cache, &expected.author, &expected.body).unwrap();
    assert_eq!(cache.tail("garden", 10), Ok(vec![expected]));
    assert_eq!(
        cache
            .conn
            .query_row("SELECT author_key FROM messages", [], |row| row
                .get::<_, String>(0))
            .unwrap(),
        author_key
    );
}

#[test]
fn a_replaced_stand_in_is_not_owed_again() {
    let fixture = Store::new("stand-in-done");
    let mut store = home(&fixture);
    store.stand_ins_sending(&key('b'), "garden", &[1]).unwrap();
    holds(&mut store, &key('b'), 1);
    store.stand_in_replaced(&key('b'), "garden", 1).unwrap();
    assert_eq!(store.stand_in_members("garden", 1), Ok(Vec::new()));
    assert_eq!(
        store.lifted_message(&key('b'), &network(), "maple", "garden", 1),
        Ok(None)
    );
}

#[test]
fn removed_participants_are_owed_nothing_until_invited_back() {
    let fixture = Store::new("stand-in-removed");
    let mut store = home(&fixture);
    store.stand_ins_sending(&key('b'), "garden", &[1]).unwrap();
    holds(&mut store, &key('b'), 1);
    store
        .remove_participant("garden", &network(), "maple", &key('a'), &key('b'))
        .unwrap();
    assert_eq!(store.stand_in_members("garden", 1), Ok(Vec::new()));
    assert_eq!(
        store.stand_ins(&network(), "maple", None, 128),
        Ok(Vec::new())
    );
    assert_eq!(
        store.lifted_message(&key('b'), &network(), "maple", "garden", 1),
        Ok(None)
    );
    store
        .add_participant("garden", &network(), "maple", &key('a'), &key('b'))
        .unwrap();
    assert_eq!(store.stand_in_members("garden", 1), Ok(vec![key('b')]));
}

#[test]
fn stand_ins_are_scoped_to_the_network_and_to_rooms_homed_here() {
    let fixture = Store::new("stand-in-scope");
    let mut store = home(&fixture);
    store.stand_ins_sending(&key('b'), "garden", &[1]).unwrap();
    holds(&mut store, &key('b'), 1);
    assert_eq!(
        store.stand_ins(&key('f'), "maple", None, 128),
        Ok(Vec::new())
    );
    assert_eq!(
        store.stand_ins(&network(), "birch", None, 128),
        Ok(Vec::new())
    );
    assert_eq!(
        store.lifted_message(&key('b'), &key('f'), "maple", "garden", 1),
        Ok(None)
    );
    assert_eq!(
        store.lifted_message(&key('b'), &network(), "birch", "garden", 1),
        Ok(None)
    );
    store.conn.execute("INSERT INTO room_cache (room, home_key, through, cached_at) VALUES ('garden', ?1, 1, ?2)", params![key('a'), NOW]).unwrap();
    assert_eq!(
        store.stand_ins(&network(), "maple", None, 128),
        Ok(Vec::new())
    );
    assert_eq!(
        store.lifted_message(&key('b'), &network(), "maple", "garden", 1),
        Ok(None)
    );
}

#[test]
fn stand_ins_page_distinct_pairs_in_room_and_number_order() {
    let fixture = Store::new("stand-in-pages");
    let mut store = home(&fixture);
    store
        .post(
            "garden",
            "maple",
            &Author::member("helper", "wren"),
            "second",
            NOW,
        )
        .unwrap();
    store
        .add_participant("garden", &network(), "maple", &key('a'), &key('c'))
        .unwrap();
    for member in [key('b'), key('c')] {
        store.stand_ins_sending(&member, "garden", &[2, 1]).unwrap();
        holds(&mut store, &member, 2);
    }
    store
        .create_room("maple", "maple", "Maple", NOW, &network())
        .unwrap();
    store
        .add_participant("maple", &network(), "maple", &key('a'), &key('b'))
        .unwrap();
    store
        .post(
            "maple",
            "maple",
            &Author::member("helper", "wren"),
            "last",
            NOW,
        )
        .unwrap();
    store.stand_ins_sending(&key('b'), "maple", &[1]).unwrap();
    store
        .participant_pushed(
            &key('b'),
            "maple",
            Positions {
                through: 1,
                participants: 2,
            },
        )
        .unwrap();
    assert_eq!(
        store.stand_ins(&network(), "maple", None, 2),
        Ok(vec![("garden".into(), 1), ("garden".into(), 2)])
    );
    assert_eq!(
        store.stand_ins(&network(), "maple", Some(("garden", 2)), 2),
        Ok(vec![("maple".into(), 1)])
    );
    assert_eq!(
        store.stand_ins(&network(), "maple", Some(("maple", 1)), 2),
        Ok(Vec::new())
    );
    assert_eq!(
        store.stand_ins(&network(), "maple", None, 0),
        Ok(Vec::new())
    );
}

#[test]
fn stand_in_rows_leave_with_the_message_or_the_room() {
    let fixture = Store::new("stand-in-cascade");
    let mut store = home(&fixture);
    store
        .post(
            "garden",
            "maple",
            &Author::member("helper", "wren"),
            "second",
            NOW,
        )
        .unwrap();
    store
        .stand_ins_sending(&key('b'), "garden", &[1, 2])
        .unwrap();
    store
        .conn
        .execute("DELETE FROM messages WHERE room = 'garden' AND seq = 1", [])
        .unwrap();
    let count = || {
        store
            .conn
            .query_row("SELECT COUNT(*) FROM room_stand_ins", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
    };
    assert_eq!(count(), 1);
    store
        .conn
        .execute("DELETE FROM rooms WHERE id = 'garden'", [])
        .unwrap();
    assert_eq!(count(), 0);
}

#[test]
fn a_different_home_or_network_and_an_absent_number_leave_no_trace_or_lock() {
    let (home_dir, copy_dir) = (
        Store::new("stand-in-other-home"),
        Store::new("stand-in-other-copy"),
    );
    let store = home(&home_dir);
    let mut cache = copy(&copy_dir, &store);
    let before = cache.tail("garden", 10).unwrap();
    cache.conn.busy_timeout(std::time::Duration::ZERO).unwrap();
    let writer = copy_dir.open();
    writer.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    for (network, home_key, room, seq) in [
        (network(), key('c'), "garden", 1),
        (key('f'), key('a'), "garden", 1),
        (network(), key('a'), "garden", 2),
        (network(), key('a'), "absent", 1),
    ] {
        assert_eq!(
            cache.replace_stand_in(
                &network,
                &home_key,
                room,
                seq,
                &Author::member("helper", "wren"),
                "original text",
                is_stand_in,
                RATE,
                NOW
            ),
            Ok(())
        );
    }
    assert_eq!(cache.tail("garden", 10), Ok(before));
}

#[test]
fn an_unstored_unsigned_number_cannot_replace_the_largest_stored_number() {
    let (home_dir, copy_dir) = (
        Store::new("stand-in-large-home"),
        Store::new("stand-in-large-copy"),
    );
    let store = home(&home_dir);
    let mut cache = copy(&copy_dir, &store);
    cache
        .conn
        .execute("UPDATE messages SET seq = ?1", [i64::MAX])
        .unwrap();
    let before = cache.tail("garden", 10).unwrap();
    assert_eq!(
        cache.replace_stand_in(
            &network(),
            &key('a'),
            "garden",
            u64::MAX,
            &Author::member("helper", "wren"),
            "original text",
            is_stand_in,
            RATE,
            NOW
        ),
        Ok(())
    );
    assert_eq!(cache.tail("garden", 10), Ok(before));
}

#[test]
fn a_real_message_refuses_changes_and_accepts_its_identical_retry_without_a_lock() {
    let (home_dir, copy_dir) = (
        Store::new("stand-in-real-home"),
        Store::new("stand-in-real-copy"),
    );
    let store = home(&home_dir);
    let mut cache = copy(&copy_dir, &store);
    let author = Author::member("helper", "wren");
    replace(&mut cache, &author, "original text").unwrap();
    let before = cache.tail("garden", 10).unwrap();
    cache.conn.busy_timeout(std::time::Duration::ZERO).unwrap();
    let writer = copy_dir.open();
    writer.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert_eq!(replace(&mut cache, &author, "original text"), Ok(()));
    assert_eq!(
        replace(&mut cache, &author, "different text"),
        Err(MESSAGE_INVALID.into())
    );
    assert_eq!(
        replace(
            &mut cache,
            &Author::member("helper", "birch"),
            "original text"
        ),
        Err(MESSAGE_INVALID.into())
    );
    assert_eq!(cache.tail("garden", 10), Ok(before));
}

#[test]
fn replacement_refuses_a_human_and_cleans_the_author_and_body() {
    let (home_dir, copy_dir) = (
        Store::new("stand-in-clean-home"),
        Store::new("stand-in-clean-copy"),
    );
    let store = home(&home_dir);
    let mut cache = copy(&copy_dir, &store);
    let before = cache.tail("garden", 10).unwrap();
    assert_eq!(
        replace(&mut cache, &Author::human("wren"), "original text"),
        Err(MESSAGE_INVALID.into())
    );
    assert_eq!(cache.tail("garden", 10), Ok(before));
    let author = Author::member("helper", " wren ");
    assert_eq!(replace(&mut cache, &author, "original\u{200b}text"), Ok(()));
    let message = cache.tail("garden", 10).unwrap().remove(0);
    assert_eq!(message.author, Author::member("helper", "wren"));
    assert_eq!(message.body, "original text");
}

#[test]
fn a_full_network_refuses_replacement_without_changing_the_stand_in() {
    let (home_dir, copy_dir) = (
        Store::new("stand-in-full-home"),
        Store::new("stand-in-full-copy"),
    );
    let store = home(&home_dir);
    let mut cache = copy(&copy_dir, &store);
    let before = cache.tail("garden", 10).unwrap();
    cache
        .conn
        .execute("UPDATE rooms SET size = ?1", [1_i64 << 30])
        .unwrap();
    cache.conn.busy_timeout(std::time::Duration::ZERO).unwrap();
    let writer = copy_dir.open();
    writer.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert_eq!(
        replace(
            &mut cache,
            &Author::member("helper", "wren"),
            "original text"
        ),
        Err(ROOMS_FULL.into())
    );
    assert_eq!(cache.tail("garden", 10), Ok(before));
}

#[test]
fn replacement_counts_the_new_body_against_the_authors_daily_text_cap() {
    let (home_dir, copy_dir) = (
        Store::new("stand-in-text-home"),
        Store::new("stand-in-text-copy"),
    );
    let store = home(&home_dir);
    let mut cache = copy(&copy_dir, &store);
    let before = cache.since("garden", 0, 1).unwrap();
    let tx = cache.conn.transaction().unwrap();
    for seq in 2..=257 {
        let text = "a".repeat(if seq == 257 { 4086 } else { 4096 });
        tx.execute("INSERT INTO messages (room, seq, kind, author_host, author_kind, author, body, sent_at, author_key) VALUES ('garden', ?1, 'post', 'maple', 'helper', 'wren', ?2, ?3, ?4)", params![seq, text, NOW, key('a')]).unwrap();
    }
    tx.commit().unwrap();
    let rate = Rate {
        minute: 3000,
        day: 3000,
    };
    let author = Author::member("helper", "wren");
    assert_eq!(
        cache.replace_stand_in(
            &network(),
            &key('a'),
            "garden",
            1,
            &author,
            "12345678901",
            is_stand_in,
            rate,
            NOW
        ),
        Ok(())
    );
    assert_eq!(cache.since("garden", 0, 1).unwrap(), before);
    assert_eq!(
        cache.replace_stand_in(
            &network(),
            &key('a'),
            "garden",
            1,
            &author,
            "1234567890",
            is_stand_in,
            rate,
            NOW
        ),
        Ok(())
    );
    assert_eq!(cache.since("garden", 0, 1).unwrap()[0].body, "1234567890");
}

#[test]
fn replacement_and_a_push_leave_the_same_room_and_network_size() {
    let (home_dir, copy_dir, pushed_dir) = (
        Store::new("stand-in-size-home"),
        Store::new("stand-in-size-copy"),
        Store::new("stand-in-size-push"),
    );
    let store = home(&home_dir);
    let body = "a".repeat(3000);
    store
        .conn
        .execute("UPDATE messages SET body = ?1", [&body])
        .unwrap();
    let mut cache = copy(&copy_dir, &store);
    let mut pushed = pushed_dir.open();
    let push = store
        .participant_batch(&key('b'), &network(), "maple", NOW, 32, "")
        .unwrap()
        .unwrap();
    pushed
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
    replace(&mut cache, &Author::member("helper", "wren"), &body).unwrap();
    for sql in [
        "SELECT size FROM rooms WHERE id = 'garden'",
        "SELECT size FROM network_space",
    ] {
        let size = |store: &RoomStore| {
            store
                .conn
                .query_row(sql, [], |row| row.get::<_, i64>(0))
                .unwrap()
        };
        assert_eq!(size(&cache), size(&pushed));
    }
}

#[test]
fn no_stand_ins_need_no_write_lock() {
    let fixture = Store::new("stand-in-empty");
    let mut store = home(&fixture);
    store.conn.busy_timeout(std::time::Duration::ZERO).unwrap();
    let writer = fixture.open();
    writer.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert_eq!(store.stand_ins_sending(&key('b'), "garden", &[]), Ok(()));
}

#[test]
fn stand_in_pages_search_each_homed_rooms_key_instead_of_scanning_stand_ins() {
    let fixture = Store::new("stand-in-plan");
    let store = home(&fixture);
    let plan: Vec<String> = store
        .conn
        .prepare(&format!("EXPLAIN QUERY PLAN {}", stand_ins_query()))
        .unwrap()
        .raw_query()
        .mapped(|row| row.get(3))
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(
        plan.iter()
            .any(|step| step.starts_with("SEARCH i ") && step.contains("(room=?")),
        "{plan:?}"
    );
    assert!(
        !plan.iter().any(|step| step.starts_with("SCAN i")),
        "{plan:?}"
    );
}
