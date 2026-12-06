use super::*;
use crate::store::tests::Store;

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
        store.require_status_owner("room", "work", &other, NOW),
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
        store.require_status_owner("room", "work", &other, NOW + 59.0),
        Err(OWNED.into()),
        "a live line belongs to its owner"
    );
    assert_eq!(
        store.require_status_owner("room", "work", &other, NOW + 60.0),
        Ok(()),
        "an expired line is no one's"
    );
    assert_eq!(
        store.require_status_owner("room", "work", &member(), NOW),
        Ok(())
    );
    assert_eq!(
        store.require_status_owner("room", "work", &Author::human("member"), NOW),
        Ok(())
    );
}
