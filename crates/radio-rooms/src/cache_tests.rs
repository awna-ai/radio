use super::*;
use crate::store::tests::Store;

const NOW: f64 = 4_000_000.0;
const DAY: f64 = 86_400.0;
const NETWORK: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
fn key() -> String {
    "a".repeat(64)
}
fn push() -> CachedPush {
    CachedPush {
        room: "shared-room".into(),
        title: "Shared room".into(),
        created: 1.0,
        after: 6,
        from_start: true,
        messages: vec![Message {
            seq: 7,
            kind: MessageKind::Post,
            author_host: "home".into(),
            author: Author::human("member"),
            body: "A message".into(),
            sent_at: NOW,
            delivered_at: Some(NOW),
        }],
        status: vec![StatusLine {
            key: "work".into(),
            line: "Thinking".into(),
            set_by: Author::member("helper", "member"),
            set_at: NOW,
            expires_at: None,
            set_by_key: None,
        }],
        quotes: HashMap::new(),
    }
}
#[test]
fn a_push_without_participants_leaves_no_lines_key() {
    let fixture = Store::new("cache-no-key");
    let mut store = fixture.open();
    let mut batch = push();
    batch.status[0].set_by_key = Some(key());
    store
        .cache_push(NETWORK, "home", &key(), &batch, NOW)
        .unwrap();
    let lines = store.status("shared-room", NOW).unwrap();
    assert_eq!((lines.len(), &lines[0].set_by_key), (1, &None));
}

#[test]
fn cache_push_creates_room_messages_and_snapshot() {
    let fixture = Store::new("cache-create");
    let mut store = fixture.open();
    let batch = push();
    assert_eq!(
        store.cache_push(NETWORK, "home", &key(), &batch, NOW),
        Ok(7)
    );
    let room = store.room(&batch.room).unwrap().unwrap();
    assert_eq!(
        (
            room.home.as_str(),
            room.network.as_str(),
            room.title.as_str()
        ),
        ("home", NETWORK, "Shared room")
    );
    assert_eq!(store.since(&batch.room, 0, 32).unwrap(), batch.messages);
    assert_eq!(store.status(&batch.room, NOW).unwrap(), batch.status);
}

#[test]
fn cache_push_requires_contiguity_and_replaces_snapshot_only_when_applied() {
    let fixture = Store::new("cache-contiguous");
    let mut store = fixture.open();
    let mut batch = push();
    assert_eq!(
        store.cache_push(NETWORK, "home", &key(), &batch, NOW),
        Ok(7)
    );
    batch.after = 9;
    batch.from_start = false;
    batch.messages[0].seq = 10;
    batch.status.clear();
    assert_eq!(
        store.cache_push(NETWORK, "home", &key(), &batch, NOW),
        Ok(7)
    );
    assert_eq!(store.tail(&batch.room, 32).unwrap().len(), 1);
    assert_eq!(store.status(&batch.room, NOW).unwrap().len(), 1);
    batch.after = 7;
    batch.messages[0].seq = 8;
    assert_eq!(
        store.cache_push(NETWORK, "home", &key(), &batch, NOW),
        Ok(8)
    );
    assert_eq!(
        store
            .tail(&batch.room, 32)
            .unwrap()
            .iter()
            .map(|m| m.seq)
            .collect::<Vec<_>>(),
        [7, 8]
    );
    assert!(store.status(&batch.room, NOW).unwrap().is_empty());
    batch.after = 6;
    batch.from_start = true;
    batch.messages[0].seq = 7;
    assert_eq!(
        store.cache_push(NETWORK, "home", &key(), &batch, NOW),
        Ok(8)
    );
    batch.room = "fresh-room".into();
    batch.from_start = false;
    assert_eq!(
        store.cache_push(NETWORK, "home", &key(), &batch, NOW),
        Ok(0)
    );
    assert!(store.room(&batch.room).unwrap().is_none());
    batch.from_start = true;
    assert_eq!(
        store.cache_push(NETWORK, "home", &key(), &batch, NOW),
        Ok(7)
    );
}

#[test]
fn cache_push_refuses_held_room_ids_and_other_home_keys() {
    let fixture = Store::new("cache-held");
    let mut store = fixture.open();
    let batch = push();
    for (room, network) in [
        ("computer", "local"),
        ("own-room", NETWORK),
        (
            "other-room",
            "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
        ),
    ] {
        store
            .create_room(room, "member", "Held room", NOW, network)
            .unwrap();
        let mut batch = batch.clone();
        batch.room = room.into();
        assert_eq!(
            store.cache_push(NETWORK, "home", &key(), &batch, NOW),
            Err(ROOM_HELD.into())
        );
        assert_eq!(store.room(room).unwrap().unwrap().home, "member");
        assert!(store.tail(room, 32).unwrap().is_empty());
    }
    store
        .cache_push(NETWORK, "home", &key(), &batch, NOW)
        .unwrap();
    let mut next = batch.clone();
    next.after = 7;
    next.messages[0].seq = 8;
    next.from_start = false;
    assert_eq!(
        store.cache_push(NETWORK, "other", &"d".repeat(64), &next, NOW),
        Err(ROOM_HELD.into())
    );
    assert_eq!(
        store.cache_push(&"e".repeat(64), "home", &key(), &next, NOW),
        Err(ROOM_HELD.into())
    );
    assert_eq!(store.tail(&batch.room, 32).unwrap(), batch.messages);
    assert_eq!(store.status(&batch.room, NOW).unwrap(), batch.status);
}

#[test]
fn cache_push_cleans_atomically() {
    let fixture = Store::new("cache-clean");
    let mut store = fixture.open();
    let batch = push();
    for invalid in 0..6 {
        let mut bad = batch.clone();
        match invalid {
            0 => bad.messages[0].body = "\0".into(),
            1 => bad.status[0].line = "\0".into(),
            2 => bad.messages[0].author.kind = "BAD".into(),
            3 => bad.status[0].line = "x".repeat(201),
            4 => {
                bad.status = (0..21)
                    .map(|n| {
                        let mut line = batch.status[0].clone();
                        line.key = format!("key-{n}");
                        line
                    })
                    .collect();
            }
            _ => {
                bad.status = (0..20)
                    .map(|n| {
                        let mut line = batch.status[0].clone();
                        line.key = format!("key-{n}");
                        line.line = "x".repeat(200);
                        line
                    })
                    .collect();
            }
        }
        assert!(
            store
                .cache_push(NETWORK, "home", &key(), &bad, NOW)
                .is_err(),
            "invalid push {invalid} must fail cleaning"
        );
        assert!(
            store.room(&batch.room).unwrap().is_none(),
            "failed cleaning must not create a room"
        );
    }
    let mut clean = batch.clone();
    clean.messages[0].body = "hello\0".into();
    clean.status[0].line = "work\tready\0".into();
    store
        .cache_push(NETWORK, "home", &key(), &clean, NOW)
        .unwrap();
    assert_eq!(store.tail(&batch.room, 1).unwrap()[0].body, "hello");
    assert_eq!(
        store.status(&batch.room, NOW).unwrap()[0].line,
        "work ready"
    );
    let previous = store.tail(&batch.room, 32).unwrap();
    let mut next = batch;
    next.after = 7;
    next.from_start = false;
    next.messages[0].seq = 8;
    next.status[0].line = "\0".into();
    assert!(
        store
            .cache_push(NETWORK, "home", &key(), &next, NOW)
            .is_err()
    );
    assert_eq!(store.tail(&next.room, 32).unwrap(), previous);
    assert_eq!(store.status(&next.room, NOW).unwrap()[0].line, "work ready");
}

#[test]
fn cache_push_refuses_times_past_the_clock_skew() {
    let fixture = Store::new("cache-future");
    let mut store = fixture.open();
    let late = NOW + FUTURE_SKEW + 1.0;
    for field in 0..4 {
        let mut bad = push();
        match field {
            0 => bad.messages[0].sent_at = late,
            1 => bad.messages[0].delivered_at = Some(late),
            2 => bad.created = late,
            _ => bad.status[0].set_at = late,
        }
        assert_eq!(
            store.cache_push(NETWORK, "home", &key(), &bad, NOW),
            Err("not a time".into()),
            "a time from the future would keep field {field} past the thirty-day prune"
        );
        assert!(store.room(&bad.room).unwrap().is_none());
    }
    let mut skewed = push();
    skewed.messages[0].sent_at = NOW + FUTURE_SKEW;
    skewed.created = NOW + FUTURE_SKEW;
    assert_eq!(
        store.cache_push(NETWORK, "home", &key(), &skewed, NOW),
        Ok(7),
        "the clocks of two computers may differ within the skew"
    );
}

#[test]
fn cached_rooms_refuse_every_write() {
    let fixture = Store::new("cache-writes");
    let mut store = fixture.open();
    let batch = push();
    store
        .cache_push(NETWORK, "home", &key(), &batch, NOW)
        .unwrap();
    let room = &batch.room;
    let by = Author::human("member");
    assert_eq!(
        store.post_visible(room, "member", &by, "post", NOW, true),
        Err(HOMED_ELSEWHERE.into())
    );
    assert_eq!(
        store.set_status_visible(room, "work", "Ready", "member", &by, None, NOW, true),
        Err(HOMED_ELSEWHERE.into())
    );
    assert_eq!(
        store.clear_status_visible(room, "work", "member", &by, NOW, true),
        Err(HOMED_ELSEWHERE.into())
    );
    assert_eq!(
        store.post_turn(room, "member", &by, "turn", |_| Ok("{}".into()), NOW),
        Err(HOMED_ELSEWHERE.into())
    );
    assert_eq!(
        store.replace_deliberation(room, "{}"),
        Err(HOMED_ELSEWHERE.into())
    );
    assert_eq!(
        store.post_from_member(
            room,
            NETWORK,
            "home",
            &key(),
            &"a".repeat(32),
            "member",
            &by,
            "remote",
            NOW,
            NOW
        ),
        Err(HOMED_ELSEWHERE.into())
    );
    assert_eq!(
        store.require_writable(room, true),
        Err(HOMED_ELSEWHERE.into())
    );
    assert_eq!(
        store.require_writable(room, false),
        Err("no such room".into())
    );
    assert!(store.is_cached(room).unwrap());
    assert_eq!(
        store.create_room(room, "member", "New title", NOW, NETWORK),
        Err("the room already exists".into())
    );
    assert_eq!(store.tail(room, 32).unwrap(), batch.messages);
    assert_eq!(store.status(room, NOW).unwrap(), batch.status);
    assert!(store.deliberation(room).unwrap().is_none());
}

#[test]
fn prune_cache_keeps_only_recent_cached_history() {
    let fixture = Store::new("cache-prune");
    let mut store = fixture.open();
    let mut batch = push();
    batch.after = 0;
    batch.messages[0].seq = 1;
    store
        .cache_push(NETWORK, "home", &key(), &batch, NOW)
        .unwrap();
    store
        .create_room("own", "member", "Own room", NOW, "local")
        .unwrap();
    store
        .post("own", "member", &Author::human("member"), "Old local", NOW)
        .unwrap();
    assert_eq!(store.prune_cache(NOW + 30.0 * 86400.0 + 1.0), Ok(1));
    assert!(store.room(&batch.room).unwrap().is_none());
    assert_eq!(store.tail("own", 32).unwrap().len(), 1);
    assert!(!store.is_cached(&batch.room).unwrap());
    assert!(store.status(&batch.room, NOW).unwrap().is_empty());

    batch.room = "active".into();
    store
        .cache_push(NETWORK, "home", &key(), &batch, NOW)
        .unwrap();
    batch.after = 1;
    batch.messages[0].seq = 2;
    batch.messages[0].sent_at = NOW + 86400.0;
    store
        .cache_push(NETWORK, "home", &key(), &batch, NOW + 86400.0)
        .unwrap();
    store.prune_cache(NOW + 30.0 * 86400.0 + 1.0).unwrap();
    assert_eq!(
        store
            .tail("active", 32)
            .unwrap()
            .iter()
            .map(|m| m.seq)
            .collect::<Vec<_>>(),
        [2]
    );
    batch.after = 2;
    batch.messages[0].seq = 3;
    batch.messages[0].sent_at = NOW;
    store
        .cache_push(NETWORK, "home", &key(), &batch, NOW + 30.0 * 86400.0 + 1.0)
        .unwrap();
    assert_eq!(
        store
            .tail("active", 32)
            .unwrap()
            .iter()
            .map(|m| m.seq)
            .collect::<Vec<_>>(),
        [2]
    );
    batch.after = 3;
    batch.messages[0].seq = 4;
    batch.messages[0].sent_at = NOW + 30.0 * 86400.0 + 1.0;
    assert_eq!(
        store.cache_push(NETWORK, "home", &key(), &batch, NOW + 30.0 * 86400.0 + 1.0),
        Ok(4)
    );
    assert_eq!(
        store
            .tail("active", 32)
            .unwrap()
            .iter()
            .map(|m| m.seq)
            .collect::<Vec<_>>(),
        [2, 4]
    );
}

#[test]
fn push_batch_starts_recent_then_continues_without_age_filter() {
    let fixture = Store::new("cache-batch");
    let mut store = fixture.open();
    let by = Author::human("member");
    let member = "d".repeat(64);
    for (room, network, home) in [
        ("local", "local", "home"),
        (
            "other-network",
            "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
            "home",
        ),
        ("other-home", NETWORK, "other"),
        ("shared-room", NETWORK, "home"),
        ("too-old", NETWORK, "home"),
    ] {
        store.create_room(room, home, "Room", 1.0, network).unwrap();
        store
            .post(room, home, &by, "Old post", NOW - 31.0 * 86400.0)
            .unwrap();
    }
    store
        .post("shared-room", "home", &by, "Recent post", NOW)
        .unwrap();
    store
        .post(
            "shared-room",
            "home",
            &by,
            "Late old post",
            NOW - 31.0 * 86400.0,
        )
        .unwrap();
    store
        .set_status("shared-room", "work", "Ready", "home", &by, None, NOW)
        .unwrap();
    let mut cached = push();
    cached.room = "cached".into();
    store
        .cache_push(NETWORK, "home", &key(), &cached, NOW)
        .unwrap();
    let first = store
        .push_batch(&member, NETWORK, "home", NOW, 1, "")
        .unwrap()
        .expect("a recent batch must be sent");
    assert_eq!(
        (first.room.as_str(), first.after, first.from_start),
        ("shared-room", 1, true)
    );
    assert_eq!(
        first.messages.iter().map(|m| m.seq).collect::<Vec<_>>(),
        [2]
    );
    assert_eq!(first.status[0].line, "Ready");
    store.pushed(&member, "shared-room", 2).unwrap();
    let next = store
        .push_batch(&member, NETWORK, "home", NOW, 1, "")
        .unwrap()
        .unwrap();
    assert_eq!((next.after, next.from_start), (2, false));
    assert_eq!(next.messages.iter().map(|m| m.seq).collect::<Vec<_>>(), [3]);
    store.pushed(&member, "shared-room", u64::MAX).unwrap();
    assert!(
        store
            .push_batch(&member, NETWORK, "home", NOW, 32, "")
            .unwrap()
            .is_none()
    );
    store
        .post("shared-room", "home", &by, "A later post", NOW)
        .unwrap();
    let clamped = store
        .push_batch(&member, NETWORK, "home", NOW, 32, "")
        .unwrap()
        .expect("a clamped position must leave later messages eligible");
    assert_eq!(clamped.after, 4);
    assert_eq!(clamped.messages[0].seq, 5);
    store.pushed(&member, "shared-room", 0).unwrap();
    let again = store
        .push_batch(&member, NETWORK, "home", NOW, 32, "")
        .unwrap()
        .unwrap();
    assert_eq!(
        again.messages.iter().map(|m| m.seq).collect::<Vec<_>>(),
        [2, 3, 4, 5]
    );
    assert!(again.from_start);
    assert!(
        store
            .push_batch(&member, "local", "home", NOW, 32, "")
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .push_batch(&member, NETWORK, "home", NOW, 0, "")
            .unwrap()
            .is_none()
    );
}

#[test]
fn push_batch_moves_past_a_room_the_member_refused() {
    let fixture = Store::new("push-batch-after-room");
    let mut store = fixture.open();
    let member = key();
    let by = Author::human("wren");
    for room in ["apple", "birch", "cedar"] {
        store
            .create_room(room, "home", "Room", 1.0, NETWORK)
            .unwrap();
        store.post(room, "home", &by, "A post", NOW).unwrap();
    }
    let rooms = |after: &str| {
        store
            .push_batch(&member, NETWORK, "home", NOW, 32, after)
            .unwrap()
            .map(|batch| batch.room)
    };
    assert_eq!(rooms("").as_deref(), Some("apple"));
    assert_eq!(
        rooms("apple").as_deref(),
        Some("birch"),
        "a refused room must not hide the rooms after it"
    );
    assert_eq!(rooms("birch").as_deref(), Some("cedar"));
    assert_eq!(rooms("cedar"), None);
}

#[test]
fn cache_migration_keeps_previous_rooms_and_messages() {
    let fixture = Store::new("cache-migration");
    fs::create_dir_all(fixture.path().parent().unwrap()).unwrap();
    let conn = Connection::open(fixture.path()).unwrap();
    for version in 0..7 {
        conn.execute_batch(&migration_sql(version)).unwrap();
    }
    conn.execute_batch("INSERT INTO schema_version VALUES (7); INSERT INTO rooms VALUES ('room', 'home', 'Room', 1.0, 'local'); INSERT INTO messages VALUES ('room', 1, 'home', 'human', 'member', 'Kept', 2.0, NULL, 'post');").unwrap();
    drop(conn);
    let store = fixture.open();
    assert_eq!(schema_version(store.conn()), Ok(MIGRATIONS.len()));
    assert_eq!(store.tail("room", 32).unwrap()[0].body, "Kept");
    for table in ["room_cache", "room_pushes"] {
        let exists: bool = store
            .conn
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?1)",
            )
            .unwrap()
            .query_row([table], |row| row.get(0))
            .unwrap();
        assert!(exists, "migration must add {table}");
    }
    assert!(!store.is_cached("room").unwrap());
}

#[test]
fn mismatched_cache_push_ignores_invalid_snapshot() {
    let fixture = Store::new("cache-mismatched-snapshot");
    let mut store = fixture.open();
    let mut batch = push();
    store
        .cache_push(NETWORK, "home", &key(), &batch, NOW)
        .unwrap();
    batch.after = 9;
    batch.from_start = false;
    batch.messages[0].seq = 10;
    batch.title = "\0".into();
    batch.status[0].line = "\0".into();
    assert_eq!(
        store.cache_push(NETWORK, "home", &key(), &batch, NOW),
        Ok(7)
    );
    assert_eq!(
        store.room(&batch.room).unwrap().unwrap().title,
        "Shared room"
    );
    assert_eq!(store.status(&batch.room, NOW).unwrap()[0].line, "Thinking");
}

#[test]
fn a_cached_room_stays_thirty_days_after_its_last_push() {
    let fixture = Store::new("cache-old-room");
    let mut store = fixture.open();
    let later = NOW + 31.0 * DAY;
    let mut batch = push();
    let mut fill = |store: &mut RoomStore, room: &str, sent_at: f64| {
        batch.room = room.into();
        batch.messages[0].sent_at = sent_at;
        let through = store.cache_push(NETWORK, "home", &key(), &batch, later);
        assert_eq!(through, Ok(7), "{room}");
    };
    fill(&mut store, "old", NOW);
    fill(&mut store, "aging", later - 30.0 * DAY + 60.0);
    fill(&mut store, "ahead", later);
    // By a clock that is ahead of this one.
    let mut ahead = push();
    ahead.room = "ahead".into();
    ahead.after = 7;
    ahead.messages[0].seq = 8;
    ahead.messages[0].sent_at = later + 200.0;
    let through = store.cache_push(NETWORK, "home", &key(), &ahead, later);
    assert_eq!(through, Ok(8));
    let mut all = |at: f64| {
        let removed = store.prune_cache(at).unwrap();
        let held = ["old", "aging", "ahead"].map(|room| {
            let messages = store.tail(room, 32).unwrap().len();
            let status = store.status(room, at).unwrap().len();
            store.room(room).unwrap().map(|_| (messages, status))
        });
        (removed, held)
    };
    let [empty, one, two] = [0, 1, 2].map(|messages| Some((messages, 1)));
    assert_eq!(all(later), (0, [empty, one, two]));
    // The hour's prune takes the message, and leaves the room that somebody sent just now.
    assert_eq!(all(later + 3600.0), (0, [empty, empty, two]));
    let month = later + 30.0 * DAY;
    assert_eq!(all(month - 1.0), (0, [empty, empty, two]));
    assert_eq!(all(month + 1.0), (2, [None, None, one]));
    assert_eq!(all(month + 201.0), (1, [None, None, None]));
}

#[test]
fn each_push_gives_a_cached_room_another_thirty_days() {
    let fixture = Store::new("cache-pushed-again");
    let mut store = fixture.open();
    let mut batch = push();
    let first = NOW + 31.0 * DAY;
    let last = first + 10.0 * DAY;
    for (seq, at) in [(7, first), (8, last)] {
        batch.after = seq - 1;
        batch.messages[0].seq = seq;
        let through = store.cache_push(NETWORK, "home", &key(), &batch, at);
        assert_eq!(through, Ok(seq));
    }
    assert_eq!(store.prune_cache(first + 30.0 * DAY + 1.0), Ok(0));
    assert_eq!(store.prune_cache(last + 30.0 * DAY + 1.0), Ok(1));
}

#[test]
fn a_push_leaves_older_messages_to_the_prune() {
    let fixture = Store::new("cache-own-prune");
    let mut store = fixture.open();
    let mut batch = push();
    let later = NOW + 31.0 * 86400.0;
    batch.after = 0;
    batch.messages[0].seq = 1;
    for room in ["quiet", "busy"] {
        batch.room = room.into();
        store
            .cache_push(NETWORK, "home", &key(), &batch, NOW)
            .unwrap();
    }
    batch.after = 1;
    batch.messages[0].seq = 2;
    batch.messages[0].sent_at = later;
    store
        .cache_push(NETWORK, "home", &key(), &batch, later)
        .unwrap();
    let held = |store: &RoomStore, room: &str| -> Vec<u64> {
        let messages = store.tail(room, 32).unwrap();
        messages.iter().map(|message| message.seq).collect()
    };
    batch.after = 2;
    batch.messages[0].seq = 3;
    batch.messages[0].sent_at = NOW;
    let through = store.cache_push(NETWORK, "home", &key(), &batch, later);
    assert_eq!(through, Ok(3), "the room goes on past an old message");
    assert_eq!(held(&store, "busy"), [1, 2], "an old one is not stored");
    assert_eq!(held(&store, "quiet"), [1], "a push reads no other room");
    assert_eq!(store.prune_cache(later), Ok(1));
    assert!(store.room("quiet").unwrap().is_none());
    assert_eq!(held(&store, "busy"), [2]);
}

#[test]
fn a_prune_with_nothing_to_drop_never_waits_for_the_write_lock() {
    let fixture = Store::new("cache-idle-prune");
    let mut store = fixture.open();
    store
        .cache_push(NETWORK, "home", &key(), &push(), NOW)
        .unwrap();
    let mut other = fixture.open();
    let _writing = other
        .conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    store
        .conn
        .busy_timeout(std::time::Duration::from_millis(1))
        .unwrap();
    assert_eq!(store.prune_cache(NOW), Ok(0));
    assert!(store.prune_cache(NOW + 31.0 * 86400.0).is_err());
}

#[test]
fn a_prune_keeps_a_room_opened_here_since_it_looked() {
    let fixture = Store::new("cache-reopened");
    let mut store = fixture.open();
    store
        .cache_push(NETWORK, "home", &key(), &push(), NOW)
        .unwrap();
    let later = NOW + 31.0 * 86400.0;
    let room = push().room;
    assert_eq!(aged(&store.conn, later), Ok(vec![room.clone()]));
    store
        .conn
        .execute("DELETE FROM room_cache WHERE room = ?1", [&room])
        .unwrap();
    assert_eq!(prune(&store.conn, &room, later), Ok(0));
    assert_eq!(store.tail(&room, 32).unwrap().len(), 1);
}
