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
