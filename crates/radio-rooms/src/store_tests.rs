use super::*;
use crate::store::space::tests::BEFORE_SIZES;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// The rate of a network whose founder set none.
pub(super) const RATE: Rate = Rate {
    minute: 20,
    day: 600,
};

pub(super) struct Store(PathBuf);

impl Store {
    pub(super) fn new(name: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(std::env::temp_dir().join(format!(
            "radio-rooms-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )))
    }

    pub(super) fn path(&self) -> PathBuf {
        self.0.join("rooms/rooms.db")
    }

    pub(super) fn open(&self) -> RoomStore {
        RoomStore::open(&self.path()).unwrap()
    }

    fn room(&self) -> RoomStore {
        let mut store = self.open();
        store
            .create_room("room", "node-a", "Room", 1.0, "local")
            .unwrap();
        store
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn author() -> Author {
    Author::member("helper", "juniper")
}

#[test]
fn fresh_store_is_private_and_reopens_without_repeating_migrations() {
    let fixture = Store::new("fresh");
    let store = fixture.open();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(fixture.path().parent().unwrap()), 0o700);
    assert_eq!(mode(&fixture.path()), 0o600);
    let journal: String = store
        .conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(journal, "wal");
    let fk: u32 = store
        .conn
        .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
        .unwrap();
    assert_eq!(fk, 1);
    drop(store);
    std::fs::set_permissions(
        fixture.path().parent().unwrap(),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let store = fixture.open();
    assert_eq!(mode(fixture.path().parent().unwrap()), 0o700);
    let versions: Vec<u32> = store
        .conn
        .prepare("SELECT version FROM schema_version")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(versions, [MIGRATIONS.len() as u32]);
}

#[test]
fn opening_an_existing_store_tightens_file_permissions() {
    let fixture = Store::new("existing-mode");
    fs::create_dir_all(fixture.path().parent().unwrap()).unwrap();
    fs::write(fixture.path(), "").unwrap();
    fs::set_permissions(fixture.path(), fs::Permissions::from_mode(0o644)).unwrap();
    let _store = fixture.open();
    assert_eq!(
        fs::metadata(fixture.path()).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn newer_store_is_refused() {
    let fixture = Store::new("future");
    let store = fixture.open();
    store
        .conn
        .execute("UPDATE schema_version SET version = 99", [])
        .unwrap();
    drop(store);
    assert_eq!(
        RoomStore::open(&fixture.path()).err().unwrap(),
        "the room store is newer than this build"
    );
}

#[test]
fn a_linked_database_or_parent_is_refused() {
    let fixture = Store::new("links");
    std::fs::create_dir_all(fixture.path().parent().unwrap()).unwrap();
    let target = fixture.0.join("target");
    std::fs::write(&target, "").unwrap();
    symlink(&target, fixture.path()).unwrap();
    assert!(RoomStore::open(&fixture.path()).is_err());
    assert_eq!(std::fs::metadata(&target).unwrap().len(), 0);
    std::fs::remove_file(fixture.path()).unwrap();
    std::fs::remove_dir(fixture.path().parent().unwrap()).unwrap();
    symlink(&fixture.0, fixture.path().parent().unwrap()).unwrap();
    assert!(RoomStore::open(&fixture.path()).is_err());
    assert!(!fixture.0.join("rooms.db").exists());
}

#[test]
fn rooms_check_ids_and_clean_titles() {
    let fixture = Store::new("rooms");
    let mut store = fixture.open();
    for id in ["", "a/b", "two words", "é", &"a".repeat(65)] {
        assert!(
            store
                .create_room(id, "node-a", "Room", 1.0, "local")
                .is_err()
        );
    }
    assert!(
        store
            .create_room("empty", "node-a", "\0\t ", 1.0, "local")
            .is_err()
    );
    store
        .create_room(
            "A.z_9-",
            "node-a",
            &format!("\0{}", "t".repeat(121)),
            1.0,
            "local",
        )
        .unwrap();
    let title: String = store
        .conn
        .query_row("SELECT title FROM rooms WHERE id = ?1", ["A.z_9-"], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(title, format!("{}…", "t".repeat(120)));
    assert!(
        store
            .create_room("A.z_9-", "node-a", "Duplicate", 2.0, "local")
            .is_err()
    );
}

#[test]
fn posts_sequence_per_room_and_preserve_authors_and_times() {
    let fixture = Store::new("posts");
    let mut store = fixture.room();
    store
        .create_room("other", "node-b", "Other", 1.0, "local")
        .unwrap();
    for seq in 1..=3 {
        assert_eq!(
            store.post("room", "node-a", &author(), "hello", seq as f64),
            Ok(seq)
        );
    }
    let human = Author::human("sam");
    assert_eq!(store.post("other", "node-b", &human, "hi", 4.0), Ok(1));
    assert!(
        store
            .post("missing", "node-a", &author(), "hello", 5.0)
            .is_err()
    );
    assert_eq!(
        store.tail("other", 1).unwrap(),
        [Message {
            seq: 1,
            kind: MessageKind::Post,
            author_host: "node-b".into(),
            author: human,
            body: "hi".into(),
            sent_at: 4.0,
            delivered_at: None,
        }]
    );
}

#[test]
fn bodies_are_cleaned_and_limited_in_bytes_without_cutting() {
    let fixture = Store::new("bodies");
    let mut store = fixture.room();
    assert_eq!(BODY_MAX_BYTES, 4096);
    assert!(
        store
            .post("room", "node-a", &author(), &"é".repeat(2048), 1.0)
            .is_ok()
    );
    assert!(
        store
            .post("room", "node-a", &author(), &"a".repeat(4097), 1.0)
            .is_err()
    );
    assert!(
        store
            .post("room", "node-a", &author(), " \0\u{7}\n\t ", 1.0)
            .is_err()
    );
    assert_eq!(
        store.post("room", "node-a", &author(), " a\0b\u{7}c\n\td ", 2.0),
        Ok(2)
    );
    let rows = store.tail("room", 5).unwrap();
    assert_eq!(rows[0].body.len(), 4096);
    assert_eq!(rows[1].body, "a b c\n\td");
}

#[test]
fn status_checks_keys_and_counts_unicode_characters() {
    let fixture = Store::new("status-lines");
    let mut store = fixture.room();
    assert_eq!(STATUS_LINE_MAX_CHARS, 200);
    assert_eq!(KEY_MAX_CHARS, 40);
    for key in ["", "a/b", "two words", "é", &"k".repeat(41)] {
        assert!(
            store
                .set_status(
                    "room",
                    key,
                    "ok",
                    "node-a",
                    &Author::member("helper", "juniper"),
                    None,
                    1.0
                )
                .is_err()
        );
    }
    assert!(
        store
            .set_status(
                "missing",
                "key",
                "ok",
                "node-a",
                &Author::member("helper", "juniper"),
                None,
                1.0
            )
            .is_err()
    );
    assert!(
        store
            .set_status(
                "room",
                "key",
                " \0\n\t ",
                "node-a",
                &Author::member("helper", "juniper"),
                None,
                1.0
            )
            .is_err()
    );
    store
        .set_status(
            "room",
            "A.z_9-",
            &"é".repeat(200),
            "node-a",
            &Author::member("helper", "juniper"),
            None,
            1.0,
        )
        .unwrap();
    assert!(
        store
            .set_status(
                "room",
                "A.z_9-",
                &"x".repeat(201),
                "node-a",
                &Author::member("helper", "juniper"),
                None,
                2.0
            )
            .is_err()
    );
    store
        .set_status(
            "room",
            &"k".repeat(40),
            " a\nb\tc\0d ",
            "node-a",
            &Author::member("helper", "juniper"),
            Some(5.0),
            2.0,
        )
        .unwrap();
    let rows = store.status("room", 2.0).unwrap();
    assert_eq!(rows[0].line, "é".repeat(200));
    assert_eq!(
        rows[1],
        StatusLine {
            key: "k".repeat(40),
            line: "a b c d".into(),
            set_by: Author::member("helper", "juniper"),
            set_at: 2.0,
            expires_at: Some(5.0),
            set_by_key: None,
        }
    );
}

#[test]
fn status_key_cap_replacements_expiry_and_clear() {
    let fixture = Store::new("status-keys");
    let mut store = fixture.room();
    assert_eq!(STATUS_MAX_KEYS, 20);
    for i in 0..20 {
        store
            .set_status(
                "room",
                &format!("k{i:02}"),
                "ok",
                "node-a",
                &Author::member("helper", "juniper"),
                Some(5.0),
                1.0,
            )
            .unwrap();
    }
    assert!(
        store
            .set_status(
                "room",
                "extra",
                "ok",
                "node-a",
                &Author::member("helper", "juniper"),
                None,
                1.0
            )
            .is_err()
    );
    store
        .set_status(
            "room",
            "k00",
            "replaced",
            "node-a",
            &Author::human("sam"),
            None,
            2.0,
        )
        .unwrap();
    assert_eq!(store.status("room", 2.0).unwrap().len(), 20);
    assert_eq!(store.status("room", 5.0).unwrap().len(), 1);
    store
        .set_status(
            "room",
            "extra",
            "ok",
            "node-a",
            &Author::member("helper", "juniper"),
            None,
            5.0,
        )
        .unwrap();
    let rows = store.status("room", 5.0).unwrap();
    assert_eq!(
        rows.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(),
        ["extra", "k00"]
    );
    assert_eq!(
        store.clear_status("room", "extra", "node-a", &author(), 5.0),
        Ok(Some(23))
    );
    assert_eq!(
        store.clear_status("room", "extra", "node-a", &author(), 5.0),
        Ok(None)
    );
}

#[test]
fn status_byte_cap_counts_replacements_once_and_drops_expired_lines() {
    let fixture = Store::new("status-bytes");
    let mut store = fixture.room();
    assert_eq!(STATUS_MAX_BYTES, 2048);
    for i in 0..5 {
        store
            .set_status(
                "room",
                &format!("k{i}"),
                &"é".repeat(200),
                "node-a",
                &Author::member("helper", "juniper"),
                Some(5.0),
                1.0,
            )
            .unwrap();
    }
    store
        .set_status(
            "room",
            "edge",
            &"x".repeat(48),
            "node-a",
            &Author::member("helper", "juniper"),
            None,
            1.0,
        )
        .unwrap();
    store
        .set_status(
            "room",
            "k0",
            &"é".repeat(200),
            "node-a",
            &Author::member("helper", "juniper"),
            Some(5.0),
            2.0,
        )
        .unwrap();
    assert!(
        store
            .set_status(
                "room",
                "edge",
                &"x".repeat(49),
                "node-a",
                &Author::member("helper", "juniper"),
                None,
                2.0
            )
            .is_err()
    );
    assert!(
        store
            .set_status(
                "room",
                "extra",
                "x",
                "node-a",
                &Author::member("helper", "juniper"),
                None,
                2.0
            )
            .is_err()
    );
    assert_eq!(store.status("room", 2.0).unwrap()[0].line.len(), 48);
    store
        .set_status(
            "room",
            "extra",
            &"é".repeat(200),
            "node-a",
            &Author::member("helper", "juniper"),
            None,
            5.0,
        )
        .unwrap();
    assert_eq!(store.status("room", 5.0).unwrap().len(), 2);
}

#[test]
fn tail_is_newest_n_oldest_first_and_capped_at_500() {
    let fixture = Store::new("tail");
    let mut store = fixture.room();
    for i in 1..=503 {
        store
            .post("room", "node-a", &author(), "hi", i as f64)
            .unwrap();
    }
    let seqs = |limit| {
        store
            .tail("room", limit)
            .unwrap()
            .iter()
            .map(|m| m.seq)
            .collect::<Vec<_>>()
    };
    assert_eq!(seqs(3), [501, 502, 503]);
    assert!(seqs(0).is_empty());
    assert_eq!(seqs(usize::MAX), (4..=503).collect::<Vec<_>>());
    assert!(store.tail("missing", 10).unwrap().is_empty());
}

#[test]
#[ignore]
fn throughput() {
    let fixture = Store::new("throughput");
    let mut store = fixture.room();
    let body = "x".repeat(200);
    let started = Instant::now();
    for i in 0..10_000 {
        store
            .post("room", "node-a", &author(), &body, i as f64)
            .unwrap();
    }
    let posts = 10_000.0 / started.elapsed().as_secs_f64();
    let started = Instant::now();
    for _ in 0..1_000 {
        assert_eq!(store.tail("room", 50).unwrap().len(), 50);
    }
    let reads = 1_000.0 / started.elapsed().as_secs_f64();
    eprintln!("rooms throughput: {posts:.0} posts/s, {reads:.0} tail reads/s");
    assert!(posts >= 100.0, "{posts:.0} posts/s is below 100");
    assert!(reads >= 100.0, "{reads:.0} reads/s is below 100");
}

#[test]
fn names_are_bounded_for_every_field() {
    let mut actual = Vec::new();
    let mut expected = Vec::new();
    for text in ["", " \t\n ", &"é".repeat(65), &"é".repeat(64)] {
        let fixture = Store::new("names");
        let mut store = fixture.room();
        let results = [
            store.create_room("other", text, "Other", 1.0, "local"),
            store.post("room", text, &author(), "hi", 1.0).map(|_| ()),
            store
                .post("room", "node-a", &Author::member("helper", text), "hi", 1.0)
                .map(|_| ()),
            store
                .post("room", "node-a", &Author::human(text), "hi", 1.0)
                .map(|_| ()),
            store
                .set_status(
                    "room",
                    "key",
                    "ok",
                    "node-a",
                    &Author::member("helper", text),
                    None,
                    1.0,
                )
                .map(|_| ()),
        ];
        actual.extend(results);
        let result = if text.chars().count() == 64 {
            Ok(())
        } else {
            Err("not a name".into())
        };
        expected.extend(vec![result; 5]);
    }
    assert_eq!(actual, expected);
}

#[test]
fn names_are_cleaned_before_storage() {
    let fixture = Store::new("clean-names");
    let mut store = fixture.open();
    store
        .create_room("room", " \0node-a\0 ", "Room", 1.0, "local")
        .unwrap();
    store
        .post(
            "room",
            " \0node-a\0 ",
            &Author::member("helper", " \0juniper\0 "),
            "hi",
            1.0,
        )
        .unwrap();
    store
        .post(
            "room",
            " \0node-a\0 ",
            &Author::human(" \0sam\0 "),
            "hi",
            1.0,
        )
        .unwrap();
    store
        .set_status(
            "room",
            "key",
            "ok",
            "node-a",
            &Author::member("helper", " \0juniper\0 "),
            None,
            1.0,
        )
        .unwrap();
    let home: String = store
        .conn
        .query_row("SELECT home FROM rooms WHERE id = 'room'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let messages = store.since("room", 0, 2).unwrap();
    let status = store.status("room", 1.0).unwrap();
    assert_eq!(
        (
            home.as_str(),
            messages[0].author_host.as_str(),
            &messages[0].author,
            &messages[1].author,
            &status[0].set_by
        ),
        (
            "node-a",
            "node-a",
            &Author::member("helper", "juniper"),
            &Author::human("sam"),
            &Author::member("helper", "juniper")
        )
    );
}

#[test]
fn names_replace_inner_newlines_and_tabs_before_storage() {
    for text in ["mi\nmi", "mi\tmi"] {
        let fixture = Store::new("single-line-names");
        let mut store = fixture.open();
        store
            .create_room("room", text, "Room", 1.0, "local")
            .unwrap();
        for author in [Author::member("helper", text), Author::human(text)] {
            store.post("room", text, &author, "hi", 1.0).unwrap();
        }
        store
            .set_status(
                "room",
                "key",
                "ok",
                "node-a",
                &Author::member("helper", text),
                None,
                1.0,
            )
            .unwrap();
        let home: String = store
            .conn
            .query_row("SELECT home FROM rooms WHERE id = 'room'", [], |row| {
                row.get(0)
            })
            .unwrap();
        let messages = store.since("room", 0, 2).unwrap();
        let status = store.status("room", 1.0).unwrap();
        assert_eq!(home, "mi mi");
        assert_eq!(messages[0].author_host, "mi mi");
        assert_eq!(messages[1].author_host, "mi mi");
        assert_eq!(messages[0].author, Author::member("helper", "mi mi"));
        assert_eq!(messages[1].author, Author::human("mi mi"));
        assert_eq!(status[0].set_by, Author::member("helper", "mi mi"));
    }
}

#[test]
fn times_must_be_finite_at_every_boundary() {
    let mut actual = Vec::new();
    for at in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let fixture = Store::new("times");
        let mut store = fixture.room();
        actual.extend([
            store.create_room("other", "node-a", "Other", at, "local"),
            store
                .post("room", "node-a", &author(), "hi", at)
                .map(|_| ()),
            store
                .set_status("room", "key", "ok", "node-a", &author(), None, at)
                .map(|_| ()),
            store
                .set_status("room", "expiry", "ok", "node-a", &author(), Some(at), 1.0)
                .map(|_| ()),
            store.status("room", at).map(|_| ()),
        ]);
    }
    assert_eq!(actual, vec![Err("not a time".into()); 15]);
}

fn human() -> Author {
    Author::human("sam")
}

#[test]
fn a_version_1_store_migrates_to_3_and_keeps_its_rows() {
    let fixture = Store::new("migrate-1");
    std::fs::create_dir_all(fixture.path().parent().unwrap()).unwrap();
    let conn = Connection::open(fixture.path()).unwrap();
    conn.execute_batch(&migration_sql(0)).unwrap();
    conn.execute_batch(
        "INSERT INTO schema_version (version) VALUES (1);
         INSERT INTO rooms VALUES ('room', 'node-a', 'Room', 1.0);
         INSERT INTO messages (room, seq, author_host, author_kind, author, body, sent_at)
             VALUES ('room', 1, 'node-a', 'helper', 'juniper', 'hi', 1.0);
         INSERT INTO room_status (room, key, line, set_by, set_at) VALUES ('room', 'work', 'Ready', 'sam', 1.0);",
    )
    .unwrap();
    drop(conn);
    let mut store = fixture.open();
    assert_eq!(store.tail("room", 5).unwrap()[0].kind, MessageKind::Post);
    assert_eq!(store.status("room", 1.0).unwrap()[0].set_by, human());
    assert_eq!(
        store.set_status("room", "work", "Mine", "node-a", &author(), None, 2.0),
        Err(OWNED.into())
    );
}

#[test]
fn setting_and_clearing_status_are_numbered_events_in_the_chat_log() {
    let fixture = Store::new("events");
    let mut store = fixture.room();
    assert_eq!(store.post("room", "node-a", &human(), "hi", 1.0), Ok(1));
    assert_eq!(
        store.set_status("room", "work", "Ready", "node-b", &author(), Some(9.0), 2.0),
        Ok(2)
    );
    assert_eq!(
        store.clear_status("room", "work", "node-b", &author(), 3.0),
        Ok(Some(3))
    );
    assert_eq!(
        store.clear_status("room", "work", "node-b", &author(), 3.0),
        Ok(None)
    );
    let events = store.since("room", 1, 10).unwrap();
    assert_eq!(
        events,
        [
            Message {
                seq: 2,
                kind: MessageKind::StatusSet,
                author_host: "node-b".into(),
                author: author(),
                body: "work: Ready".into(),
                sent_at: 2.0,
                delivered_at: None,
            },
            Message {
                seq: 3,
                kind: MessageKind::StatusClear,
                author_host: "node-b".into(),
                author: author(),
                body: "work".into(),
                sent_at: 3.0,
                delivered_at: None,
            },
        ]
    );
    assert!(
        store
            .set_status("room", "work", "x", "node-b", &author(), Some(3.0), 3.0)
            .is_err()
    );
    assert_eq!(store.room("room").unwrap().unwrap().last_seq, 3);
}

#[test]
fn a_helper_changes_only_her_own_lines_and_the_human_changes_any() {
    let fixture = Store::new("owners");
    let mut store = fixture.room();
    let sam = Author::member("helper", "sam");
    store
        .set_status("room", "juniper", "N", "node-a", &author(), None, 1.0)
        .unwrap();
    store
        .set_status("room", "human", "H", "node-a", &human(), None, 1.0)
        .unwrap();
    for key in ["juniper", "human"] {
        assert_eq!(
            store.set_status("room", key, "taken", "node-a", &sam, None, 2.0),
            Err(OWNED.into())
        );
        assert_eq!(
            store.clear_status("room", key, "node-a", &sam, 2.0),
            Err(OWNED.into())
        );
    }
    assert_eq!(
        store.set_status(
            "room",
            "human",
            "taken",
            "node-a",
            &Author::member("helper", "sam"),
            None,
            2.0
        ),
        Err(OWNED.into())
    );
    store
        .set_status("room", "juniper", "N2", "node-a", &author(), None, 2.0)
        .unwrap();
    assert!(
        store
            .clear_status("room", "juniper", "node-a", &author(), 2.0)
            .unwrap()
            .is_some()
    );
    store
        .set_status("room", "juniper", "N3", "node-a", &author(), None, 2.0)
        .unwrap();
    store
        .set_status(
            "room",
            "juniper",
            "by sam the human",
            "node-a",
            &human(),
            None,
            3.0,
        )
        .unwrap();
    assert!(
        store
            .clear_status("room", "human", "node-a", &human(), 3.0)
            .unwrap()
            .is_some()
    );
    let rows = store.status("room", 3.0).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].line.as_str(), &rows[0].set_by),
        ("by sam the human", &human())
    );
    assert_eq!(
        store.set_status("room", "juniper", "back", "node-a", &author(), None, 4.0),
        Err(OWNED.into())
    );
}

#[test]
fn an_expired_line_is_gone_for_its_owner_check_and_its_clear() {
    let fixture = Store::new("expired-owner");
    let mut store = fixture.room();
    store
        .set_status("room", "work", "N", "node-a", &author(), Some(5.0), 1.0)
        .unwrap();
    store
        .set_status("room", "gone", "N", "node-a", &author(), Some(5.0), 1.0)
        .unwrap();
    let sam = Author::member("helper", "sam");
    assert_eq!(
        store.clear_status("room", "gone", "node-a", &sam, 5.0),
        Ok(None)
    );
    assert!(
        store
            .set_status("room", "work", "S", "node-a", &sam, None, 5.0)
            .is_ok()
    );
    assert_eq!(store.status("room", 5.0).unwrap()[0].set_by, sam);
}

#[test]
fn an_expiry_must_be_after_now() {
    let fixture = Store::new("expiry-now");
    let mut store = fixture.room();
    for at in [1.0, 0.5] {
        assert_eq!(
            store.set_status("room", "work", "N", "node-a", &author(), Some(at), 1.0),
            Err("the expiry is not in the future".into())
        );
    }
    assert!(store.status("room", 0.0).unwrap().is_empty());
}

#[test]
fn clear_checks_its_key_room_names_and_time() {
    let fixture = Store::new("clear-checks");
    let mut store = fixture.room();
    assert_eq!(
        store.clear_status("room", "a/b", "node-a", &author(), 1.0),
        Err("not a status key".into())
    );
    assert_eq!(
        store.clear_status("missing", "key", "node-a", &author(), 1.0),
        Err("no such room".into())
    );
    assert_eq!(
        store.clear_status("room", "key", "", &author(), 1.0),
        Err("not a name".into())
    );
    assert_eq!(
        store.clear_status("room", "key", "node-a", &author(), f64::NAN),
        Err("not a time".into())
    );
}

#[test]
fn ensure_room_creates_once_and_rooms_list_with_their_last_number() {
    let fixture = Store::new("ensure");
    let mut store = fixture.open();
    assert_eq!(
        store.ensure_room("z-node-a", "node-a", "Room room on node-a", 1.0),
        Ok(true)
    );
    assert_eq!(
        store.ensure_room("z-node-a", "node-a", "Another title", 2.0),
        Ok(false)
    );
    assert!(store.ensure_room("a/b", "node-a", "Bad", 1.0).is_err());
    store
        .create_room("room", "node-b", "Room", 3.0, "local")
        .unwrap();
    store.post("room", "node-b", &author(), "hi", 4.0).unwrap();
    store.post("room", "node-b", &author(), "hi", 5.0).unwrap();
    assert_eq!(
        store.rooms(None, READ_MAX).unwrap(),
        [
            RoomRow {
                network: "local".into(),
                shared_with: None,
                id: "room".into(),
                home: "node-b".into(),
                title: "Room".into(),
                created: 3.0,
                last_seq: 2,
            },
            RoomRow {
                network: "local".into(),
                shared_with: None,
                id: "z-node-a".into(),
                home: "node-a".into(),
                title: "Room room on node-a".into(),
                created: 1.0,
                last_seq: 0,
            },
        ]
    );
    assert_eq!(
        store.room("z-node-a").unwrap().unwrap().title,
        "Room room on node-a"
    );
    assert_eq!(store.room("missing").unwrap(), None);
}

#[test]
fn since_is_after_n_oldest_first_and_capped_at_500() {
    let fixture = Store::new("since");
    let mut store = fixture.room();
    for i in 1..=503 {
        store
            .post("room", "node-a", &author(), "hi", i as f64)
            .unwrap();
    }
    let seqs = |after, limit| {
        store
            .since("room", after, limit)
            .unwrap()
            .iter()
            .map(|m| m.seq)
            .collect::<Vec<_>>()
    };
    assert_eq!(seqs(500, 10), [501, 502, 503]);
    assert_eq!(seqs(0, 2), [1, 2]);
    assert_eq!(seqs(0, usize::MAX), (1..=500).collect::<Vec<_>>());
    assert!(seqs(503, 10).is_empty());
    assert!(seqs(u64::MAX, 10).is_empty());
    assert!(store.since("missing", 0, 10).unwrap().is_empty());
}

fn earlier(fixture: &Store, version: usize) {
    fs::create_dir_all(fixture.path().parent().unwrap()).unwrap();
    let conn = Connection::open(fixture.path()).unwrap();
    conn.execute_batch("CREATE TABLE schema_version (version INTEGER NOT NULL);
        CREATE TABLE rooms (id TEXT PRIMARY KEY, home TEXT NOT NULL, title TEXT NOT NULL, created REAL NOT NULL) STRICT;
        CREATE TABLE messages (
            room TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
            seq INTEGER NOT NULL, author_host TEXT NOT NULL,
            author_kind TEXT NOT NULL CHECK (author_kind IN ('helper','human')),
            author TEXT NOT NULL, body TEXT NOT NULL, sent_at REAL NOT NULL, delivered_at REAL,
            PRIMARY KEY (room, seq)
        ) STRICT, WITHOUT ROWID;
        CREATE TABLE room_status (
            room TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
            key TEXT NOT NULL, line TEXT NOT NULL, set_by TEXT NOT NULL,
            set_at REAL NOT NULL, expires_at REAL, PRIMARY KEY (room, key)
        ) STRICT, WITHOUT ROWID;
        CREATE TABLE outbox (
            id INTEGER PRIMARY KEY, room TEXT NOT NULL, home TEXT NOT NULL,
            author_kind TEXT NOT NULL CHECK (author_kind IN ('helper','human')),
            author TEXT NOT NULL, body TEXT NOT NULL, queued_at REAL NOT NULL
        ) STRICT;
        INSERT INTO rooms VALUES ('room', 'node-a', 'Room', 1.0);
        INSERT INTO messages VALUES ('room', 1, 'node-a', 'helper', 'juniper', 'hi', 2.0, 3.0);
        INSERT INTO room_status VALUES ('room', 'ready', 'Ready', 'sam', 4.0, 20.0);
        INSERT INTO outbox VALUES (7, 'room', 'node-b', 'helper', 'juniper', 'queued', 5.0);").unwrap();
    if version == 2 {
        conn.execute_batch("ALTER TABLE messages ADD COLUMN kind TEXT NOT NULL DEFAULT 'post' CHECK (kind IN ('post','status_set','status_clear'));
            ALTER TABLE room_status ADD COLUMN set_by_kind TEXT NOT NULL DEFAULT 'human' CHECK (set_by_kind IN ('helper','human'));
            INSERT INTO messages VALUES ('room', 2, 'node-a', 'human', 'sam', 'ready: Ready', 4.0, NULL, 'status_set');
            INSERT INTO messages VALUES ('room', 3, 'node-a', 'human', 'sam', 'ready', 5.0, NULL, 'status_clear');").unwrap();
    }
    conn.execute("INSERT INTO schema_version VALUES (?1)", [version as i64])
        .unwrap();
}

fn schema(store: &RoomStore) -> Vec<(String, String)> {
    store
        .conn()
        .prepare("SELECT name, sql FROM sqlite_schema WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |row| {
            let sql: String = row.get(1)?;
            Ok((row.get(0)?, sql.split_whitespace().collect::<String>()))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn check_earlier(version: usize) {
    let fixture = Store::new("earlier");
    earlier(&fixture, version);
    let mut store = fixture.open();
    assert_eq!(
        store
            .conn()
            .query_row("SELECT version FROM schema_version", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        MIGRATIONS.len() as i64
    );
    assert_eq!(
        store.rooms(None, READ_MAX).unwrap(),
        [RoomRow {
            network: "local".into(),
            shared_with: None,
            id: "room".into(),
            home: "node-a".into(),
            title: "Room".into(),
            created: 1.0,
            last_seq: if version == 1 { 1 } else { 3 }
        }]
    );
    let mut expected = vec![Message {
        seq: 1,
        kind: MessageKind::Post,
        author_host: "node-a".into(),
        author: author(),
        body: "hi".into(),
        sent_at: 2.0,
        delivered_at: Some(3.0),
    }];
    if version == 2 {
        for (seq, kind, body, sent_at) in [
            (2, MessageKind::StatusSet, "ready: Ready", 4.0),
            (3, MessageKind::StatusClear, "ready", 5.0),
        ] {
            expected.push(Message {
                seq,
                kind,
                author_host: "node-a".into(),
                author: human(),
                body: body.into(),
                sent_at,
                delivered_at: None,
            });
        }
    }
    assert_eq!(store.tail("room", 20).unwrap(), expected);
    assert_eq!(
        store.status("room", 6.0).unwrap(),
        [StatusLine {
            key: "ready".into(),
            line: "Ready".into(),
            set_by: human(),
            set_at: 4.0,
            expires_at: Some(20.0),
            set_by_key: None,
        }]
    );
    let queued = store
        .conn()
        .query_row(
            "SELECT id, room, home, author_kind, author, body, queued_at FROM outbox",
            [],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, f64>(6)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        queued,
        (
            7,
            "room".into(),
            "node-b".into(),
            "helper".into(),
            "juniper".into(),
            "queued".into(),
            5.0
        )
    );
    assert!(
        store
            .conn()
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .query([])
            .unwrap()
            .next()
            .unwrap()
            .is_none()
    );
    assert_eq!(
        store
            .conn()
            .query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    let default: Option<String> = store
        .conn()
        .query_row(
            "SELECT dflt_value FROM pragma_table_info('room_status') WHERE name = 'set_by_kind'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(default, None);
    let member = Author::member("scribe", "wren");
    assert_eq!(
        store.register("lantern", "1.0", std::slice::from_ref(&member), 6.0),
        Ok(1)
    );
    assert!(store.is_member(&member).unwrap());
    assert_eq!(
        store.post("room", "node-a", &member, "new", 6.0),
        Ok(if version == 1 { 2 } else { 4 })
    );
    assert!(
        store
            .conn()
            .execute(
                "INSERT INTO outbox (id, post_id, room, home, author_host, author_kind, author, body, queued_at) VALUES (8, '11111111111111111111111111111111', 'room', 'node-a', 'node-a', 'Bad', 'wren', 'bad', 6.0)",
                []
            )
            .is_err()
    );
}

#[test]
fn an_earlier_fixed_list_store_migrates_to_generic_kinds() {
    check_earlier(2);
}

#[test]
fn an_earlier_version_1_fixed_list_store_migrates_to_generic_kinds() {
    check_earlier(1);
}

#[test]
fn fresh_and_migrated_schemas_match() {
    let fresh = Store::new("schema-fresh");
    let fresh = fresh.open();
    for version in [1, 2] {
        let fixture = Store::new("schema-earlier");
        earlier(&fixture, version);
        assert_eq!(schema(&fresh), schema(&fixture.open()));
    }
}

#[test]
fn author_kinds_are_checked_everywhere() {
    let fixture = Store::new("kinds");
    let mut store = fixture.room();
    assert_eq!(READ_MAX, 500);
    for kind in ["helper", "a", "a-b_c9", &"a".repeat(40)] {
        assert!(is_kind(kind));
        let by = Author::member(kind, "juniper");
        assert_eq!(
            store.register("lantern", "1", std::slice::from_ref(&by), 1.0),
            Ok(1)
        );
        assert_eq!(store.is_member(&by), Ok(true));
        assert!(store.post("room", "node-a", &by, "hi", 1.0).is_ok());
        assert!(
            store
                .set_status("room", kind, "ok", "node-a", &by, None, 1.0)
                .is_ok()
        );
        assert!(
            store
                .clear_status("room", kind, "node-a", &by, 1.0)
                .unwrap()
                .is_some()
        );
    }
    for kind in ["", "Helper", "1x", "a b", "a.b", "ä", &"a".repeat(41)] {
        assert!(!is_kind(kind));
        let by = Author::member(kind, "juniper");
        let expected = Err("not a member kind".to_owned());
        assert_eq!(
            store.post("room", "node-a", &by, "hi", 1.0).map(|_| ()),
            expected
        );
        assert_eq!(
            store
                .set_status("room", "key", "ok", "node-a", &by, None, 1.0)
                .map(|_| ()),
            expected
        );
        assert_eq!(
            store
                .clear_status("room", "key", "node-a", &by, 1.0)
                .map(|_| ()),
            expected
        );
        assert_eq!(
            store
                .register("lantern", "1", std::slice::from_ref(&by), 1.0)
                .map(|_| ()),
            expected
        );
        assert_eq!(store.is_member(&by).map(|_| ()), expected);
    }
    for kind in ["a-b", "a.b", "A", "", "1x", &"a".repeat(41)] {
        let valid = kind == "a-b";
        for sql in [
            "INSERT INTO messages (room, seq, author_host, author_kind, author, body, sent_at, kind) VALUES ('room', 999, 'node-a', ?1, 'wren', 'hi', 1.0, 'post')",
            "INSERT INTO room_status (room, key, line, set_by, set_at, set_by_kind) VALUES ('room', 'raw', 'hi', 'wren', 1.0, ?1)",
            "INSERT INTO outbox (id, post_id, room, home, author_host, author_kind, author, body, queued_at) VALUES (999, '11111111111111111111111111111111', 'room', 'node-a', 'node-a', ?1, 'wren', 'hi', 1.0)",
            "INSERT INTO members (app, kind, name) VALUES ('lantern', ?1, 'wren')",
        ] {
            store.conn().execute_batch("SAVEPOINT kind_case").unwrap();
            let result = store.conn().execute(sql, [kind]);
            if valid {
                assert_eq!(result.unwrap(), 1, "{kind}: {sql}");
            } else {
                let rusqlite::Error::SqliteFailure(error, _) = result.unwrap_err() else {
                    panic!("expected a constraint failure");
                };
                assert_eq!(
                    error.extended_code,
                    rusqlite::ffi::SQLITE_CONSTRAINT_CHECK,
                    "{kind}: {sql}"
                );
            }
            store
                .conn()
                .execute_batch("ROLLBACK TO kind_case; RELEASE kind_case")
                .unwrap();
        }
    }
    assert!(is_kind(HUMAN));
    assert!(human().is_human());
    assert!(!author().is_human());
}

#[test]
fn has_members_follows_registration_replacement() {
    let fixture = Store::new("has-members");
    let mut store = fixture.open();
    assert!(!store.has_members().unwrap());
    store.register("lantern", "1.0", &[author()], 1.0).unwrap();
    assert!(store.has_members().unwrap());
    store.register("lantern", "1.1", &[], 2.0).unwrap();
    assert!(!store.has_members().unwrap());
}

#[test]
fn member_count_counts_an_apps_registered_members() {
    let fixture = Store::new("member-count");
    let mut store = fixture.open();
    assert_eq!(store.member_count("lantern"), Ok(0));
    let other = Author::member("scribe", "wren");
    store
        .register("lantern", "1.0", &[author(), other.clone()], 1.0)
        .unwrap();
    store
        .register("harbor", "2.0", std::slice::from_ref(&other), 1.0)
        .unwrap();
    assert_eq!(
        (store.member_count("lantern"), store.member_count("harbor")),
        (Ok(2), Ok(1))
    );
    store.register("lantern", "1.1", &[other], 2.0).unwrap();
    store.register("harbor", "2.1", &[], 2.0).unwrap();
    assert_eq!(
        (store.member_count("lantern"), store.member_count("harbor")),
        (Ok(1), Ok(0))
    );
}

#[test]
fn register_refuses_the_kinds_radio_uses_itself() {
    let fixture = Store::new("register-reserved");
    let mut store = fixture.open();
    store.register("lantern", "1.0", &[author()], 1.0).unwrap();
    let scribe = Author::member("scribe", "wren");
    for kind in ["human", "person", "hidden"] {
        let reserved = Author::member(kind, "wren");
        assert_eq!(
            store.register("lantern", "1.1", &[scribe.clone(), reserved], 2.0),
            Err("not a member kind".into()),
            "{kind}"
        );
        // The earlier list stands.
        assert_eq!(store.member_count("lantern"), Ok(1), "{kind}");
        assert_eq!(store.is_member(&author()), Ok(true), "{kind}");
        assert_eq!(store.is_member(&scribe), Ok(false), "{kind}");
    }
    for kind in ["person", "hidden"] {
        assert_eq!(store.is_member(&Author::member(kind, "wren")), Ok(false));
    }
    // Only the whole word is taken.
    let near = ["persona", "a-person", "hidden_one"].map(|kind| Author::member(kind, "wren"));
    assert_eq!(store.register("lantern", "1.1", &near, 2.0), Ok(3));
}

#[test]
fn register_replaces_lists_per_app() {
    let fixture = Store::new("register");
    let mut store = fixture.open();
    let other = Author::member("scribe", "wren");
    assert_eq!(store.register("lantern", "1.0", &[author()], 1.0), Ok(1));
    assert_eq!(
        store.is_member(&Author::member("scribe", "juniper")),
        Ok(false)
    );
    assert_eq!(
        store.is_member(&Author::member("helper", "wren")),
        Ok(false)
    );
    assert_eq!(
        store.register("lantern-2", "2.0", &[other.clone(), author()], 1.0),
        Ok(2)
    );
    store.register("lantern", "1.1+test-2", &[], 2.0).unwrap();
    assert!(store.is_member(&author()).unwrap());
    store
        .register("lantern-2", "2.1", std::slice::from_ref(&other), 2.0)
        .unwrap();
    assert!(!store.is_member(&author()).unwrap());
    assert!(store.is_member(&other).unwrap());
    for who in ["sam", "ada", &"é".repeat(64)] {
        assert_eq!(store.is_member(&Author::human(who)), Ok(true));
    }
    for who in ["", &"a".repeat(65)] {
        assert_eq!(
            store.is_member(&Author::human(who)),
            Err("not a name".into())
        );
    }
    assert_eq!(
        store.register("lantern", "1", &[human()], 3.0),
        Err("not a member kind".into())
    );
    let many: Vec<_> = (0..MEMBERS_MAX)
        .map(|i| Author::member("helper", format!("juniper-{i}")))
        .collect();
    assert_eq!(MEMBERS_MAX, 256);
    assert_eq!(store.register("lantern", "3", &many, 3.0), Ok(256));
    let mut excess = many.clone();
    excess.push(Author::member("Bad", ""));
    assert_eq!(
        store.register("lantern", "4", &excess, 4.0),
        Err("too many members".into())
    );
    assert_eq!(
        store.register(
            "lantern",
            "4",
            &[author(), Author::member("helper", "")],
            4.0
        ),
        Err("not a name".into())
    );
    assert_eq!(
        store.register("lantern", "4", &[author()], f64::NAN),
        Err("not a time".into())
    );
    assert!(store.is_member(&many[255]).unwrap());
    assert!(!store.is_member(&author()).unwrap());
    assert_eq!(
        store
            .conn()
            .query_row(
                "SELECT app_version, registered_at FROM apps WHERE app = 'lantern'",
                [],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?))
            )
            .unwrap(),
        ("3".into(), 3.0)
    );
    for app in ["", "a/b", "a b", "ä", &"a".repeat(65)] {
        assert_eq!(
            store.register(app, "1", &[], 1.0),
            Err("not an app name".into())
        );
    }
    for version in ["", "a b", "v/1", "ä", &"a".repeat(65)] {
        assert_eq!(
            store.register("lantern", version, &[], 1.0),
            Err("not a version".into())
        );
    }
    let raw = Author::member("helper", " jun\u{200B}iper\n");
    assert_eq!(
        store.register(
            "lantern",
            "4",
            &[raw.clone(), Author::member("helper", "jun iper")],
            4.0
        ),
        Ok(1)
    );
    assert_eq!(store.is_member(&raw), Ok(true));
    drop(store);
    let mut store = fixture.open();
    assert_eq!(store.is_member(&raw), Ok(true));
    assert_eq!(store.is_member(&other), Ok(true));
    store
        .create_room("room", "node-a", "Room", 1.0, "local")
        .unwrap();
    store.post("room", "node-a", &raw, "hi", 1.0).unwrap();
    assert_eq!(store.tail("room", 1).unwrap()[0].author.name, "jun iper");
}

#[test]
fn ownership_needs_kind_and_name() {
    let fixture = Store::new("kind-owner");
    let mut store = fixture.room();
    store
        .set_status("room", "key", "ok", "node-a", &author(), None, 1.0)
        .unwrap();
    for by in [
        Author::member("scribe", "juniper"),
        Author::member("helper", "wren"),
    ] {
        assert_eq!(
            store.set_status("room", "key", "bad", "node-a", &by, None, 2.0),
            Err(OWNED.into())
        );
        assert_eq!(
            store.clear_status("room", "key", "node-a", &by, 2.0),
            Err(OWNED.into())
        );
    }
    assert!(
        store
            .set_status("room", "key", "ok", "node-a", &author(), None, 2.0)
            .is_ok()
    );
    assert!(
        store
            .clear_status("room", "key", "node-a", &author(), 2.0)
            .unwrap()
            .is_some()
    );
    for who in ["sam", "ada"] {
        store
            .set_status("room", "key", "ok", "node-a", &author(), None, 3.0)
            .unwrap();
        assert!(
            store
                .set_status(
                    "room",
                    "key",
                    "ok",
                    "node-a",
                    &Author::human(who),
                    None,
                    4.0
                )
                .is_ok()
        );
        assert!(
            store
                .clear_status("room", "key", "node-a", &Author::human(who), 4.0)
                .unwrap()
                .is_some()
        );
    }
}

#[test]
fn registration_rolls_back_a_failed_insert() {
    let fixture = Store::new("register-rollback");
    let mut store = fixture.open();
    store.register("lantern", "1", &[author()], 1.0).unwrap();
    store.conn().execute_batch("CREATE TRIGGER refuse_member BEFORE INSERT ON members WHEN NEW.name = 'wren' BEGIN SELECT RAISE(ABORT, 'refused'); END;").unwrap();
    assert_eq!(
        store.register("lantern", "2", &[Author::member("scribe", "wren")], 2.0),
        Err("the room store could not be written".into())
    );
    assert_eq!(store.is_member(&author()), Ok(true));
    assert_eq!(
        store.is_member(&Author::member("scribe", "wren")),
        Ok(false)
    );
    assert_eq!(
        store
            .conn()
            .query_row(
                "SELECT app_version, registered_at FROM apps WHERE app = 'lantern'",
                [],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?))
            )
            .unwrap(),
        ("1".into(), 1.0)
    );
}

#[test]
fn private_directories_refuse_files_and_links_and_obey_recursion() {
    let fixture = Store::new("private-dir");
    let nested = fixture.0.join("parent/child");
    assert_eq!(
        crate::private_dir(&nested, false),
        Err("could not be created")
    );
    crate::private_dir(&nested, true).unwrap();
    assert_eq!(
        fs::metadata(&nested).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let file = fixture.0.join("file");
    fs::write(&file, "").unwrap();
    assert_eq!(crate::private_dir(&file, true), Err("not a directory"));
    let link = fixture.0.join("link");
    symlink(&nested, &link).unwrap();
    assert_eq!(crate::private_dir(&link, true), Err("not a directory"));
    fs::set_permissions(&nested, fs::Permissions::from_mode(0o755)).unwrap();
    crate::private_dir(&nested, false).unwrap();
    assert_eq!(
        fs::metadata(&nested).unwrap().permissions().mode() & 0o777,
        0o700
    );
}

#[test]
fn text_cleaning_preserves_helper_boundaries() {
    use crate::text::{clean, is_invisible, truncate};
    assert_eq!(truncate("héllo", 3), "hél…");
    assert_eq!(truncate("héllo", 5), "héllo");
    assert_eq!(truncate("", 0), "");
    assert_eq!(
        clean(" \0a\nb\tc\u{200B}d\u{FEFF} ", usize::MAX),
        "a\nb\tc d"
    );
    for (lo, hi) in [
        (0x00AD, 0x00AD),
        (0x034F, 0x034F),
        (0x061C, 0x061C),
        (0x115F, 0x1160),
        (0x17B4, 0x17B5),
        (0x180B, 0x180F),
        (0x200B, 0x200F),
        (0x2028, 0x202E),
        (0x2060, 0x206F),
        (0x3164, 0x3164),
        (0xFE00, 0xFE0F),
        (0xFEFF, 0xFEFF),
        (0xFFA0, 0xFFA0),
        (0xFFF0, 0xFFFB),
        (0x1BCA0, 0x1BCA3),
        (0x1D173, 0x1D17A),
        (0xE0000, 0xE0FFF),
    ] {
        for code in lo..=hi {
            assert!(is_invisible(char::from_u32(code).unwrap()));
        }
        assert!(!is_invisible(char::from_u32(lo - 1).unwrap()));
        assert!(!is_invisible(char::from_u32(hi + 1).unwrap()));
    }
}

#[test]
fn room_pages_are_bounded_and_ordered() {
    let fixture = Store::new("pages");
    let mut store = fixture.open();
    for i in (0..501).rev() {
        store
            .create_room(&format!("r{i:03}"), "node-a", "Room", 1.0, "local")
            .unwrap();
    }
    let first = store.rooms(None, usize::MAX).unwrap();
    assert_eq!(first.len(), READ_MAX);
    let second = store.rooms(Some(&first.last().unwrap().id), 500).unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].id, "r500");
    assert_eq!(store.rooms(Some("r000x"), 1).unwrap()[0].id, "r001");
    assert!(store.rooms(None, 0).unwrap().is_empty());
    assert!(store.rooms(Some("z"), 500).unwrap().is_empty());
    assert_eq!(first[0].id, "r000");
    assert_eq!(first[499].id, "r499");
}

#[test]
fn failed_upgrade_leaves_the_entire_version_one_store_unchanged() {
    fn dump(conn: &Connection) -> Vec<Vec<Vec<rusqlite::types::Value>>> {
        let tables: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        std::iter::once(
            "SELECT type, name, tbl_name, rootpage, sql FROM sqlite_schema ORDER BY type, name"
                .to_owned(),
        )
        .chain(
            tables
                .into_iter()
                .map(|table| format!("SELECT * FROM {table} ORDER BY 1")),
        )
        .map(|sql| {
            let mut stmt = conn.prepare(&sql).unwrap();
            let columns = stmt.column_count();
            stmt.query_map([], |row| (0..columns).map(|i| row.get(i)).collect())
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        })
        .collect()
    }
    let fixture = Store::new("atomic-upgrade");
    earlier(&fixture, 1);
    let conn = Connection::open(fixture.path()).unwrap();
    conn.execute_batch(
        "PRAGMA ignore_check_constraints = ON; UPDATE outbox SET author_kind = 'Bad';",
    )
    .unwrap();
    let before = dump(&conn);
    drop(conn);
    assert_eq!(
        RoomStore::open(&fixture.path()).err().as_deref(),
        Some("the room store could not be migrated")
    );
    let conn = Connection::open(fixture.path()).unwrap();
    assert_eq!(
        conn.query_row("SELECT version FROM schema_version", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(dump(&conn), before);
}

#[test]
fn sqlite_reopen_refuses_a_link_substituted_after_the_file_check() {
    let fixture = Store::new("sqlite-link");
    drop(fixture.open());
    let path = fixture
        .path()
        .parent()
        .unwrap()
        .canonicalize()
        .unwrap()
        .join(DB_FILE);
    drop(Connection::open_with_flags(&path, STORE_OPEN_FLAGS).unwrap());
    let checked = fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .unwrap();
    let moved = fixture.path().with_extension("moved");
    fs::rename(fixture.path(), &moved).unwrap();
    symlink(&moved, fixture.path()).unwrap();
    assert!(checked.metadata().unwrap().is_file());
    assert!(Connection::open_with_flags(&path, STORE_OPEN_FLAGS).is_err());
}

#[test]
fn creating_an_existing_room_names_the_conflict_and_preserves_it() {
    let fixture = Store::new("duplicate-room");
    let mut store = fixture.room();
    let before = store.room("room").unwrap();
    assert_eq!(
        store.create_room("room", "node-b", "Changed", 2.0, "local"),
        Err("the room already exists".into())
    );
    assert_eq!(store.room("room").unwrap(), before);
    store.conn().execute_batch("CREATE TRIGGER refuse_room BEFORE INSERT ON rooms BEGIN SELECT RAISE(ABORT, 'blocked'); END;").unwrap();
    assert_eq!(
        store.create_room("other", "node-a", "Other", 2.0, "local"),
        Err(UNWRITABLE.into())
    );
}

#[test]
fn invisible_formats_and_fillers_are_spaces_in_bodies_statuses_and_names() {
    let fixture = Store::new("invisible-text");
    let mut store = fixture.room();
    for code in [
        0x00AD, 0x061C, 0x180E, 0x200B, 0x2028, 0x202A, 0x2060, 0x206F, 0xFE00, 0xFEFF, 0xFFF9,
        0x1D173, 0xE0000, 0x115F, 0x1160, 0x3164, 0xFFA0, 0x034F, 0x17B4, 0x180B, 0x1BCA0, 0xE0100,
        0xFFF0, 0xE01EF,
    ] {
        let c = char::from_u32(code).unwrap();
        let input = format!("{c}a{c}b{c}");
        let author = Author::human(&input);
        let seq = store.post("room", "node-a", &author, &input, 2.0).unwrap();
        let message = store.since("room", seq - 1, 1).unwrap().remove(0);
        assert_eq!(message.body, "a b", "body U+{code:04X}");
        assert_eq!(message.author.name, "a b", "name U+{code:04X}");
        store
            .set_status("room", "plan", &input, "node-a", &author, None, 3.0)
            .unwrap();
        let status = store.status("room", 3.0).unwrap().remove(0);
        assert_eq!(status.line, "a b", "status U+{code:04X}");
        assert_eq!(status.set_by.name, "a b", "status name U+{code:04X}");
    }
    let ordinary = "Letters 😀 e\u{0301}";
    let author = Author::human(ordinary);
    let seq = store
        .post("room", "node-a", &author, ordinary, 4.0)
        .unwrap();
    let message = store.since("room", seq - 1, 1).unwrap().remove(0);
    assert_eq!(message.body, ordinary);
    assert_eq!(message.author.name, ordinary);
    store
        .set_status("room", "plan", ordinary, "node-a", &author, None, 5.0)
        .unwrap();
    let status = store.status("room", 5.0).unwrap().remove(0);
    assert_eq!(status.line, ordinary);
    assert_eq!(status.set_by.name, ordinary);
}

// An independent older schema: do not build fixtures with this store's migrations.
fn import_source(fixture: &Store, version: usize) -> Connection {
    fs::create_dir_all(fixture.path().parent().unwrap()).unwrap();
    let conn = Connection::open(fixture.path()).unwrap();
    conn.execute_batch("PRAGMA journal_mode = WAL;
        CREATE TABLE schema_version (version INTEGER NOT NULL);
        CREATE TABLE rooms (id TEXT PRIMARY KEY, home TEXT NOT NULL, title TEXT NOT NULL, created REAL NOT NULL) STRICT;
        CREATE TABLE messages (
            room TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
            seq INTEGER NOT NULL, author_host TEXT NOT NULL,
            author_kind TEXT NOT NULL CHECK (author_kind IN ('human','gardener')),
            author TEXT NOT NULL, body TEXT NOT NULL, sent_at REAL NOT NULL, delivered_at REAL,
            PRIMARY KEY (room, seq)
        ) STRICT, WITHOUT ROWID;
        CREATE TABLE room_status (
            room TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
            key TEXT NOT NULL, line TEXT NOT NULL, set_by TEXT NOT NULL,
            set_at REAL NOT NULL, expires_at REAL, PRIMARY KEY (room, key)
        ) STRICT, WITHOUT ROWID;
        CREATE TABLE outbox (
            id INTEGER PRIMARY KEY, room TEXT NOT NULL, home TEXT NOT NULL,
            author_kind TEXT NOT NULL CHECK (author_kind IN ('human','gardener')),
            author TEXT NOT NULL, body TEXT NOT NULL, queued_at REAL NOT NULL
        ) STRICT;
        INSERT INTO rooms VALUES ('porch', 'node-b', ' Porch ', 1.0);
        INSERT INTO messages VALUES ('porch', 7, 'node-b', 'gardener', ' Bramble ', ' hello ', 2.0, 3.0);
        INSERT INTO room_status VALUES ('porch', 'work', ' Ready ', 'Wren', 4.0, 20.0);
        INSERT INTO outbox VALUES (1, 'porch', 'node-b', 'gardener', 'Bramble', 'queued', 5.0);").unwrap();
    if version == 2 {
        conn.execute_batch("ALTER TABLE messages ADD COLUMN kind TEXT NOT NULL DEFAULT 'post' CHECK (kind IN ('post','status_set','status_clear'));
            ALTER TABLE room_status ADD COLUMN set_by_kind TEXT NOT NULL DEFAULT 'human' CHECK (set_by_kind IN ('human','gardener'));
            UPDATE room_status SET set_by_kind = 'gardener';
            INSERT INTO rooms VALUES ('yard', 'node-c', 'Yard', 6.0);
            INSERT INTO messages VALUES ('porch', 9, 'node-b', 'gardener', 'Bramble', 'work: Ready', 4.0, NULL, 'status_set');
            INSERT INTO messages VALUES ('yard', 2, 'node-c', 'human', 'Wren', 'outside', 7.0, NULL, 'post');").unwrap();
    }
    conn.execute("INSERT INTO schema_version VALUES (?1)", [version as i64])
        .unwrap();
    conn
}

fn imported(
    added: u64,
    merged: u64,
    messages: u64,
    statuses: u64,
    skipped: u64,
) -> Result<Import, String> {
    Ok(Import::Imported(ImportReport {
        rooms_added: added,
        rooms_merged: merged,
        messages,
        statuses,
        skipped,
    }))
}

fn import_count(store: &RoomStore) -> i64 {
    store
        .conn()
        .query_row("SELECT COUNT(*) FROM imports", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn imports_rooms_messages_and_status_into_an_empty_store() {
    let source = Store::new("import-source");
    let _source = import_source(&source, 2);
    let target = Store::new("import-target");
    let mut store = target.open();
    assert_eq!(
        store.import_rooms(&source.path(), 10.0),
        imported(2, 0, 3, 1, 0)
    );
    assert_eq!(
        store.rooms(None, READ_MAX).unwrap(),
        [
            RoomRow {
                network: "local".into(),
                shared_with: None,
                id: "porch".into(),
                home: "node-b".into(),
                title: "Porch".into(),
                created: 1.0,
                last_seq: 2
            },
            RoomRow {
                network: "local".into(),
                shared_with: None,
                id: "yard".into(),
                home: "node-c".into(),
                title: "Yard".into(),
                created: 6.0,
                last_seq: 1
            },
        ]
    );
    assert_eq!(
        store.tail("porch", 10).unwrap(),
        [
            Message {
                seq: 1,
                kind: MessageKind::Post,
                author_host: "node-b".into(),
                author: Author::member("gardener", "Bramble"),
                body: "hello".into(),
                sent_at: 2.0,
                delivered_at: Some(3.0)
            },
            Message {
                seq: 2,
                kind: MessageKind::StatusSet,
                author_host: "node-b".into(),
                author: Author::member("gardener", "Bramble"),
                body: "work: Ready".into(),
                sent_at: 4.0,
                delivered_at: None
            },
        ]
    );
    assert_eq!(
        store.tail("yard", 10).unwrap(),
        [Message {
            seq: 1,
            kind: MessageKind::Post,
            author_host: "node-c".into(),
            author: Author::human("Wren"),
            body: "outside".into(),
            sent_at: 7.0,
            delivered_at: None
        }]
    );
    assert_eq!(
        store.status("porch", 10.0).unwrap(),
        [StatusLine {
            key: "work".into(),
            line: "Ready".into(),
            set_by: Author::member("gardener", "Wren"),
            set_at: 4.0,
            expires_at: Some(20.0),
            set_by_key: None,
        }]
    );
    let record: (String, f64, i64, i64, i64, i64) = store
        .conn()
        .query_row(
            "SELECT source, imported_at, rooms, messages, statuses, skipped FROM imports",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        record,
        (
            source
                .path()
                .canonicalize()
                .unwrap()
                .to_str()
                .unwrap()
                .into(),
            10.0,
            2,
            3,
            1,
            0
        )
    );
    assert_eq!(
        store
            .conn()
            .query_row("SELECT COUNT(*) FROM outbox", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn a_version_one_store_imports_with_default_kinds() {
    let source = Store::new("import-one");
    let _source = import_source(&source, 1);
    let target = Store::new("import-target");
    let mut store = target.open();
    assert_eq!(
        store.import_rooms(&source.path(), 10.0),
        imported(1, 0, 1, 1, 0)
    );
    assert_eq!(store.tail("porch", 10).unwrap()[0].kind, MessageKind::Post);
    assert_eq!(
        store.status("porch", 10.0).unwrap()[0].set_by,
        Author::human("Wren")
    );
}

#[test]
fn rooms_that_exist_here_are_merged_after_this_stores_messages() {
    let source = Store::new("import-merge");
    let conn = import_source(&source, 2);
    conn.execute_batch("INSERT INTO messages VALUES ('porch', 8, 'node-b', 'human', 'Wren', 'middle', 3.0, NULL, 'post');").unwrap();
    let target = Store::new("import-target");
    let mut store = target.open();
    store
        .create_room("porch", "node-a", "Here", 0.0, "local")
        .unwrap();
    store
        .post("porch", "node-a", &Author::human("Wren"), "first", 1.0)
        .unwrap();
    store
        .set_status(
            "porch",
            "work",
            "Local",
            "node-a",
            &Author::human("Wren"),
            None,
            2.0,
        )
        .unwrap();
    let before = store.tail("porch", 10).unwrap();
    assert_eq!(
        store.import_rooms(&source.path(), 10.0),
        imported(1, 1, 4, 0, 0)
    );
    let room = store.room("porch").unwrap().unwrap();
    assert_eq!(
        (
            room.home.as_str(),
            room.title.as_str(),
            room.created,
            room.last_seq
        ),
        ("node-a", "Here", 0.0, 5)
    );
    let messages = store.tail("porch", 10).unwrap();
    assert_eq!(&messages[..2], before);
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.seq, m.body.as_str()))
            .collect::<Vec<_>>(),
        [
            (1, "first"),
            (2, "work: Local"),
            (3, "hello"),
            (4, "middle"),
            (5, "work: Ready")
        ]
    );
    assert_eq!(store.status("porch", 10.0).unwrap()[0].line, "Local");
    assert_eq!(
        store
            .conn()
            .query_row("SELECT rooms FROM imports", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        2
    );
}

#[test]
fn the_same_source_imports_once() {
    let source = Store::new("import-once");
    let conn = import_source(&source, 2);
    let target = Store::new("import-target");
    let mut store = target.open();
    assert_eq!(
        store.import_rooms(&source.path(), 10.0),
        imported(2, 0, 3, 1, 0)
    );
    let rooms = store.rooms(None, READ_MAX).unwrap();
    let messages = store.tail("porch", 10).unwrap();
    assert_eq!(
        store.import_rooms(&source.path(), 11.0),
        Ok(Import::AlreadyImported)
    );
    drop(conn);
    fs::remove_file(source.path()).unwrap();
    assert_eq!(
        store.import_rooms(&source.path(), 11.0),
        Err("the store to import could not be opened".into())
    );
    assert_eq!(store.rooms(None, READ_MAX).unwrap(), rooms);
    assert_eq!(store.tail("porch", 10).unwrap(), messages);
    assert_eq!(import_count(&store), 1);
}

#[test]
fn only_versions_one_and_two_are_imported() {
    let target = Store::new("import-target");
    let mut store = target.open();
    for version in [0, 3, 4, 99] {
        let source = Store::new("import-version");
        fs::create_dir_all(source.path().parent().unwrap()).unwrap();
        let conn = Connection::open(source.path()).unwrap();
        if version != 0 {
            conn.execute_batch("CREATE TABLE schema_version (version INTEGER NOT NULL)")
                .unwrap();
            conn.execute("INSERT INTO schema_version VALUES (?1)", [version])
                .unwrap();
        }
        assert_eq!(
            store.import_rooms(&source.path(), 10.0),
            Err("the store to import is not a version this build can import".into()),
            "version {version}"
        );
        assert!(store.rooms(None, READ_MAX).unwrap().is_empty());
        assert_eq!(import_count(&store), 0);
    }
}

#[test]
fn invalid_rows_are_skipped_and_counted() {
    let source = Store::new("import-invalid");
    let conn = import_source(&source, 2);
    conn.execute_batch("PRAGMA ignore_check_constraints = ON;
        INSERT INTO rooms VALUES ('bad id', 'node-b', 'Bad', 1.0);
        INSERT INTO messages VALUES ('bad id', 1, 'node-b', 'human', 'Wren', 'lost', 1.0, NULL, 'post');
        INSERT INTO room_status VALUES ('bad id', 'lost', 'lost', 'Wren', 1.0, NULL, 'human');
        INSERT INTO messages VALUES ('porch', 11, 'node-b', 'human', 'Wren', '', 1.0, NULL, 'post');
        INSERT INTO messages VALUES ('porch', 12, 'node-b', 'human', 'Wren', 'bad', 1.0, NULL, 'nonsense');
        INSERT INTO room_status VALUES ('porch', 'gone', 'Old', 'Wren', 1.0, 10.0, 'human');").unwrap();
    conn.execute(
        "INSERT INTO room_status VALUES ('porch', 'long', ?1, 'Wren', 1.0, NULL, 'human')",
        ["x".repeat(300)],
    )
    .unwrap();
    let target = Store::new("import-target");
    let mut store = target.open();
    assert_eq!(
        store.import_rooms(&source.path(), 10.0),
        imported(2, 0, 3, 1, 6)
    );
    assert_eq!(store.rooms(None, READ_MAX).unwrap().len(), 2);
    assert_eq!(store.tail("porch", 20).unwrap().len(), 2);
    assert_eq!(store.status("porch", 10.0).unwrap().len(), 1);
    assert_eq!(
        store
            .conn()
            .query_row("SELECT skipped FROM imports", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        6
    );
}

#[test]
fn the_source_is_never_written() {
    let source = Store::new("import-readonly");
    let conn = import_source(&source, 2);
    let wal = source.path().with_file_name("rooms.db-wal");
    let before = (fs::read(source.path()).unwrap(), fs::read(&wal).unwrap());
    let target = Store::new("import-target");
    let mut store = target.open();
    assert_eq!(
        store.import_rooms(&source.path(), 10.0),
        imported(2, 0, 3, 1, 0)
    );
    assert_eq!(
        (fs::read(source.path()).unwrap(), fs::read(&wal).unwrap()),
        before
    );
    assert_eq!(schema_version(&conn), Ok(2));
}

#[test]
fn a_link_or_a_missing_source_is_refused() {
    let source = Store::new("import-paths");
    let _source = import_source(&source, 2);
    let target = Store::new("import-target");
    let mut store = target.open();
    let link = source.0.join("link");
    symlink(source.path(), &link).unwrap();
    for (path, error) in [
        (link, "the store to import could not be opened"),
        (
            source.0.join("missing"),
            "the store to import could not be opened",
        ),
        (
            source.0.clone(),
            "the store to import can be changed by another user",
        ),
        (
            PathBuf::from("relative.db"),
            "the store to import is not an absolute path",
        ),
    ] {
        assert_eq!(store.import_rooms(&path, 10.0), Err(error.into()));
        assert_eq!(import_count(&store), 0);
    }
}

#[test]
fn a_fifo_source_is_refused_without_blocking() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::sync::mpsc;

    let source = Store::new("import-fifo");
    fs::create_dir_all(&source.0).unwrap();
    let fifo = source.0.join("source.db");
    let path = CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: path is a valid NUL-terminated path for the duration of this call.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    let target = Store::new("import-target");
    let mut store = target.open();
    let (send, receive) = mpsc::channel();
    let source_path = fifo.clone();
    let worker = std::thread::spawn(move || {
        let _ = send.send(store.import_rooms(&source_path, 10.0));
    });
    let result = receive.recv_timeout(Duration::from_secs(2));
    if result.is_err() {
        // Release a blocked reader before asserting so the regression leaves no thread behind.
        let _writer = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo)
            .unwrap();
        let _ = receive.recv_timeout(Duration::from_secs(2)).unwrap();
    }
    worker.join().unwrap();
    assert!(
        result.is_ok(),
        "a FIFO source blocked import for more than 2 seconds"
    );
    assert_eq!(
        result.unwrap(),
        Err("the store to import can be changed by another user".into())
    );
}

#[test]
fn a_wal_source_includes_its_uncheckpointed_rows() {
    let source = Store::new("import-wal");
    let conn = import_source(&source, 2);
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
        .unwrap();
    let writer = Connection::open(source.path()).unwrap();
    writer
        .execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
        .unwrap();
    writer.execute_batch("INSERT INTO messages VALUES ('porch', 20, 'node-b', 'human', 'Wren', 'in the wal', 8.0, NULL, 'post')").unwrap();
    assert!(
        fs::metadata(source.path().with_file_name("rooms.db-wal"))
            .unwrap()
            .len()
            > 0
    );
    let target = Store::new("import-target");
    let mut store = target.open();
    assert_eq!(
        store.import_rooms(&source.path(), 10.0),
        imported(2, 0, 4, 1, 0)
    );
    assert_eq!(store.tail("porch", 10).unwrap()[2].body, "in the wal");
}

#[test]
fn a_failed_write_records_nothing() {
    let source = Store::new("import-rollback");
    let _source = import_source(&source, 2);
    let target = Store::new("import-target");
    let mut store = target.open();
    store.conn().execute_batch("CREATE TRIGGER refuse_import BEFORE INSERT ON messages BEGIN SELECT RAISE(ABORT, 'x'); END;").unwrap();
    assert_eq!(
        store.import_rooms(&source.path(), 10.0),
        Err(UNWRITABLE.into())
    );
    assert!(store.rooms(None, READ_MAX).unwrap().is_empty());
    assert_eq!(
        store
            .conn()
            .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(import_count(&store), 0);
    store
        .conn()
        .execute_batch("DROP TRIGGER refuse_import")
        .unwrap();
    assert_eq!(
        store.import_rooms(&source.path(), 10.0),
        imported(2, 0, 3, 1, 0)
    );
}

#[test]
fn a_version_three_store_migrates_to_the_newest_keeping_its_rows() {
    let target = Store::new("import-upgrade");
    let mut store = target.room();
    store
        .post("room", "node-a", &Author::human("Wren"), "kept", 2.0)
        .unwrap();
    store.conn().execute_batch(&format!("{BEFORE_SIZES} DELETE FROM schema_version; INSERT INTO schema_version VALUES (3); DROP INDEX messages_counted; ALTER TABLE room_status DROP COLUMN set_by_key; ALTER TABLE messages DROP COLUMN author_key; DROP TABLE IF EXISTS room_cache; DROP TABLE IF EXISTS room_pushes; DROP TABLE IF EXISTS remote_posts; DROP TABLE IF EXISTS remote_edits; DROP TABLE IF EXISTS imports; DROP TABLE IF EXISTS deliberations; DROP TABLE IF EXISTS held; DROP TABLE IF EXISTS room_participants; DROP TRIGGER room_network_immutable; ALTER TABLE rooms DROP COLUMN network; ALTER TABLE members DROP COLUMN network;")).unwrap();
    drop(store);
    let store = target.open();
    assert_eq!(schema_version(store.conn()), Ok(MIGRATIONS.len()));
    assert_eq!(store.tail("room", 10).unwrap()[0].body, "kept");
    assert_eq!(import_count(&store), 0);
}

#[test]
fn import_checks_time_plain_paths_and_canonical_parent_aliases() {
    use std::os::unix::ffi::OsStringExt;
    let source = Store::new("import-boundaries");
    let _source = import_source(&source, 2);
    let target = Store::new("import-target");
    let mut store = target.open();
    for now in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(
            store.import_rooms(&source.path(), now),
            Err("not a time".into())
        );
    }
    let non_plain = source.0.join(std::ffi::OsString::from_vec(vec![0xff]));
    assert_eq!(
        store.import_rooms(&non_plain, 10.0),
        Err("the store to import is not a plain path".into())
    );
    let alias = source.0.join("alias");
    symlink(source.path().parent().unwrap(), &alias).unwrap();
    assert_eq!(
        store.import_rooms(&alias.join(DB_FILE), 10.0),
        imported(2, 0, 3, 1, 0)
    );
    assert_eq!(
        store.import_rooms(&source.path(), 10.0),
        Ok(Import::AlreadyImported)
    );
    assert_eq!(import_count(&store), 1);
}

#[test]
fn unreadable_source_rows_and_versions_use_fixed_errors() {
    let source = Store::new("import-unreadable");
    let conn = import_source(&source, 2);
    let target = Store::new("import-target");
    let mut store = target.open();
    conn.execute_batch("DROP TABLE messages").unwrap();
    assert_eq!(
        store.import_rooms(&source.path(), 10.0),
        Err("the store to import is not a version this build can import".into())
    );
    conn.execute_batch("INSERT INTO schema_version VALUES (2)")
        .unwrap();
    assert_eq!(
        store.import_rooms(&source.path(), 10.0),
        Err("the store to import is not a version this build can import".into())
    );
    assert_eq!(import_count(&store), 0);
    assert!(store.rooms(None, READ_MAX).unwrap().is_empty());
}

#[test]
fn imported_fields_follow_the_shared_validation_rules() {
    for (sql, expected) in [
        (
            "UPDATE rooms SET home = '' WHERE id = 'porch'",
            imported(1, 0, 1, 0, 4),
        ),
        (
            "UPDATE rooms SET title = '' WHERE id = 'porch'",
            imported(1, 0, 1, 0, 4),
        ),
        (
            "UPDATE rooms SET created = 1e999 WHERE id = 'porch'",
            imported(1, 0, 1, 0, 4),
        ),
        (
            "UPDATE messages SET author_host = '' WHERE room = 'porch'",
            imported(2, 0, 1, 1, 2),
        ),
        (
            "UPDATE messages SET author_kind = 'Bad' WHERE room = 'porch'",
            imported(2, 0, 1, 1, 2),
        ),
        (
            "UPDATE messages SET author = '' WHERE room = 'porch'",
            imported(2, 0, 1, 1, 2),
        ),
        (
            "UPDATE messages SET body = replace(hex(zeroblob(4097)), '00', 'x') WHERE room = 'porch'",
            imported(2, 0, 1, 1, 2),
        ),
        (
            "UPDATE messages SET sent_at = 1e999 WHERE room = 'porch'",
            imported(2, 0, 1, 1, 2),
        ),
        (
            "UPDATE messages SET delivered_at = 1e999 WHERE room = 'porch'",
            imported(2, 0, 1, 1, 2),
        ),
        (
            "UPDATE room_status SET key = 'bad key'",
            imported(2, 0, 3, 0, 1),
        ),
        ("UPDATE room_status SET line = ''", imported(2, 0, 3, 0, 1)),
        (
            "UPDATE room_status SET set_by = ''",
            imported(2, 0, 3, 0, 1),
        ),
        (
            "UPDATE room_status SET set_by_kind = 'Bad'",
            imported(2, 0, 3, 0, 1),
        ),
        (
            "UPDATE room_status SET set_at = 1e999",
            imported(2, 0, 3, 0, 1),
        ),
        (
            "UPDATE room_status SET expires_at = 1e999",
            imported(2, 0, 3, 0, 1),
        ),
    ] {
        let source = Store::new("import-fields");
        let conn = import_source(&source, 2);
        conn.execute_batch("PRAGMA ignore_check_constraints = ON")
            .unwrap();
        conn.execute_batch(sql).unwrap();
        let target = Store::new("import-target");
        let mut store = target.open();
        assert_eq!(store.import_rooms(&source.path(), 10.0), expected, "{sql}");
    }
}

#[test]
fn a_source_writable_by_another_user_is_refused() {
    let source = Store::new("import-writable");
    let _conn = import_source(&source, 2);
    fs::set_permissions(source.path(), fs::Permissions::from_mode(0o666)).unwrap();
    let target = Store::new("import-target");
    let mut store = target.open();
    assert_eq!(
        store.import_rooms(&source.path(), 10.0),
        Err("the store to import can be changed by another user".into())
    );
    assert_eq!(import_count(&store), 0);
    assert!(store.rooms(None, READ_MAX).unwrap().is_empty());
}

#[test]
fn a_case_alias_is_already_imported() {
    let source = Store::new("import-case");
    let conn = import_source(&source, 2);
    fs::write(source.0.join("a"), b"").unwrap();
    if !source.0.join("A").exists() {
        return;
    }
    drop(conn);
    let target = Store::new("import-target");
    let mut store = target.open();
    assert!(matches!(
        store.import_rooms(&source.path(), 10.0),
        Ok(Import::Imported(_))
    ));
    assert_eq!(
        store.import_rooms(&source.path().with_file_name("ROOMS.DB"), 10.0),
        Ok(Import::AlreadyImported)
    );
    assert_eq!(import_count(&store), 1);
}

#[test]
fn a_hard_link_is_already_imported() {
    let source = Store::new("import-hard-link");
    drop(import_source(&source, 2));
    let alias = source.0.join("alias.db");
    fs::hard_link(source.path(), &alias).unwrap();
    let target = Store::new("import-target");
    let mut store = target.open();
    assert!(matches!(
        store.import_rooms(&source.path(), 10.0),
        Ok(Import::Imported(_))
    ));
    assert_eq!(
        store.import_rooms(&alias, 10.0),
        Ok(Import::AlreadyImported)
    );
    assert_eq!(import_count(&store), 1);
}

#[test]
fn a_hard_link_to_this_store_is_refused() {
    let target = Store::new("import-self");
    let mut store = target.open();
    let alias = target.0.join("alias.db");
    fs::hard_link(target.path(), &alias).unwrap();
    assert_eq!(
        store.import_rooms(&alias, 10.0),
        Err("the store to import is this store".into())
    );
    assert_eq!(import_count(&store), 0);
}

#[test]
fn the_source_deadline_rolls_back_the_import() {
    let source = Store::new("import-deadline");
    let conn = import_source(&source, 2);
    conn.execute_batch("WITH RECURSIVE n(i) AS (SELECT 100 UNION ALL SELECT i+1 FROM n WHERE i<2099)
        INSERT INTO messages SELECT 'porch', i, 'node-b', 'human', 'Wren', 'hello', 1.0, NULL, 'post' FROM n;").unwrap();
    let target = Store::new("import-target");
    let mut store = target.open();
    // The source holds 2,003 messages, and passing the cap answers "too large". So these two
    // answers place the stop after the first 100 messages and before the last, by no clock.
    for (cap, refusal) in [
        (100, "the store to import is too large"),
        (2_002, "the store to import could not be read"),
    ] {
        assert_eq!(
            store.import_rooms_with_deadline(&source.path(), 10.0, Duration::ZERO, cap),
            Err(refusal.into())
        );
        assert_eq!(import_count(&store), 0);
        assert!(store.rooms(None, READ_MAX).unwrap().is_empty());
    }
    // With time left, the same store comes in whole.
    assert_eq!(
        store.import_rooms_with_deadline(&source.path(), 10.0, Duration::from_secs(600), 2_003),
        imported(2, 0, 2_003, 1, 0)
    );
}

#[test]
fn a_recursive_rooms_view_is_refused_before_reading() {
    let source = Store::new("import-view");
    let conn = import_source(&source, 2);
    conn.execute_batch(
        "DROP TABLE rooms;
        CREATE VIEW rooms AS WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n)
        SELECT 'porch' AS id, 'node-b' AS home, 'Porch' AS title, i * 1.0 AS created FROM n;",
    )
    .unwrap();
    let target = Store::new("import-target");
    let mut store = target.open();
    // A read of the view runs until the deadline and answers "could not be read", so the
    // refusal's text proves the view was never read; the bound sits well under the deadline.
    let began = Instant::now();
    assert_eq!(
        store.import_rooms_with_deadline(&source.path(), 10.0, Duration::from_secs(10), 1_000_000),
        Err("the store to import is not a version this build can import".into())
    );
    assert!(began.elapsed() < Duration::from_secs(5));
    assert_eq!(import_count(&store), 0);
    assert!(store.rooms(None, READ_MAX).unwrap().is_empty());
}

#[test]
fn an_oversized_source_value_rolls_back_the_import() {
    let source = Store::new("import-large-value");
    let conn = import_source(&source, 2);
    conn.execute(
        "UPDATE messages SET body = ?1 WHERE room = 'yard'",
        ["x".repeat(2 << 20)],
    )
    .unwrap();
    let target = Store::new("import-target");
    let mut store = target.open();
    assert_eq!(
        store.import_rooms(&source.path(), 10.0),
        Err("the store to import could not be read".into())
    );
    assert_eq!(import_count(&store), 0);
    assert!(store.rooms(None, READ_MAX).unwrap().is_empty());
}

#[test]
fn the_source_message_cap_rolls_back_the_import() {
    let source = Store::new("import-cap");
    let conn = import_source(&source, 2);
    conn.execute_batch("INSERT INTO messages VALUES ('yard', 3, 'node-c', 'human', 'Wren', 'fourth', 8.0, NULL, 'post')").unwrap();
    let target = Store::new("import-target");
    let mut store = target.open();
    assert_eq!(
        store.import_rooms_with_deadline(&source.path(), 10.0, Duration::from_secs(30), 3),
        Err("the store to import is too large".into())
    );
    assert_eq!(import_count(&store), 0);
    assert!(store.rooms(None, READ_MAX).unwrap().is_empty());
}

#[test]
fn a_checkpoint_empties_the_wal_while_the_store_stays_open() {
    let fixture = Store::new("checkpoint");
    let store = fixture.room();
    let rooms = store.rooms(None, READ_MAX).unwrap();
    let wal = fixture.path().with_file_name("rooms.db-wal");
    assert!(fs::metadata(&wal).unwrap().len() > 0);
    assert_eq!(
        checkpoint_store(&fixture.path(), Duration::from_secs(1)),
        Ok(())
    );
    assert_eq!(fs::metadata(&wal).unwrap().len(), 0);
    let reopened = fixture.open();
    assert_eq!(reopened.rooms(None, READ_MAX).unwrap(), rooms);
}

#[test]
fn a_checkpoint_never_creates_a_missing_store() {
    let fixture = Store::new("checkpoint-missing");
    fs::create_dir_all(fixture.path().parent().unwrap()).unwrap();
    assert!(checkpoint_store(&fixture.path(), Duration::from_secs(1)).is_err());
    assert!(!fixture.path().exists());
}

#[test]
fn a_snapshot_restores_rooms_messages_and_schema_without_migrating() {
    let fixture = Store::new("snapshot");
    let mut store = fixture.room();
    store
        .post("room", "node-a", &Author::human("Wren"), "first", 2.0)
        .unwrap();
    store
        .post("room", "node-a", &Author::human("Wren"), "second", 3.0)
        .unwrap();
    let rooms = store.rooms(None, READ_MAX).unwrap();
    let messages = store.tail("room", 10).unwrap();
    assert_eq!(schema_version(store.conn()), Ok(MIGRATIONS.len()));
    let snapshot = fixture.0.join("snapshot.db");
    assert_eq!(snapshot_store(&fixture.path(), &snapshot), Ok(()));
    assert_eq!(
        fs::metadata(&snapshot).unwrap().permissions().mode() & 0o777,
        0o600
    );
    store
        .conn()
        .execute_batch("UPDATE schema_version SET version = version + 1; DELETE FROM rooms")
        .unwrap();
    drop(store);
    assert_eq!(
        RoomStore::open(&fixture.path()).map(|_| ()),
        Err("the room store is newer than this build".into())
    );
    for suffix in ["-wal", "-shm"] {
        fs::write(
            fixture.path().with_file_name(format!("rooms.db{suffix}")),
            b"stale",
        )
        .unwrap();
    }
    assert_eq!(restore_store(&snapshot, &fixture.path()), Ok(()));
    assert!(!snapshot.exists());
    for suffix in ["-wal", "-shm"] {
        assert!(
            !fixture
                .path()
                .with_file_name(format!("rooms.db{suffix}"))
                .exists()
        );
    }
    let restored = fixture.open();
    assert_eq!(schema_version(restored.conn()), Ok(MIGRATIONS.len()));
    assert_eq!(restored.rooms(None, READ_MAX).unwrap(), rooms);
    assert_eq!(restored.tail("room", 10).unwrap(), messages);
}

#[test]
fn an_existing_snapshot_is_refused_even_when_empty_or_linked() {
    let fixture = Store::new("snapshot-existing");
    let _store = fixture.room();
    let snapshot = fixture.0.join("snapshot.db");
    fs::write(&snapshot, b"").unwrap();
    assert_eq!(
        snapshot_store(&fixture.path(), &snapshot),
        Err("the snapshot already exists".into())
    );
    fs::remove_file(&snapshot).unwrap();
    symlink(fixture.0.join("missing"), &snapshot).unwrap();
    assert_eq!(
        snapshot_store(&fixture.path(), &snapshot),
        Err("the snapshot already exists".into())
    );
}

#[test]
fn a_symlinked_snapshot_is_refused_before_touching_the_store() {
    let fixture = Store::new("snapshot-link");
    drop(fixture.room());
    let before = fs::read(fixture.path()).unwrap();
    let snapshot = fixture.0.join("snapshot.db");
    symlink(fixture.path(), &snapshot).unwrap();
    let wal = fixture.path().with_file_name("rooms.db-wal");
    fs::write(&wal, b"keep").unwrap();
    assert_eq!(
        restore_store(&snapshot, &fixture.path()),
        Err("the snapshot is not a file".into())
    );
    assert_eq!(fs::read(fixture.path()).unwrap(), before);
    assert_eq!(fs::read(wal).unwrap(), b"keep");
}

#[test]
fn snapshotting_a_missing_store_does_not_create_it() {
    let fixture = Store::new("snapshot-missing");
    fs::create_dir_all(&fixture.0).unwrap();
    let snapshot = fixture.0.join("snapshot.db");
    assert_eq!(
        snapshot_store(&fixture.path(), &snapshot),
        Err("the room store could not be opened".into())
    );
    assert!(!fixture.path().exists());
    assert!(!snapshot.exists());
}

#[test]
fn a_deadline_during_the_version_query_uses_the_read_error() {
    let source = Store::new("import-schema-deadline");
    let conn = import_source(&source, 2);
    conn.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<10000)
        INSERT INTO schema_version SELECT 2 FROM n",
    )
    .unwrap();
    let target = Store::new("import-target");
    let mut store = target.open();
    assert_eq!(
        store.import_rooms_with_deadline(&source.path(), 10.0, Duration::ZERO, 1_000_000),
        Err("the store to import could not be read".into())
    );
    assert_eq!(import_count(&store), 0);
    assert!(store.rooms(None, READ_MAX).unwrap().is_empty());
}

#[test]
fn unsafe_import_side_files_are_refused() {
    for linked in [true, false] {
        let source = Store::new("unsafe-side");
        drop(import_source(&source, 2));
        let wal = source.path().with_file_name("rooms.db-wal");
        if linked {
            symlink(source.path(), &wal).unwrap();
        } else {
            fs::write(&wal, b"").unwrap();
            fs::set_permissions(&wal, fs::Permissions::from_mode(0o666)).unwrap();
        }
        let target = Store::new("import-target");
        let mut store = target.open();
        assert_eq!(
            store.import_rooms(&source.path(), 10.0),
            Err("the store to import can be changed by another user".into()),
            "linked={linked}"
        );
        assert!(store.rooms(None, READ_MAX).unwrap().is_empty());
        assert_eq!(import_count(&store), 0);
    }
}

#[test]
fn a_fifo_import_journal_is_refused_without_blocking() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let source = Store::new("import-journal-fifo");
    drop(import_source(&source, 2));
    let journal = source.path().with_file_name("rooms.db-journal");
    let path = CString::new(journal.as_os_str().as_bytes()).unwrap();
    // SAFETY: path is a valid NUL-terminated path in our test folder.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    let target = Store::new("import-target");
    let mut store = target.open();
    let began = Instant::now();
    assert_eq!(
        store.import_rooms(&source.path(), 10.0),
        Err("the store to import can be changed by another user".into())
    );
    assert!(began.elapsed() < Duration::from_secs(1));
    assert_eq!(import_count(&store), 0);
}

#[test]
fn unsafe_import_folders_are_refused() {
    for mode in [0o1777, 0o777] {
        let source = Store::new("unsafe-folder");
        drop(import_source(&source, 2));
        let folder = source.path().parent().unwrap().to_owned();
        fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
        let target = Store::new("import-target");
        let mut store = target.open();
        let result = store.import_rooms(&source.path(), 10.0);
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            result,
            Err("the store to import can be changed by another user".into()),
            "mode={mode:o}"
        );
        assert!(store.rooms(None, READ_MAX).unwrap().is_empty());
        assert_eq!(import_count(&store), 0);
    }
}

#[test]
fn checking_a_fifo_store_version_is_refused_without_blocking() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let fixture = Store::new("version-fifo");
    fs::create_dir_all(fixture.path().parent().unwrap()).unwrap();
    let path = CString::new(fixture.path().as_os_str().as_bytes()).unwrap();
    // SAFETY: path is a valid NUL-terminated path in our test folder.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    let began = Instant::now();
    assert_eq!(store_is_newer(&fixture.path()), Err(UNREADABLE.into()));
    assert!(began.elapsed() < Duration::from_secs(1));
}

#[test]
fn checking_store_versions_never_changes_the_file() {
    let fixture = Store::new("version-check");
    assert_eq!(store_is_newer(&fixture.path()), Ok(false));
    assert!(!fixture.path().exists());
    drop(fixture.open());
    let before = fs::read(fixture.path()).unwrap();
    assert_eq!(store_is_newer(&fixture.path()), Ok(false));
    assert_eq!(fs::read(fixture.path()).unwrap(), before);
    let conn = Connection::open(fixture.path()).unwrap();
    conn.execute("UPDATE schema_version SET version = version + 1", [])
        .unwrap();
    drop(conn);
    let before = fs::read(fixture.path()).unwrap();
    assert_eq!(store_is_newer(&fixture.path()), Ok(true));
    assert_eq!(fs::read(fixture.path()).unwrap(), before);
}

#[test]
fn an_older_store_is_told_from_a_current_one_without_changing_it() {
    let fixture = Store::new("version-older");
    assert_eq!(store_is_older(&fixture.path()), Ok(false));
    assert!(!fixture.path().exists());
    drop(fixture.open());
    assert_eq!(store_is_older(&fixture.path()), Ok(false));
    for (step, answer) in [("- 1", Ok(true)), ("+ 2", Err(NEWER.to_owned()))] {
        let conn = Connection::open(fixture.path()).unwrap();
        conn.execute(
            &format!("UPDATE schema_version SET version = version {step}"),
            [],
        )
        .unwrap();
        drop(conn);
        let before = fs::read(fixture.path()).unwrap();
        assert_eq!(store_is_older(&fixture.path()), answer);
        assert_eq!(fs::read(fixture.path()).unwrap(), before);
    }
}

#[test]
fn registered_tracks_apps_even_without_members() {
    let fixture = Store::new("registered");
    let mut store = fixture.open();
    assert_eq!(store.registered("lantern"), Ok(false));
    store.register("lantern", "1.0", &[], 1.0).unwrap();
    assert_eq!(store.registered("lantern"), Ok(true));
    assert_eq!(store.registered("meadow"), Ok(false));
}

#[test]
fn deliberation_records_open_their_room_and_change_only_with_a_turn() {
    let dir = Store::new("deliberation");
    let mut store = dir.open();
    store
        .create_room("plain", "node-a", "Plain", 1.0, "local")
        .unwrap();
    store
        .create_deliberation("council", "node-a", "Council", "{\"r\":0}", 2.0, "local")
        .unwrap();
    assert_eq!(
        store
            .create_deliberation("council", "node-a", "Again", "{}", 3.0, "local")
            .unwrap_err(),
        "the room already exists"
    );
    assert_eq!(
        store
            .create_deliberation("plain", "node-a", "Plain", "{}", 3.0, "local")
            .unwrap_err(),
        "the room already exists"
    );
    assert_eq!(store.deliberation("plain").unwrap(), None);
    assert_eq!(store.room("council").unwrap().unwrap().title, "Council");
    assert_eq!(
        store.deliberation("council").unwrap().as_deref(),
        Some("{\"r\":0}")
    );
    let seq = store
        .post_turn(
            "council",
            "node-a",
            &author(),
            "turn",
            |_| Ok("{\"r\":1}".into()),
            4.0,
        )
        .unwrap();
    assert_eq!(seq, 1);
    assert_eq!(store.tail("council", 10).unwrap()[0].body, "turn");
    assert_eq!(
        store.deliberation("council").unwrap().as_deref(),
        Some("{\"r\":1}")
    );
    assert_eq!(
        store
            .post_turn(
                "plain",
                "node-a",
                &author(),
                "turn",
                |_| Ok("{}".into()),
                5.0
            )
            .unwrap_err(),
        "not a deliberation"
    );
    assert!(store.tail("plain", 10).unwrap().is_empty());
    assert_eq!(
        store
            .post_turn(
                "council",
                "node-a",
                &author(),
                "",
                |_| Ok("{\"r\":2}".into()),
                6.0
            )
            .unwrap_err(),
        MESSAGE_INVALID
    );
    assert_eq!(
        store.deliberation("council").unwrap().as_deref(),
        Some("{\"r\":1}")
    );
}

#[test]
fn a_record_is_replaced_without_a_post_only_in_a_deliberation() {
    let dir = Store::new("deliberation-replace");
    let mut store = dir.open();
    store
        .create_room("plain", "node-a", "Plain", 1.0, "local")
        .unwrap();
    store
        .create_deliberation("council", "node-a", "Council", "{\"r\":0}", 2.0, "local")
        .unwrap();
    store.replace_deliberation("council", "{\"r\":1}").unwrap();
    assert_eq!(
        store.deliberation("council").unwrap().as_deref(),
        Some("{\"r\":1}")
    );
    assert!(store.tail("council", 10).unwrap().is_empty());
    assert_eq!(
        store.replace_deliberation("plain", "{}").unwrap_err(),
        "not a deliberation"
    );
    assert_eq!(store.deliberation("plain").unwrap(), None);
}

#[test]
fn a_turn_whose_post_fails_keeps_the_old_record() {
    let dir = Store::new("deliberation-atomic");
    let mut store = dir.open();
    store
        .create_deliberation("council", "node-a", "Council", "{\"r\":0}", 1.0, "local")
        .unwrap();
    store
        .conn()
        .execute(
            "INSERT INTO messages (room, seq, author_host, author_kind, author, body, sent_at) VALUES ('council', ?1, 'node-a', 'human', 'sam', 'last', 1.0)",
            [i64::MAX],
        )
        .unwrap();
    assert!(
        store
            .post_turn(
                "council",
                "node-a",
                &author(),
                "turn",
                |_| Ok("{\"r\":1}".into()),
                2.0
            )
            .is_err()
    );
    assert_eq!(
        store.deliberation("council").unwrap().as_deref(),
        Some("{\"r\":0}")
    );
}

#[test]
fn network_migration_keeps_existing_rooms_local() {
    let fixture = Store::new("network-migration");
    fs::create_dir_all(fixture.path().parent().unwrap()).unwrap();
    let conn = Connection::open(fixture.path()).unwrap();
    for version in 0..5 {
        conn.execute_batch(&migration_sql(version)).unwrap();
    }
    conn.execute_batch(
        "INSERT INTO schema_version VALUES (5);
        INSERT INTO rooms VALUES ('porch', 'node-a', 'Porch', 1.0);
        INSERT INTO rooms VALUES ('yard', 'node-b', 'Yard', 2.0);",
    )
    .unwrap();
    drop(conn);
    let store = fixture.open();
    let networks: Vec<String> = store
        .conn()
        .prepare("SELECT network FROM rooms ORDER BY id")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(networks, ["local", "local"]);
    assert_eq!(schema_version(store.conn()), Ok(MIGRATIONS.len()));
}

#[test]
fn room_network_rejects_invalid_values() {
    let fixture = Store::new("network-invalid");
    let store = fixture.open();
    for network in [
        "",
        "remote",
        &"a".repeat(63),
        &"a".repeat(65),
        &"A".repeat(64),
        &format!("{}g", "a".repeat(63)),
    ] {
        assert!(store.conn().execute("INSERT INTO rooms (id, home, title, created, network) VALUES ('room', 'node-a', 'Room', 1.0, ?1)", [network]).is_err(), "{network}");
    }
    assert!(store.rooms(None, READ_MAX).unwrap().is_empty());
}

#[test]
fn room_network_is_immutable() {
    let fixture = Store::new("network-immutable");
    let store = fixture.room();
    for network in ["local", &"a".repeat(64)] {
        let error = store
            .conn()
            .execute("UPDATE rooms SET network = ?1 WHERE id = 'room'", [network])
            .unwrap_err();
        assert!(error.to_string().contains("the room network cannot change"));
    }
    let network: String = store
        .conn()
        .query_row("SELECT network FROM rooms WHERE id = 'room'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(network, "local");
    store
        .conn()
        .execute(
            "UPDATE rooms SET title = 'Another title' WHERE id = 'room'",
            [],
        )
        .unwrap();
}

#[test]
fn rooms_keep_the_network_they_are_opened_with() {
    let fixture = Store::new("network-create");
    let network = "a".repeat(64);
    let mut store = fixture.open();
    store
        .create_room("plain", "node-a", "Plain", 1.0, &network)
        .unwrap();
    store
        .create_deliberation("council", "node-a", "Council", "{}", 2.0, &network)
        .unwrap();
    store
        .ensure_room("imported", "node-a", "Imported", 3.0)
        .unwrap();
    drop(store);
    let store = fixture.open();
    for id in ["council", "plain"] {
        let stored: String = store
            .conn()
            .query_row("SELECT network FROM rooms WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(stored, network);
        assert_eq!(store.room(id).unwrap().unwrap().network, network);
    }
    let local: String = store
        .conn()
        .query_row(
            "SELECT network FROM rooms WHERE id = 'imported'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(local, "local");
    assert_eq!(
        store
            .rooms(None, READ_MAX)
            .unwrap()
            .into_iter()
            .map(|row| (row.id, row.network))
            .collect::<Vec<_>>(),
        [
            ("council".into(), network.clone()),
            ("imported".into(), "local".into()),
            ("plain".into(), network)
        ]
    );
}

#[test]
fn import_never_merges_into_a_network_room() {
    let source = Store::new("import-source");
    let _source = import_source(&source, 2);
    let target = Store::new("import-target");
    let mut store = target.open();
    let network = "ab".repeat(32);
    store
        .create_room("porch", "node-a", "Here", 0.0, &network)
        .unwrap();
    store
        .post("porch", "node-a", &Author::human("Wren"), "kept", 1.0)
        .unwrap();
    store
        .set_status(
            "porch",
            "busy",
            "Kept",
            "node-a",
            &Author::human("Wren"),
            None,
            2.0,
        )
        .unwrap();
    let room = store.room("porch").unwrap();
    let messages = store.tail("porch", 10).unwrap();
    let statuses = store.status("porch", 10.0).unwrap();
    assert_eq!(
        store.import_rooms(&source.path(), 10.0),
        imported(1, 0, 1, 0, 4)
    );
    assert_eq!(store.room("porch").unwrap(), room);
    assert_eq!(store.tail("porch", 10).unwrap(), messages);
    assert_eq!(store.status("porch", 10.0).unwrap(), statuses);
    assert_eq!(store.room("yard").unwrap().unwrap().network, "local");
    assert_eq!(store.tail("yard", 10).unwrap().len(), 1);
    assert_eq!(
        store.import_rooms(&source.path(), 11.0),
        Ok(Import::AlreadyImported)
    );
}

#[test]
fn delete_network_rooms_deletes_only_selected_network_and_cascades() {
    let fixture = Store::new("delete-network");
    let mut store = fixture.open();
    let network = "ab".repeat(32);
    let other = "cd".repeat(32);
    for (room, network) in [
        ("panel", network.as_str()),
        ("second", network.as_str()),
        ("other", other.as_str()),
        ("local", "local"),
    ] {
        store
            .create_deliberation(room, "node-a", room, "{\"round\":0}", 1.0, network)
            .unwrap();
        store
            .post(room, "node-a", &Author::human("wren"), "kept", 2.0)
            .unwrap();
        store
            .set_status(
                room,
                "busy",
                "working",
                "node-a",
                &Author::human("wren"),
                None,
                3.0,
            )
            .unwrap();
    }
    assert_eq!(store.holds_rooms_of(&network), Ok(true));
    assert_eq!(store.delete_network_rooms(&network).unwrap(), 2);
    assert_eq!(store.holds_rooms_of(&network), Ok(false));
    assert_eq!(store.holds_rooms_of(&other), Ok(true));
    for room in ["panel", "second"] {
        assert!(store.room(room).unwrap().is_none());
        assert!(store.since(room, 0, 500).unwrap().is_empty());
        assert!(store.status(room, 4.0).unwrap().is_empty());
        assert!(store.deliberation(room).unwrap().is_none());
    }
    for room in ["other", "local"] {
        assert!(store.room(room).unwrap().is_some());
        assert_eq!(store.since(room, 0, 500).unwrap().len(), 2);
        assert_eq!(store.status(room, 4.0).unwrap().len(), 1);
        assert_eq!(
            store.deliberation(room).unwrap().as_deref(),
            Some("{\"round\":0}")
        );
    }
    assert_eq!(store.delete_network_rooms(&network).unwrap(), 0);
}

#[test]
fn delete_network_rooms_refuses_local_without_writes() {
    let fixture = Store::new("delete-local-network");
    let mut store = fixture.room();
    store
        .post("room", "node-a", &Author::human("wren"), "kept", 2.0)
        .unwrap();
    assert!(store.delete_network_rooms("local").is_err());
    assert!(store.room("room").unwrap().is_some());
    assert_eq!(store.since("room", 0, 500).unwrap().len(), 1);
}

#[test]
fn member_posts_number_after_existing_messages_and_keep_delivery_details() {
    let fixture = Store::new("member-post");
    let mut store = fixture.open();
    let network = "a".repeat(64);
    store
        .create_room("room", "node-a", "Room", 1.0, &network)
        .unwrap();
    store
        .post("room", "node-a", &author(), "first", 2.0)
        .unwrap();
    assert_eq!(
        store.post_from_member(
            "room",
            &network,
            "node-a",
            &"b".repeat(64),
            &"c".repeat(32),
            "node-b",
            &Author::human("wren"),
            "remote",
            3.0,
            4.0
        ),
        Ok(2)
    );
    let messages = store.tail("room", 10).unwrap();
    assert_eq!(
        messages[1],
        Message {
            seq: 2,
            kind: MessageKind::Post,
            author_host: "node-b".into(),
            author: Author::human("wren"),
            body: "remote".into(),
            sent_at: 3.0,
            delivered_at: Some(4.0)
        }
    );
}

#[test]
fn member_post_retries_are_identified_by_sender_and_id_without_writes() {
    let fixture = Store::new("member-retries");
    let mut store = fixture.open();
    let network = "a".repeat(64);
    store
        .create_room("room", "node-a", "Room", 1.0, &network)
        .unwrap();
    let sender = "b".repeat(64);
    let id = "c".repeat(32);
    assert_eq!(
        store.post_from_member(
            "room",
            &network,
            "node-a",
            &sender,
            &id,
            "node-b",
            &author(),
            "first",
            2.0,
            3.0
        ),
        Ok(1)
    );
    let changes = store.conn.total_changes();
    assert_eq!(
        store.post_from_member(
            "room",
            &network,
            "node-a",
            &sender,
            &id,
            "changed",
            &author(),
            "changed",
            9.0,
            10.0
        ),
        Ok(1)
    );
    assert_eq!(store.conn.total_changes(), changes);
    assert_eq!(store.tail("room", 10).unwrap().len(), 1);
    assert_eq!(
        store.post_from_member(
            "room",
            &network,
            "node-a",
            &"d".repeat(64),
            &id,
            "node-c",
            &author(),
            "second",
            4.0,
            5.0
        ),
        Ok(2)
    );
}

#[test]
fn member_posts_require_the_room_home_and_nonlocal_network_without_writes() {
    let fixture = Store::new("member-scope");
    let mut store = fixture.open();
    let network = "a".repeat(64);
    for (room, home, net) in [
        ("local", "node-a", "local"),
        ("other-network", "node-a", &"d".repeat(64)),
        ("other-home", "node-b", &network),
        ("right", "node-a", &network),
    ] {
        store.create_room(room, home, "Room", 1.0, net).unwrap();
    }
    for (room, net) in [
        ("local", network.as_str()),
        ("local", "local"),
        ("other-network", network.as_str()),
        ("other-home", network.as_str()),
        ("missing", network.as_str()),
        ("right", "local"),
    ] {
        let changes = store.conn.total_changes();
        assert_eq!(
            store.post_from_member(
                room,
                net,
                "node-a",
                &"b".repeat(64),
                &"c".repeat(32),
                "node-b",
                &author(),
                "post",
                2.0,
                3.0
            ),
            Err("no such room".into()),
            "{room} {net}"
        );
        assert_eq!(store.conn.total_changes(), changes);
    }
}

#[test]
fn member_post_ids_expire_after_two_days_and_can_be_numbered_again() {
    let fixture = Store::new("member-prune");
    let mut store = fixture.open();
    let network = "a".repeat(64);
    store
        .create_room("room", "node-a", "Room", 1.0, &network)
        .unwrap();
    let sender = "b".repeat(64);
    let id = "c".repeat(32);
    assert_eq!(
        store.post_from_member(
            "room",
            &network,
            "node-a",
            &sender,
            &id,
            "node-b",
            &author(),
            "first",
            2.0,
            3.0
        ),
        Ok(1)
    );
    assert_eq!(
        store.post_from_member(
            "room",
            &network,
            "node-a",
            &sender,
            &"d".repeat(32),
            "node-b",
            &author(),
            "second",
            2.0,
            3.0 + 48.0 * 3600.0
        ),
        Ok(2)
    );
    let count = || {
        store
            .conn
            .query_row(
                "SELECT COUNT(*) FROM remote_posts WHERE id = ?1",
                [&id],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
    };
    assert_eq!(count(), 1, "the exact boundary remains deduplicated");
    assert_eq!(
        store.post_from_member(
            "room",
            &network,
            "node-a",
            &sender,
            &"e".repeat(32),
            "node-b",
            &author(),
            "third",
            2.0,
            4.0 + 48.0 * 3600.0
        ),
        Ok(3)
    );
    let count: i64 = store
        .conn
        .query_row(
            "SELECT COUNT(*) FROM remote_posts WHERE id = ?1",
            [&id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
    assert_eq!(
        store.post_from_member(
            "room",
            &network,
            "node-a",
            &sender,
            &id,
            "node-b",
            &author(),
            "again",
            2.0,
            5.0 + 48.0 * 3600.0
        ),
        Ok(4)
    );
    assert_eq!(store.tail("room", 10).unwrap().len(), 4);
}

#[test]
fn member_post_migration_keeps_the_previous_store_and_messages() {
    let fixture = Store::new("member-migration");
    fs::create_dir_all(fixture.path().parent().unwrap()).unwrap();
    let conn = Connection::open(fixture.path()).unwrap();
    for version in 0..6 {
        conn.execute_batch(&migration_sql(version)).unwrap();
    }
    conn.execute_batch("INSERT INTO schema_version VALUES (6); INSERT INTO rooms VALUES ('room', 'node-a', 'Room', 1.0, 'local'); INSERT INTO messages VALUES ('room', 1, 'node-a', 'human', 'wren', 'kept', 2.0, NULL, 'post');").unwrap();
    drop(conn);
    let store = fixture.open();
    let exists: bool = store
        .conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'remote_posts')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(exists, "the previous store gains the remote post index");
    assert_eq!(schema_version(store.conn()), Ok(MIGRATIONS.len()));
    assert_eq!(store.room("room").unwrap().unwrap().network, "local");
    assert_eq!(store.tail("room", 10).unwrap()[0].body, "kept");
}

#[test]
fn member_posts_clean_before_writing_and_roll_back_failed_deduplication() {
    let fixture = Store::new("member-atomic");
    let mut store = fixture.open();
    let network = "a".repeat(64);
    store
        .create_room("room", "node-a", "Room", 1.0, &network)
        .unwrap();
    for (who, body, expected) in [
        (Author::human("wren"), "\0", MESSAGE_INVALID),
        (Author::human("\0"), "post", "not a name"),
        (Author::member("BAD", "wren"), "post", "not a member kind"),
    ] {
        assert_eq!(
            store.post_from_member(
                "room",
                &network,
                "node-a",
                &"b".repeat(64),
                &"c".repeat(32),
                "node-b",
                &who,
                body,
                2.0,
                3.0
            ),
            Err(expected.into())
        );
        assert!(store.tail("room", 10).unwrap().is_empty());
    }
    assert_eq!(
        store.post_from_member(
            "room",
            &network,
            "node-a",
            "bad",
            &"c".repeat(32),
            "node-b",
            &author(),
            "post",
            2.0,
            3.0
        ),
        Err(UNWRITABLE.into())
    );
    assert!(store.tail("room", 10).unwrap().is_empty());
    assert_eq!(
        store.post_from_member(
            "room",
            &network,
            "node-a",
            &"b".repeat(64),
            &"c".repeat(32),
            "node-b",
            &author(),
            "\0post",
            2.0,
            3.0
        ),
        Ok(1)
    );
    assert_eq!(store.tail("room", 10).unwrap()[0].body, "post");
    store.delete_network_rooms(&network).unwrap();
    let count: i64 = store
        .conn
        .query_row("SELECT COUNT(*) FROM remote_posts", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        count, 0,
        "forgetting a network cascades to the post identifiers"
    );
}

#[test]
fn member_post_retries_refuse_the_local_network_without_writes() {
    let fixture = Store::new("member-local-retry");
    let mut store = fixture.open();
    let network = "a".repeat(64);
    let sender = "b".repeat(64);
    let id = "c".repeat(32);
    store
        .create_room("room", "node-a", "Room", 1.0, &network)
        .unwrap();
    assert_eq!(
        store.post_from_member(
            "room",
            &network,
            "node-a",
            &sender,
            &id,
            "node-b",
            &author(),
            "post",
            2.0,
            3.0
        ),
        Ok(1)
    );
    let changes = store.conn.total_changes();
    assert_eq!(
        store.post_from_member(
            "room",
            "local",
            "node-a",
            &sender,
            &id,
            "node-b",
            &author(),
            "post",
            2.0,
            4.0
        ),
        Err("no such room".into())
    );
    assert_eq!(store.conn.total_changes(), changes);
    assert_eq!(store.tail("room", 10).unwrap().len(), 1);
}

#[test]
fn member_post_ids_cannot_move_between_rooms() {
    let fixture = Store::new("member-room-reuse");
    let mut store = fixture.open();
    let network = "a".repeat(64);
    for room in ["first", "second"] {
        store
            .create_room(room, "node-a", room, 1.0, &network)
            .unwrap();
    }
    let post = |store: &mut RoomStore, room: &str, sender: &str| {
        store.post_from_member(
            room,
            &network,
            "node-a",
            sender,
            &"c".repeat(32),
            "node-b",
            &author(),
            "kept",
            2.0,
            3.0,
        )
    };
    assert_eq!(post(&mut store, "first", &"b".repeat(64)), Ok(1));
    let before: (String, i64, f64) = store
        .conn()
        .query_row("SELECT room, seq, received_at FROM remote_posts", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert_eq!(
        post(&mut store, "second", &"b".repeat(64)),
        Err("post id already used".into())
    );
    assert!(store.since("second", 0, 500).unwrap().is_empty());
    assert_eq!(store.since("first", 0, 500).unwrap().len(), 1);
    let after: (String, i64, f64) = store
        .conn()
        .query_row("SELECT room, seq, received_at FROM remote_posts", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert_eq!(before, after);
    assert_eq!(post(&mut store, "second", &"d".repeat(64)), Ok(1));
}

#[test]
fn member_posts_from_two_stores_share_sequences_and_retries() {
    let fixture = Store::new("member-concurrent");
    let mut first = fixture.open();
    let network = "a".repeat(64);
    first
        .create_room("room", "node-a", "Room", 1.0, &network)
        .unwrap();
    let second = fixture.open();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let workers: Vec<_> = [first, second]
        .into_iter()
        .enumerate()
        .map(|(index, mut store)| {
            let barrier = barrier.clone();
            let network = network.clone();
            std::thread::spawn(move || {
                barrier.wait();
                let shared = store
                    .post_from_member(
                        "room",
                        &network,
                        "node-a",
                        &"b".repeat(64),
                        &"c".repeat(32),
                        "node-b",
                        &author(),
                        "shared",
                        2.0,
                        3.0,
                    )
                    .unwrap();
                let mut seqs = vec![];
                for i in 0..25 {
                    seqs.push(
                        store
                            .post_from_member(
                                "room",
                                &network,
                                "node-a",
                                &"b".repeat(64),
                                &format!("{:032x}", index * 25 + i),
                                "node-b",
                                &author(),
                                "distinct",
                                2.0,
                                3.0,
                            )
                            .unwrap(),
                    );
                }
                (shared, seqs)
            })
        })
        .collect();
    let results: Vec<_> = workers.into_iter().map(|w| w.join().unwrap()).collect();
    assert_eq!(results[0].0, results[1].0);
    let mut seqs: Vec<_> = results.iter().flat_map(|r| r.1.iter().copied()).collect();
    seqs.push(results[0].0);
    seqs.sort_unstable();
    assert_eq!(seqs, (1..=51).collect::<Vec<_>>());
    let messages = fixture.open().since("room", 0, 500).unwrap();
    assert_eq!(messages.len(), 51);
    assert_eq!(messages.iter().filter(|m| m.body == "shared").count(), 1);
}

const NET_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const NET_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

#[test]
fn a_bound_registration_records_each_members_network() {
    let fixture = Store::new("register-bound");
    let mut store = fixture.open();
    let other = Author::member("scribe", "wren");
    assert_eq!(
        store.register_bound(
            "lantern",
            "1.0",
            &[(author(), Some(NET_A.into())), (other.clone(), None)],
            1.0
        ),
        Ok(2)
    );
    assert!(store.is_member(&author()).unwrap());
    assert_eq!(store.bindings(&author()), Ok(vec![NET_A.to_owned()]));
    assert_eq!(store.bindings(&other), Ok(vec![]));
    assert_eq!(store.bindings(&human()), Ok(vec![]));
    // A second app's unbound listing never widens a binding; its own binding adds a network.
    store
        .register_bound("lantern-2", "2.0", &[(author(), None)], 2.0)
        .unwrap();
    assert_eq!(store.bindings(&author()), Ok(vec![NET_A.to_owned()]));
    store
        .register_bound("lantern-2", "2.1", &[(author(), Some(NET_B.into()))], 3.0)
        .unwrap();
    assert_eq!(
        store.bindings(&author()),
        Ok(vec![NET_A.to_owned(), NET_B.to_owned()])
    );
    // Replacing the list drops its bindings.
    store.register("lantern", "1.1", &[author()], 4.0).unwrap();
    assert_eq!(store.bindings(&author()), Ok(vec![NET_B.to_owned()]));
    store.register("lantern-2", "2.2", &[], 5.0).unwrap();
    assert_eq!(store.bindings(&author()), Ok(vec![]));
}

#[test]
fn a_bound_registration_refuses_a_bad_network_and_a_member_bound_twice() {
    let fixture = Store::new("register-bound-refusals");
    let mut store = fixture.open();
    store
        .register_bound("lantern", "1.0", &[(author(), Some(NET_A.into()))], 1.0)
        .unwrap();
    for network in [
        "local",
        "",
        "AAAA",
        &NET_A[1..],
        &NET_A.to_uppercase(),
        &format!("{NET_A}0"),
    ] {
        assert_eq!(
            store.register_bound(
                "lantern",
                "1.1",
                &[(author(), Some(network.to_owned()))],
                2.0
            ),
            Err("not a network".into()),
            "{network:?}"
        );
    }
    let twice = [
        (author(), Some(NET_A.to_owned())),
        (author(), Some(NET_B.to_owned())),
    ];
    assert_eq!(
        store.register_bound("lantern", "1.1", &twice, 2.0),
        Err("a member is bound to two networks".into())
    );
    let unbound_and_bound = [(author(), None), (author(), Some(NET_B.to_owned()))];
    assert_eq!(
        store.register_bound("lantern", "1.1", &unbound_and_bound, 2.0),
        Err("a member is bound to two networks".into())
    );
    // The same member listed twice with the same binding is one entry.
    let same = [
        (author(), Some(NET_B.to_owned())),
        (author(), Some(NET_B.to_owned())),
    ];
    assert_eq!(store.register_bound("lantern", "1.1", &same, 2.0), Ok(1));
    // A refused registration wrote nothing.
    assert_eq!(store.bindings(&author()), Ok(vec![NET_B.to_owned()]));
}

#[test]
fn a_store_from_before_bindings_keeps_its_members_unbound() {
    let fixture = Store::new("register-bound-pre");
    let store = fixture.open();
    store
        .conn()
        .execute_batch(&format!(
            "{BEFORE_SIZES} DROP INDEX messages_counted;
             ALTER TABLE room_status DROP COLUMN set_by_key;
             ALTER TABLE messages DROP COLUMN author_key;
             ALTER TABLE room_pushes DROP COLUMN participants;
             ALTER TABLE members DROP COLUMN network;
             DROP TABLE held;
             DROP TABLE room_participants;
             DELETE FROM schema_version; INSERT INTO schema_version VALUES ({});
             INSERT INTO apps (app, app_version, registered_at) VALUES ('lantern', '1.0', 1.0);
             INSERT INTO members (app, kind, name) VALUES ('lantern', 'helper', 'juniper');",
            MIGRATIONS.len() - 18
        ))
        .unwrap();
    drop(store);
    let store = fixture.open();
    assert_eq!(schema_version(store.conn()), Ok(MIGRATIONS.len()));
    assert!(store.is_member(&author()).unwrap());
    assert_eq!(store.bindings(&author()), Ok(vec![]));
}

#[test]
fn failing_turn_record_rolls_back_the_appended_message_and_keeps_the_old_record() {
    let fixture = Store::new("turn-record-rollback");
    let mut store = fixture.open();
    store
        .create_deliberation("council", "node-a", "Council", "old", 1.0, "local")
        .unwrap();
    let result = store.post_turn(
        "council",
        "node-a",
        &author(),
        "turn",
        |seq| {
            assert_eq!(seq, 1);
            Err("record failed".into())
        },
        2.0,
    );
    assert_eq!(result, Err("record failed".into()));
    assert!(store.tail("council", 10).unwrap().is_empty());
    assert_eq!(
        store.deliberation("council").unwrap().as_deref(),
        Some("old")
    );
    assert_eq!(
        store.post_turn(
            "council",
            "node-a",
            &author(),
            "turn",
            |seq| Ok(format!("seq:{seq}")),
            3.0
        ),
        Ok(1)
    );
    assert_eq!(
        store.deliberation("council").unwrap().as_deref(),
        Some("seq:1")
    );
}

#[test]
fn participant_invitations_require_the_network_and_home() {
    let fixture = Store::new("participant-home");
    let mut store = fixture.open();
    store
        .create_room("room", "node-a", "Room", 1.0, NET_A)
        .unwrap();
    store
        .create_room("private", "node-a", "Private", 1.0, "local")
        .unwrap();
    for (room, network, home) in [
        ("private", "local", "node-a"),
        ("room", NET_B, "node-a"),
        ("room", NET_A, "node-b"),
        ("absent", NET_A, "node-a"),
    ] {
        assert_eq!(
            store.add_participant(room, network, home, NET_A, NET_B),
            Err("no such room".into())
        );
    }
    store
        .conn()
        .execute(
            "INSERT INTO room_cache VALUES ('room', ?1, 0, 1.0)",
            [NET_A],
        )
        .unwrap();
    assert_eq!(
        store.add_participant("room", NET_A, "node-a", NET_A, NET_B),
        Err(HOMED_ELSEWHERE.into())
    );
}

#[test]
fn participant_invitations_keep_order_and_allow_repeats_at_capacity() {
    let fixture = Store::new("participant-cap");
    let mut store = fixture.open();
    store
        .create_room("room", "node-a", "Room", 1.0, NET_A)
        .unwrap();
    let mut invite = |key: &str| store.add_participant("room", NET_A, "node-a", NET_A, key);
    let first = invite(NET_B).unwrap();
    assert_eq!(first, [NET_A, NET_B]);
    assert_eq!(invite(NET_B), Ok(first.clone()));
    assert_eq!(invite(NET_A), Ok(first));
    for i in 2..1000 {
        invite(&format!("{i:064x}")).unwrap();
    }
    assert_eq!(invite(NET_B).unwrap().len(), 1000);
    assert_eq!(
        invite(&"c".repeat(64)),
        Err("the room has too many participants".into())
    );
}

#[test]
fn participant_posts_require_the_opener_or_an_invitation_before_numbering() {
    let fixture = Store::new("participant-post");
    let mut store = fixture.open();
    store
        .create_room("room", "node-a", "Room", 1.0, NET_A)
        .unwrap();
    let post = |store: &mut RoomStore, sender: &str, opener: &str| {
        store.post_from_participant(
            "room",
            NET_A,
            "node-a",
            sender,
            &"d".repeat(32),
            "node-b",
            &author(),
            "post",
            2.0,
            3.0,
            opener,
            RATE,
            false,
        )
    };
    assert_eq!(post(&mut store, NET_B, NET_A), Err("no such room".into()));
    assert!(store.tail("room", 10).unwrap().is_empty());
    assert_eq!(post(&mut store, NET_A, NET_A), Ok(1));
    store
        .add_participant("room", NET_A, "node-a", NET_A, NET_B)
        .unwrap();
    let stranger = "c".repeat(64);
    assert_eq!(
        post(&mut store, &stranger, &stranger),
        Err("no such room".into())
    );
    assert_eq!(post(&mut store, NET_B, NET_A), Ok(2));
    assert_eq!(post(&mut store, NET_B, NET_A), Ok(2));
    assert_eq!(store.tail("room", 10).unwrap().len(), 2);
}

#[test]
fn a_store_from_before_participants_gains_an_empty_participant_table() {
    let fixture = Store::new("participant-pre");
    let mut store = fixture.open();
    store
        .create_room("room", "node-a", "Room", 1.0, NET_A)
        .unwrap();
    store
        .conn()
        .execute_batch(&format!(
            "{BEFORE_SIZES} DROP INDEX messages_counted;
             ALTER TABLE room_status DROP COLUMN set_by_key;
             ALTER TABLE messages DROP COLUMN author_key;
             ALTER TABLE room_pushes DROP COLUMN participants;
             DROP TABLE room_participants;
             DELETE FROM schema_version; INSERT INTO schema_version VALUES ({});",
            MIGRATIONS.len() - 15
        ))
        .unwrap();
    drop(store);
    let mut store = fixture.open();
    assert_eq!(schema_version(store.conn()), Ok(MIGRATIONS.len()));
    assert_eq!(
        store.add_participant("room", NET_A, "node-a", NET_A, NET_B),
        Ok(vec![NET_A.to_owned(), NET_B.to_owned()])
    );
}

#[test]
fn rooms_are_counted_by_network_and_the_oldest_are_named() {
    let fixture = Store::new("rooms-by-network");
    let mut store = fixture.open();
    let (network, other) = ("ab".repeat(32), "cd".repeat(32));
    assert_eq!(store.rooms_by_network(), Ok(vec![]));
    for (room, title, at, network) in [
        ("panel", "Second", 3.0, network.as_str()),
        ("second", "Third", 1.0, network.as_str()),
        ("third", "First", 2.0, network.as_str()),
        ("other", "Other", 1.0, other.as_str()),
        ("local", "Local", 1.0, "local"),
    ] {
        store
            .create_room(room, "node-a", title, at, network)
            .unwrap();
    }
    assert_eq!(store.messages_in(&network), Ok(0));
    for room in ["panel", "panel", "third", "other"] {
        store
            .post(room, "node-a", &Author::human("wren"), "kept", 4.0)
            .unwrap();
    }
    assert_eq!(store.messages_in(&network), Ok(3));
    assert_eq!(
        store.rooms_by_network(),
        Ok(vec![(network.clone(), 3), (other, 1)])
    );
    assert_eq!(
        store.titles_in(&network, 2),
        Ok(vec!["Third".into(), "First".into()])
    );
    // Once it is another home's, the oldest comes after this computer's own.
    store
        .conn
        .execute(
            "INSERT INTO room_cache VALUES ('second', ?1, 0, 1.0)",
            ["b".repeat(64)],
        )
        .unwrap();
    assert_eq!(
        store.titles_in(&network, 2),
        Ok(vec!["First".into(), "Second".into()])
    );
    assert_eq!(store.titles_in(&"ef".repeat(32), 2), Ok(vec![]));
}

const SHARED: Belongs = Belongs {
    network: NET_A,
    shared_with: Some(NET_B),
};

#[test]
fn a_room_keeps_the_network_it_is_shared_with_for_good() {
    let fixture = Store::new("shared-room");
    let mut store = fixture.open();
    store
        .create_room("porch", "node-a", "Porch", 1.0, SHARED)
        .unwrap();
    store
        .create_deliberation("jury", "node-a", "Jury", "{}", 1.0, SHARED)
        .unwrap();
    store
        .create_room("shed", "node-a", "Shed", 1.0, NET_A)
        .unwrap();
    for room in ["porch", "jury"] {
        let row = store.room(room).unwrap().unwrap();
        assert_eq!(row.belongs(), SHARED);
    }
    let rows = store.rooms(None, READ_MAX).unwrap();
    let shared: Vec<_> = rows.iter().map(|row| row.shared_with.as_deref()).collect();
    assert_eq!(shared, [Some(NET_B), Some(NET_B), None]);
    for change in [
        "UPDATE rooms SET shared_with = NULL WHERE id = 'porch'".to_owned(),
        format!("UPDATE rooms SET shared_with = '{NET_B}' WHERE id = 'shed'"),
    ] {
        let refused = store.conn().execute_batch(&change).unwrap_err();
        let fixed = "the network a room is shared with cannot change";
        assert!(refused.to_string().contains(fixed), "{refused}");
    }
}

#[test]
fn a_room_is_never_shared_with_itself_or_from_this_computer_alone() {
    let fixture = Store::new("shared-room-refused");
    let mut store = fixture.open();
    for (network, other) in [
        ("local", NET_B),
        (NET_A, NET_A),
        (NET_A, "local"),
        (NET_A, "nearby"),
        (NET_A, &NET_B.to_uppercase()),
    ] {
        let belongs = Belongs {
            network,
            shared_with: Some(other),
        };
        let made = store.create_room("porch", "node-a", "Porch", 1.0, belongs);
        assert_eq!(made, Err(UNWRITABLE.into()), "{network} {other}");
    }
    assert_eq!(store.room("porch"), Ok(None));
}

#[test]
fn a_store_from_before_shared_rooms_keeps_its_rooms_shared_with_none() {
    let fixture = Store::new("shared-room-pre");
    let mut store = fixture.open();
    store
        .create_room("porch", "node-a", "Porch", 1.0, NET_A)
        .unwrap();
    store
        .conn()
        .execute_batch(&format!(
            "DROP TABLE room_acts; DROP TRIGGER room_theirs_immutable; ALTER TABLE rooms DROP COLUMN theirs; DROP TRIGGER room_share_immutable; ALTER TABLE rooms DROP COLUMN shared_with;
             ALTER TABLE held DROP COLUMN shared_with; UPDATE schema_version SET version = {};",
            MIGRATIONS.len() - 3
        ))
        .unwrap();
    drop(store);
    let mut store = fixture.open();
    assert_eq!(schema_version(store.conn()), Ok(MIGRATIONS.len()));
    let kept = store.room("porch").unwrap().unwrap();
    assert_eq!(kept.belongs(), NET_A.into());
    store
        .create_room("shed", "node-a", "Shed", 1.0, SHARED)
        .unwrap();
}
