use super::*;
use crate::store::tests::Store;

const NOW: f64 = 4_000_000.0;
const NETWORK: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
fn key() -> String {
    "a".repeat(64)
}
fn id(n: usize) -> String {
    format!("{n:032x}")
}
fn cache(store: &mut RoomStore, room: &str, home_key: &str) {
    store
        .cache_push(
            NETWORK,
            "home",
            home_key,
            &CachedPush {
                room: room.into(),
                title: "Room".into(),
                created: NOW,
                after: 0,
                from_start: true,
                messages: vec![Message {
                    seq: 1,
                    kind: MessageKind::Post,
                    author_host: "home".into(),
                    author: Author::human("member"),
                    body: "First".into(),
                    sent_at: NOW,
                    delivered_at: None,
                }],
                status: vec![],
                quotes: HashMap::new(),
            },
            NOW,
        )
        .unwrap();
}
fn queue(store: &mut RoomStore, room: &str, n: usize, now: f64) -> Result<(), String> {
    store.queue_post(
        room,
        "member-computer",
        &Author::human("member"),
        "A post\0",
        &id(n),
        now,
    )
}

#[test]
fn outbox_migration_keeps_legacy_waiting_post() {
    let fixture = Store::new("outbox-migration");
    fs::create_dir_all(fixture.path().parent().unwrap()).unwrap();
    let conn = Connection::open(fixture.path()).unwrap();
    for version in 0..8 {
        conn.execute_batch(&migration_sql(version)).unwrap();
    }
    conn.execute_batch("INSERT INTO schema_version VALUES (8); INSERT INTO outbox VALUES (7, 'old-room', 'home', 'human', 'member', 'Kept', 2.0);").unwrap();
    drop(conn);
    let store = fixture.open();
    let row = store
        .conn
        .prepare_cached("SELECT post_id, seq, delivered_at, failed_at FROM outbox WHERE id = 7")
        .and_then(|mut stmt| {
            stmt.query_row([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, Option<f64>>(2)?,
                    r.get::<_, Option<f64>>(3)?,
                ))
            })
        });
    assert!(
        row.is_ok(),
        "migration must retain legacy rows with delivery fields"
    );
    let (post_id, seq, delivered_at, failed_at) = row.unwrap();
    assert_eq!(post_id.len(), 32);
    assert!(
        post_id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    assert_eq!((seq, delivered_at, failed_at), (None, None, None));
}

#[test]
fn queue_post_cleans_and_requires_cached_room() {
    let fixture = Store::new("outbox-queue");
    let mut store = fixture.open();
    cache(&mut store, "room", &key());
    assert_eq!(
        queue(&mut store, "room", 1, NOW),
        Ok(()),
        "a cached post must queue"
    );
    let rows = store.outbox("room").unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(
        (
            &row.post_id,
            row.home.as_str(),
            row.home_key.as_str(),
            row.body.as_str(),
            row.author_host.as_str()
        ),
        (&id(1), "home", key().as_str(), "A post", "member-computer")
    );
    assert_eq!(
        (row.seq, row.delivered_at, row.failed_at),
        (None, None, None)
    );
    assert_eq!(row.author, Author::human("member"));
    assert_eq!(row.queued_at, NOW);
    store
        .create_room("local-room", "member", "Room", NOW, "local")
        .unwrap();
    for room in ["local-room", "missing"] {
        assert_eq!(queue(&mut store, room, 2, NOW), Err("no such room".into()));
        assert!(store.outbox(room).unwrap().is_empty());
    }
    for (by, body) in [
        (Author::human("member"), "\0"),
        (Author::member("BAD", "member"), "text"),
    ] {
        assert!(
            store
                .queue_post("room", "member-computer", &by, body, &id(3), NOW)
                .is_err()
        );
    }
    assert_eq!(store.outbox("room").unwrap().len(), 1);
}

#[test]
fn waiting_posts_keep_queue_order_and_bound_home_key() {
    let fixture = Store::new("outbox-order");
    let mut store = fixture.open();
    cache(&mut store, "room", &key());
    for n in [3, 1, 2] {
        queue(&mut store, "room", n, NOW).unwrap();
    }
    let rows = store.waiting(NETWORK, 2).unwrap();
    assert_eq!(
        rows.iter().map(|r| r.post_id.clone()).collect::<Vec<_>>(),
        [id(3), id(1)],
        "waiting must preserve insertion order and limit"
    );
    assert!(rows.iter().all(|r| r.home_key == key()));
    assert!(store.waiting(NETWORK, 0).unwrap().is_empty());
    assert!(
        store.waiting(&"c".repeat(64), 10).unwrap().is_empty(),
        "each network's link sends the writes of its own rooms only"
    );
}

#[test]
fn delivered_posts_remain_until_cache_reaches_their_number() {
    let fixture = Store::new("outbox-delivered");
    let mut store = fixture.open();
    cache(&mut store, "room", &key());
    queue(&mut store, "room", 1, NOW).unwrap();
    store.delivered(&id(1), 2, NOW + 1.0).unwrap();
    let row = store.outbox("room").unwrap().remove(0);
    assert_eq!(
        (row.seq, row.delivered_at),
        (Some(2), Some(NOW + 1.0)),
        "delivery must record the home's number and time"
    );
    assert!(store.waiting(NETWORK, 10).unwrap().is_empty());
    store.delivered(&id(1), 3, NOW + 2.0).unwrap();
    assert_eq!(store.outbox("room").unwrap()[0].seq, Some(2));
    let push = CachedPush {
        room: "room".into(),
        title: "Room".into(),
        created: NOW,
        after: 1,
        from_start: false,
        messages: vec![Message {
            seq: 2,
            kind: MessageKind::Post,
            author_host: "member-computer".into(),
            author: Author::human("member"),
            body: "A post".into(),
            sent_at: NOW,
            delivered_at: Some(NOW + 1.0),
        }],
        status: vec![],
        quotes: HashMap::new(),
    };
    store
        .cache_push(NETWORK, "home", &key(), &push, NOW + 2.0)
        .unwrap();
    assert!(
        store.outbox("room").unwrap().is_empty(),
        "a pushed number must replace the outbox row atomically"
    );
    queue(&mut store, "room", 2, NOW + 2.0).unwrap();
    store.delivered(&id(2), 1, NOW + 3.0).unwrap();
    assert!(
        store.outbox("room").unwrap().is_empty(),
        "an already cached number must be removed immediately"
    );
}

#[test]
fn waiting_posts_expire_after_twenty_four_hours() {
    let fixture = Store::new("outbox-expire");
    let mut store = fixture.open();
    cache(&mut store, "room", &key());
    queue(&mut store, "room", 1, NOW - 86401.0).unwrap();
    queue(&mut store, "room", 2, NOW - 86399.0).unwrap();
    assert_eq!(
        store.expire_outbox(NOW),
        Ok(1),
        "one post older than twenty four hours must expire"
    );
    let rows = store.outbox("room").unwrap();
    assert_eq!(rows[0].failed_at, Some(NOW));
    assert_eq!(rows[1].failed_at, None);
    assert_eq!(
        store
            .waiting(NETWORK, 10)
            .unwrap()
            .iter()
            .map(|r| r.post_id.clone())
            .collect::<Vec<_>>(),
        [id(2)]
    );
    assert!(store.expire_outbox(f64::NAN).is_err());
}

#[test]
fn refused_posts_are_retained_then_removed_with_abandoned_rooms() {
    let fixture = Store::new("outbox-refuse");
    let mut store = fixture.open();
    cache(&mut store, "room", &key());
    queue(&mut store, "room", 1, NOW).unwrap();
    store.refuse_queued(&id(1), NOW + 1.0).unwrap();
    assert_eq!(
        store.outbox("room").unwrap()[0].failed_at,
        Some(NOW + 1.0),
        "a refusal must make the row unreachable"
    );
    store.refuse_queued(&id(1), NOW + 2.0).unwrap();
    assert!(store.waiting(NETWORK, 10).unwrap().is_empty());
    assert_eq!(
        store.expire_outbox(NOW + 1.0 + super::super::cache::CACHE_AGE),
        Ok(0)
    );
    assert_eq!(
        store.expire_outbox(NOW + 2.0 + super::super::cache::CACHE_AGE),
        Ok(1)
    );
    assert!(store.outbox("room").unwrap().is_empty());
    queue(&mut store, "room", 2, NOW).unwrap();
    store
        .conn
        .execute("DELETE FROM room_cache WHERE room = 'room'", [])
        .unwrap();
    assert_eq!(store.expire_outbox(NOW), Ok(1));
    assert!(store.outbox("room").unwrap().is_empty());
}

#[test]
fn queue_limit_counts_only_waiting_posts_for_the_bound_home() {
    let fixture = Store::new("outbox-limit");
    let mut store = fixture.open();
    cache(&mut store, "room", &key());
    cache(&mut store, "same-home", &key());
    cache(&mut store, "other-home", &"c".repeat(64));
    for n in 1..=1000 {
        queue(&mut store, "room", n, NOW).unwrap();
    }
    assert_eq!(
        queue(&mut store, "same-home", 1001, NOW),
        Err(ROOM_UNREACHABLE.into()),
        "the next waiting post to the same home must refuse"
    );
    assert!(store.outbox("same-home").unwrap().is_empty());
    assert_eq!(queue(&mut store, "other-home", 1001, NOW), Ok(()));
    store.delivered(&id(1), 2, NOW).unwrap();
    assert_eq!(queue(&mut store, "same-home", 1002, NOW), Ok(()));
    store.refuse_queued(&id(2), NOW).unwrap();
    assert_eq!(queue(&mut store, "same-home", 1003, NOW), Ok(()));
    store
        .conn
        .execute(
            "UPDATE outbox SET queued_at = ?1 WHERE post_id = ?2",
            params![NOW - 86401.0, id(3)],
        )
        .unwrap();
    assert_eq!(
        queue(&mut store, "same-home", 1004, NOW),
        Ok(()),
        "queueing must expire old waiting posts before counting"
    );
    assert_eq!(store.outbox("room").unwrap()[2].failed_at, Some(NOW));
}

#[test]
fn a_rebound_room_never_sends_an_old_outbox_to_the_new_home() {
    for removal in ["prune", "delete"] {
        let fixture = Store::new("outbox-rebound");
        let mut store = fixture.open();
        cache(&mut store, "room", &key());
        let later = NOW + super::super::cache::CACHE_AGE + 1.0;
        queue(&mut store, "room", 1, later).unwrap();
        if removal == "prune" {
            assert_eq!(store.prune_cache(later), Ok(1));
        } else {
            store
                .conn
                .execute("DELETE FROM rooms WHERE id = 'room'", [])
                .unwrap();
        }
        let new_key = "c".repeat(64);
        let push = CachedPush {
            room: "room".into(),
            title: "New room".into(),
            created: later,
            after: 0,
            from_start: true,
            messages: vec![Message {
                seq: 1,
                kind: MessageKind::Post,
                author_host: "new-home".into(),
                author: Author::human("member"),
                body: "New history".into(),
                sent_at: later,
                delivered_at: None,
            }],
            status: vec![],
            quotes: HashMap::new(),
        };
        store
            .cache_push(NETWORK, "new-home", &new_key, &push, later)
            .unwrap();
        assert!(
            store.outbox("room").unwrap().is_empty(),
            "rebinding after {removal} must discard the old home's queue"
        );
        assert!(
            store.waiting(NETWORK, 10).unwrap().is_empty(),
            "an old queued post must never acquire the new home's key"
        );
    }
}

#[test]
fn reading_messages_and_outbox_uses_one_snapshot_during_a_push() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let fixture = Store::new("outbox-read-snapshot");
    let mut store = fixture.open();
    cache(&mut store, "room", &key());
    queue(&mut store, "room", 1, NOW).unwrap();
    store.delivered(&id(1), 2, NOW + 1.0).unwrap();
    let mut writer = fixture.open();
    let pushed = Arc::new(AtomicBool::new(false));
    let observed = pushed.clone();
    store.conn.flush_prepared_statement_cache();
    store
        .conn
        .authorizer(Some(move |context: AuthContext<'_>| {
            if matches!(
                context.action,
                AuthAction::Read {
                    table_name: "room_cache",
                    ..
                }
            ) && !pushed.swap(true, Ordering::SeqCst)
            {
                let push = CachedPush {
                    room: "room".into(),
                    title: "Room".into(),
                    created: NOW,
                    after: 1,
                    from_start: false,
                    messages: vec![Message {
                        seq: 2,
                        kind: MessageKind::Post,
                        author_host: "member-computer".into(),
                        author: Author::human("member"),
                        body: "A post".into(),
                        sent_at: NOW,
                        delivered_at: Some(NOW + 1.0),
                    }],
                    status: vec![],
                    quotes: HashMap::new(),
                };
                writer
                    .cache_push(NETWORK, "home", &key(), &push, NOW + 2.0)
                    .unwrap();
            }
            Authorization::Allow
        }))
        .unwrap();
    let (messages, outbox, _) = store.read_with_outbox("room", None, 32, &[]).unwrap();
    assert!(
        observed.load(Ordering::SeqCst),
        "the writer must push between the message and outbox queries"
    );
    assert!(
        messages.iter().any(|m| m.seq == 2)
            || outbox.as_ref().unwrap().iter().any(|p| p.seq == Some(2)),
        "a concurrent push must not make the post disappear from both messages and outbox"
    );
    store
        .conn
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .unwrap();
    let (messages, outbox, _) = store.read_with_outbox("room", Some(1), 1, &[]).unwrap();
    assert_eq!(messages[0].seq, 2);
    assert!(outbox.unwrap().is_empty());
    store
        .create_room("own", "member", "Room", NOW, "local")
        .unwrap();
    assert!(
        store
            .read_with_outbox("own", None, 32, &[])
            .unwrap()
            .1
            .is_none()
    );
}

#[test]
fn a_late_answer_numbers_a_post_already_given_up_on() {
    let fixture = Store::new("outbox-late-answer");
    let mut store = fixture.open();
    cache(&mut store, "room", &key());
    queue(&mut store, "room", 1, NOW).unwrap();
    store.refuse_queued(&id(1), NOW + 1.0).unwrap();
    store.delivered(&id(1), 2, NOW + 2.0).unwrap();
    let row = store.outbox("room").unwrap().remove(0);
    assert_eq!(
        (row.seq, row.failed_at),
        (Some(2), None),
        "a post the home numbered is delivered, never shown as unreachable"
    );
}

#[test]
fn status_outbox_migration_keeps_a_waiting_post_and_enforces_edit_shapes() {
    let fixture = Store::new("status-outbox-migration");
    fs::create_dir_all(fixture.path().parent().unwrap()).unwrap();
    let conn = Connection::open(fixture.path()).unwrap();
    for version in 0..9 {
        conn.execute_batch(&migration_sql(version)).unwrap();
    }
    conn.execute_batch("INSERT INTO schema_version VALUES (9); INSERT INTO outbox (post_id, room, home, author_host, author_kind, author, body, queued_at) VALUES ('11111111111111111111111111111111', 'room', 'home', 'computer', 'helper', 'member', 'Kept', 2.0);").unwrap();
    conn.execute_batch("INSERT INTO outbox (post_id, room, home, author_host, author_kind, author, body, queued_at, seq, delivered_at) VALUES ('22222222222222222222222222222222', 'room', 'home', 'computer', 'helper', 'member', 'Numbered', 3.0, 7, 4.0); INSERT INTO outbox (post_id, room, home, author_host, author_kind, author, body, queued_at, failed_at) VALUES ('33333333333333333333333333333333', 'room', 'home', 'computer', 'helper', 'member', 'Refused', 5.0, 6.0);").unwrap();
    drop(conn);
    let store = fixture.open();
    let states: Vec<_> = store
        .outbox("room")
        .unwrap()
        .into_iter()
        .map(|row| (row.post_id, row.seq, row.delivered_at, row.failed_at))
        .collect();
    assert_eq!(
        states,
        [
            ("1".repeat(32), None, None, None),
            ("2".repeat(32), Some(7), Some(4.0), None),
            ("3".repeat(32), None, None, Some(6.0)),
        ],
        "the migration keeps every delivery state"
    );
    let indexed: bool = store
        .conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'index' AND name = 'outbox_room')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(indexed, "the rebuilt outbox keeps its room index");
    store
        .conn
        .execute_batch("DELETE FROM outbox WHERE post_id <> '11111111111111111111111111111111'")
        .unwrap();
    let rows = store.outbox("room");
    assert!(rows.is_ok(), "a legacy outbox row must still be readable");
    let shape = store
        .conn
        .prepare_cached("SELECT kind, status_key, expires_at FROM outbox")
        .and_then(|mut stmt| {
            stmt.query_row([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<f64>>(2)?,
                ))
            })
        });
    assert!(
        shape.is_ok(),
        "the status migration must add the edit columns"
    );
    assert_eq!(shape.unwrap(), ("post".into(), None, None));
    for (kind, key, expiry) in [
        ("post", Some("key"), None),
        ("status_set", None, None),
        ("status_clear", Some("key"), Some(3.0)),
    ] {
        assert!(
            store
                .conn
                .execute(
                    "UPDATE outbox SET kind = ?1, status_key = ?2, expires_at = ?3",
                    params![kind, key, expiry]
                )
                .is_err(),
            "invalid outbox edit shapes must refuse"
        );
    }
}

#[test]
fn queued_status_edits_keep_shapes_order_and_share_the_waiting_limit() {
    let fixture = Store::new("status-outbox");
    let mut store = fixture.open();
    cache(&mut store, "room", &key());
    let by = Author::member("helper", "member");
    assert_eq!(
        store.queue_status_set(
            "room",
            "computer",
            &by,
            "work",
            "Ready\nnow\0",
            Some(NOW + 60.0),
            &id(3),
            NOW
        ),
        Ok(()),
        "a cached status set must queue"
    );
    assert_eq!(
        store.queue_status_clear("room", "computer", &by, "work", &id(1), NOW),
        Ok(())
    );
    queue(&mut store, "room", 2, NOW).unwrap();
    let rows = store.outbox("room").unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| row.post_id.clone())
            .collect::<Vec<_>>(),
        [id(3), id(1), id(2)]
    );
    assert_eq!(
        rows.iter().map(|row| row.kind).collect::<Vec<_>>(),
        [
            QueuedKind::StatusSet,
            QueuedKind::StatusClear,
            QueuedKind::Post
        ]
    );
    assert_eq!(
        (
            &rows[0].body,
            rows[0].status_key.as_deref(),
            rows[0].expires_at
        ),
        (&"Ready now".to_string(), Some("work"), Some(NOW + 60.0))
    );
    assert_eq!(
        (
            &rows[1].body,
            rows[1].status_key.as_deref(),
            rows[1].expires_at
        ),
        (&"work".to_string(), Some("work"), None)
    );
    assert_eq!(
        (rows[2].status_key.as_deref(), rows[2].expires_at),
        (None, None)
    );
    store
        .create_room("local-room", "member", "Room", NOW, "local")
        .unwrap();
    for room in ["local-room", "missing"] {
        assert_eq!(
            store.queue_status_set(room, "computer", &by, "work", "Ready", None, &id(4), NOW),
            Err("no such room".into())
        );
        assert_eq!(
            store.queue_status_clear(room, "computer", &by, "work", &id(4), NOW),
            Err("no such room".into())
        );
        assert!(store.outbox(room).unwrap().is_empty());
    }
    for n in 4..=1000 {
        queue(&mut store, "room", n, NOW).unwrap();
    }
    assert_eq!(
        store.queue_status_clear("room", "computer", &by, "work", &id(1001), NOW),
        Err(ROOM_UNREACHABLE.into())
    );
    assert_eq!(
        store.queue_status_set(
            "room",
            "computer",
            &by,
            "work",
            "Ready",
            None,
            &id(1001),
            NOW
        ),
        Err(ROOM_UNREACHABLE.into())
    );
    assert_eq!(
        queue(&mut store, "room", 1001, NOW),
        Err(ROOM_UNREACHABLE.into())
    );
    assert_eq!(store.applied(&id(1)), Ok(()));
    assert_eq!(store.outbox("room").unwrap().len(), 999);
    assert!(
        !store
            .outbox("room")
            .unwrap()
            .iter()
            .any(|row| row.post_id == id(1))
    );
    assert_eq!(queue(&mut store, "room", 1001, NOW), Ok(()));
}

#[test]
fn a_delivered_post_its_home_never_sends_back_leaves_after_thirty_days() {
    let fixture = Store::new("outbox-unreturned");
    let mut store = fixture.open();
    cache(&mut store, "room", &key());
    queue(&mut store, "room", 1, NOW).unwrap();
    // The number and its time are the home's word.
    store.delivered(&id(1), 2, NOW * 10.0).unwrap();
    let days = super::super::cache::CACHE_AGE;
    assert_eq!(store.expire_outbox(NOW + days), Ok(0));
    assert_eq!(store.expire_outbox(NOW + days + 1.0), Ok(1));
    assert!(store.outbox("room").unwrap().is_empty());
}

#[test]
fn muted_messages_are_left_out_before_the_read_limit() {
    let fixture = Store::new("muted-read");
    let mut store = fixture.open();
    store
        .create_room("garden", "maple", "Garden", NOW, NETWORK)
        .unwrap();
    store
        .add_participant("garden", NETWORK, "maple", &key(), &"c".repeat(64))
        .unwrap();
    for n in 1..=9 {
        store
            .post(
                "garden",
                "maple",
                &Author::member("helper", "wren"),
                "hello",
                NOW,
            )
            .unwrap();
        if n > 1 && n < 7 {
            store
                .conn
                .execute(
                    "UPDATE messages SET author_key = ?1 WHERE seq = ?2",
                    params!["c".repeat(64), n],
                )
                .unwrap();
        } else if n >= 7 {
            store
                .conn
                .execute(
                    "UPDATE messages SET author_key = ?1 WHERE seq = ?2",
                    params!["d".repeat(64), n],
                )
                .unwrap();
        }
    }
    let left_out = [("c".repeat(64), 1)];
    let read = |since, limit, out: &[(String, u64)]| {
        store
            .read_with_outbox("garden", since, limit, out)
            .unwrap()
            .0
            .into_iter()
            .map(|m| m.seq)
            .collect::<Vec<_>>()
    };
    assert_eq!(read(Some(1), 3, &left_out), vec![7, 8, 9]);
    assert_eq!(read(None, 3, &left_out), vec![7, 8, 9]);
    assert_eq!(read(Some(0), 4, &left_out), vec![1, 7, 8, 9]);
    assert_eq!(
        read(Some(0), 10, &[(key(), 0)]),
        (2..=9).collect::<Vec<_>>()
    );
    assert_eq!(store.since("garden", 0, 20).unwrap().len(), 9);
}

#[test]
fn a_tail_fills_its_page_before_the_muted_messages() {
    let fixture = Store::new("muted-tail");
    let mut store = fixture.open();
    store
        .create_room("garden", "maple", "Garden", NOW, NETWORK)
        .unwrap();
    for n in 1..=8 {
        store
            .post(
                "garden",
                "maple",
                &Author::member("helper", "wren"),
                "hello",
                NOW,
            )
            .unwrap();
        let author = if n <= 3 { "d" } else { "c" }.repeat(64);
        store
            .conn
            .execute(
                "UPDATE messages SET author_key = ?1 WHERE seq = ?2",
                params![author, n],
            )
            .unwrap();
    }
    let (messages, _, _) = store
        .read_with_outbox("garden", None, 3, &[("c".repeat(64), 0)])
        .unwrap();
    assert_eq!(
        messages.into_iter().map(|m| m.seq).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
}

#[test]
fn a_read_finds_three_messages_among_twenty_thousand_from_muted_authors() {
    let fixture = Store::new("many-muted-authors");
    let mut store = fixture.open();
    store
        .create_room("garden", "maple", "Garden", NOW, NETWORK)
        .unwrap();
    store
        .conn
        .execute_batch(
            "WITH RECURSIVE numbers(n) AS (
        VALUES(1) UNION ALL SELECT n + 1 FROM numbers WHERE n < 20003
    ) INSERT INTO messages (room, seq, kind, author_host, author_kind, author, body,
        sent_at, delivered_at, author_key)
    SELECT 'garden', n, 'post', 'maple', 'helper', 'wren', 'hello', 4000000.0, NULL,
        CASE WHEN n IN (1, 10002, 20003) THEN printf('%064x', 999) ELSE printf('%064x', n % 999) END
        FROM numbers;",
        )
        .unwrap();
    let left_out: Vec<_> = (0..999).map(|n| (format!("{n:064x}"), 0)).collect();
    for since in [Some(0), None] {
        let (messages, _, _) = store
            .read_with_outbox("garden", since, 3, &left_out)
            .unwrap();
        assert_eq!(
            messages
                .into_iter()
                .map(|message| message.seq)
                .collect::<Vec<_>>(),
            vec![1, 10002, 20003]
        );
    }
}

#[test]
fn the_message_at_a_mutes_after_stays_readable_but_the_next_does_not() {
    let fixture = Store::new("mute-boundary");
    let mut store = fixture.open();
    store
        .create_room("garden", "maple", "Garden", NOW, NETWORK)
        .unwrap();
    store
        .add_participant("garden", NETWORK, "maple", &key(), &"c".repeat(64))
        .unwrap();
    for _ in 0..2 {
        store
            .post(
                "garden",
                "maple",
                &Author::member("helper", "wren"),
                "hello",
                NOW,
            )
            .unwrap();
    }
    for since in [Some(0), None] {
        let (messages, _, _) = store
            .read_with_outbox("garden", since, 10, &[(key(), 1)])
            .unwrap();
        assert_eq!(
            messages
                .into_iter()
                .map(|message| message.seq)
                .collect::<Vec<_>>(),
            vec![1]
        );
    }
}

#[test]
fn an_older_store_drops_members_of_the_kinds_radio_uses_and_gives_up_what_they_queued() {
    let fixture = Store::new("reserved-kinds");
    let mut store = fixture.open();
    cache(&mut store, "room", &key());
    let helper = Author::member("helper", "wren");
    store
        .register("lantern", "1.0", std::slice::from_ref(&helper), NOW)
        .unwrap();
    // An earlier version took these kinds, bound to the room's network too.
    store
        .conn
        .execute_batch(&format!(
            "INSERT INTO members (app, kind, name, network) VALUES
                 ('lantern', 'person', 'wren', '{NETWORK}'), ('lantern', 'hidden', 'Hidden', NULL);
             UPDATE schema_version SET version = {};",
            MIGRATIONS.len() - 6
        ))
        .unwrap();
    let writers = [
        Author::human("wren"),
        helper.clone(),
        Author::member("person", "wren"),
        Author::member("hidden", "Hidden"),
        Author::member("person", "wren"),
        Author::member("person", "wren"),
    ];
    for (n, by) in writers.iter().enumerate() {
        store
            .queue_post("room", "member-computer", by, "A post", &id(n), NOW)
            .unwrap();
    }
    store
        .conn
        .execute_batch(&format!(
            "UPDATE outbox SET seq = 7, delivered_at = {NOW} WHERE post_id = '{}';
             UPDATE outbox SET failed_at = {NOW} WHERE post_id = '{}';
             DROP TABLE room_acts; DROP TRIGGER room_theirs_immutable; ALTER TABLE rooms DROP COLUMN theirs; DROP TRIGGER room_share_immutable; ALTER TABLE rooms DROP COLUMN shared_with; ALTER TABLE held DROP COLUMN shared_with; ALTER TABLE outbox DROP COLUMN quote; DROP TABLE room_quotes;",
            id(4),
            id(5)
        ))
        .unwrap();
    drop(store);
    let store = fixture.open();
    assert_eq!(schema_version(&store.conn), Ok(MIGRATIONS.len()));
    assert_eq!(store.member_count("lantern"), Ok(1));
    assert_eq!(store.is_member(&helper), Ok(true));
    for gone in &writers[2..4] {
        assert_eq!(store.is_member(gone), Ok(false), "{gone:?}");
        assert_eq!(store.bindings(gone), Ok(vec![]), "{gone:?}");
    }
    let rows = store.outbox("room").unwrap();
    let states: Vec<_> = rows
        .iter()
        .map(|row| (row.author.kind.as_str(), row.seq, row.failed_at.is_some()))
        .collect();
    assert_eq!(
        states,
        [
            ("human", None, false),
            ("helper", None, false),
            ("person", None, true),
            ("hidden", None, true),
            ("person", Some(7), false),
            ("person", None, true),
        ]
    );
    // The time is the clock's, in seconds, so the row is shown and then removed as any other is; one
    // that had already failed keeps its own.
    let clock = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    assert!((clock - rows[2].failed_at.unwrap()).abs() < 3_600.0);
    assert_eq!(rows[5].failed_at, Some(NOW));
    // Nothing given up is ever sent.
    let next: Vec<_> = store
        .waiting(NETWORK, 10)
        .unwrap()
        .into_iter()
        .map(|row| row.author.kind)
        .collect();
    assert_eq!(next, ["human", "helper"]);
}

#[test]
fn an_older_store_loses_the_status_lines_of_the_kinds_radio_uses_only_where_it_keeps_the_room() {
    let fixture = Store::new("reserved-lines");
    let mut store = fixture.open();
    cache(&mut store, "copy", &key());
    store
        .create_room("kept", "home", "Kept", NOW, NETWORK)
        .unwrap();
    let elsewhere = "c".repeat(64);
    store
        .conn
        .execute_batch(&format!(
            "INSERT INTO room_status (room, key, line, set_by, set_by_kind, set_at, set_by_key) VALUES
                 ('kept', 'app', 'As the person', 'wren', 'person', {NOW}, NULL),
                 ('kept', 'mark', 'As Radio', 'Hidden', 'hidden', {NOW}, NULL),
                 ('kept', 'theirs', 'Away', 'birch', 'person', {NOW}, '{elsewhere}'),
                 ('kept', 'helper', 'Digging', 'wren', 'helper', {NOW}, NULL),
                 ('kept', 'mine', 'Here', 'wren', 'human', {NOW}, NULL),
                 ('copy', 'home', 'Away', 'birch', 'person', {NOW}, NULL);
             DROP TABLE room_acts; DROP TRIGGER room_theirs_immutable; ALTER TABLE rooms DROP COLUMN theirs; DROP TRIGGER room_share_immutable; ALTER TABLE rooms DROP COLUMN shared_with; ALTER TABLE held DROP COLUMN shared_with; ALTER TABLE outbox DROP COLUMN quote; DROP TABLE room_quotes;
             UPDATE schema_version SET version = {};",
            MIGRATIONS.len() - 6
        ))
        .unwrap();
    drop(store);
    let store = fixture.open();
    let keys = |room: &str| -> Vec<String> {
        store
            .status(room, NOW)
            .unwrap()
            .into_iter()
            .map(|line| line.key)
            .collect()
    };
    assert_eq!(keys("kept"), ["helper", "mine", "theirs"]);
    assert_eq!(keys("copy"), ["home"]);
}
