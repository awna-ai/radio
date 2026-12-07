use super::*;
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
    let (messages, outbox) = store.read_with_outbox("square", None, 32).unwrap();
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
            "DROP TABLE held;
             DELETE FROM schema_version; INSERT INTO schema_version VALUES ({});",
            MIGRATIONS.len() - 1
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
    let seq = store
        .release_turn(
            &id(1),
            "table",
            "node-a",
            &helper(),
            "A turn",
            "{\"round\":2}",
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
