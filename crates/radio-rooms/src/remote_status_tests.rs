use super::*;
use crate::store::space::tests::BEFORE_SIZES;
use crate::store::tests::{RATE, Store};

const NOW: f64 = 4_000_000.0;
fn network() -> String {
    "a".repeat(64)
}
fn sender() -> String {
    "b".repeat(64)
}
fn id(n: usize) -> String {
    format!("{n:032x}")
}
fn member() -> Author {
    Author::member("helper", "member")
}
fn set(key: &str, line: &str) -> StatusEdit {
    StatusEdit::Set {
        key: key.into(),
        line: line.into(),
        expires_at: None,
    }
}
fn clear(key: &str) -> StatusEdit {
    StatusEdit::Clear { key: key.into() }
}
fn apply(
    store: &mut RoomStore,
    n: usize,
    by: &Author,
    edit: StatusEdit,
) -> Result<Option<u64>, String> {
    store.status_from_member(
        "room",
        &network(),
        "home",
        &sender(),
        &id(n),
        "member-computer",
        by,
        edit,
        NOW,
    )
}
fn room(store: &mut RoomStore) {
    store
        .create_room("room", "home", "Room", NOW, &network())
        .unwrap();
}

#[test]
fn member_status_edits_enforce_ownership_and_remember_numbered_and_empty_retries() {
    let fixture = Store::new("member-status");
    let mut store = fixture.open();
    room(&mut store);
    assert_eq!(
        apply(&mut store, 1, &member(), set("work", "Ready\nnow\0")),
        Ok(Some(1)),
        "a member's status set must be numbered"
    );
    let status = store.status("room", NOW).unwrap();
    assert_eq!(status[0].line, "Ready now");
    assert_eq!(status[0].set_by, member());
    let messages = store.tail("room", 10).unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].author_host, "member-computer");
    assert_eq!(messages[0].kind, MessageKind::StatusSet);
    let other = Author::member("helper", "other-member");
    for edit in [set("work", "Changed"), clear("work")] {
        assert_eq!(apply(&mut store, 2, &other, edit), Err(OWNED.into()));
        assert_eq!(store.tail("room", 10).unwrap().len(), 1);
    }
    assert_eq!(
        store.require_status_owner("room", "work", &other, None, NOW),
        Err(OWNED.into())
    );
    assert_eq!(
        apply(&mut store, 1, &other, clear("work")),
        Ok(Some(1)),
        "a retry must return its first answer before ownership checks"
    );
    assert_eq!(store.tail("room", 10).unwrap().len(), 1);
    assert_eq!(
        apply(
            &mut store,
            2,
            &Author::human("member"),
            set("work", "Changed")
        ),
        Ok(Some(2))
    );
    assert_eq!(
        apply(&mut store, 3, &Author::human("member"), clear("work")),
        Ok(Some(3))
    );
    assert_eq!(apply(&mut store, 4, &member(), clear("absent")), Ok(None));
    assert_eq!(
        apply(&mut store, 4, &other, set("absent", "Never set")),
        Ok(None)
    );
    assert!(store.status("room", NOW).unwrap().is_empty());
    assert_eq!(store.tail("room", 10).unwrap().len(), 3);
    store
        .create_room("other-room", "home", "Room", NOW, &network())
        .unwrap();
    assert_eq!(
        store.status_from_member(
            "other-room",
            &network(),
            "home",
            &sender(),
            &id(4),
            "member-computer",
            &member(),
            clear("absent"),
            NOW
        ),
        Err(POST_REUSED.into())
    );
}

#[test]
fn member_status_edits_require_the_home_and_share_local_caps() {
    let fixture = Store::new("member-status-bounds");
    let mut store = fixture.open();
    room(&mut store);
    store
        .create_room("local-room", "home", "Room", NOW, "local")
        .unwrap();
    store
        .create_room("elsewhere", "other-home", "Room", NOW, &network())
        .unwrap();
    for (room, network) in [
        ("local-room", "local".into()),
        ("elsewhere", network()),
        ("room", "c".repeat(64)),
        ("missing", network()),
    ] {
        assert_eq!(
            store.status_from_member(
                room,
                &network,
                "home",
                &sender(),
                &id(1),
                "member-computer",
                &member(),
                set("work", "Ready"),
                NOW
            ),
            Err("no such room".into())
        );
    }
    assert!(store.tail("room", 100).unwrap().is_empty());
    for n in 0..STATUS_MAX_KEYS {
        assert_eq!(
            apply(
                &mut store,
                n + 1,
                &member(),
                set(&format!("key{n}"), "Ready")
            ),
            Ok(Some((n + 1) as u64))
        );
    }
    assert_eq!(
        apply(&mut store, 100, &member(), set("overflow", "Ready")),
        Err("the room has too much status".into())
    );
    assert_eq!(store.status("room", NOW).unwrap().len(), STATUS_MAX_KEYS);
    store
        .create_room("bytes", "home", "Room", NOW, &network())
        .unwrap();
    for n in 0..10 {
        store
            .set_status(
                "bytes",
                &format!("key{n}"),
                &"a".repeat(200),
                "home",
                &member(),
                None,
                NOW,
            )
            .unwrap();
    }
    assert_eq!(
        store.status_from_member(
            "bytes",
            &network(),
            "home",
            &sender(),
            &id(101),
            "member-computer",
            &member(),
            set("overflow", &"a".repeat(49)),
            NOW
        ),
        Err("the room has too much status".into())
    );
    assert_eq!(store.tail("bytes", 100).unwrap().len(), 10);
}

#[test]
fn member_status_retry_records_expire_after_forty_eight_hours() {
    let fixture = Store::new("member-status-expiry");
    let mut store = fixture.open();
    room(&mut store);
    assert_eq!(
        apply(&mut store, 1, &member(), clear("absent")),
        Ok(None),
        "an empty clear must remember its answer"
    );
    assert_eq!(
        store.status_from_member(
            "room",
            &network(),
            "home",
            &sender(),
            &id(2),
            "member-computer",
            &member(),
            clear("absent"),
            NOW + 48.0 * 3600.0 + 1.0
        ),
        Ok(None)
    );
    let ids: Vec<String> = store
        .conn
        .prepare_cached("SELECT id FROM remote_edits ORDER BY id")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(ids, [id(2)]);
}

#[test]
fn the_owner_check_ignores_an_expired_line() {
    let fixture = Store::new("member-status-owner-expiry");
    let mut store = fixture.open();
    room(&mut store);
    let other = Author::member("helper", "other-member");
    store
        .set_status(
            "room",
            "work",
            "Ready",
            "home",
            &member(),
            Some(NOW + 60.0),
            NOW,
        )
        .unwrap();
    assert_eq!(
        store.require_status_owner("room", "work", &other, None, NOW + 59.0),
        Err(OWNED.into()),
        "a live line belongs to its owner"
    );
    assert_eq!(
        store.require_status_owner("room", "work", &other, None, NOW + 60.0),
        Ok(()),
        "an expired line is no one's"
    );
    assert_eq!(
        store.require_status_owner("room", "work", &member(), None, NOW),
        Ok(())
    );
    assert_eq!(
        store.require_status_owner("room", "work", &Author::human("member"), None, NOW),
        Ok(())
    );
}

/// Applies an edit sent by the participant `from`, whose computer is called `birch`.
fn from_participant(
    store: &mut RoomStore,
    from: char,
    n: usize,
    by: &Author,
    edit: StatusEdit,
) -> Result<Option<u64>, String> {
    store.status_from_participant(
        "room",
        &network(),
        "home",
        &from.to_string().repeat(64),
        &id(n),
        "birch",
        by,
        edit,
        NOW,
        &"f".repeat(64),
        RATE,
        false,
    )
}

#[test]
fn a_participants_line_belongs_to_its_computer_as_well_as_its_member() {
    let fixture = Store::new("participant-status");
    let mut store = fixture.open();
    room(&mut store);
    for key in ['b', 'c'] {
        store
            .add_participant(
                "room",
                &network(),
                "home",
                &"f".repeat(64),
                &key.to_string().repeat(64),
            )
            .unwrap();
    }
    let person = Author::member(PERSON, "wren");
    assert_eq!(
        from_participant(&mut store, 'b', 1, &member(), set("work", "Digging")),
        Ok(Some(1))
    );
    assert_eq!(
        from_participant(&mut store, 'b', 1, &member(), set("work", "Digging")),
        Ok(Some(1)),
        "a retry answers the first answer"
    );
    // Another computer's member of the same kind and name, its person, and a member here.
    for (from, by) in [('c', &member()), ('c', &person)] {
        for edit in [set("work", "Mine now"), clear("work")] {
            assert_eq!(
                from_participant(&mut store, from, 2, by, edit),
                Err(OWNED.into()),
                "{by:?}"
            );
        }
    }
    let local = |store: &mut RoomStore, by: &Author, line: &str| {
        store.set_status_visible("room", "work", line, "home", by, None, NOW, true)
    };
    assert_eq!(
        local(&mut store, &member(), "Mine now"),
        Err(OWNED.into()),
        "a member here is not the participant's of the same name"
    );
    assert_eq!(
        from_participant(&mut store, 'b', 3, &person, set("work", "Resting")),
        Ok(Some(2)),
        "the person there changes any line their computer set"
    );
    assert_eq!(
        from_participant(&mut store, 'b', 4, &member(), clear("work")),
        Err(OWNED.into()),
        "which is then the person's"
    );
    assert_eq!(
        local(&mut store, &Author::human("ada"), "Done"),
        Ok(3),
        "the person here changes any line"
    );
    assert_eq!(
        from_participant(&mut store, 'b', 5, &person, clear("work")),
        Err(OWNED.into()),
        "a line set here is nobody else's"
    );
    assert_eq!(
        local(&mut store, &person, "Mine now"),
        Err(OWNED.into()),
        "a member here of the kind another computer's person goes by is a member"
    );
    assert_eq!(
        from_participant(&mut store, 'b', 6, &member(), set("shed", "Open")),
        Ok(Some(4))
    );
    assert_eq!(
        from_participant(&mut store, 'b', 7, &person, clear("shed")),
        Ok(Some(5))
    );
    let there = || Some("b".repeat(64));
    let authors: Vec<Option<String>> = store
        .conn
        .prepare("SELECT author_key FROM messages WHERE room = 'room' ORDER BY seq")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        authors,
        [there(), there(), None, there(), there()],
        "each event names the computer it came from"
    );
}

#[test]
fn lines_are_left_out_by_the_key_that_set_them() {
    let fixture = Store::new("status-without");
    let mut store = fixture.open();
    room(&mut store);
    let [home, theirs, others] = ['f', 'b', 'c'].map(|key| key.to_string().repeat(64));
    for key in [&theirs, &others] {
        store
            .add_participant("room", &network(), "home", &home, key)
            .unwrap();
    }
    // One member's name on three computers: only the key tells the lines apart.
    from_participant(&mut store, 'b', 1, &member(), set("birch", "Ready")).unwrap();
    from_participant(&mut store, 'c', 2, &member(), set("cedar", "Ready")).unwrap();
    store
        .set_status("room", "home", "Ready", "home", &member(), None, NOW)
        .unwrap();
    let mut lines = store.status("room", NOW).unwrap();
    let read_at_home = lines.clone();
    // A copy whose home says a line another computer's message set is somebody else's.
    let said = |key: &str| StatusLine {
        set_by_key: Some(key.into()),
        ..lines[0].clone()
    };
    let (told, lied) = (said(&theirs), said(&"c".repeat(64)));
    let left_of = |store: &RoomStore, line: &StatusLine, key: &String| {
        store
            .status_lines_without("room", vec![line.clone()], std::slice::from_ref(key))
            .unwrap()
            .len()
    };
    let left = |store: &RoomStore, lines: &[StatusLine], keys: &[&String]| -> Vec<String> {
        let keys: Vec<_> = keys.iter().map(|key| (*key).clone()).collect();
        store
            .status_lines_without("room", lines.to_vec(), &keys)
            .unwrap()
            .into_iter()
            .map(|line| line.key)
            .collect()
    };
    for cached in [false, true] {
        if cached {
            store
                .conn
                .execute(
                    "INSERT INTO room_cache (room, home_key, through, cached_at) VALUES ('room', ?1, 3, ?2)",
                    params![home, NOW],
                )
                .unwrap();
            // As a home on an older Radio sends them.
            for line in &mut lines {
                line.set_by_key = None;
            }
            assert_eq!(left_of(&store, &told, &theirs), 0);
            assert_eq!(left_of(&store, &told, &home), 1);
            assert_eq!(left_of(&store, &lied, &theirs), 0, "its message is theirs");
            assert_eq!(left_of(&store, &lied, &"c".repeat(64)), 0, "its key is c's");
        }
        assert_eq!(
            left(&store, &lines, &[]),
            ["birch", "cedar", "home"],
            "{cached}"
        );
        assert_eq!(
            left(&store, &lines, &[&theirs]),
            ["cedar", "home"],
            "{cached}"
        );
        assert_eq!(
            left(&store, &lines, &[&home]),
            ["birch", "cedar"],
            "{cached}"
        );
        assert_eq!(
            left(&store, &lines, &[&theirs, &home]),
            ["cedar"],
            "{cached}"
        );
    }
    // The home set the line birch did, in the same words: another day it says nothing about this
    // one, and in the same moment nobody can tell the two apart, so birch's still counts.
    let again = |seq: i64, at: f64| {
        store
            .conn
            .execute(
                "INSERT INTO messages (room, seq, kind, author_host, author_kind, author, body, sent_at, delivered_at)
                VALUES ('room', ?1, 'status_set', 'home', 'helper', 'member', 'birch: Ready', ?2, ?2)",
                params![seq, at],
            )
            .unwrap();
    };
    again(4, NOW + 1.0);
    assert_eq!(left(&store, &lines, &[&home]), ["birch", "cedar"]);
    again(5, NOW);
    assert_eq!(left(&store, &lines, &[&home]), ["cedar"]);
    assert_eq!(left(&store, &lines, &[&theirs]), ["cedar", "home"]);
    // The copy lost the message that set a line, so nothing says whose it was.
    store
        .conn
        .execute("DELETE FROM messages WHERE body = 'cedar: Ready'", [])
        .unwrap();
    assert_eq!(left(&store, &lines, &[&theirs]), ["home"]);
    assert_eq!(left(&store, &lines, &[]), ["birch", "cedar", "home"]);
    assert_eq!(
        left_of(&store, &read_at_home[1], &theirs),
        1,
        "its key says"
    );
    let stranger = "d".repeat(64);
    assert_eq!(
        left(&store, &lines, &[&stranger]),
        ["birch", "cedar", "home"],
        "a key that was never in the room set none of its lines"
    );
    for place in 3..PARTICIPANTS_BATCH {
        assert_eq!(
            left(&store, &lines, &[&stranger]).len(),
            3,
            "{place} participants"
        );
        store
            .conn
            .execute(
                "INSERT INTO room_participants (room, key, position) VALUES ('room', ?1, ?2)",
                params![format!("{place:064x}"), place as i64],
            )
            .unwrap();
    }
    assert_eq!(
        left(&store, &lines, &[&stranger]),
        ["birch", "home"],
        "more participants may be on their way, the stranger among them"
    );

    // At the home, a line goes by the key it was read with, though somebody else replaced it since.
    store.conn.execute("DELETE FROM room_cache", []).unwrap();
    store
        .conn
        .execute(
            "UPDATE room_status SET line = 'Gone', set_by_key = ?1 WHERE key = 'birch'",
            [&others],
        )
        .unwrap();
    assert_eq!(left(&store, &read_at_home, &[&theirs]), ["cedar", "home"]);

    store.conn.execute("DELETE FROM rooms", []).unwrap();
    assert_eq!(
        left(&store, &read_at_home, &[&theirs]),
        ["cedar", "home"],
        "the room was deleted after its lines were read"
    );
}

#[test]
fn only_a_participant_edits_a_network_rooms_status() {
    let fixture = Store::new("participant-status-who");
    let mut store = fixture.open();
    room(&mut store);
    let refused = Err("no such room".to_owned());
    assert_eq!(
        from_participant(&mut store, 'b', 1, &member(), set("work", "Digging")),
        refused,
        "nobody was invited yet"
    );
    store
        .add_participant("room", &network(), "home", &"f".repeat(64), &"b".repeat(64))
        .unwrap();
    assert_eq!(
        from_participant(&mut store, 'c', 1, &member(), set("work", "Digging")),
        refused
    );
    assert_eq!(
        from_participant(&mut store, 'c', 2, &member(), clear("work")),
        refused
    );
    let writer = rusqlite::Connection::open(fixture.path()).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let asked = std::time::Instant::now();
    assert_eq!(
        from_participant(&mut store, 'c', 3, &member(), clear("work")),
        refused,
        "a stranger never waits for the write lock"
    );
    assert!(asked.elapsed() < std::time::Duration::from_secs(1));
    writer.execute_batch("ROLLBACK").unwrap();
    assert!(store.tail("room", 10).unwrap().is_empty());
}

#[test]
fn a_store_from_before_line_keys_keeps_its_lines_as_its_own() {
    let fixture = Store::new("status-key-pre");
    let mut store = fixture.open();
    room(&mut store);
    store
        .set_status_visible(
            "room",
            "work",
            "Digging",
            "home",
            &member(),
            None,
            NOW,
            true,
        )
        .unwrap();
    store
        .conn
        .execute_batch(&format!(
            "{BEFORE_SIZES} ALTER TABLE room_participants DROP COLUMN removed;
             DROP INDEX messages_counted;
             ALTER TABLE room_status DROP COLUMN set_by_key;
             DELETE FROM schema_version; INSERT INTO schema_version VALUES ({});",
            MIGRATIONS.len() - 11
        ))
        .unwrap();
    drop(store);
    let mut store = fixture.open();
    assert_eq!(schema_version(&store.conn), Ok(MIGRATIONS.len()));
    assert_eq!(store.status("room", NOW).unwrap()[0].line, "Digging");
    store
        .set_status_visible(
            "room",
            "work",
            "Resting",
            "home",
            &member(),
            None,
            NOW,
            true,
        )
        .unwrap();
}

#[test]
fn a_muted_participant_can_only_retry_a_numbered_status() {
    let fixture = Store::new("muted-status");
    let mut store = fixture.open();
    room(&mut store);
    store
        .add_participant("room", &network(), "home", &"f".repeat(64), &sender())
        .unwrap();
    let old = from_participant(&mut store, 'b', 1, &member(), set("work", "Ready")).unwrap();
    let mut send = |from: char, n| {
        store.status_from_participant(
            "room",
            &network(),
            "home",
            &from.to_string().repeat(64),
            &id(n),
            "birch",
            &member(),
            set("work", "Ready"),
            f64::NAN,
            &"f".repeat(64),
            RATE,
            true,
        )
    };
    assert_eq!(send('b', 1), Ok(old));
    assert_eq!(send('c', 2), Err("no such room".into()));
    assert_eq!(send('b', 2), Err(MUTED.into()));
}

#[test]
fn status_events_only_find_the_messages_of_current_lines() {
    let fixture = Store::new("status-events");
    let mut store = fixture.open();
    room(&mut store);
    store
        .create_room("garden", "home", "Garden", NOW, &network())
        .unwrap();
    let by = member();
    let old = store
        .set_status("room", "work", "old", "home", &by, None, NOW)
        .unwrap();
    let live = store
        .set_status("room", "work", "ready: now", "home", &by, None, NOW + 1.0)
        .unwrap();
    let cleared = store
        .set_status("room", "gone", "gone", "home", &by, None, NOW + 2.0)
        .unwrap();
    store
        .clear_status("room", "gone", "home", &by, NOW + 3.0)
        .unwrap();
    store
        .set_status("garden", "other", "other", "home", &by, None, NOW + 1.0)
        .unwrap();
    let post = store
        .post("room", "home", &by, "work: ready: now", NOW + 1.0)
        .unwrap();
    let events = store
        .status_events("room", &[old, live, cleared, post], &[NOW + 1.0])
        .unwrap();
    assert_eq!(
        events.iter().map(|event| event.seq).collect::<Vec<_>>(),
        [live]
    );
    let line = &store.status("room", NOW + 4.0).unwrap()[0];
    assert!(status_message_sets(&events[0], line));
    let mut different = events[0].clone();
    different.kind = MessageKind::Post;
    assert!(!status_message_sets(&different, line));
    different = events[0].clone();
    different.sent_at = f64::from_bits(line.set_at.to_bits() + 1);
    assert!(!status_message_sets(&different, line));
    different = events[0].clone();
    different.body = "work: different".into();
    assert!(!status_message_sets(&different, line));
    assert_eq!(
        store
            .status_events("garden", &[old, live, cleared, post], &[NOW + 1.0])
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn status_event_parts_keep_later_separators_and_check_the_key() {
    assert_eq!(
        parse_status_event("work: ready: now"),
        Some(("work", "ready: now"))
    );
    for body in ["work", ": ready", "bad key: ready", "work:ready"] {
        assert_eq!(parse_status_event(body), None);
    }
    assert_eq!(
        parse_status_event(&format!("{}: ready", "a".repeat(KEY_MAX_CHARS + 1))),
        None
    );
}

#[test]
fn status_events_keep_the_callers_snapshot_after_a_line_is_replaced() {
    let fixture = Store::new("status-snapshot");
    let mut store = fixture.open();
    room(&mut store);
    let at = 1_700_000_000.123_456_7;
    let seq = store
        .set_status("room", "work", "old", "home", &member(), None, at)
        .unwrap();
    let lines = store.status("room", at).unwrap();
    store
        .set_status("room", "work", "new", "home", &member(), None, at + 1.0)
        .unwrap();
    let events = store
        .status_events("room", &[seq], &[lines[0].set_at])
        .unwrap();
    assert_eq!(events.len(), 1);
    assert!(status_message_sets(&events[0], &lines[0]));
    let adjacent = f64::from_bits(at.to_bits() + 1);
    assert!(
        store
            .status_events("room", &[seq], &[adjacent])
            .unwrap()
            .is_empty()
    );
}

#[test]
fn status_event_parts_require_a_clean_bounded_line() {
    for text in [
        "".into(),
        "a".repeat(STATUS_LINE_MAX_CHARS + 1),
        "ready\nnow".into(),
        "ready\tnow".into(),
        " ready".into(),
        "ready\u{200b}now".into(),
    ] {
        assert_eq!(
            parse_status_event(&format!("work: {text}")),
            None,
            "{text:?}"
        );
    }
    let text = "é".repeat(STATUS_LINE_MAX_CHARS);
    let body = format!("work: {text}");
    assert_eq!(parse_status_event(&body), Some(("work", text.as_str())));
}
