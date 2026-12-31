use super::*;
use crate::store::{
    participants::{ParticipantPush, Positions},
    rates::tests::{DAWN, DAY, NOW, apply, helper, home, key, message, network, post_as, push},
    tests::{RATE, Store},
};

/// Takes away secrets and sizes, as a store from before them.
pub(in crate::store) const BEFORE_SIZES: &str =
    "DROP TABLE room_acts; DROP TRIGGER room_theirs_immutable; ALTER TABLE rooms DROP COLUMN theirs; DROP TRIGGER room_share_immutable; ALTER TABLE rooms DROP COLUMN shared_with; ALTER TABLE held DROP COLUMN shared_with; ALTER TABLE outbox DROP COLUMN quote; DROP TABLE room_quotes; DROP TABLE room_checks; DROP TABLE room_stand_ins; DROP TABLE room_secrets; ALTER TABLE room_pushes DROP COLUMN secret;
    DROP TRIGGER message_added; DROP TRIGGER message_removed;
    DROP TRIGGER participant_added; DROP TRIGGER participant_removed;
    DROP TRIGGER room_added; DROP TRIGGER room_removed; DROP TRIGGER room_resized;
    DROP TABLE network_space; ALTER TABLE rooms DROP COLUMN size;";

fn size(store: &RoomStore, room: &str) -> i64 {
    store
        .conn
        .query_row("SELECT size FROM rooms WHERE id = ?1", [room], |row| {
            row.get(0)
        })
        .unwrap()
}
fn space(store: &RoomStore, network: &str) -> i64 {
    store
        .conn
        .query_row(
            "SELECT size FROM network_space WHERE network = ?1",
            [network],
            |row| row.get(0),
        )
        .unwrap()
}
/// Has `room` take all the space its network's rooms may, less `left`.
fn fill(store: &RoomStore, room: &str, left: i64) {
    store
        .conn
        .execute(
            "UPDATE rooms SET size = ?2 WHERE id = ?1",
            params![room, SPACE - left],
        )
        .unwrap();
}
fn receive(
    store: &mut RoomStore,
    network: &str,
    push: &ParticipantPush,
) -> Result<Positions, String> {
    store.cache_participant_push(
        network,
        &key('b'),
        "oak",
        &key('d'),
        push,
        |_| None,
        RATE,
        NOW,
    )
}
fn posts(from: u64, to: u64) -> Vec<Message> {
    (from..=to)
        .map(|seq| message(seq, MessageKind::Post, NOW, None))
        .collect()
}
fn full<T: std::fmt::Debug + PartialEq>(answer: Result<T, String>) {
    assert_eq!(answer, Err(ROOMS_FULL.to_owned()));
}

#[test]
fn a_room_is_as_big_as_what_it_holds() {
    let fixture = Store::new("space-size");
    let mut store = home(&fixture);
    let empty = 16_384 + 3 * 512;
    assert_eq!(size(&store, "garden"), empty);
    post_as(&mut store, "garden", 'b', 1, NOW, NOW).unwrap();
    assert_eq!(size(&store, "garden"), empty + 1_024);
    // `maple` and `wren` are nine bytes of the text.
    let wren = Author::member("helper", "wren");
    for (bytes, more) in [(503, 1_024), (504, 5_120), (4_096, 5_120)] {
        let before = size(&store, "garden");
        store
            .post("garden", "maple", &wren, &"x".repeat(bytes), NOW)
            .unwrap();
        assert_eq!(size(&store, "garden") - before, more, "{bytes}");
    }
    assert_eq!(size(&store, "orchard"), empty, "another room's are its own");
    assert_eq!(space(&store, &network()), size(&store, "garden") + empty);
    store
        .conn
        .execute(
            "DELETE FROM room_participants WHERE room = 'orchard' AND position = 2",
            [],
        )
        .unwrap();
    assert_eq!(size(&store, "orchard"), empty - 512);
}

#[test]
fn a_cached_room_shrinks_as_its_messages_age_out() {
    let fixture = Store::new("space-prune");
    let mut store = fixture.open();
    let mut messages = posts(1, 3);
    messages[0].sent_at = NOW - 29.0 * DAY;
    apply(&mut store, 'd', &push("garden", 'd', 0, messages));
    let before = size(&store, "garden");
    store.prune_cache(NOW + 2.0 * DAY).unwrap();
    assert_eq!(before - size(&store, "garden"), 1_024);
    store.prune_cache(NOW + 31.0 * DAY).unwrap();
    assert!(store.room("garden").unwrap().is_none());
    assert_eq!(space(&store, &network()), 0);
}

#[test]
fn a_store_from_before_the_cap_counts_what_it_holds() {
    let fixture = Store::new("space-upgrade");
    let mut store = home(&fixture);
    for id in 0..5 {
        post_as(&mut store, "garden", 'b', id, NOW, NOW).unwrap();
    }
    store
        .post("garden", "maple", &helper(), &"x".repeat(2_000), NOW)
        .unwrap();
    let before = [size(&store, "garden"), size(&store, "orchard")];
    let taken = space(&store, &network());
    store
        .conn
        .execute_batch(&format!(
            "{BEFORE_SIZES} DELETE FROM schema_version; INSERT INTO schema_version VALUES ({});",
            MIGRATIONS.len() - 10
        ))
        .unwrap();
    drop(store);
    let store = fixture.open();
    assert_eq!(schema_version(&store.conn), Ok(MIGRATIONS.len()));
    assert_eq!([size(&store, "garden"), size(&store, "orchard")], before);
    assert_eq!(space(&store, &network()), taken);
}

#[test]
fn a_receiver_stores_nothing_more_of_a_full_network() {
    let fixture = Store::new("space-receive");
    let mut store = fixture.open();
    let first = receive(&mut store, &network(), &push("garden", 'd', 0, posts(1, 2))).unwrap();
    assert_eq!(first.through, 2);
    fill(&store, "garden", 0);
    assert_eq!(store.network_full(&network()), Ok(true));
    full(receive(
        &mut store,
        &network(),
        &push("garden", 'd', 2, posts(3, 4)),
    ));
    full(receive(
        &mut store,
        &network(),
        &push("orchard", 'd', 0, vec![]),
    ));
    assert!(store.room("orchard").unwrap().is_none());
    // One held here under that id would answer the same: nobody learns which it is.
    store
        .create_room("desk", "birch", "Desk", NOW, "local")
        .unwrap();
    let desk = push("desk", 'd', 0, posts(1, 1));
    full(receive(&mut store, &network(), &desk));
    assert_eq!(store.since("garden", 0, 500).unwrap().len(), 2);
    // Another network has its own space.
    assert_eq!(store.network_full(&key('f')), Ok(false));
    receive(&mut store, &key('f'), &push("meadow", 'd', 0, posts(1, 1))).unwrap();
    // A push that changes nothing is still answered with what is held.
    let again = push("garden", 'd', 1, posts(2, 2));
    assert_eq!(receive(&mut store, &network(), &again).unwrap().through, 2);
    // With space again the room goes on where it stopped.
    fill(&store, "garden", 1);
    let held = receive(&mut store, &network(), &desk);
    assert_eq!(held, Err(super::super::cache::ROOM_HELD.into()));
    let next = push("garden", 'd', 2, posts(3, 4));
    assert_eq!(receive(&mut store, &network(), &next).unwrap().through, 4);
    assert_eq!(store.since("garden", 0, 500).unwrap().len(), 4);
}

#[test]
fn a_home_that_is_full_asks_its_participants_to_try_again() {
    let fixture = Store::new("space-home");
    let mut store = home(&fixture);
    let edit = |store: &mut RoomStore, id: u32, line: Option<&str>| {
        let key_of = "plan".to_owned();
        store.status_from_participant(
            "garden",
            &network(),
            "maple",
            &key('b'),
            &format!("{id:032x}"),
            "birch",
            &helper(),
            match line {
                Some(line) => StatusEdit::Set {
                    key: key_of,
                    line: line.into(),
                    expires_at: None,
                },
                None => StatusEdit::Clear { key: key_of },
            },
            NOW,
            &key('a'),
            RATE,
            false,
        )
    };
    post_as(&mut store, "garden", 'b', 1, NOW, NOW).unwrap();
    edit(&mut store, 1, Some("on it")).unwrap();
    // Any room of the network fills it.
    fill(&store, "orchard", 0);
    let blocker = Connection::open(fixture.path()).unwrap();
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    full(post_as(&mut store, "garden", 'b', 2, NOW, NOW));
    full(edit(&mut store, 2, Some("done")));
    full(edit(&mut store, 2, None));
    assert_eq!(
        post_as(&mut store, "garden", 'b', 1, NOW, NOW),
        Ok(1),
        "a retry is no new message"
    );
    assert_eq!(edit(&mut store, 1, Some("on it")), Ok(Some(2)));
    assert_eq!(store.since("garden", 0, 500).unwrap().len(), 2);
}

#[test]
fn a_personal_room_has_no_cap() {
    let fixture = Store::new("space-personal");
    let mut store = fixture.open();
    let mut push = push("garden", 'd', 0, posts(1, 1)).batch;
    store
        .cache_push(&network(), "oak", &key('d'), &push, NOW)
        .unwrap();
    fill(&store, "garden", 0);
    (push.after, push.from_start, push.messages) = (1, false, posts(2, 2));
    assert_eq!(
        store.cache_push(&network(), "oak", &key('d'), &push, NOW),
        Ok(2)
    );
}

#[test]
fn a_forgotten_network_gives_its_space_back() {
    let fixture = Store::new("space-forget");
    let mut store = home(&fixture);
    post_as(&mut store, "garden", 'b', 1, NOW, NOW).unwrap();
    fill(&store, "garden", 0);
    store.delete_network_rooms(&network()).unwrap();
    assert_eq!(store.network_full(&network()), Ok(false));
    assert_eq!(space(&store, &network()), 0);
}

/// Whatever a home sends, the file takes about what is counted, so the cap bounds the disk.
#[test]
fn what_is_counted_is_what_the_file_takes() {
    let long = |letter: &str| letter.repeat(NAME_MAX_CHARS);
    for (name, bytes) in [
        ("rooms", None),
        ("statuses", None),
        ("short", Some(1)),
        ("unspilt", Some(384)),
        ("spilling", Some(900)),
        ("middling", Some(1_500)),
        ("longest", Some(BODY_MAX_BYTES)),
    ] {
        let fixture = Store::new(&format!("space-file-{name}"));
        let store = fixture.open();
        let pages = |store: &RoomStore| -> i64 {
            store
                .conn
                .query_row(
                    "SELECT page_count * page_size FROM pragma_page_count, pragma_page_size",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        };
        let before = pages(&store);
        store
            .conn
            .execute_batch("BEGIN; CREATE TEMP TABLE n (n INTEGER PRIMARY KEY);
                WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < 3000) INSERT INTO n SELECT n FROM c;")
            .unwrap();
        if let Some(bytes) = bytes {
            // Ids, names and keys as long as they come, from many authors in no order.
            store.conn.execute(
                "INSERT INTO rooms (id, home, title, created, network) VALUES (?1, ?2, ?2, 0, ?3)",
                params![long("r"), long("h"), network()],
            ).unwrap();
            store.conn.execute(
                "INSERT INTO messages (room, seq, author_host, author_kind, author, body, sent_at, delivered_at, author_key)
                    SELECT ?1, n, ?2, 'helper', ?3, ?4, ?5 + n, ?5 + n, printf('%064x', (n * 7919) % 1000) FROM n",
                params![long("r"), long("b"), long("w"), "x".repeat(bytes), DAWN],
            ).unwrap();
            store.conn.execute(
                "INSERT INTO remote_posts SELECT author_key, printf('%032x', seq), room, seq, sent_at FROM messages",
                [],
            ).unwrap();
        } else {
            // With `statuses`, every room holds all the status a room may.
            let rooms = if name == "statuses" { 150 } else { 3_000 };
            store.conn.execute(
                "INSERT INTO rooms (id, home, title, created, network) SELECT printf('%064d', n), ?1, ?2, 0, ?3 FROM n WHERE n <= ?4",
                params![long("h"), "\u{10348}".repeat(120), network(), rooms],
            ).unwrap();
            store.conn.execute(
                "INSERT INTO room_participants (room, key, position) SELECT printf('%064d', 1 + n % 100), printf('%064x', n), n FROM n",
                [],
            ).unwrap();
            store.conn.execute(
                "INSERT INTO room_status (room, key, line, set_by_kind, set_by, set_at)
                    SELECT printf('%064d', 1 + n % 150), printf('%040d', n), ?1, 'helper', ?2, 0 FROM n",
                params!["x".repeat(100), long("\u{10348}")],
            ).unwrap();
            store
                .conn
                .execute(
                    "INSERT INTO room_pushes (member, room, through, participants) SELECT key, room, 0, 0 FROM room_participants",
                    [],
                )
                .unwrap();
        }
        store.conn.execute_batch("COMMIT").unwrap();
        let counted: i64 = store
            .conn
            .query_row("SELECT SUM(size) FROM rooms", [], |row| row.get(0))
            .unwrap();
        let taken = pages(&store) - before;
        assert!(
            taken <= counted + counted / 5,
            "{name}: {taken} taken, {counted} counted"
        );
    }
}
