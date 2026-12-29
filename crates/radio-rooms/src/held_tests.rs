use super::*;
use crate::store::space::tests::BEFORE_SIZES;
use crate::store::tests::Store;

const NOW: f64 = 4_000_000.0;
const OUTSIDE: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
const OTHER: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

fn id(n: usize) -> String {
    format!("{n:032x}")
}

fn helper() -> Author {
    Author::member("helper", "juniper")
}

fn rooms(store: &mut RoomStore) {
    store
        .create_room("square", "node-a", "Square", NOW, OUTSIDE)
        .unwrap();
    store
        .create_room("market", "node-a", "Market", NOW, OUTSIDE)
        .unwrap();
    store
        .create_room("garden", "node-a", "Garden", NOW, OTHER)
        .unwrap();
}

fn post() -> HeldWrite<'static> {
    HeldWrite {
        kind: HeldKind::Post,
        key: None,
        expires_at: None,
        drafted_from: None,
        leak_check: LeakCheck::NotRun,
    }
}

fn hold(store: &mut RoomStore, n: usize, room: &str, now: f64) -> Result<(), String> {
    store.hold(
        &id(n),
        room,
        "member-computer",
        &helper(),
        "A post\0",
        post(),
        now,
    )
}

#[test]
fn held_writes_are_cleaned_and_listed_oldest_first_by_network() {
    let fixture = Store::new("held-list");
    let mut store = fixture.open();
    rooms(&mut store);
    hold(&mut store, 1, "square", NOW).unwrap();
    store
        .hold(
            &id(2),
            "market",
            "member-computer",
            &helper(),
            "busy",
            HeldWrite {
                kind: HeldKind::Status,
                key: Some("work"),
                expires_at: Some(NOW + 60.0),
                drafted_from: Some(OTHER),
                leak_check: LeakCheck::Flagged,
            },
            NOW + 1.0,
        )
        .unwrap();
    store
        .hold(
            &id(3),
            "garden",
            "member-computer",
            &helper(),
            "A turn",
            HeldWrite {
                kind: HeldKind::Turn,
                key: None,
                expires_at: None,
                drafted_from: Some("local"),
                leak_check: LeakCheck::Passed,
            },
            NOW + 2.0,
        )
        .unwrap();

    let all = store.held_list(None).unwrap();
    assert_eq!(
        all.iter().map(|held| held.id.as_str()).collect::<Vec<_>>(),
        [id(1), id(2), id(3)]
    );
    assert_eq!(all[0].body, "A post");
    assert_eq!(all[0].network, OUTSIDE);
    assert_eq!(all[0].kind, HeldKind::Post);
    assert_eq!(all[0].leak_check, LeakCheck::NotRun);
    assert_eq!(all[0].author, helper());
    assert_eq!(all[1].kind, HeldKind::Status);
    assert_eq!(all[1].key.as_deref(), Some("work"));
    assert_eq!(all[1].expires_at, Some(NOW + 60.0));
    assert_eq!(all[1].drafted_from.as_deref(), Some(OTHER));
    assert_eq!(all[1].leak_check, LeakCheck::Flagged);
    assert_eq!(all[2].kind, HeldKind::Turn);
    assert_eq!(all[2].held_at, NOW + 2.0);

    let outside = store.held_list(Some(OUTSIDE)).unwrap();
    assert_eq!(outside.len(), 2);
    assert!(outside.iter().all(|held| held.network == OUTSIDE));
    assert_eq!(store.held(&id(3)).unwrap().unwrap().room, "garden");
    assert_eq!(store.held(&id(9)).unwrap(), None);
}

#[test]
fn a_held_write_is_not_a_message_or_a_queued_post() {
    let fixture = Store::new("held-apart");
    let mut store = fixture.open();
    rooms(&mut store);
    hold(&mut store, 1, "square", NOW).unwrap();
    let (messages, outbox, _) = store.read_with_outbox("square", None, 32, &[]).unwrap();
    assert!(messages.is_empty());
    assert_eq!(outbox, None);
    assert!(store.outbox("square").unwrap().is_empty());
}

#[test]
fn hold_refuses_bad_writes_and_writes_nothing() {
    let fixture = Store::new("held-refuse");
    let mut store = fixture.open();
    rooms(&mut store);
    assert_eq!(
        hold(&mut store, 1, "nowhere", NOW),
        Err("no such room".into())
    );
    let empty = store.hold(
        &id(2),
        "square",
        "member-computer",
        &helper(),
        "\0",
        post(),
        NOW,
    );
    assert!(empty.is_err());
    let keyless = store.hold(
        &id(3),
        "square",
        "member-computer",
        &helper(),
        "busy",
        HeldWrite {
            kind: HeldKind::Status,
            key: None,
            expires_at: None,
            drafted_from: None,
            leak_check: LeakCheck::NotRun,
        },
        NOW,
    );
    assert!(keyless.is_err());
    let drafted = store.hold(
        &id(4),
        "square",
        "member-computer",
        &helper(),
        "A post",
        HeldWrite {
            kind: HeldKind::Post,
            key: None,
            expires_at: None,
            drafted_from: Some("not-a-network"),
            leak_check: LeakCheck::NotRun,
        },
        NOW,
    );
    assert_eq!(drafted, Err("not a network".into()));
    let bad_id = store.hold(
        "not-an-id",
        "square",
        "member-computer",
        &helper(),
        "A post",
        post(),
        NOW,
    );
    assert!(bad_id.is_err());
    assert_eq!(store.held_list(None).unwrap(), vec![]);
}

#[test]
fn a_network_holds_at_most_a_hundred_writes() {
    let fixture = Store::new("held-cap");
    let mut store = fixture.open();
    rooms(&mut store);
    for n in 0..HELD_MAX {
        let room = if n % 2 == 0 { "square" } else { "market" };
        hold(&mut store, n, room, NOW).unwrap();
    }
    assert_eq!(
        hold(&mut store, HELD_MAX, "square", NOW),
        Err(HELD_FULL.into())
    );
    assert_eq!(store.held_list(Some(OUTSIDE)).unwrap().len(), HELD_MAX);
    hold(&mut store, HELD_MAX + 1, "garden", NOW).unwrap();
}

#[test]
fn removing_a_held_write_is_once_and_forgetting_its_network_removes_it() {
    let fixture = Store::new("held-remove");
    let mut store = fixture.open();
    rooms(&mut store);
    hold(&mut store, 1, "square", NOW).unwrap();
    hold(&mut store, 2, "garden", NOW).unwrap();
    assert_eq!(store.remove_held(&id(1)), Ok(true));
    assert_eq!(store.remove_held(&id(1)), Ok(false));
    hold(&mut store, 3, "market", NOW).unwrap();
    store.delete_network_rooms(OUTSIDE).unwrap();
    assert_eq!(
        store
            .held_list(None)
            .unwrap()
            .into_iter()
            .map(|held| held.id)
            .collect::<Vec<_>>(),
        [id(2)]
    );
}

#[test]
fn a_store_from_before_the_hold_gains_an_empty_held_table() {
    let fixture = Store::new("held-pre");
    let store = fixture.open();
    store
        .conn()
        .execute_batch(&format!(
            "{BEFORE_SIZES} DROP INDEX messages_counted;
             ALTER TABLE room_status DROP COLUMN set_by_key;
             ALTER TABLE messages DROP COLUMN author_key;
             ALTER TABLE room_pushes DROP COLUMN participants;
             DROP TABLE held;
             DROP TABLE room_participants;
             DELETE FROM schema_version; INSERT INTO schema_version VALUES ({});",
            MIGRATIONS.len() - 16
        ))
        .unwrap();
    drop(store);
    let mut store = fixture.open();
    assert_eq!(schema_version(store.conn()), Ok(MIGRATIONS.len()));
    assert_eq!(store.held_list(None).unwrap(), vec![]);
    rooms(&mut store);
    hold(&mut store, 1, "square", NOW).unwrap();
}

fn hold_kind(store: &mut RoomStore, n: usize, room: &str, write: HeldWrite<'_>, body: &str) {
    store
        .hold(&id(n), room, "member-computer", &helper(), body, write, NOW)
        .unwrap();
}

fn status() -> HeldWrite<'static> {
    HeldWrite {
        kind: HeldKind::Status,
        key: Some("work"),
        expires_at: Some(NOW + 60.0),
        drafted_from: None,
        leak_check: LeakCheck::Passed,
    }
}

fn cache(store: &mut RoomStore, room: &str) {
    store
        .cache_push(
            OUTSIDE,
            "home",
            &"a".repeat(64),
            &CachedPush {
                room: room.into(),
                title: "Porch".into(),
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

#[test]
fn releasing_a_held_post_numbers_it_and_removes_the_row_once() {
    let fixture = Store::new("held-release-post");
    let mut store = fixture.open();
    rooms(&mut store);
    hold(&mut store, 1, "square", NOW).unwrap();
    let person = Author::human("juniper");
    let seq = store
        .release_post(&id(1), "square", "node-a", &person, "Edited\0", NOW + 5.0)
        .unwrap();
    assert_eq!(store.held(&id(1)), Ok(None));
    let messages = store.tail("square", 8).unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].seq, seq);
    assert_eq!(messages[0].body, "Edited");
    assert_eq!(messages[0].author, person);
    assert_eq!(
        store.release_post(&id(1), "square", "node-a", &person, "Again", NOW + 6.0),
        Err(NO_SUCH_HELD.into())
    );
    assert_eq!(store.tail("square", 8).unwrap().len(), 1);
}

#[test]
fn a_refused_release_writes_nothing_and_keeps_the_row() {
    let fixture = Store::new("held-release-refused");
    let mut store = fixture.open();
    rooms(&mut store);
    store
        .set_status(
            "market",
            "work",
            "theirs",
            "node-a",
            &Author::member("helper", "rowan"),
            None,
            NOW,
        )
        .unwrap();
    hold_kind(&mut store, 1, "market", status(), "busy");
    let before = store.tail("market", 8).unwrap();
    assert_eq!(
        store.release_status(
            &id(1),
            "market",
            "work",
            "busy",
            "node-a",
            &helper(),
            Some(NOW + 60.0),
            NOW + 1.0
        ),
        Err(OWNED.into())
    );
    assert_eq!(store.tail("market", 8).unwrap(), before);
    assert!(store.held(&id(1)).unwrap().is_some());
}

#[test]
fn releasing_a_held_status_line_sets_it() {
    let fixture = Store::new("held-release-status");
    let mut store = fixture.open();
    rooms(&mut store);
    hold_kind(&mut store, 1, "market", status(), "busy");
    store
        .release_status(
            &id(1),
            "market",
            "work",
            "busy",
            "node-a",
            &helper(),
            Some(NOW + 60.0),
            NOW + 1.0,
        )
        .unwrap();
    assert_eq!(store.held(&id(1)), Ok(None));
    let lines = store.status("market", NOW + 2.0).unwrap();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].line, "busy");
}

#[test]
fn releasing_a_held_turn_posts_it_with_its_record() {
    let fixture = Store::new("held-release-turn");
    let mut store = fixture.open();
    store
        .create_deliberation("table", "node-a", "Table", "{\"round\":1}", NOW, OUTSIDE)
        .unwrap();
    hold_kind(
        &mut store,
        1,
        "table",
        HeldWrite {
            kind: HeldKind::Turn,
            ..post()
        },
        "A turn",
    );
    assert_eq!(
        store.release_turn(
            &id(1),
            "table",
            "node-a",
            &helper(),
            "A turn",
            |seq| {
                assert_eq!(seq, 1);
                Err("record failed".into())
            },
            NOW + 1.0
        ),
        Err("record failed".into())
    );
    assert!(store.held(&id(1)).unwrap().is_some());
    assert!(store.tail("table", 8).unwrap().is_empty());
    assert_eq!(
        store.deliberation("table"),
        Ok(Some("{\"round\":1}".into()))
    );
    let seq = store
        .release_turn(
            &id(1),
            "table",
            "node-a",
            &helper(),
            "A turn",
            |_| Ok("{\"round\":2}".into()),
            NOW + 1.0,
        )
        .unwrap();
    assert_eq!(store.held(&id(1)), Ok(None));
    assert_eq!(store.tail("table", 8).unwrap()[0].seq, seq);
    assert_eq!(
        store.deliberation("table"),
        Ok(Some("{\"round\":2}".into()))
    );
}

#[test]
fn releasing_into_a_cached_room_queues_it_and_removes_the_row() {
    let fixture = Store::new("held-release-queued");
    let mut store = fixture.open();
    cache(&mut store, "porch");
    hold(&mut store, 1, "porch", NOW).unwrap();
    hold_kind(&mut store, 2, "porch", status(), "busy");
    store
        .release_queued_post(
            &id(1),
            "porch",
            "node-a",
            &helper(),
            "A post",
            &id(11),
            NOW + 1.0,
        )
        .unwrap();
    store
        .release_queued_status(
            &id(2),
            "porch",
            "node-a",
            &helper(),
            "work",
            "busy",
            Some(NOW + 60.0),
            &id(12),
            NOW + 1.0,
        )
        .unwrap();
    assert_eq!(store.held_list(None), Ok(vec![]));
    let queued = store.outbox("porch").unwrap();
    assert_eq!(
        queued.iter().map(|q| q.post_id.clone()).collect::<Vec<_>>(),
        [id(11), id(12)]
    );
    assert_eq!(
        store.release_queued_post(
            &id(1),
            "porch",
            "node-a",
            &helper(),
            "A post",
            &id(13),
            NOW + 2.0
        ),
        Err(NO_SUCH_HELD.into())
    );
    assert_eq!(store.outbox("porch").unwrap().len(), 2);
}

fn porch(terms: Option<&'static str>) -> HeldRoom<'static> {
    HeldRoom {
        room: "porch",
        belongs: OUTSIDE.into(),
        title: "Porch\0",
        terms,
        drafted_from: None,
        leak_check: LeakCheck::Flagged,
    }
}

const TERMS: &str = r#"{"kind":"text","seats":[{"kind":"helper","name":"juniper"}]}"#;

#[test]
fn a_held_room_is_listed_and_counted_with_its_network_before_it_exists() {
    let fixture = Store::new("held-room");
    let mut store = fixture.open();
    rooms(&mut store);
    store
        .hold_room(&id(1), "member-computer", &helper(), porch(None), NOW)
        .unwrap();
    let mut convene = porch(Some(TERMS));
    convene.room = "stoop";
    store
        .hold_room(&id(2), "member-computer", &helper(), convene, NOW + 1.0)
        .unwrap();
    assert_eq!(store.room("porch").unwrap(), None);
    let listed = store.held_list(Some(OUTSIDE)).unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].id, id(1));
    assert_eq!(listed[0].room, "porch");
    assert_eq!(listed[0].network, OUTSIDE);
    assert_eq!(listed[0].kind, HeldKind::Room);
    assert_eq!(listed[0].body, "Porch");
    assert_eq!(listed[0].author, helper());
    assert_eq!(listed[0].leak_check, LeakCheck::Flagged);
    assert_eq!(listed[0].terms, None);
    assert_eq!(listed[1].kind, HeldKind::Convene);
    assert_eq!(listed[1].terms.as_deref(), Some(TERMS));
    assert_eq!(store.held(&id(2)).unwrap().unwrap(), listed[1]);
    assert!(store.held_list(Some(OTHER)).unwrap().is_empty());
    // Held rooms count toward their network's cap with its held posts.
    for n in 3..=HELD_MAX {
        hold(&mut store, n, "square", NOW).unwrap();
    }
    assert_eq!(
        hold(&mut store, HELD_MAX + 1, "square", NOW),
        Err(HELD_FULL.into())
    );
    let mut over = porch(None);
    over.room = "deck";
    assert_eq!(
        store.hold_room(&id(HELD_MAX + 1), "member-computer", &helper(), over, NOW),
        Err(HELD_FULL.into())
    );
    hold(&mut store, HELD_MAX + 2, "garden", NOW).unwrap();
}

#[test]
fn hold_room_refuses_bad_rooms_and_writes_nothing() {
    let fixture = Store::new("held-room-bad");
    let mut store = fixture.open();
    rooms(&mut store);
    let mut taken = porch(None);
    taken.room = "square";
    let mut bad_id = porch(None);
    bad_id.room = "not a room";
    let mut untitled = porch(None);
    untitled.title = " \0";
    let mut bad_network = porch(None);
    bad_network.belongs = "nearby".into();
    let mut bad_draft = porch(None);
    bad_draft.drafted_from = Some("nearby");
    for (write, phrase) in [
        (taken, "the room already exists"),
        (bad_id, "not a room id"),
        (untitled, "the room needs a title"),
        (bad_network, "not a network"),
        (bad_draft, "not a network"),
    ] {
        assert_eq!(
            store.hold_room(&id(1), "member-computer", &helper(), write, NOW),
            Err(phrase.into())
        );
    }
    assert_eq!(
        store.hold_room("short", "member-computer", &helper(), porch(None), NOW),
        Err("not a held post id".into())
    );
    assert!(store.held_list(None).unwrap().is_empty());
}

#[test]
fn releasing_a_held_room_opens_it_and_removes_the_row_once() {
    let fixture = Store::new("held-room-release");
    let mut store = fixture.open();
    rooms(&mut store);
    store
        .hold_room(&id(1), "member-computer", &helper(), porch(None), NOW)
        .unwrap();
    let mut convene = porch(Some(TERMS));
    convene.room = "stoop";
    store
        .hold_room(&id(2), "member-computer", &helper(), convene, NOW)
        .unwrap();
    store
        .release_room(&id(1), "node-a", "Front porch", None, NOW + 5.0)
        .unwrap();
    let room = store.room("porch").unwrap().unwrap();
    assert_eq!(room.title, "Front porch");
    assert_eq!(room.home, "node-a");
    assert_eq!(room.network, OUTSIDE);
    assert_eq!(store.deliberation("porch").unwrap(), None);
    assert_eq!(
        store.release_room(&id(1), "node-a", "Again", None, NOW),
        Err(NO_SUCH_HELD.into())
    );
    store
        .release_room(&id(2), "node-a", "Stoop", Some("{\"record\":1}"), NOW)
        .unwrap();
    assert_eq!(
        store.deliberation("stoop").unwrap().as_deref(),
        Some("{\"record\":1}")
    );
    assert!(store.held_list(None).unwrap().is_empty());
}

#[test]
fn a_refused_room_release_opens_nothing_and_keeps_the_row() {
    let fixture = Store::new("held-room-refused");
    let mut store = fixture.open();
    rooms(&mut store);
    store
        .hold_room(&id(1), "member-computer", &helper(), porch(None), NOW)
        .unwrap();
    hold(&mut store, 2, "square", NOW).unwrap();
    // The id was taken since, by another room.
    store
        .create_room("porch", "node-a", "Taken", NOW, OTHER)
        .unwrap();
    assert_eq!(
        store.release_room(&id(1), "node-a", "Porch", None, NOW),
        Err("the room already exists".into())
    );
    assert_eq!(store.room("porch").unwrap().unwrap().title, "Taken");
    // A held post is not a held room.
    assert_eq!(
        store.release_room(&id(2), "node-a", "Square", None, NOW),
        Err(NO_SUCH_HELD.into())
    );
    assert_eq!(
        store.release_room(&id(1), "node-a", " ", None, NOW),
        Err("the room needs a title".into())
    );
    assert_eq!(store.held_list(None).unwrap().len(), 2);
}

#[test]
fn forgetting_a_network_removes_its_held_rooms() {
    let fixture = Store::new("held-room-forget");
    let mut store = fixture.open();
    rooms(&mut store);
    store
        .hold_room(&id(1), "member-computer", &helper(), porch(None), NOW)
        .unwrap();
    let mut other = porch(None);
    other.belongs = OTHER.into();
    other.room = "shed";
    store
        .hold_room(&id(2), "member-computer", &helper(), other, NOW)
        .unwrap();
    store.delete_network_rooms(OUTSIDE).unwrap();
    assert_eq!(
        store
            .held_list(None)
            .unwrap()
            .into_iter()
            .map(|held| held.id)
            .collect::<Vec<_>>(),
        [id(2)]
    );
}

#[test]
fn a_store_with_held_posts_keeps_them_when_rooms_can_be_held() {
    let fixture = Store::new("held-room-pre");
    let mut store = fixture.open();
    rooms(&mut store);
    let last = MIGRATIONS.len() - 15;
    store
        .conn()
        .execute_batch(&format!(
            "{BEFORE_SIZES} DROP INDEX messages_counted;
             ALTER TABLE room_status DROP COLUMN set_by_key;
             ALTER TABLE messages DROP COLUMN author_key;
             ALTER TABLE room_pushes DROP COLUMN participants;
             DROP TABLE held;
             DROP TABLE room_participants;
             {}
             DELETE FROM schema_version; INSERT INTO schema_version VALUES ({last});
             INSERT INTO held (id, room, author_host, author_kind, author, body, kind, leak_check, held_at)
                 VALUES ('{}', 'square', 'member-computer', 'helper', 'juniper', 'A post', 'post', 'not_run', {NOW});",
            migration_sql(last - 1),
            id(1)
        ))
        .unwrap();
    drop(store);
    let mut store = fixture.open();
    assert_eq!(schema_version(store.conn()), Ok(MIGRATIONS.len()));
    let listed = store.held_list(None).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].kind, HeldKind::Post);
    assert_eq!(listed[0].room, "square");
    assert_eq!(listed[0].network, OUTSIDE);
    store
        .hold_room(&id(2), "member-computer", &helper(), porch(None), NOW)
        .unwrap();
    // A post's held row still goes with its room.
    store.delete_network_rooms(OUTSIDE).unwrap();
    assert!(store.held_list(None).unwrap().is_empty());
}

/// A room of `network` kept on another computer, whose status shows `work` and showed `gone`.
fn cached(store: &mut RoomStore, room: &str, network: &str) {
    let line = |key: &str, expires_at| StatusLine {
        key: key.into(),
        line: "Ready".into(),
        set_by: helper(),
        set_at: NOW,
        expires_at,
        set_by_key: None,
    };
    store
        .cache_push(
            network,
            "home",
            &"a".repeat(64),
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
                status: vec![line("work", None), line("gone", Some(NOW + 5.0))],
                quotes: HashMap::new(),
            },
            NOW,
        )
        .unwrap();
}

fn queued(store: &mut RoomStore, n: usize, room: &str, author: &Author, now: f64) {
    store
        .queue_post(room, "member-computer", author, "A post", &id(n), now)
        .unwrap();
}

fn waiting(store: &RoomStore, network: &str) -> Vec<String> {
    let rows = store.waiting(network, 1_000).unwrap();
    rows.into_iter().map(|row| row.post_id).collect()
}

#[test]
fn only_waiting_writes_by_members_not_bound_to_the_network_are_held() {
    let fixture = Store::new("held-queued");
    let mut store = fixture.open();
    cached(&mut store, "square", OUTSIDE);
    cached(&mut store, "garden", OTHER);
    let bound = Author::member("helper", "wren");
    let members = [
        (helper(), None),
        (bound.clone(), Some(OUTSIDE.to_owned())),
        // The same name under another kind is another member.
        (Author::member("tool", "juniper"), Some(OUTSIDE.to_owned())),
        // Bound since to another network, or to both: neither may write here any more.
        (Author::member("helper", "ash"), Some(OTHER.to_owned())),
        (Author::member("helper", "rowan"), Some(OUTSIDE.to_owned())),
    ];
    let both = [(Author::member("helper", "rowan"), Some(OTHER.to_owned()))];
    store.register_bound("kettle", "1.0", &both, NOW).unwrap();
    store
        .register_bound("lantern", "1.0", &members, NOW)
        .unwrap();
    queued(&mut store, 2, "square", &helper(), NOW);
    queued(&mut store, 3, "square", &helper(), NOW);
    queued(&mut store, 4, "square", &bound, NOW);
    queued(&mut store, 5, "square", &Author::human("sam"), NOW);
    queued(&mut store, 6, "garden", &helper(), NOW);
    store
        .queue_status_set(
            "square",
            "member-computer",
            &helper(),
            "mood",
            "Busy",
            Some(NOW + 60.0),
            &id(7),
            NOW,
        )
        .unwrap();
    for (n, key) in [(8, "work"), (9, "gone"), (10, "unseen")] {
        store
            .queue_status_clear("square", "member-computer", &helper(), key, &id(n), NOW)
            .unwrap();
    }
    for (n, name) in [(11, "ash"), (12, "rowan"), (13, "juniper")] {
        queued(
            &mut store,
            n,
            "square",
            &Author::member("helper", name),
            NOW,
        );
    }
    // Numbered by its home, and not in the cache yet.
    store.delivered(&id(13), 9, NOW).unwrap();
    store.refuse_queued(&id(2), NOW).unwrap();
    // Last, since queueing gives up what is too old by then: the mark must not hold it either.
    queued(&mut store, 1, "square", &helper(), NOW - 90_000.0);

    assert_eq!(store.hold_queued(OUTSIDE, NOW + 9.0), Ok(4));
    let held = store.held_list(None).unwrap();
    assert_eq!(
        held,
        [
            Held {
                id: id(3),
                room: "square".into(),
                network: OUTSIDE.into(),
                shared_with: None,
                kind: HeldKind::Post,
                author: helper(),
                author_host: "member-computer".into(),
                body: "A post".into(),
                key: None,
                expires_at: None,
                drafted_from: None,
                leak_check: LeakCheck::NotRun,
                held_at: NOW + 9.0,
                terms: None,
            },
            Held {
                id: id(7),
                kind: HeldKind::Status,
                body: "Busy".into(),
                key: Some("mood".into()),
                expires_at: Some(NOW + 60.0),
                ..held[0].clone()
            },
            Held {
                id: id(11),
                author: Author::member("helper", "ash"),
                ..held[0].clone()
            },
            Held {
                id: id(12),
                author: Author::member("helper", "rowan"),
                ..held[0].clone()
            },
        ]
    );
    assert_eq!(waiting(&store, OUTSIDE), [id(4), id(5), id(8)]);
    assert_eq!(waiting(&store, OTHER), [id(6)]);
    let failed: Vec<_> = store
        .outbox("square")
        .unwrap()
        .into_iter()
        .filter(|row| row.failed_at.is_some())
        .map(|row| row.post_id)
        .collect();
    assert_eq!(failed, [id(2), id(1)], "refused before, and too old");
    let numbered = store.outbox("square").unwrap();
    assert!(numbered.iter().any(|row| row.seq == Some(9)));
    assert_eq!(store.hold_queued(OUTSIDE, NOW + 9.0), Ok(0), "held once");
}

#[test]
fn queued_writes_past_the_networks_cap_are_given_up_never_left_to_go() {
    let fixture = Store::new("held-queued-cap");
    let mut store = fixture.open();
    cached(&mut store, "square", OUTSIDE);
    hold(&mut store, 500, "square", NOW).unwrap();
    for n in 1..=HELD_MAX {
        queued(&mut store, n, "square", &helper(), NOW);
    }
    assert_eq!(store.hold_queued(OUTSIDE, NOW), Ok(HELD_MAX - 1));
    let held = store.held_list(None).unwrap();
    assert_eq!(held.len(), HELD_MAX);
    assert_eq!((&held[1].id, &held[99].id), (&id(1), &id(99)));
    assert!(waiting(&store, OUTSIDE).is_empty());
    let left = store.outbox("square").unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!((&left[0].post_id, left[0].failed_at), (&id(100), Some(NOW)));
}

#[test]
fn a_write_held_on_its_way_is_held_no_longer_once_its_home_numbers_it() {
    let fixture = Store::new("held-on-its-way");
    let mut store = fixture.open();
    cached(&mut store, "square", OUTSIDE);
    queued(&mut store, 1, "square", &helper(), NOW);
    queued(&mut store, 2, "square", &helper(), NOW);
    assert_eq!(store.is_waiting(&id(1)), Ok(true));
    store.hold_queued(OUTSIDE, NOW).unwrap();
    assert_eq!(store.is_waiting(&id(1)), Ok(false));
    store.delivered(&id(1), 2, NOW).unwrap();
    let held = store.held_list(None).unwrap();
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].id, id(2));
}

#[test]
fn a_held_room_opens_shared_with_the_network_it_was_asked_for() {
    let fixture = Store::new("held-room-shared");
    let mut store = fixture.open();
    let mut write = porch(None);
    write.belongs.shared_with = Some(OTHER);
    let belongs = write.belongs;
    store
        .hold_room(&id(1), "member-computer", &helper(), write, NOW)
        .unwrap();
    let held = store.held_list(None).unwrap().pop().unwrap();
    assert_eq!(held.belongs(), belongs);
    for (network, other, phrase) in [
        (OUTSIDE, "nearby", "not a network"),
        (OUTSIDE, OUTSIDE, "the room store could not be written"),
        ("local", OTHER, "the room store could not be written"),
    ] {
        let mut write = porch(None);
        write.room = "shed";
        write.belongs = Belongs {
            network,
            shared_with: Some(other),
        };
        let held = store.hold_room(&id(2), "member-computer", &helper(), write, NOW);
        assert_eq!(held, Err(phrase.into()), "{network} {other}");
    }
    let opened = store.release_room(&id(1), "node-a", "Porch", None, NOW + 1.0);
    opened.unwrap();
    assert_eq!(store.room("porch").unwrap().unwrap().belongs(), belongs);
}

#[test]
fn a_held_post_says_which_network_its_room_is_shared_with() {
    let fixture = Store::new("held-post-shared");
    let mut store = fixture.open();
    let shared = Belongs {
        network: OUTSIDE,
        shared_with: Some(OTHER),
    };
    store
        .create_room("porch", "node-a", "Porch", NOW, shared)
        .unwrap();
    store
        .hold(
            &id(1),
            "porch",
            "member-computer",
            &helper(),
            "A post",
            post(),
            NOW,
        )
        .unwrap();
    let held = store.held_list(None).unwrap().pop().unwrap();
    assert_eq!(held.belongs(), shared);
}
