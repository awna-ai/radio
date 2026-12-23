use super::*;
use radio_rooms::{RATE_REACHED, ROOMS_FULL};

fn wren() -> serde_json::Value {
    serde_json::json!({"kind":"helper","name":"wren"})
}

/// Has this computer post as often as it may in a minute into `room`.
fn fill(server: &mut Server, room: &str) {
    let host = server.host.clone();
    for _ in 0..20 {
        server
            .store
            .post(room, &host, &Author::human("ash"), "hello", now().unwrap())
            .unwrap();
    }
}

#[test]
fn this_computers_own_writes_into_another_network_are_rated() {
    let (_fixture, mut server, _, inside) = held_fixture();
    for _ in 0..20 {
        server
            .dispatch(held_write("post", "birch", &wren()))
            .unwrap();
        server
            .dispatch(held_write("status_set", "birch", &wren()))
            .unwrap();
    }
    server
        .dispatch(room_network_open("create_room", "alder", &inside))
        .unwrap();
    for op in ["post", "status_set", "status_clear"] {
        for room in ["birch", "alder"] {
            assert_eq!(
                server.dispatch(held_write(op, room, &wren())),
                Err(RATE_REACHED.into()),
                "{op} {room}"
            );
        }
    }
    assert_eq!(messages(&server, "birch").len(), 40);
    assert_eq!(
        server.store.status("birch", now().unwrap()).unwrap().len(),
        1
    );
    let person = serde_json::json!({"kind":"human","name":"ash"});
    let mut clear = held_write("status_clear", "birch", &person);
    clear["key"] = serde_json::json!("busy-wren");
    let cleared = server.dispatch(clear).unwrap();
    assert_eq!(cleared.removed, Some(true), "the person can always clear");
}

#[test]
fn a_turn_counts_as_a_post_and_a_refused_one_takes_no_round() {
    let (_fixture, mut server, _, inside) = held_fixture();
    let mut convene = room_network_open("deliberation_convene", "council", &inside);
    convene["author"] = wren();
    convene["seats"] = serde_json::json!([wren(), {"kind":"human","name":"finch"}]);
    server.dispatch(convene).unwrap();
    fill(&mut server, "birch");
    let turn = held_write("deliberation_turn", "council", &wren());
    assert_eq!(server.dispatch(turn), Err(RATE_REACHED.into()));
    assert!(messages(&server, "council").is_empty());
    let state = serde_json::json!({
        "v":1,"op":"deliberation_state","room":"council","networks":true
    });
    let state = serde_json::to_value(server.dispatch(state).unwrap()).unwrap();
    assert_eq!(state["deliberation"]["round"], 0, "{state}");
    assert_eq!(state["deliberation"]["posted"], serde_json::json!([]));
}

#[test]
fn a_reached_rate_keeps_a_held_post_and_asks_the_person_nothing() {
    let (_fixture, server, _, _) = held_fixture();
    let (confirm, asked) = answering(Answer::Confirmed);
    let mut server = server.with_confirm(Some(confirm));
    let id = held_id(
        server
            .dispatch(held_write("post", "cedar", &wren()))
            .unwrap(),
    );
    fill(&mut server, "cedar");
    let person = serde_json::json!({"kind":"human","name":"ash"});
    assert_eq!(
        server.dispatch(held_write("post", "cedar", &person)),
        Err(RATE_REACHED.into())
    );
    assert!(server.settle_confirmations().is_empty());
    assert!(asked.lock().unwrap().is_empty(), "no alert was shown");
    server.dispatch(approve_request(&id)).unwrap();
    assert_eq!(
        server.settle_confirmations(),
        [Err(RATE_REACHED.to_owned())]
    );
    assert_eq!(held_list(&mut server).len(), 1, "it can be approved later");
    assert_eq!(messages(&server, "cedar").len(), 20);
}

#[test]
fn the_persons_own_networks_have_neither_rate_nor_cap() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"home"}))
        .unwrap();
    let personal = server
        .fleet_db()
        .unwrap()
        .personal_network()
        .unwrap()
        .unwrap()
        .id;
    let person = serde_json::json!({"kind":"human","name":"ash"});
    for (room, network) in [("hearth", personal.as_str()), ("porch", "local")] {
        server
            .dispatch(room_network_open("create_room", room, network))
            .unwrap();
        for _ in 0..25 {
            server.dispatch(held_write("post", room, &person)).unwrap();
            server
                .dispatch(held_write("status_set", room, &person))
                .unwrap();
        }
        // Nor a bound on what their rooms take.
        take_all_space(&fixture, room);
        server.dispatch(held_write("post", room, &person)).unwrap();
    }
    let listed = server.dispatch(serde_json::json!({"v":1,"op":"network_list"}));
    let networks = listed.unwrap().networks.unwrap();
    assert_eq!((networks.len(), networks[0].rooms_full), (1, None));
}

#[test]
fn a_participant_past_its_rate_is_asked_to_try_again() {
    use radio_link::{
        room::{Incoming, IncomingStatus, RoomHome},
        wire::{ROOM_STORE, RoomStatusEdit},
    };
    let (fixture, mut server, network, opener, cedar) = invite_fixture();
    room_invite(&mut server, "garden", &cedar.public().to_string(), true).unwrap();
    let (wake, _woken) = std::sync::mpsc::sync_channel(1);
    let home = room_home::NetworkHome::open(
        room_home::LinkStore::new(&fixture.db(), None),
        "test-host".into(),
        network.clone(),
        opener,
        wake,
    );
    let mut post = member_room_post();
    post.room = "garden".into();
    post.author_kind = "helper".into();
    let mut edit = RoomStatusEdit {
        room: "garden".into(),
        id: String::new(),
        author_kind: "helper".into(),
        author: "wren".into(),
        key: "work".into(),
        line: None,
        expires: None,
        sent: post.sent,
        at: post.at,
    };
    for id in 0..21 {
        post.id = format!("{id:032x}");
        edit.id = format!("{id:032x}");
        let posted = home.post(&Incoming {
            from: cedar.public(),
            from_name: "cedar",
            network: &network,
            post: &post,
        });
        let edited = home.status(&IncomingStatus {
            from: cedar.public(),
            from_name: "cedar",
            network: &network,
            edit: &edit,
        });
        if id < 20 {
            assert_eq!((posted, edited), (Ok(id + 1), Ok(None)));
        } else {
            assert_eq!((posted, edited), (Err(ROOM_STORE), Err(ROOM_STORE)));
        }
    }
}

/// Has `room` take all the space its network's rooms may.
fn take_all_space(fixture: &Fixture, room: &str) {
    resize(fixture, room, 1 << 30);
}

fn resize(fixture: &Fixture, room: &str, size: i64) {
    rusqlite::Connection::open(fixture.db())
        .unwrap()
        .execute(
            "UPDATE rooms SET size = ?2 WHERE id = ?1",
            rusqlite::params![room, size],
        )
        .unwrap();
}

/// Writes as much text as a day's posts may hold, and all but a few bytes of what its status
/// messages may, an hour ago.
fn write_a_days_text(fixture: &Fixture, server: &mut Server, room: &str) {
    let host = server.host.clone();
    let earlier = now().unwrap() - 3_600.0;
    let (ash, text) = (Author::human("ash"), "x".repeat(4_096));
    for _ in 0..256 {
        let store = &mut server.store;
        store.post(room, &host, &ash, &text, earlier).unwrap();
    }
    let seq = server
        .store
        .set_status_visible(room, "mood", "calm", &host, &ash, None, earlier, true)
        .unwrap();
    rusqlite::Connection::open(fixture.db())
        .unwrap()
        .execute(
            "UPDATE messages SET body = CAST(zeroblob(1048576 - 3) AS TEXT) WHERE room = ?1 AND seq = ?2",
            rusqlite::params![room, seq as i64],
        )
        .unwrap();
}

#[test]
fn a_megabyte_of_text_in_a_day_is_all_this_computer_may_write() {
    let (fixture, mut server, _, inside) = held_fixture();
    let person = serde_json::json!({"kind":"human","name":"ash"});
    let mut convene = room_network_open("deliberation_convene", "council", &inside);
    convene["author"] = wren();
    convene["seats"] = serde_json::json!([wren(), {"kind":"human","name":"finch"}]);
    server.dispatch(convene).unwrap();
    let held = ["post", "status_set"]
        .map(|op| held_id(server.dispatch(held_write(op, "cedar", &wren())).unwrap()));
    write_a_days_text(&fixture, &mut server, "birch");
    write_a_days_text(&fixture, &mut server, "cedar");
    for (op, room, author) in [
        ("post", "birch", wren()),
        ("deliberation_turn", "council", wren()),
        ("status_set", "birch", wren()),
        ("status_clear", "birch", wren()),
        ("post", "cedar", person),
    ] {
        assert_eq!(
            server.dispatch(held_write(op, room, &author)),
            Err(RATE_REACHED.into()),
            "{op} into {room}"
        );
    }
    for id in held {
        server.dispatch(approve_request(&id)).unwrap();
        let settled = server.settle_confirmations();
        assert_eq!(settled, [Err(RATE_REACHED.to_owned())]);
    }
    assert_eq!(held_list(&mut server).len(), 2);
}

#[test]
fn a_full_network_takes_no_write_and_says_so() {
    let (fixture, server, outside, inside) = held_fixture();
    let (confirm, asked) = answering(Answer::Confirmed);
    let mut server = server.with_confirm(Some(confirm));
    let person = serde_json::json!({"kind":"human","name":"ash"});
    let mut convene = room_network_open("deliberation_convene", "council", &inside);
    convene["author"] = wren();
    convene["seats"] = serde_json::json!([wren(), {"kind":"human","name":"finch"}]);
    server.dispatch(convene).unwrap();
    server
        .dispatch(held_write("status_set", "birch", &wren()))
        .unwrap();
    let id = held_id(
        server
            .dispatch(held_write("post", "cedar", &wren()))
            .unwrap(),
    );
    take_all_space(&fixture, "birch");
    for (op, room) in [
        ("post", "birch"),
        ("status_set", "birch"),
        ("status_clear", "birch"),
        ("deliberation_turn", "council"),
    ] {
        assert_eq!(
            server.dispatch(held_write(op, room, &wren())),
            Err(ROOMS_FULL.into()),
            "{op}"
        );
    }
    assert!(messages(&server, "council").is_empty());
    let mut clear = held_write("status_clear", "birch", &person);
    clear["key"] = serde_json::json!("busy-wren");
    let cleared = server.dispatch(clear).unwrap();
    assert_eq!(cleared.removed, Some(true), "the person can always clear");
    // Only that network is full.
    let full = |server: &mut Server, network: &str| {
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
            .unwrap()
            .networks
            .unwrap()
            .into_iter()
            .find(|row| row.id == network)
            .unwrap()
            .rooms_full
    };
    assert_eq!(full(&mut server, &inside), Some(true));
    assert_eq!(full(&mut server, &outside), None);
    take_all_space(&fixture, "cedar");
    assert_eq!(full(&mut server, &outside), Some(true));
    assert_eq!(
        server.dispatch(held_write("post", "cedar", &person)),
        Err(ROOMS_FULL.into())
    );
    assert_eq!(
        server.dispatch(approve_request(&id)),
        Err(ROOMS_FULL.into())
    );
    assert!(server.settle_confirmations().is_empty());
    assert!(asked.lock().unwrap().is_empty(), "no alert was shown");
    resize(&fixture, "cedar", 16_384);
    server.dispatch(approve_request(&id)).unwrap();
    take_all_space(&fixture, "cedar");
    let settled = server.settle_confirmations();
    assert_eq!(settled, [Err(ROOMS_FULL.to_owned())], "filled meanwhile");
    assert_eq!(held_list(&mut server).len(), 1, "it can be approved later");
    assert!(messages(&server, "cedar").is_empty());
}

#[test]
fn a_write_for_another_home_waits_for_space_here() {
    let (fixture, mut server, outside, _) = held_fixture();
    cache_hearth(&fixture, &outside, Vec::new());
    let id = held_id(
        server
            .dispatch(held_write("post", "hearth", &wren()))
            .unwrap(),
    );
    server.dispatch(approve_request(&id)).unwrap();
    // Any room of the network fills it.
    take_all_space(&fixture, "cedar");
    let juniper = serde_json::json!({"kind":"helper","name":"juniper"});
    for op in ["post", "status_set"] {
        assert_eq!(
            server.dispatch(held_write(op, "hearth", &juniper)),
            Err(ROOMS_FULL.into()),
            "{op}"
        );
    }
    assert_eq!(server.settle_confirmations(), [Err(ROOMS_FULL.to_owned())]);
    assert_eq!(
        server.dispatch(approve_request(&id)),
        Err(ROOMS_FULL.into())
    );
    assert_eq!(held_list(&mut server).len(), 1);
    assert!(server.store.outbox("hearth").unwrap().is_empty());
    // A clear takes a line away, there and here.
    let cleared = server.dispatch(held_write("status_clear", "hearth", &juniper));
    assert_eq!(cleared.unwrap().queued, Some(true));
}

#[test]
fn a_held_room_may_be_opened_in_a_full_network() {
    let (fixture, mut server, outside, _) = held_fixture();
    let mut open = room_network_open("create_room", "aspen", &outside);
    open["author"] = wren();
    let id = held_id(server.dispatch(open).unwrap());
    take_all_space(&fixture, "cedar");
    server.dispatch(approve_request(&id)).unwrap();
    assert!(matches!(server.settle_confirmations()[..], [Ok(_)]));
    assert!(server.store.room("aspen").unwrap().is_some());
}
