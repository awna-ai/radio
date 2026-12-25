use super::*;
use radio_link::moderation::{Act, ModerationRecord, room_name};

const NOT_A_MODERATOR: &str = "only a moderator does that";

fn moderate(
    server: &mut Server,
    op: &str,
    network: &str,
    act: serde_json::Value,
) -> Result<u64, String> {
    let request = serde_json::json!({"v":1,"op":op,"network":network,"act":act});
    server
        .dispatch(request)
        .map(|answer| answer.moderation.unwrap().standing)
}

fn act(server: &mut Server, network: &str, act: serde_json::Value) -> Result<u64, String> {
    moderate(server, "network_moderate", network, act)
}

fn undo(server: &mut Server, network: &str, act: serde_json::Value) -> Result<u64, String> {
    moderate(server, "network_moderate_undo", network, act)
}

fn kept(server: &Server, network: &str) -> Vec<ModerationRecord> {
    let (db, _) = server.network_store_and_key(network).unwrap();
    db.moderation().unwrap()
}

fn secret(server: &Server, network: &str) -> String {
    server
        .store
        .room_secret(network, "garden")
        .unwrap()
        .unwrap()
}

fn say(server: &mut Server, room: &str, body: &str) {
    let host = server.host.clone();
    let author = Author::member("helper", "wren");
    let at = now().unwrap();
    server.store.post(room, &host, &author, body, at).unwrap();
}

/// A founder with the room `garden`, one message in it, and a member that holds both.
fn shared_room() -> RecordPushFixture {
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let network = fixture.network.clone();
    let opened = room_network_open("create_room", "garden", &network);
    fixture.founder.dispatch(opened).unwrap();
    say(&mut fixture.founder, "garden", "hello");
    let member = fixture.member_key.public().to_string();
    room_invite(&mut fixture.founder, "garden", &member, true).unwrap();
    fixture.wait_for(|| {
        let held = fixture.member.store.since("garden", 0, 10);
        held.is_ok_and(|messages| messages.len() == 1)
            && fixture
                .member
                .store
                .room_secret(&network, "garden")
                .unwrap()
                .is_some()
    });
    fixture
}

fn name_the_member(fixture: &mut RecordPushFixture) {
    let computer = fixture.member_key.public().to_string();
    let request = serde_json::json!({
        "v":1,"op":"network_moderator_add","network":fixture.network,"computer":computer
    });
    fixture.founder.dispatch(request).unwrap();
    fixture.wait_for(|| {
        let (db, _) = fixture
            .member
            .network_store_and_key(&fixture.network)
            .unwrap();
        db.fleet().unwrap().unwrap().body.moderators == [computer.clone()]
    });
}

#[test]
fn a_moderators_hide_reaches_a_members_store_and_an_undo_lifts_it_on_both() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let hide = serde_json::json!({"kind":"hide","room":"garden","seq":1});
    assert_eq!(
        act(&mut fixture.member, &network, hide.clone()),
        Err(NOT_A_MODERATOR.into())
    );
    assert!(kept(&fixture.member, &network).is_empty());

    name_the_member(&mut fixture);
    assert_eq!(act(&mut fixture.member, &network, hide.clone()), Ok(1));
    let hidden = kept(&fixture.member, &network);
    fixture.wait_for(|| kept(&fixture.founder, &network) == hidden);
    let [record] = &hidden[..] else {
        panic!("one record")
    };
    let home = fixture.founder_key.public().to_string();
    let Act::Hide { room, seq, .. } = &record.body.act else {
        panic!("a hide")
    };
    assert_eq!(
        (room, *seq),
        (
            &room_name(
                &secret(&fixture.founder, &network),
                &network,
                &home,
                "garden"
            ),
            1
        )
    );
    let text = serde_json::to_string(record).unwrap();
    assert!(!text.contains("garden") && !text.contains("hello") && !text.contains(&home));

    assert_eq!(undo(&mut fixture.founder, &network, hide.clone()), Ok(0));
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 2);
    assert_eq!(
        kept(&fixture.member, &network),
        kept(&fixture.founder, &network)
    );
    assert_eq!(
        undo(&mut fixture.member, &network, hide),
        Err("nothing to undo".into())
    );
}

/// The home and a copy hold it differently, so each signs from its own store.
#[test]
fn a_home_and_a_copy_sign_the_same_hide_of_each_kind_of_message() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    name_the_member(&mut fixture);
    let home = fixture.founder_key.public();
    let mut post = member_room_post();
    post.author_kind = "helper".into();
    let pusher = fixture
        .member
        .network_links_for_test()
        .node_for_test(&network)
        .unwrap()
        .room_pusher();
    assert_eq!(pusher.post(home, &post), Ok(2));
    let host = fixture.founder.host.clone();
    let wren = Author::human("wren");
    let store = &mut fixture.founder.store;
    let at = now().unwrap();
    store
        .set_status("garden", &host, "goal", "two lines", &wren, None, at)
        .unwrap();
    store
        .clear_status("garden", &host, "goal", &wren, at)
        .unwrap();
    fixture.founder.network_links_for_test().wake_rooms();
    fixture.wait_for(|| {
        let held = fixture.member.store.since("garden", 0, 10);
        held.is_ok_and(|messages| messages.len() == 4)
    });
    for seq in 1..=4 {
        let hide = serde_json::json!({"kind":"hide","room":"garden","seq":seq});
        let signed = |server: &mut Server| {
            act(server, &network, hide.clone()).unwrap();
            let own = server.network_store_and_key(&network).unwrap().1;
            let own = own.public().to_string();
            let mut records = kept(server, &network);
            records.retain(|record| record.body.signer == own);
            records.pop().unwrap().body.act
        };
        let at_home = signed(&mut fixture.founder);
        assert!(matches!(at_home, Act::Hide { seq: hidden, .. } if hidden == seq));
        assert_eq!(at_home, signed(&mut fixture.member), "{seq}");
    }
}

#[test]
fn a_muted_moderator_is_refused_the_undo_of_their_own_mute() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    name_the_member(&mut fixture);
    let member = fixture.member_key.public().to_string();
    let mute = serde_json::json!({"kind":"mute","room":"garden","computer":member});
    assert_eq!(act(&mut fixture.founder, &network, mute.clone()), Ok(1));
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
    assert_eq!(
        undo(&mut fixture.member, &network, mute),
        Err("nobody undoes their own mute".into())
    );
    assert_eq!(kept(&fixture.member, &network).len(), 1);
}

#[test]
fn a_removal_and_a_mute_reach_a_members_store() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let someone = radio_link::SecretKey::generate().public().to_string();
    let mute = serde_json::json!({"kind":"mute","room":"garden","computer":someone});
    let remove = serde_json::json!({"kind":"remove","computer":someone});
    assert_eq!(act(&mut fixture.founder, &network, mute.clone()), Ok(1));
    assert_eq!(act(&mut fixture.founder, &network, remove.clone()), Ok(1));
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 2);
    let acts: Vec<_> = kept(&fixture.founder, &network)
        .into_iter()
        .map(|record| record.body.act)
        .collect();
    let home = fixture.founder_key.public().to_string();
    let room = room_name(
        &secret(&fixture.founder, &network),
        &network,
        &home,
        "garden",
    );
    let subject = someone.clone();
    assert_eq!(acts[0], Act::Mute { room, subject });
    assert_eq!(acts[1], Act::Remove { subject: someone });
    assert_eq!(undo(&mut fixture.founder, &network, mute), Ok(0));
    assert_eq!(
        undo(&mut fixture.founder, &network, remove),
        Err("only a hidden message or a mute can be undone".into())
    );
}

#[test]
fn an_act_that_names_nothing_here_is_refused_and_signs_nothing() {
    let (_fixture, mut server, network) = relay_fixture();
    let other = server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"meadow","scope":"internal"}))
        .unwrap()
        .network
        .unwrap()
        .id;
    for (room, network) in [("garden", &network), ("porch", &other)] {
        let opened = room_network_open("create_room", room, network);
        server.dispatch(opened).unwrap();
        say(&mut server, room, "hello");
    }
    let someone = radio_link::SecretKey::generate().public().to_string();
    let founder = server.network_store_and_key(&network).unwrap().1;
    let founder = founder.public().to_string();
    for (act, both, expected) in [
        // The computer's own room is on no network.
        (
            serde_json::json!({"kind":"hide","room":"test-host","seq":1}),
            true,
            "no such room",
        ),
        (
            serde_json::json!({"kind":"hide","room":"porch","seq":1}),
            true,
            "no such room",
        ),
        (
            serde_json::json!({"kind":"mute","room":"porch","computer":someone}),
            true,
            "no such room",
        ),
        (
            serde_json::json!({"kind":"mute","room":"nowhere","computer":someone}),
            true,
            "no such room",
        ),
        (
            serde_json::json!({"kind":"hide","room":"garden","seq":2}),
            false,
            "no such message",
        ),
        (
            serde_json::json!({"kind":"hide","room":"garden","seq":0}),
            false,
            "no such message",
        ),
        (
            serde_json::json!({"kind":"mute","room":"garden","computer":"birch"}),
            true,
            "not a computer key",
        ),
        (
            serde_json::json!({"kind":"remove","computer":"a".repeat(63)}),
            true,
            "not a computer key",
        ),
        (
            serde_json::json!({"kind":"remove","computer":founder}),
            false,
            "the founder can't be moderated",
        ),
    ] {
        let answer = moderate(&mut server, "network_moderate", &network, act.clone());
        assert_eq!(answer, Err(expected.into()), "{act}");
        let expected = if both {
            expected
        } else if act["kind"] == "remove" {
            "only a hidden message or a mute can be undone"
        } else {
            "nothing to undo"
        };
        assert_eq!(
            undo(&mut server, &network, act.clone()),
            Err(expected.into()),
            "{act}"
        );
    }
    assert!(kept(&server, &network).is_empty());
}

#[test]
fn a_network_that_can_not_be_moderated_is_refused() {
    let (_fixture, mut server, network) = relay_fixture();
    let personal = room_post_network(&mut server);
    let someone = radio_link::SecretKey::generate().public().to_string();
    let remove = serde_json::json!({"kind":"remove","computer":someone});
    // A relay change under way touches the network's record, which this does not.
    let guard = server.relay_guard(&network, false).unwrap();
    assert_eq!(act(&mut server, &network, remove.clone()), Ok(1));
    drop(guard);
    server.fleet_db().unwrap().leave_network(&network).unwrap();
    for (network, expected) in [
        (personal.as_str(), "the personal network has no moderators"),
        (network.as_str(), "that network was left"),
        ("unknown", "no such network"),
    ] {
        for op in ["network_moderate", "network_moderate_undo"] {
            let answer = moderate(&mut server, op, network, remove.clone());
            assert_eq!(answer, Err(expected.into()), "{op}");
        }
    }
}

/// An app that repeats an act uses up none of what the members take from this computer.
#[test]
fn records_signed_while_a_push_runs_wait_for_it_and_a_repeat_adds_none() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let mutes = [(); 2].map(|()| {
        let someone = radio_link::SecretKey::generate().public().to_string();
        serde_json::json!({"kind":"mute","room":"garden","computer":someone})
    });
    fixture
        .founder
        .network_links_for_test()
        .hold_moderation_for_test(&network);
    for mute in mutes.iter().chain(&mutes) {
        assert_eq!(act(&mut fixture.founder, &network, mute.clone()), Ok(1));
    }
    let undone = undo(&mut fixture.founder, &network, mutes[0].clone());
    assert_eq!(undone, Ok(0));
    let signed = kept(&fixture.founder, &network);
    assert_eq!(signed.len(), 3);
    let waiting = fixture
        .founder
        .network_links_for_test()
        .waiting_for_test(&network);
    assert_eq!(waiting, Some(signed.clone()));
    assert!(kept(&fixture.member, &network).is_empty());

    let sync = fixture.founder.network_sync().unwrap();
    while super::super::network_links::hand_over_waiting(&sync, &network) {}
    assert_eq!(kept(&fixture.member, &network), signed);
    let links = fixture.founder.network_links_for_test();
    assert_eq!(links.waiting_for_test(&network), None, "the push ended");
}

#[test]
fn a_copy_without_its_secret_refuses_room_acts_and_signs_nothing() {
    let (fixture, mut server, network) = relay_fixture();
    let home = radio_link::SecretKey::generate().public().to_string();
    let at = now().unwrap();
    let push = radio_rooms::CachedPush {
        room: "garden".into(),
        title: "Garden".into(),
        created: at,
        after: 0,
        from_start: true,
        messages: vec![radio_rooms::Message {
            seq: 1,
            kind: radio_rooms::MessageKind::Post,
            author_host: home.clone(),
            author: Author::member("helper", "wren"),
            body: "hello".into(),
            sent_at: at,
            delivered_at: None,
        }],
        status: vec![],
    };
    server
        .store
        .cache_push(&network, "birch", &home, &push, at)
        .unwrap();
    let secret = "a".repeat(64);
    server
        .store
        .keep_secret(&network, &home, "garden", &secret)
        .unwrap();
    let conn = rusqlite::Connection::open(fixture.db()).unwrap();
    conn.execute("DELETE FROM room_secrets WHERE room='garden'", [])
        .unwrap();
    let someone = radio_link::SecretKey::generate().public().to_string();
    for act in [
        serde_json::json!({"kind":"hide","room":"garden","seq":1}),
        serde_json::json!({"kind":"mute","room":"garden","computer":someone}),
    ] {
        for op in ["network_moderate", "network_moderate_undo"] {
            assert_eq!(
                moderate(&mut server, op, &network, act.clone()),
                Err("the room's home has not sent this computer the room's secret yet".into()),
                "{op}: {act}"
            );
            assert!(kept(&server, &network).is_empty());
        }
    }
}

#[test]
fn both_moderation_hashes_need_the_rooms_secret() {
    use radio_link::moderation::SharedMessage;
    let (_fixture, mut server, network) = relay_fixture();
    server
        .dispatch(room_network_open("create_room", "garden", &network))
        .unwrap();
    say(&mut server, "garden", "hello");
    let own = server
        .network_store_and_key(&network)
        .unwrap()
        .1
        .public()
        .to_string();
    let hide = serde_json::json!({"kind":"hide","room":"garden","seq":1});
    assert_eq!(act(&mut server, &network, hide), Ok(1));
    let records = kept(&server, &network);
    let Act::Hide { room, message, .. } = &records[0].body.act else {
        panic!("a hide")
    };
    let secret = secret(&server, &network);
    let held = server
        .store
        .numbered(&network, &own, "garden", 1)
        .unwrap()
        .unwrap();
    let message_hash = |secret: &str| {
        SharedMessage {
            secret,
            home: &held.home,
            room: "garden",
            seq: 1,
            author: &held.author,
            kind: held.kind,
            sent_at: held.sent_at,
            body: &held.body,
        }
        .hash()
    };
    for wrong in ["", &"b".repeat(64)] {
        assert_ne!(*room, room_name(wrong, &network, &own, "garden"));
        assert_ne!(*message, message_hash(wrong));
    }
    assert_eq!(*room, room_name(&secret, &network, &own, "garden"));
    assert_eq!(*message, message_hash(&secret));
}

#[test]
fn reopening_the_home_keeps_the_same_moderated_room_name() {
    let (fixture, mut server, network) = relay_fixture();
    server
        .dispatch(room_network_open("create_room", "garden", &network))
        .unwrap();
    say(&mut server, "garden", "hello");
    let hide = serde_json::json!({"kind":"hide","room":"garden","seq":1});
    assert_eq!(act(&mut server, &network, hide.clone()), Ok(1));
    let before = kept(&server, &network)[0].body.act.clone();
    assert_eq!(undo(&mut server, &network, hide.clone()), Ok(0));
    server.store = RoomStore::open(&fixture.db()).unwrap();
    assert_eq!(act(&mut server, &network, hide), Ok(1));
    assert_eq!(kept(&server, &network).last().unwrap().body.act, before);
    let secret = secret(&server, &network);
    let own = server
        .network_store_and_key(&network)
        .unwrap()
        .1
        .public()
        .to_string();
    let Act::Hide { room, .. } = before else {
        panic!("a hide")
    };
    assert_eq!(room, room_name(&secret, &network, &own, "garden"));
}
