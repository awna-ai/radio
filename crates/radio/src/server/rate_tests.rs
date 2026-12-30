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
    written(
        &mut server,
        room_network_open("create_room", "alder", &inside),
    )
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
    let cleared = written(&mut server, clear).unwrap();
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
        members(&server, &network),
        crate::server::shared_links::SharedLinks::none(),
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
    let cleared = written(&mut server, clear).unwrap();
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

fn network_rate(server: &mut Server, network: &str, rate: Option<(u32, u32)>) -> serde_json::Value {
    let mut request = serde_json::json!({"v":1,"op":"network_rate","network":network});
    if let Some((minute, day)) = rate {
        request["minute"] = minute.into();
        request["day"] = day.into();
    }
    serde_json::to_value(server.dispatch(request).unwrap()).unwrap()["network"].clone()
}

#[test]
fn the_founder_sets_a_networks_rate_and_any_member_reads_it() {
    let (fixture, mut server, network) = relay_fixture();
    let default = network_rate(&mut server, &network, None);
    assert_eq!(default["rate"], serde_json::json!({"minute":20,"day":600}));
    let version = default["version"].as_u64().unwrap();
    let set = network_rate(&mut server, &network, Some((50, 1000)));
    assert_eq!(set["rate"], serde_json::json!({"minute":50,"day":1000}));
    assert_eq!(set["version"], version + 1);
    let same = network_rate(&mut server, &network, Some((50, 1000)));
    assert_eq!(same, set, "the same rate signs nothing");
    fs::write(
        fixture
            .0
            .join("link/networks")
            .join(format!("{network}.key")),
        radio_link::SecretKey::generate().to_bytes(),
    )
    .unwrap();
    assert_eq!(network_rate(&mut server, &network, None), set);
    let request = serde_json::json!({
        "v":1,"op":"network_rate","network":network,"minute":50,"day":1000
    });
    let mut not_a_rate = request.clone();
    not_a_rate["minute"] = 0.into();
    for request in [request, not_a_rate] {
        assert_eq!(
            server.dispatch(request).unwrap_err(),
            "only the founder changes the network's record"
        );
    }
}

#[test]
fn a_record_that_cannot_be_read_never_gives_this_computer_a_higher_rate() {
    let (_fixture, mut server, network) = relay_fixture();
    assert_eq!(server.network_own_rate(&network), Ok(RATE));
    network_rate(&mut server, &network, Some((5, 600)));
    assert_eq!(server.network_own_rate(&network).unwrap().minute, 5);
    let path = server.network_store_file(&network).unwrap();
    fs::write(path, "not a store").unwrap();
    assert!(server.network_own_rate(&network).is_err());
    assert_eq!(server.network_own_rate(&"ab".repeat(32)), Ok(RATE));
}

#[test]
fn a_rate_waits_for_a_relay_change_that_is_running() {
    let (_fixture, mut server, network) = relay_fixture();
    let before = relay_stored(&server, &network);
    let guard = server.relay_guard(&network, false).unwrap();
    let request = serde_json::json!({
        "v":1,"op":"network_rate","network":network,"minute":50,"day":1000
    });
    assert_eq!(
        server.dispatch(request).unwrap_err(),
        "a relay change for this network is still running"
    );
    assert_eq!(relay_stored(&server, &network), before);
    drop(guard);
}

#[test]
fn a_rate_that_is_not_one_changes_nothing() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let mut init = |name: &str, scope: &str| {
        let request = serde_json::json!({"v":1,"op":"network_init","name":name,"scope":scope});
        server.dispatch(request).unwrap().network.unwrap().id
    };
    let network = init("orchard", "internal");
    let left = init("meadow", "external");
    let personal = server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"home"}))
        .unwrap()
        .network
        .unwrap()
        .id;
    leave_index(&fixture, &left);
    let before = relay_stored(&server, &network);
    let not_a_rate = radio_link::fleet_db::NOT_A_RATE;
    let both = "a rate needs both minute and day";
    let unknown = "ab".repeat(32);
    for (id, minute, day, error) in [
        (&network, Some(0), Some(600), not_a_rate),
        (&network, Some(20), Some(19), not_a_rate),
        (&network, Some(101), Some(3000), not_a_rate),
        (&network, Some(100), Some(3001), not_a_rate),
        (&network, Some(20), None, both),
        (&network, None, Some(600), both),
        (
            &personal,
            Some(20),
            Some(600),
            "the personal network has no rate",
        ),
        (&personal, None, None, "the personal network has no rate"),
        (&left, None, None, "that network was left"),
        (&unknown, None, None, "no such network"),
    ] {
        let mut request = serde_json::json!({"v":1,"op":"network_rate","network":id});
        for (field, value) in [("minute", minute), ("day", day)] {
            if let Some(value) = value {
                request[field] = value.into();
            }
        }
        assert_eq!(
            server.dispatch(request.clone()).unwrap_err(),
            error,
            "{request}"
        );
        assert_eq!(relay_stored(&server, &network), before);
    }
}

#[test]
fn this_computers_own_writes_follow_the_rate_the_founder_set() {
    let (_fixture, mut server, network) = relay_fixture();
    written(
        &mut server,
        room_network_open("create_room", "garden", &network),
    )
    .unwrap();
    server
        .dispatch(serde_json::json!({
            "v":1,"op":"register","app":"lantern","app_version":"1.0",
            "members":[{"kind":"helper","name":"wren"}]
        }))
        .unwrap();
    let mut post = || server.dispatch(held_write("post", "garden", &wren()));
    for _ in 0..20 {
        post().unwrap();
    }
    assert_eq!(post(), Err(RATE_REACHED.into()));
    network_rate(&mut server, &network, Some((22, 600)));
    let mut post = || server.dispatch(held_write("post", "garden", &wren()));
    post().unwrap();
    post().unwrap();
    assert_eq!(post(), Err(RATE_REACHED.into()));
}

/// Has the member `cedar` post into `garden` until its home here asks it to try again.
fn posts_taken(
    home: &dyn radio_link::room::RoomHome,
    network: &str,
    cedar: &radio_link::SecretKey,
    from: u64,
) -> u64 {
    let mut post = member_room_post();
    post.author_kind = "helper".into();
    for taken in 0.. {
        post.id = format!("{:032x}", from + taken);
        let incoming = radio_link::room::Incoming {
            from: cedar.public(),
            from_name: "cedar",
            network,
            post: &post,
        };
        if home.post(&incoming).is_err() {
            return taken;
        }
    }
    unreachable!()
}

#[test]
fn a_home_takes_what_the_founders_rate_allows_and_no_record_goes_past_the_ceiling() {
    let (fixture, mut server, network, opener, cedar) = invite_fixture();
    room_invite(&mut server, "garden", &cedar.public().to_string(), true).unwrap();
    let (wake, _woken) = std::sync::mpsc::sync_channel(1);
    let home = room_home::NetworkHome::open(
        room_home::LinkStore::new(&fixture.db(), None),
        "test-host".into(),
        network.clone(),
        opener,
        wake,
        members(&server, &network),
        crate::server::shared_links::SharedLinks::none(),
    );
    assert_eq!(posts_taken(&home, &network, &cedar, 0), 20);
    network_rate(&mut server, &network, Some((25, 600)));
    assert_eq!(posts_taken(&home, &network, &cedar, 1000), 5, "at once");
    // A founder whose own program would sign any rate.
    let (mut db, key) = server.network_store_and_key(&network).unwrap();
    let mut body = db.fleet().unwrap().unwrap().body;
    body.version += 1;
    let any = radio_link::fleet::Rate {
        minute: 5000,
        day: 90_000,
    };
    body.rate = Some(radio_link::fleet::SignedRate {
        now: any,
        highest: any,
    });
    db.store_record(&radio_link::fleet::sign(
        body,
        radio_link::fleet::Signer::Founder,
        &key,
    ))
    .unwrap();
    assert_eq!(
        posts_taken(&home, &network, &cedar, 2000),
        75,
        "the ceiling"
    );
    let shown = network_rate(&mut server, &network, None);
    assert_eq!(shown["rate"], serde_json::json!({"minute":100,"day":3000}));
}

#[test]
fn a_receiver_keeps_what_the_highest_rate_ever_set_allowed() {
    use radio_link::room::{IncomingPush, RoomCache};
    let (fixture, mut server, network, own, cedar) = invite_fixture();
    let cedar_id = cedar.public().to_string();
    let cache = room_cache::NetworkCache::open(
        &fixture.db(),
        server.network_sync().unwrap().deliveries,
        members(&server, &network),
        network.clone(),
        (own.clone(), "test-host".into()),
        crate::server::shared_links::SharedLinks::none(),
    );
    let kept = |room: &str| {
        let mut push = participant_push(&cedar_id, &own);
        push.room = room.into();
        push.messages = (1..=30)
            .map(|seq| radio_link::wire::PushedMessage {
                seq,
                ..push.messages[0].clone()
            })
            .collect();
        cache
            .push(&IncomingPush {
                from: cedar.public(),
                from_name: "cedar",
                network: &network,
                push: &push,
            })
            .unwrap();
        fixture.reader().since(room, 0, 500).unwrap().len()
    };
    network_rate(&mut server, &network, Some((25, 600)));
    network_rate(&mut server, &network, Some((10, 600)));
    assert_eq!(
        kept("meadow"),
        25,
        "history from before it was lowered stays"
    );
}
