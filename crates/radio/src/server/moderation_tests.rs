use super::*;
use radio_link::moderation::{Act, ModerationRecord, room_name};

const NOT_A_MODERATOR: &str = "only a moderator does that";

fn mutes(server: &mut Server, room: &str) -> Result<Vec<(String, u64)>, String> {
    let Some((network, members)) = server.moderation_store(room)? else {
        return Ok(Vec::new());
    };
    mutes::room_mutes(&server.store, &members, &network, room)
}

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

/// Waits for the member's start-up read so nothing else brings a record for minutes,
/// and for the founder's earlier push to end so its last `hand_over_waiting` call
/// cannot remove the hold placed here.
fn hold_moderation(fixture: &RecordPushFixture) {
    fixture.wait_for(|| {
        fixture
            .member
            .network_links_for_test()
            .moderation_rounds_for_test(&fixture.network)
            >= 1
            && fixture
                .founder
                .network_links_for_test()
                .waiting_for_test::<ModerationRecord>(&fixture.network)
                .is_none()
    });
    fixture
        .founder
        .network_links_for_test()
        .hold_for_test::<ModerationRecord>(&fixture.network);
}

/// A founder with the room `garden`, one message in it, and a member that holds both.
fn shared_room() -> RecordPushFixture {
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let network = fixture.network.clone();
    let opened = room_network_open("create_room", "garden", &network);
    written(&mut fixture.founder, opened).unwrap();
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

#[test]
fn network_room_handlers_refuse_a_removed_sender_before_reading_the_room() {
    use radio_link::{
        room::{
            Incoming, IncomingLifted, IncomingPush, IncomingSecret, IncomingStatus, RoomCache,
            RoomHome,
        },
        wire::{LiftedMessage, NO_ROOM, RoomSecret, RoomStatusEdit},
    };
    let (fixture, mut server, network, own, cedar) = invite_fixture();
    let cedar_id = cedar.public().to_string();
    room_invite(&mut server, "garden", &cedar_id, true).unwrap();
    let members = members(&server, &network);
    let (wake, _) = std::sync::mpsc::sync_channel(1);
    let home = room_home::NetworkHome::open(
        room_home::LinkStore::new(&fixture.db(), None),
        server.host.clone(),
        network.clone(),
        own.clone(),
        wake,
        members.clone(),
        crate::server::shared_links::SharedLinks::none(),
    );
    let cache = room_cache::NetworkCache::open(
        &fixture.db(),
        server.network_sync().unwrap().deliveries,
        members,
        network.clone(),
        (own.clone(), "maple".into()),
        crate::server::shared_links::SharedLinks::none(),
    );
    let mut push = participant_push(&cedar_id, &own);
    push.room = "birch".into();
    cache
        .push(&IncomingPush {
            from: cedar.public(),
            from_name: "cedar",
            network: &network,
            push: &push,
        })
        .unwrap();
    assert_eq!(
        act(
            &mut server,
            &network,
            serde_json::json!({"kind":"remove","computer":cedar_id})
        ),
        Ok(1)
    );
    let mut post = member_room_post();
    post.author_kind = "helper".into();
    assert_eq!(
        home.post(&Incoming {
            from: cedar.public(),
            from_name: "cedar",
            network: &network,
            post: &post,
        }),
        Err(NO_ROOM)
    );
    let edit = RoomStatusEdit {
        room: "garden".into(),
        id: "cd".repeat(16),
        author_kind: "helper".into(),
        author: "wren".into(),
        key: "work".into(),
        line: Some("ready".into()),
        expires: None,
        sent: post.sent,
        at: post.at,
    };
    assert_eq!(
        home.status(&IncomingStatus {
            from: cedar.public(),
            from_name: "cedar",
            network: &network,
            edit: &edit,
        }),
        Err(NO_ROOM)
    );
    push.participants = None;
    assert_eq!(
        cache.push(&IncomingPush {
            from: cedar.public(),
            from_name: "cedar",
            network: &network,
            push: &push,
        }),
        Err(NO_ROOM)
    );
    assert_eq!(
        cache.secret(&IncomingSecret {
            from: cedar.public(),
            network: &network,
            secret: &RoomSecret {
                room: "birch".into(),
                secret: "ab".repeat(32),
                removed: vec![],
            },
        }),
        Err(NO_ROOM)
    );
    assert_eq!(
        cache.lifted(&IncomingLifted {
            from: cedar.public(),
            network: &network,
            message: &LiftedMessage {
                room: "birch".into(),
                seq: 1,
                author_kind: "helper".into(),
                author: "wren".into(),
                body: "hello".into(),
                quote: None,
            },
        }),
        Err(NO_ROOM)
    );
    assert!(server.store.since("garden", 0, 10).unwrap().is_empty());
    assert_eq!(server.store.room_secret(&network, "birch"), Ok(None));
}

#[test]
fn a_lifted_message_from_the_home_cannot_replace_a_real_cached_message() {
    use radio_link::{
        room::{IncomingLifted, IncomingPush, RoomCache},
        wire::{BAD_POST, LiftedMessage},
    };
    let (fixture, mut server, network, own, cedar) = invite_fixture();
    let cedar_id = cedar.public().to_string();
    room_invite(&mut server, "garden", &cedar_id, true).unwrap();
    let cache = room_cache::NetworkCache::open(
        &fixture.db(),
        server.network_sync().unwrap().deliveries,
        members(&server, &network),
        network.clone(),
        (own.clone(), "maple".into()),
        crate::server::shared_links::SharedLinks::none(),
    );
    let mut push = participant_push(&cedar_id, &own);
    push.room = "birch".into();
    cache
        .push(&IncomingPush {
            from: cedar.public(),
            from_name: "cedar",
            network: &network,
            push: &push,
        })
        .unwrap();
    let before = server.store.since("birch", 0, 10).unwrap();
    assert_eq!(before.len(), 1);
    assert_eq!(
        cache.lifted(&IncomingLifted {
            from: cedar.public(),
            network: &network,
            message: &LiftedMessage {
                room: "birch".into(),
                seq: 1,
                author_kind: "helper".into(),
                author: "finch".into(),
                body: "a different message".into(),
                quote: None,
            },
        }),
        Err(BAD_POST)
    );
    assert_eq!(server.store.since("birch", 0, 10).unwrap(), before);
}

#[test]
fn a_network_removal_closes_the_link_and_keeps_both_room_histories() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let member = fixture.member_key.public();
    let home = fixture.founder_key.public();
    let pusher = fixture
        .member
        .network_links_for_test()
        .node_for_test(&network)
        .unwrap()
        .room_pusher();
    let mut post = member_room_post();
    post.author_kind = "helper".into();
    assert_eq!(post_to_home(&pusher, home, &post), Ok(2));
    fixture.wait_for(|| fixture.member.store.since("garden", 0, 10).unwrap().len() == 2);
    assert!(
        fixture
            .founder
            .network_links_for_test()
            .node_for_test(&network)
            .unwrap()
            .link()
            .connected_to(&member)
    );
    assert_eq!(
        act(
            &mut fixture.founder,
            &network,
            serde_json::json!({"kind":"remove","computer":member.to_string()})
        ),
        Ok(1)
    );
    assert!(
        !fixture
            .founder
            .network_links_for_test()
            .node_for_test(&network)
            .unwrap()
            .link()
            .connected_to(&member)
    );
    post.id = "cd".repeat(16);
    assert!(pusher.post(home, &post).is_err());
    assert_eq!(fixture.founder.store.last_number("garden"), Ok(2));
    assert_eq!(
        room_invite(&mut fixture.founder, "garden", &member.to_string(), true),
        Err(NOT_NETWORK_MEMBER.into())
    );
    let listed = fixture
        .founder
        .dispatch(serde_json::json!({"v":1,"op":"network_computer_list","network":network}))
        .unwrap()
        .computers
        .unwrap();
    assert_eq!(
        listed
            .iter()
            .find(|computer| computer.id == member.to_string())
            .unwrap()
            .state,
        "removed"
    );
    say(&mut fixture.founder, "garden", "after the removal");
    fixture.founder.network_links_for_test().wake_rooms();
    assert_eq!(
        read_numbers(&mut fixture.founder, "garden"),
        Ok(vec![1, 2, 3])
    );
    assert_eq!(read_numbers(&mut fixture.member, "garden"), Ok(vec![1, 2]));
    assert!(fixture.founder.store.room("garden").unwrap().is_some());
    assert!(fixture.member.store.room("garden").unwrap().is_some());
}

#[test]
fn unnaming_a_moderator_closes_the_link_when_an_older_removal_counts() {
    let mut fixture = shared_room();
    name_the_member(&mut fixture);
    let network = fixture.network.clone();
    let member = fixture.member_key.public();
    let signer = radio_link::SecretKey::generate();
    let record = radio_link::moderation::sign(
        radio_link::moderation::ModerationBody {
            network: network.clone(),
            signer: signer.public().to_string(),
            nonce: "ab".repeat(16),
            act: Act::Remove {
                subject: member.to_string(),
            },
        },
        &signer,
    );
    fixture
        .founder
        .network_store_and_key(&network)
        .unwrap()
        .0
        .apply_moderation(&record, &fixture.founder_key.public())
        .unwrap();
    let pusher = fixture
        .member
        .network_links_for_test()
        .node_for_test(&network)
        .unwrap()
        .room_pusher();
    let mut post = member_room_post();
    post.author_kind = "helper".into();
    assert_eq!(
        post_to_home(&pusher, fixture.founder_key.public(), &post),
        Ok(2)
    );
    assert!(
        fixture
            .founder
            .network_links_for_test()
            .node_for_test(&network)
            .unwrap()
            .link()
            .connected_to(&member)
    );
    fixture.founder.dispatch(serde_json::json!({"v":1,"op":"network_moderator_remove","network":network,"computer":member.to_string()})).unwrap();
    assert!(
        !fixture
            .founder
            .network_links_for_test()
            .node_for_test(&network)
            .unwrap()
            .link()
            .connected_to(&member)
    );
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
    assert_eq!(post_to_home(&pusher, home, &post), Ok(2));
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
    assert_eq!(
        acts[0],
        Act::Mute {
            room,
            subject,
            after: 1
        }
    );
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
        written(&mut server, opened).unwrap();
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
    hold_moderation(&fixture);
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
    while super::super::network_links::hand_over_waiting::<ModerationRecord>(&sync, &network) {}
    assert_eq!(kept(&fixture.member, &network), signed);
    let mut links = fixture.founder.network_links_for_test();
    assert_eq!(
        links.waiting_for_test::<ModerationRecord>(&network),
        None,
        "the push ended"
    );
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
        quotes: Default::default(),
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
    written(
        &mut server,
        room_network_open("create_room", "garden", &network),
    )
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
    written(
        &mut server,
        room_network_open("create_room", "garden", &network),
    )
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

fn read_numbers(server: &mut Server, room: &str) -> Result<Vec<u64>, String> {
    server
        .dispatch(serde_json::json!({"v":1,"op":"read","room":room,"since":0,"networks":true}))
        .map(|answer| {
            answer
                .messages
                .unwrap()
                .into_iter()
                .map(|message| message.seq)
                .collect()
        })
}

#[test]
fn a_mute_refuses_own_and_wire_writes_but_leaves_the_earlier_message() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let member = fixture.member_key.public().to_string();
    fixture
        .member
        .dispatch(serde_json::json!({
            "v":1,"op":"register","app":"maple","app_version":"1.0",
            "members":[{"kind":"helper","name":"wren","network":network}]
        }))
        .unwrap();
    let pusher = fixture
        .member
        .network_links_for_test()
        .node_for_test(&network)
        .unwrap()
        .room_pusher();
    let mut post = member_room_post();
    post.author_kind = "helper".into();
    assert_eq!(
        post_to_home(&pusher, fixture.founder_key.public(), &post),
        Ok(2)
    );
    fixture.founder.network_links_for_test().wake_rooms();
    fixture.wait_for(|| fixture.member.store.since("garden", 0, 10).unwrap().len() == 2);
    let mute = serde_json::json!({"kind":"mute","room":"garden","computer":member});
    assert_eq!(act(&mut fixture.founder, &network, mute.clone()), Ok(1));
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    for op in ["post", "status_set", "status_clear"] {
        assert_eq!(
            fixture.member.dispatch(bound_write(op, "garden", &wren)),
            Err("a moderator muted this computer in that room".into()),
            "{op}"
        );
    }
    assert!(fixture.member.store.outbox("garden").unwrap().is_empty());
    assert_eq!(
        pusher.post(fixture.founder_key.public(), &post),
        Ok(2),
        "a numbered retry stays answered"
    );
    post.id = "cd".repeat(16);
    assert_eq!(
        pusher.post(fixture.founder_key.public(), &post),
        Err(radio_link::wire::BAD_POST)
    );
    for line in [Some("working".into()), None] {
        let edit = radio_link::wire::RoomStatusEdit {
            room: "garden".into(),
            id: "ef".repeat(16),
            author_kind: "helper".into(),
            author: "wren".into(),
            key: "work".into(),
            line,
            expires: None,
            sent: post.sent,
            at: post.at,
        };
        assert_eq!(
            pusher.status(fixture.founder_key.public(), &edit),
            Err(radio_link::wire::BAD_POST)
        );
    }
    for server in [&mut fixture.founder, &mut fixture.member] {
        assert_eq!(read_numbers(server, "garden"), Ok(vec![1, 2]));
    }
    assert_eq!(undo(&mut fixture.founder, &network, mute), Ok(0));
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 2);
    assert_eq!(
        fixture
            .member
            .dispatch(bound_write("post", "garden", &wren))
            .unwrap()
            .queued,
        Some(true)
    );
}

fn remove_network_key(server: &Server, network: &str) {
    fs::remove_file(
        server
            .link_dir
            .as_ref()
            .unwrap()
            .join(radio_link::key::NETWORKS_DIR)
            .join(format!("{network}.key")),
    )
    .unwrap();
}

#[test]
fn restored_rooms_read_without_network_keys() {
    let mut fixture = shared_room();
    for server in [&mut fixture.founder, &mut fixture.member] {
        remove_network_key(server, &fixture.network);
        assert_eq!(read_numbers(server, "garden"), Ok(vec![1]));
    }
}

#[test]
fn restored_room_writes_load_a_key_only_for_the_copy() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    written(
        &mut fixture.founder,
        room_network_open("create_room", "birch", &network),
    )
    .unwrap();
    for server in [&mut fixture.founder, &mut fixture.member] {
        server
            .dispatch(serde_json::json!({
                "v":1,"op":"register","app":"maple","app_version":"1.0",
                "members":[{"kind":"helper","name":"wren","network":network}]
            }))
            .unwrap();
        remove_network_key(server, &network);
    }
    let author = serde_json::json!({"kind":"helper","name":"wren"});
    for (room, seq) in [("garden", 2), ("birch", 1)] {
        assert_eq!(
            fixture
                .founder
                .dispatch(bound_write("post", room, &author))
                .map(|answer| answer.seq),
            Ok(Some(seq))
        );
    }
    assert_eq!(
        fixture
            .member
            .dispatch(bound_write("post", "garden", &author)),
        Err("the link key could not be read".into())
    );
}

#[test]
fn a_room_read_fails_when_its_network_store_cannot_be_read() {
    let (_fixture, mut server, network) = relay_fixture();
    written(
        &mut server,
        room_network_open("create_room", "garden", &network),
    )
    .unwrap();
    say(&mut server, "garden", "hello");
    assert_eq!(read_numbers(&mut server, "garden"), Ok(vec![1]));
    let path = server.network_store_file(&network).unwrap();
    fs::write(path, "not a store").unwrap();
    assert!(read_numbers(&mut server, "garden").is_err());
}

pub(super) fn removed_member() -> RecordPushFixture {
    let fixture = shared_room();
    let network = fixture.network.clone();
    let log = fixture.member.log.clone();
    fixture
        .member
        .network_links_for_test()
        .stop_one(&network, &log);
    let (mut founder, key) = fixture.founder.network_store_and_key(&network).unwrap();
    let (removal, _) = founder
        .remove(
            &key,
            &fixture.member_key.public().to_string(),
            now().unwrap(),
        )
        .unwrap();
    let (mut member, key) = fixture.member.network_store_and_key(&network).unwrap();
    assert_eq!(
        member.apply(&key.public(), "", &removal, now().unwrap()),
        Ok(radio_link::fleet_db::Applied::LeftFleet)
    );
    assert_eq!(member.fleet().unwrap(), None);
    fixture
}

#[test]
fn a_removed_members_kept_room_stays_readable() {
    let mut fixture = removed_member();
    assert_eq!(read_numbers(&mut fixture.member, "garden"), Ok(vec![1]));
}

#[test]
fn a_removed_members_post_is_refused_even_without_its_key() {
    let mut fixture = removed_member();
    let mut registration = serde_json::to_value(register(vec![helper()])).unwrap();
    registration["v"] = 1.into();
    fixture.member.dispatch(registration).unwrap();
    let author = serde_json::to_value(helper()).unwrap();
    let request = bound_write("post", "garden", &author);
    let before = fixture
        .member
        .dispatch(request.clone())
        .map(|answer| answer.queued);
    assert_eq!(
        before,
        Err("this computer was removed from that network".into())
    );
    remove_network_key(&fixture.member, &fixture.network);
    assert_eq!(
        fixture.member.dispatch(request).map(|answer| answer.queued),
        before
    );
}

#[test]
fn a_read_fails_when_only_the_hidden_lookup_cannot_be_read() {
    let mut fixture = removed_member();
    assert_eq!(mutes(&mut fixture.member, "garden"), Ok(Vec::new()));
    let path = fixture.member.network_store_file(&fixture.network).unwrap();
    rusqlite::Connection::open(path)
        .unwrap()
        .execute_batch("DROP TABLE moderation;")
        .unwrap();
    assert_eq!(mutes(&mut fixture.member, "garden"), Ok(Vec::new()));
    assert!(read_numbers(&mut fixture.member, "garden").is_err());
}

#[test]
fn a_mute_leaves_out_later_numbers_in_either_arrival_order_and_undo_restores_them() {
    for mute_first in [false, true] {
        let mut fixture = shared_room();
        let network = fixture.network.clone();
        let member = fixture.member_key.public().to_string();
        let home = fixture.founder_key.public().to_string();
        if !mute_first {
            hold_moderation(&fixture);
        }
        let mute = serde_json::json!({"kind":"mute","room":"garden","computer":member});
        assert_eq!(act(&mut fixture.founder, &network, mute.clone()), Ok(1));
        if mute_first {
            fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
        }
        let at = now().unwrap();
        let host = fixture.founder.host.clone();
        assert_eq!(
            fixture.founder.store.post_from_participant(
                "garden",
                &network,
                &host,
                &member,
                &"cd".repeat(16),
                "birch",
                &Author::member("helper", "wren"),
                "after the number",
                at,
                at,
                &home,
                radio_rooms::Rate {
                    minute: 20,
                    day: 200
                },
                false,
            ),
            Ok(2)
        );
        fixture.founder.network_links_for_test().wake_rooms();
        fixture.wait_for(|| fixture.member.store.since("garden", 0, 10).unwrap().len() == 2);
        assert_eq!(read_numbers(&mut fixture.founder, "garden"), Ok(vec![1]));
        if !mute_first {
            assert_eq!(read_numbers(&mut fixture.member, "garden"), Ok(vec![1, 2]));
            let sync = fixture.founder.network_sync().unwrap();
            while super::super::network_links::hand_over_waiting::<ModerationRecord>(
                &sync, &network,
            ) {}
        }
        assert_eq!(read_numbers(&mut fixture.member, "garden"), Ok(vec![1]));
        assert_eq!(undo(&mut fixture.founder, &network, mute), Ok(0));
        fixture.wait_for(|| kept(&fixture.member, &network).len() == 2);
        for server in [&mut fixture.founder, &mut fixture.member] {
            assert_eq!(read_numbers(server, "garden"), Ok(vec![1, 2]));
        }
    }
}

#[test]
fn a_mute_of_another_room_changes_neither_read() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    written(
        &mut fixture.founder,
        room_network_open("create_room", "birch", &network),
    )
    .unwrap();
    let member = fixture.member_key.public().to_string();
    room_invite(&mut fixture.founder, "birch", &member, true).unwrap();
    let mute = serde_json::json!({"kind":"mute","room":"birch","computer":member});
    assert_eq!(act(&mut fixture.founder, &network, mute), Ok(1));
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
    for server in [&mut fixture.founder, &mut fixture.member] {
        assert_eq!(read_numbers(server, "garden"), Ok(vec![1]));
    }
}

#[test]
fn a_muted_home_refuses_its_own_writes_but_the_person_can_clear_status() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    fixture
        .member
        .dispatch(serde_json::json!({
            "v":1,"op":"register","app":"maple","app_version":"1.0",
            "members":[{"kind":"helper","name":"wren","network":network}]
        }))
        .unwrap();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let mut open = room_network_open("deliberation_convene", "birch", &network);
    open["author"] = wren.clone();
    open["seats"] = serde_json::json!([wren, {"kind":"human","name":"birch"}]);
    fixture.member.dispatch(open).unwrap();
    fixture
        .member
        .dispatch(bound_write("status_set", "birch", &wren))
        .unwrap();
    let founder = fixture.founder_key.public().to_string();
    room_invite(&mut fixture.member, "birch", &founder, true).unwrap();
    fixture.wait_for(|| {
        fixture
            .founder
            .store
            .room_secret(&network, "birch")
            .unwrap()
            .is_some()
    });
    let (confirm, asked) = answering(Answer::Confirmed);
    fixture.member.confirm = Some(confirm);
    let mut held_ids = Vec::new();
    for op in ["post", "status_set", "deliberation_turn"] {
        let mut request = held_write(op, "birch", &wren);
        request["drafted_from"] = serde_json::json!("local");
        let id = held_id(fixture.member.dispatch(request).unwrap());
        fixture.member.dispatch(approve_request(&id)).unwrap();
        held_ids.push(id);
    }
    let human = serde_json::json!({"kind":"human","name":"wren"});
    assert_eq!(
        fixture
            .member
            .dispatch(bound_write("post", "birch", &human))
            .unwrap()
            .confirming,
        Some(true)
    );
    let mute = serde_json::json!({"kind":"mute","room":"birch","computer":fixture.member_key.public().to_string()});
    assert_eq!(act(&mut fixture.founder, &network, mute), Ok(1));
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
    remove_network_key(&fixture.member, &network);
    assert_eq!(
        fixture.member.settle_confirmations(),
        vec![Err("a moderator muted this computer in that room".into()); 4]
    );
    let before = asked.lock().unwrap().len();
    for id in &held_ids {
        assert_eq!(
            fixture.member.dispatch(approve_request(id)),
            Err("a moderator muted this computer in that room".into())
        );
    }
    assert_eq!(
        asked.lock().unwrap().len(),
        before,
        "a muted approval asks nothing"
    );
    assert_eq!(held_list(&mut fixture.member).len(), 3);
    for op in ["post", "status_set", "status_clear", "deliberation_turn"] {
        assert_eq!(
            fixture.member.dispatch(held_write(op, "birch", &wren)),
            Err("a moderator muted this computer in that room".into()),
            "{op}"
        );
    }
    let human = serde_json::json!({"kind":"human","name":"wren"});
    let cleared = written(
        &mut fixture.member,
        bound_write("status_clear", "birch", &human),
    )
    .unwrap();
    assert_eq!(cleared.removed, Some(true));
    assert!(fixture.member.store.outbox("birch").unwrap().is_empty());
}

#[test]
fn removing_a_participant_keeps_their_later_messages_muted() {
    let (_fixture, mut server, network) = relay_fixture();
    written(
        &mut server,
        room_network_open("create_room", "garden", &network),
    )
    .unwrap();
    say(&mut server, "garden", "hello");
    let own = server
        .network_store_and_key(&network)
        .unwrap()
        .1
        .public()
        .to_string();
    let member = radio_link::SecretKey::generate().public().to_string();
    let host = server.host.clone();
    server
        .store
        .add_participant("garden", &network, &host, &own, &member)
        .unwrap();
    let mute = serde_json::json!({"kind":"mute","room":"garden","computer":member});
    assert_eq!(act(&mut server, &network, mute), Ok(1));
    let at = now().unwrap();
    assert_eq!(
        server.store.post_from_participant(
            "garden",
            &network,
            &host,
            &member,
            &"cd".repeat(16),
            "birch",
            &Author::member("helper", "wren"),
            "after the number",
            at,
            at,
            &own,
            radio_rooms::Rate {
                minute: 20,
                day: 200
            },
            false,
        ),
        Ok(2)
    );
    assert_eq!(read_numbers(&mut server, "garden"), Ok(vec![1]));
    server
        .store
        .remove_participant("garden", &network, &host, &own, &member)
        .unwrap();
    assert_eq!(mutes(&mut server, "garden"), Ok(vec![(member, 1)]));
    assert_eq!(read_numbers(&mut server, "garden"), Ok(vec![1]));
}

fn leave_room_network(fixture: &mut RecordPushFixture) {
    fixture
        .member
        .dispatch(serde_json::json!({
            "v":1,"op":"network_leave","network":fixture.network
        }))
        .unwrap();
}

fn older_moderation_store(server: &Server, network: &str) {
    let conn = rusqlite::Connection::open(server.network_store_file(network).unwrap()).unwrap();
    // The version 25 table, before a mute carried its message number.
    conn.execute_batch(
        "DROP TABLE linked_networks; DROP TABLE blocked_participants; DROP TABLE out_notice; DROP TABLE relay_out; ALTER TABLE relay_outbox DROP COLUMN answered;
        DROP TABLE moderation;
        CREATE TABLE moderation (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            id TEXT NOT NULL UNIQUE,
            kind TEXT NOT NULL CHECK (kind IN ('remove', 'hide', 'mute', 'lift')),
            room TEXT NOT NULL CHECK ((room = '') = (kind IN ('remove', 'lift'))),
            target TEXT NOT NULL,
            signer TEXT NOT NULL,
            record TEXT NOT NULL
        ) STRICT;
        CREATE INDEX moderation_target ON moderation (kind, room, target);
        CREATE INDEX moderation_signer ON moderation (signer);
        PRAGMA user_version = 25;",
    )
    .unwrap();
}

#[test]
fn leaving_a_network_keeps_its_room_copy_readable() {
    let mut fixture = shared_room();
    leave_room_network(&mut fixture);
    assert_eq!(read_numbers(&mut fixture.member, "garden"), Ok(vec![1]));
}

#[test]
fn a_left_networks_older_store_is_migrated_on_read() {
    let mut fixture = shared_room();
    leave_room_network(&mut fixture);
    older_moderation_store(&fixture.member, &fixture.network);
    assert_eq!(read_numbers(&mut fixture.member, "garden"), Ok(vec![1]));
}

#[test]
fn a_joined_networks_older_store_is_migrated_on_read() {
    let mut fixture = shared_room();
    let log = fixture.member.log.clone();
    fixture
        .member
        .network_links_for_test()
        .stop_one(&fixture.network, &log);
    older_moderation_store(&fixture.member, &fixture.network);
    assert_eq!(read_numbers(&mut fixture.member, "garden"), Ok(vec![1]));
}

#[test]
fn leaving_a_network_keeps_its_mutes_on_reads() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let member = fixture.member_key.public().to_string();
    let mute = serde_json::json!({"kind":"mute","room":"garden","computer":member});
    assert_eq!(act(&mut fixture.founder, &network, mute), Ok(1));
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
    // A numbered message already in flight when the mute arrived is still kept.
    let post = member_room_post();
    let at = now().unwrap();
    fixture
        .founder
        .store
        .post_from_participant(
            "garden",
            &network,
            &fixture.founder.host,
            &member,
            &post.id,
            "birch",
            &Author::member("helper", "wren"),
            "in flight",
            at,
            at,
            &fixture.founder_key.public().to_string(),
            radio_rooms::Rate {
                minute: 20,
                day: 200,
            },
            false,
        )
        .unwrap();
    fixture.founder.network_links_for_test().wake_rooms();
    fixture.wait_for(|| fixture.member.store.since("garden", 0, 10).unwrap().len() == 2);
    leave_room_network(&mut fixture);
    for server in [&mut fixture.founder, &mut fixture.member] {
        remove_network_key(server, &network);
        assert_eq!(read_numbers(server, "garden"), Ok(vec![1]));
    }
}

#[test]
fn a_mute_after_the_ask_refuses_a_cached_approval_and_keeps_it_held() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    fixture
        .member
        .dispatch(serde_json::json!({
            "v":1,"op":"register","app":"maple","app_version":"1.0",
            "members":[{"kind":"helper","name":"wren","network":network}]
        }))
        .unwrap();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let mut request = held_write("post", "garden", &wren);
    request["drafted_from"] = serde_json::json!("local");
    let id = held_id(fixture.member.dispatch(request).unwrap());
    let held = held_list(&mut fixture.member);
    let (shown_tx, shown) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let released = Mutex::new(released);
    fixture.member.confirm = Some(Arc::new(move |_: &Ask| {
        shown_tx.send(()).unwrap();
        if released.lock().unwrap().recv().is_ok() {
            Answer::Confirmed
        } else {
            Answer::Cancelled
        }
    }));
    assert_eq!(
        fixture
            .member
            .dispatch(approve_request(&id))
            .unwrap()
            .confirming,
        Some(true)
    );
    shown.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(fixture.member.store.outbox("garden").unwrap().is_empty());
    let mute = serde_json::json!({"kind":"mute","room":"garden","computer":fixture.member_key.public().to_string()});
    assert_eq!(act(&mut fixture.founder, &network, mute), Ok(1));
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
    release.send(()).unwrap();
    assert_eq!(
        fixture.member.settle_confirmations(),
        vec![Err(radio_rooms::MUTED.into())]
    );
    assert!(fixture.member.store.outbox("garden").unwrap().is_empty());
    assert_eq!(held_list(&mut fixture.member), held);
}

#[test]
fn a_read_drops_a_muted_key_that_was_never_in_the_room() {
    let (_fixture, mut server, network) = relay_fixture();
    written(
        &mut server,
        room_network_open("create_room", "garden", &network),
    )
    .unwrap();
    let outsider = radio_link::SecretKey::generate().public().to_string();
    let mute = serde_json::json!({"kind":"mute","room":"garden","computer":outsider});
    assert_eq!(act(&mut server, &network, mute), Ok(1));
    assert_eq!(kept(&server, &network).len(), 1);
    assert_eq!(mutes(&mut server, "garden"), Ok(Vec::new()));
}

fn read_answer(server: &mut Server, room: &str) -> serde_json::Value {
    serde_json::to_value(
        server
            .dispatch(serde_json::json!({
                "v":1,"op":"read","room":room,"since":0,"networks":true
            }))
            .unwrap(),
    )
    .unwrap()
}

fn assert_hidden_answer(answer: &serde_json::Value) {
    let message = &answer["messages"][0];
    assert_eq!(
        message["author"],
        serde_json::json!({"kind":"hidden","name":"Hidden"})
    );
    assert_eq!(message["body"], "A moderator hid this message.");
    assert_eq!(message["hidden"], true);
    assert!(message.get("note").is_none());
    let text = answer.to_string();
    assert!(!text.contains("hello"), "{text}");
    assert!(!text.contains("wren"), "{text}");
}

#[test]
fn a_hide_changes_reads_on_the_home_and_copy_and_undo_restores_them() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let hide = serde_json::json!({"kind":"hide","room":"garden","seq":1});
    fixture
        .founder
        .store
        .post(
            "garden",
            &fixture.founder.host,
            &Author::member("helper", "birch"),
            "later",
            now().unwrap(),
        )
        .unwrap();
    fixture.founder.network_links_for_test().wake_rooms();
    fixture.wait_for(|| fixture.member.store.since("garden", 0, 10).unwrap().len() == 2);
    let before = read_answer(&mut fixture.founder, "garden")["messages"][1].clone();
    assert_eq!(act(&mut fixture.founder, &network, hide.clone()), Ok(1));
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
    for server in [&mut fixture.founder, &mut fixture.member] {
        let answer = read_answer(server, "garden");
        assert_hidden_answer(&answer);
        assert_eq!(answer["messages"][1]["body"], before["body"]);
        assert!(answer["messages"][1].get("hidden").is_none());
    }
    assert_eq!(undo(&mut fixture.founder, &network, hide), Ok(0));
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 2);
    for server in [&mut fixture.founder, &mut fixture.member] {
        let answer = read_answer(server, "garden");
        assert_eq!(answer["messages"][0]["body"], "hello");
        assert_eq!(answer["messages"][0]["author"]["name"], "wren");
        assert!(answer["messages"][0].get("hidden").is_none());
    }
}

#[test]
fn a_hide_waits_for_the_secret_and_for_the_message_it_names() {
    for missing_secret in [false, true] {
        let mut fixture = shared_room();
        let network = fixture.network.clone();
        let conn = rusqlite::Connection::open(&fixture.member.rooms_db_path).unwrap();
        let table = if missing_secret {
            "room_secrets"
        } else {
            "messages"
        };
        conn.execute_batch(&format!(
            "CREATE TEMP TABLE held AS SELECT * FROM {table}; DELETE FROM {table};"
        ))
        .unwrap();
        let hide = serde_json::json!({"kind":"hide","room":"garden","seq":1});
        assert_eq!(act(&mut fixture.founder, &network, hide), Ok(1));
        fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
        if missing_secret {
            assert_eq!(
                read_answer(&mut fixture.member, "garden")["messages"][0]["body"],
                "hello"
            );
        }
        conn.execute_batch(&format!("INSERT INTO {table} SELECT * FROM held;"))
            .unwrap();
        assert_hidden_answer(&read_answer(&mut fixture.member, "garden"));
    }
}

#[test]
fn a_standing_hide_stays_hidden_when_the_message_is_no_longer_held() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let hide = serde_json::json!({"kind":"hide","room":"garden","seq":1});
    assert_eq!(act(&mut fixture.founder, &network, hide), Ok(1));
    rusqlite::Connection::open(&fixture.founder.rooms_db_path)
        .unwrap()
        .execute("DELETE FROM messages WHERE room = 'garden' AND seq = 1", [])
        .unwrap();
    let (network, members) = fixture.founder.moderation_store("garden").unwrap().unwrap();
    let classified =
        hides::classify(&fixture.founder.store, &members, &network, "garden", &[1]).unwrap();
    assert!(matches!(classified.as_slice(), [(1, hides::Hide::Hidden)]));
}

#[test]
fn a_copy_with_another_message_shows_a_note_but_the_home_does_not() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let hide = serde_json::json!({"kind":"hide","room":"garden","seq":1});
    assert_eq!(act(&mut fixture.founder, &network, hide), Ok(1));
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
    for server in [&mut fixture.founder, &mut fixture.member] {
        rusqlite::Connection::open(&server.rooms_db_path)
            .unwrap()
            .execute(
                "UPDATE messages SET body = 'another message' WHERE room = 'garden' AND seq = 1",
                [],
            )
            .unwrap();
    }
    let answer = read_answer(&mut fixture.member, "garden");
    assert_eq!(answer["messages"][0]["body"], "another message");
    assert_eq!(
        answer["messages"][0]["note"],
        "A moderator hid another message under this number: the room's home may have sent people different messages."
    );
    assert!(answer["messages"][0].get("hidden").is_none());
    let answer = read_answer(&mut fixture.founder, "garden");
    assert_eq!(answer["messages"][0]["body"], "another message");
    assert!(answer["messages"][0].get("note").is_none());
    assert!(answer["messages"][0].get("hidden").is_none());
}

#[test]
fn a_hidden_unshared_room_and_copies_read_without_network_keys() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    written(
        &mut fixture.founder,
        room_network_open("create_room", "birch", &network),
    )
    .unwrap();
    say(&mut fixture.founder, "birch", "hello");
    for room in ["garden", "birch"] {
        assert_eq!(
            act(
                &mut fixture.founder,
                &network,
                serde_json::json!({"kind":"hide","room":room,"seq":1})
            ),
            Ok(1)
        );
    }
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 2);
    for server in [&mut fixture.founder, &mut fixture.member] {
        remove_network_key(server, &network);
        assert_hidden_answer(&read_answer(server, "garden"));
    }
    assert_hidden_answer(&read_answer(&mut fixture.founder, "birch"));
}

#[test]
fn a_removed_or_left_member_keeps_hiding_held_messages() {
    for removed in [false, true] {
        let mut fixture = shared_room();
        let network = fixture.network.clone();
        assert_eq!(
            act(
                &mut fixture.founder,
                &network,
                serde_json::json!({"kind":"hide","room":"garden","seq":1})
            ),
            Ok(1)
        );
        fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
        if removed {
            let log = fixture.member.log.clone();
            fixture
                .member
                .network_links_for_test()
                .stop_one(&network, &log);
            let (mut db, key) = fixture.founder.network_store_and_key(&network).unwrap();
            let (removal, _) = db
                .remove(
                    &key,
                    &fixture.member_key.public().to_string(),
                    now().unwrap(),
                )
                .unwrap();
            let (mut db, key) = fixture.member.network_store_and_key(&network).unwrap();
            assert_eq!(
                db.apply(&key.public(), "", &removal, now().unwrap()),
                Ok(radio_link::fleet_db::Applied::LeftFleet)
            );
        } else {
            leave_room_network(&mut fixture);
        }
        assert_hidden_answer(&read_answer(&mut fixture.member, "garden"));
    }
}

#[test]
fn a_moderator_with_only_a_stand_in_refuses_to_sign_its_hash() {
    let mut fixture = shared_room();
    name_the_member(&mut fixture);
    let network = fixture.network.clone();
    rusqlite::Connection::open(&fixture.member.rooms_db_path).unwrap().execute(
        "UPDATE messages SET author_kind = 'hidden', author = 'Hidden', body = 'A moderator hid this message.' WHERE room = 'garden'", []).unwrap();
    let before = kept(&fixture.member, &network);
    assert_eq!(
        act(
            &mut fixture.member,
            &network,
            serde_json::json!({"kind":"hide","room":"garden","seq":1})
        ),
        Err("this computer only has that message as hidden".into())
    );
    assert_eq!(kept(&fixture.member, &network), before);
    assert_hidden_answer(&read_answer(&mut fixture.member, "garden"));
}

#[test]
fn an_invited_participant_only_receives_the_stand_in_before_and_after_the_record() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    name_the_member(&mut fixture);
    hold_moderation(&fixture);
    written(
        &mut fixture.founder,
        room_network_open("create_room", "birch", &network),
    )
    .unwrap();
    say(&mut fixture.founder, "birch", "hidden before invitation");
    let home = fixture.founder_key.public().to_string();
    let original = fixture
        .founder
        .store
        .numbered(&network, &home, "birch", 1)
        .unwrap()
        .unwrap();
    let hide = serde_json::json!({"kind":"hide","room":"birch","seq":1});
    assert_eq!(act(&mut fixture.founder, &network, hide.clone()), Ok(1));
    fixture
        .founder
        .store
        .post(
            "birch",
            &fixture.founder.host,
            &Author::member("helper", "birch"),
            "later",
            now().unwrap(),
        )
        .unwrap();
    let member = fixture.member_key.public().to_string();
    room_invite(&mut fixture.founder, "birch", &member, true).unwrap();
    fixture.wait_for(|| {
        fixture
            .member
            .store
            .since("birch", 0, 10)
            .is_ok_and(|messages| messages.len() == 2)
            && fixture
                .member
                .store
                .held_secret(&network, "birch")
                .unwrap()
                .is_some()
    });
    assert!(kept(&fixture.member, &network).is_empty());
    let messages = fixture.member.store.since("birch", 0, 10).unwrap();
    assert_eq!(messages[0].author.kind, "hidden");
    assert_eq!(messages[0].author.name, "Hidden");
    assert_eq!(messages[0].body, "A moderator hid this message.");
    let numbered = fixture
        .member
        .store
        .numbered(&network, &member, "birch", 1)
        .unwrap()
        .unwrap();
    assert_eq!(numbered.author, original.author);
    assert_eq!(numbered.sent_at, original.sent_at);
    assert_eq!(messages[1].body, "later");
    let path = &fixture.member.rooms_db_path;
    let wal = path.with_extension("db-wal");
    for path in [path, &wal] {
        if path == &wal && !path.exists() {
            continue;
        }
        let bytes = fs::read(path).unwrap();
        assert!(
            !bytes
                .windows(original.body.len())
                .any(|part| part == original.body.as_bytes())
        );
    }
    assert_hidden_answer(&read_answer(&mut fixture.member, "birch"));
    let sync = fixture.founder.network_sync().unwrap();
    while super::super::network_links::hand_over_waiting::<ModerationRecord>(&sync, &network) {}
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
    assert_hidden_answer(&read_answer(&mut fixture.member, "birch"));
    let before = kept(&fixture.member, &network);
    assert_eq!(
        act(&mut fixture.member, &network, hide.clone()),
        Err("this computer only has that message as hidden".into())
    );
    assert_eq!(kept(&fixture.member, &network), before);
    assert_eq!(undo(&mut fixture.member, &network, hide), Ok(0));
    fixture.wait_for(|| kept(&fixture.founder, &network).len() == 2);
    assert_eq!(
        read_answer(&mut fixture.founder, "birch")["messages"][0]["body"],
        original.body
    );
    fixture
        .wait_for(|| fixture.member.store.since("birch", 0, 10).unwrap()[0].body == original.body);
    let restored = fixture.member.store.since("birch", 0, 10).unwrap();
    assert_eq!(restored[0].author, Author::member("helper", "wren"));
    assert_eq!(restored[1], messages[1]);
    let answer = read_answer(&mut fixture.member, "birch");
    assert_eq!(answer["messages"][0]["body"], original.body);
    assert_eq!(answer["messages"][0]["author"]["name"], "wren");
    assert!(answer["messages"][0].get("hidden").is_none());
    assert!(answer["messages"][0].get("note").is_none());
}

fn invited_stand_in() -> RecordPushFixture {
    let mut fixture = shared_room();
    name_the_member(&mut fixture);
    let network = fixture.network.clone();
    written(
        &mut fixture.founder,
        room_network_open("create_room", "birch", &network),
    )
    .unwrap();
    say(&mut fixture.founder, "birch", "hidden before invitation");
    assert_eq!(
        act(
            &mut fixture.founder,
            &network,
            serde_json::json!({"kind":"hide","room":"birch","seq":1})
        ),
        Ok(1)
    );
    fixture
        .founder
        .store
        .post(
            "birch",
            &fixture.founder.host,
            &Author::member("helper", "birch"),
            "later",
            now().unwrap(),
        )
        .unwrap();
    let member = fixture.member_key.public().to_string();
    room_invite(&mut fixture.founder, "birch", &member, true).unwrap();
    fixture.wait_for(|| {
        fixture
            .member
            .store
            .since("birch", 0, 10)
            .is_ok_and(|messages| messages.len() == 2)
            && fixture
                .member
                .store
                .held_secret(&network, "birch")
                .unwrap()
                .is_some()
            && kept(&fixture.member, &network).len() == 1
    });
    assert_hidden_answer(&read_answer(&mut fixture.member, "birch"));
    fixture
}

#[test]
fn a_lifted_message_and_its_undo_arrive_in_either_order_and_can_be_hidden_again() {
    for record_first in [false, true] {
        let mut fixture = invited_stand_in();
        let network = fixture.network.clone();
        let hide = serde_json::json!({"kind":"hide","room":"birch","seq":1});
        let later = fixture.member.store.since("birch", 0, 10).unwrap()[1].clone();
        let conn = rusqlite::Connection::open(&fixture.member.rooms_db_path).unwrap();
        if record_first {
            conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        } else {
            hold_moderation(&fixture);
        }
        assert_eq!(undo(&mut fixture.founder, &network, hide.clone()), Ok(0));
        fixture.founder.network_links_for_test().wake_rooms();
        if record_first {
            fixture.wait_for(|| kept(&fixture.member, &network).len() == 2);
            assert_hidden_answer(&read_answer(&mut fixture.member, "birch"));
            conn.execute_batch("COMMIT").unwrap();
        }
        fixture.wait_for(|| {
            fixture.member.store.since("birch", 0, 10).unwrap()[0].body
                == "hidden before invitation"
        });
        if !record_first {
            assert_eq!(kept(&fixture.member, &network).len(), 1);
            assert_hidden_answer(&read_answer(&mut fixture.member, "birch"));
            let sync = fixture.founder.network_sync().unwrap();
            while super::super::network_links::hand_over_waiting::<ModerationRecord>(
                &sync, &network,
            ) {}
            fixture.wait_for(|| kept(&fixture.member, &network).len() == 2);
        }
        let messages = fixture.member.store.since("birch", 0, 10).unwrap();
        assert_eq!(messages[0].author, Author::member("helper", "wren"));
        assert_eq!(messages[1], later);
        let answer = read_answer(&mut fixture.member, "birch");
        assert_eq!(answer["messages"][0]["body"], "hidden before invitation");
        assert_eq!(answer["messages"][0]["author"]["name"], "wren");
        assert!(answer["messages"][0].get("hidden").is_none());
        assert!(answer["messages"][0].get("note").is_none());
        assert_eq!(act(&mut fixture.member, &network, hide), Ok(1));
        fixture.wait_for(|| kept(&fixture.founder, &network).len() == 3);
        assert_hidden_answer(&read_answer(&mut fixture.member, "birch"));
        assert_hidden_answer(&read_answer(&mut fixture.founder, "birch"));
    }
}

#[test]
fn a_participant_removed_before_the_undo_never_gets_the_lifted_text() {
    let mut fixture = invited_stand_in();
    let network = fixture.network.clone();
    let member = fixture.member_key.public().to_string();
    room_remove(&mut fixture.founder, "birch", &member, true).unwrap();
    assert_eq!(
        undo(
            &mut fixture.founder,
            &network,
            serde_json::json!({"kind":"hide","room":"birch","seq":1})
        ),
        Ok(0)
    );
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 2);
    fixture.founder.store.forget_sent_secrets(&network).unwrap();
    say(&mut fixture.founder, "garden", "later");
    fixture.founder.network_links_for_test().wake_rooms();
    fixture.wait_for(|| {
        fixture.member.store.since("garden", 0, 10).unwrap().len() == 2
            && fixture
                .founder
                .store
                .owed_secrets(
                    &network,
                    &fixture.founder.host,
                    &fixture.founder_key.public().to_string(),
                )
                .unwrap()
                .is_empty()
    });
    assert_hidden_answer(&read_answer(&mut fixture.member, "birch"));
    let path = &fixture.member.rooms_db_path;
    let wal = path.with_extension("db-wal");
    for path in [path, &wal] {
        if path == &wal && !path.exists() {
            continue;
        }
        let bytes = fs::read(path).unwrap();
        assert!(
            !bytes
                .windows("hidden before invitation".len())
                .any(|part| part == b"hidden before invitation")
        );
    }
}

#[test]
fn another_network_member_cannot_replace_the_homes_stand_in() {
    use radio_link::{
        admit::Limits,
        endpoint::NetworkRelays,
        fleet_db::FleetDb,
        handler::NoHandlers,
        link::{Link, Local, Together},
        membership::{self, NetworkJoinAnswer},
        wire::LiftedMessage,
    };
    let mut fixture = invited_stand_in();
    let network = fixture.network.clone();
    let third = radio_link::SecretKey::generate();
    let time = now().unwrap();
    let (mut founder, _) = fixture.founder.network_store_and_key(&network).unwrap();
    let (code, _) = founder
        .create_network_code(&fixture.founder_key, None, None, None, time)
        .unwrap();
    let consent = membership::consent(
        &third,
        &network,
        &fixture.founder_key.public().to_string(),
        "birch",
        &[],
    );
    founder
        .admit_network(
            &fixture.founder_key,
            &code,
            &third.public(),
            "birch",
            &[],
            &consent,
            time,
        )
        .unwrap();
    let (_, introduction) = founder
        .admit_accept(&fixture.founder_key, &third.public().to_string(), time)
        .unwrap();
    let NetworkJoinAnswer::Admitted { view } = founder
        .admit_network(
            &fixture.founder_key,
            &code,
            &third.public(),
            "birch",
            &[],
            &consent,
            time,
        )
        .unwrap()
    else {
        panic!("an admitted member")
    };
    let mut third_store = FleetDb::open(&fixture._member_dir.0.join("birch.db")).unwrap();
    third_store
        .joined_network(&third.public(), &code, &view, time)
        .unwrap();
    let (mut member, _) = fixture.member.network_store_and_key(&network).unwrap();
    member
        .apply(&fixture.member_key.public(), "maple", &introduction, time)
        .unwrap();
    fixture
        .member
        .network_links_for_test()
        .stop_one(&network, &fixture.member.log);
    let sync = fixture.member.network_sync().unwrap();
    let together = Arc::new(Together::new(network.clone(), true));
    let (node, pushes, checks) = sync
        .start(
            &network,
            fixture.member_key.clone(),
            NetworkRelays::new(&fixture.transports, &[]).unwrap(),
            Some(vec!["127.0.0.1:0".parse().unwrap()]),
            member,
            together.clone(),
        )
        .unwrap();
    let addrs = node.addrs();
    fixture.member.network_links_for_test().insert_for_test(
        network.clone(),
        (node, pushes, checks),
        view.fleet.body.relays,
        vec![],
        together,
    );
    let before = fixture.member.store.since("birch", 0, 10).unwrap();
    let message = LiftedMessage {
        room: "birch".into(),
        seq: 1,
        author_kind: "helper".into(),
        author: "wren".into(),
        body: "another text".into(),
        quote: None,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let sender = Link::bind_network(
            third,
            NetworkRelays::new(&fixture.transports, &[]).unwrap(),
            Some(vec!["127.0.0.1:0".parse().unwrap()]),
            Arc::new(Mutex::new(third_store)),
            Limits::default(),
            Local {
                rooms: None,
                room_cache: None,
                rooms_only: false,
                shared: Arc::default(),
                deliveries: None,
                name: "birch".into(),
                sha: "a".repeat(64),
                clients: None,
            },
            Arc::new(NoHandlers),
            Arc::new(Together::new(network, true)),
        )
        .await
        .unwrap();
        let peer = sender
            .dial(fixture.member_key.public(), &addrs)
            .await
            .unwrap();
        assert_eq!(peer.send_lifted(&message).await, Ok(()));
        sender.close().await;
    });
    assert_eq!(fixture.member.store.since("birch", 0, 10).unwrap(), before);
}

#[test]
fn a_hidden_author_in_a_personal_room_copy_is_read_without_a_hidden_flag() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = room_post_network(&mut server);
    let mut push = pushed_room();
    push.messages[0].author_kind = "hidden".into();
    push.messages[0].author = "Hidden".into();
    push.messages[0].body = "A moderator hid this message.".into();
    server
        .room_cache()
        .unwrap()
        .push(&radio_link::room::IncomingPush {
            from: radio_link::SecretKey::from_bytes(&[71; 32]).public(),
            from_name: "birch",
            network: &network,
            push: &push,
        })
        .unwrap();
    let answer = read_answer(&mut server, "garden");
    let message = &answer["messages"][0];
    assert!(message.get("hidden").is_none(), "{message}");
    assert_eq!(message["author"]["kind"], "hidden");
    assert_eq!(message["author"]["name"], "Hidden");
    assert_eq!(message["body"], push.messages[0].body);
}

#[test]
fn a_hidden_author_at_home_is_read_without_a_hidden_flag() {
    let mut fixture = shared_room();
    fixture
        .founder
        .store
        .post(
            "garden",
            &fixture.founder.host,
            &Author::member("hidden", "Hidden"),
            "A moderator hid this message.",
            now().unwrap(),
        )
        .unwrap();
    let answer = read_answer(&mut fixture.founder, "garden");
    assert!(answer["messages"][1].get("hidden").is_none());
}

#[test]
fn a_moderator_can_hide_a_stand_in_written_at_home() {
    let mut fixture = shared_room();
    fixture
        .founder
        .store
        .post(
            "garden",
            &fixture.founder.host,
            &Author::member("hidden", "Hidden"),
            "A moderator hid this message.",
            now().unwrap(),
        )
        .unwrap();
    assert_eq!(
        act(
            &mut fixture.founder,
            &fixture.network,
            serde_json::json!({"kind":"hide","room":"garden","seq":2})
        ),
        Ok(1)
    );
}

#[test]
fn moderation_count_failure_does_not_keep_a_removed_link_open() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let member = fixture.member_key.public();
    let conn =
        rusqlite::Connection::open(fixture.founder.network_store_file(&network).unwrap()).unwrap();
    conn.execute_batch("CREATE TRIGGER damage_count AFTER INSERT ON moderation BEGIN UPDATE moderation SET record = '{}' WHERE id = NEW.id; END").unwrap();
    assert!(
        act(
            &mut fixture.founder,
            &network,
            serde_json::json!({"kind":"remove","computer":member.to_string()})
        )
        .is_err()
    );
    assert!(
        !fixture
            .founder
            .network_links_for_test()
            .node_for_test(&network)
            .unwrap()
            .link()
            .connected_to(&member)
    );
}

#[test]
fn moderation_count_failure_does_not_hold_back_the_record() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let member = fixture.member_key.public();
    let conn =
        rusqlite::Connection::open(fixture.founder.network_store_file(&network).unwrap()).unwrap();
    conn.execute_batch("CREATE TRIGGER damage_count AFTER INSERT ON moderation BEGIN UPDATE moderation SET record = '{}' WHERE id = NEW.id; END").unwrap();
    assert!(
        act(
            &mut fixture.founder,
            &network,
            serde_json::json!({"kind":"mute","room":"garden","computer":member.to_string()})
        )
        .is_err()
    );
    fixture.wait_for(|| !kept(&fixture.member, &network).is_empty());
    assert_eq!(kept(&fixture.member, &network).len(), 1);
}

#[test]
fn a_removed_members_own_server_refuses_writes_and_still_reads_and_leaves() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let code = fixture
        .founder
        .dispatch(serde_json::json!({"v":1,"op":"network_code_create","network":network}))
        .unwrap()
        .code
        .unwrap();
    let open = fixture
        .member
        .dispatch(serde_json::json!({
            "v":1,"op":"network_code_create","network":network
        }))
        .unwrap();
    let code_id = open.code_id.unwrap();
    for relay in radio_link::code::NetworkCode::parse(&code)
        .unwrap()
        .hints
        .relays
    {
        fixture
            .member
            .fleet_db()
            .unwrap()
            .mark_relay(&relay, now().unwrap())
            .unwrap();
    }
    fixture
        .member
        .dispatch(serde_json::json!({
            "v":1,"op":"register","app":"maple","app_version":"1.0",
            "members":[{"kind":"helper","name":"wren","network":network}]
        }))
        .unwrap();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let mut draft = held_write("post", "garden", &wren);
    draft["drafted_from"] = "local".into();
    let id = held_id(fixture.member.dispatch(draft).unwrap());
    let held = held_list(&mut fixture.member);
    let member = fixture.member_key.public().to_string();
    assert_eq!(
        act(
            &mut fixture.founder,
            &network,
            serde_json::json!({"kind":"remove","computer":member})
        ),
        Ok(1)
    );
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
    let listed = fixture
        .member
        .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
        .unwrap()
        .networks
        .unwrap();
    let row = listed.iter().find(|row| row.id == network).unwrap();
    assert_eq!(row.state, "removed");
    assert!(!row.work_together);
    let before = fixture.member.store.outbox("garden").unwrap();
    let human = serde_json::json!({"kind":"human","name":"wren"});
    let requests = [
        bound_write("post", "garden", &wren),
        bound_write("post", "garden", &human),
        bound_write("status_set", "garden", &wren),
        room_network_open("create_room", "birch", &network),
        serde_json::json!({"v":1,"op":"network_code_create","network":network}),
        serde_json::json!({"v":1,"op":"network_moderate","network":network,"act":{"kind":"remove","computer":member}}),
        serde_json::json!({"v":1,"op":"network_moderate_undo","network":network,"act":{"kind":"remove","computer":member}}),
        serde_json::json!({"v":1,"op":"network_moderator_add","network":network,"computer":member}),
        serde_json::json!({"v":1,"op":"network_join","code":code}),
        serde_json::json!({"v":1,"op":"network_rate","network":network,"minute":4,"day":40}),
        serde_json::json!({"v":1,"op":"network_relay_add","network":network,"url":"https://relay.example","token":format!("rt1.{}", "ab".repeat(32))}),
        serde_json::json!({"v":1,"op":"network_work_together_set","network":network,"on":true}),
        serde_json::json!({"v":1,"op":"network_scope_set","network":network,"scope":"external"}),
        serde_json::json!({"v":1,"op":"message","network":network,"computer":"garden","app":"maple","body":"hello"}),
        approve_request(&id),
    ];
    for request in requests {
        assert_eq!(
            fixture.member.dispatch(request.clone()).unwrap_err(),
            "this computer was removed from that network",
            "{}",
            request["op"]
        );
    }
    assert_eq!(fixture.member.store.outbox("garden").unwrap(), before);
    assert_eq!(held_list(&mut fixture.member), held);
    assert_eq!(read_numbers(&mut fixture.member, "garden"), Ok(vec![1]));
    fixture
        .member
        .dispatch(serde_json::json!({"v":1,"op":"list_rooms","networks":true}))
        .unwrap();
    assert_eq!(
        fixture
            .member
            .dispatch(serde_json::json!({"v":1,"op":"network_forget","network":network}))
            .unwrap_err(),
        "leave the network first"
    );
    let revoked = fixture.member.dispatch(serde_json::json!({
        "v":1,"op":"network_code_revoke","network":network,"id":code_id
    }));
    assert!(revoked.is_ok(), "{revoked:?}");
    assert_eq!(revoked.unwrap().removed, Some(true));
    let left = fixture
        .member
        .dispatch(serde_json::json!({"v":1,"op":"network_leave","network":network}))
        .unwrap()
        .network
        .unwrap();
    assert_eq!(left.state, "removed");
    assert_eq!(
        fixture
            .member
            .dispatch(serde_json::json!({"v":1,"op":"network_leave","network":network}))
            .unwrap_err(),
        "that network was left"
    );
    fixture
        .member
        .dispatch(serde_json::json!({"v":1,"op":"network_forget","network":network}))
        .unwrap();
}

#[test]
fn a_removed_network_home_numbers_nothing_until_named_a_moderator() {
    use radio_link::{
        fleet_db::Role,
        room::{Incoming, RoomHome},
        wire::ROOM_STORE,
    };
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let own = fixture.member_key.public().to_string();
    written(
        &mut fixture.member,
        room_network_open("create_room", "birch", &network),
    )
    .unwrap();
    room_invite(
        &mut fixture.member,
        "birch",
        &fixture.founder_key.public().to_string(),
        true,
    )
    .unwrap();
    let (wake, _) = std::sync::mpsc::sync_channel(1);
    let home = room_home::NetworkHome::open(
        room_home::LinkStore::new(&fixture._member_dir.db(), None),
        fixture.member.host.clone(),
        network.clone(),
        own.clone(),
        wake,
        members(&fixture.member, &network),
        crate::server::shared_links::SharedLinks::none(),
    );
    let mut post = member_room_post();
    post.room = "birch".into();
    post.author_kind = "helper".into();
    let send = |post: &radio_link::wire::RoomPost| {
        home.post(&Incoming {
            from: fixture.founder_key.public(),
            from_name: "cedar",
            network: &network,
            post,
        })
    };
    assert_eq!(send(&post), Ok(1));
    let (mut founder, key) = fixture.founder.network_store_and_key(&network).unwrap();
    let signer = radio_link::SecretKey::generate();
    let record = radio_link::moderation::sign(
        radio_link::moderation::ModerationBody {
            network: network.clone(),
            signer: signer.public().to_string(),
            nonce: "ab".repeat(16),
            act: Act::Remove {
                subject: own.clone(),
            },
        },
        &signer,
    );
    let (mut member, _) = fixture.member.network_store_and_key(&network).unwrap();
    member.apply_moderation(&record, &key.public()).unwrap();
    post.id = "cd".repeat(16);
    assert_eq!(send(&post), Err(ROOM_STORE));
    assert_eq!(fixture.member.store.last_number("birch"), Ok(1));
    let record = founder
        .change_role(&key, &own, Role::Moderator, true)
        .unwrap();
    member.store_record(&record).unwrap();
    assert_eq!(send(&post), Ok(2));
    assert_eq!(
        fixture.member.require_network(&network).unwrap().state,
        "member"
    );
}

#[test]
fn a_removal_after_the_ask_refuses_a_cached_approval_and_keeps_it_held() {
    for approve in [false, true] {
        let mut fixture = shared_room();
        let network = fixture.network.clone();
        fixture
            .member
            .dispatch(serde_json::json!({
                "v":1,"op":"register","app":"maple","app_version":"1.0",
                "members":[{"kind":"helper","name":"wren","network":network}]
            }))
            .unwrap();
        let wren = serde_json::json!({"kind":"helper","name":"wren"});
        let mut request = held_write("post", "garden", &wren);
        request["drafted_from"] = serde_json::json!("local");
        let id = held_id(fixture.member.dispatch(request).unwrap());
        let held = held_list(&mut fixture.member);
        let (shown_tx, shown) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let released = Mutex::new(released);
        fixture.member.confirm = Some(Arc::new(move |_: &Ask| {
            shown_tx.send(()).unwrap();
            if released.lock().unwrap().recv().is_ok() {
                Answer::Confirmed
            } else {
                Answer::Cancelled
            }
        }));
        assert_eq!(
            fixture
                .member
                .dispatch(if approve {
                    approve_request(&id)
                } else {
                    bound_write(
                        "post",
                        "garden",
                        &serde_json::json!({"kind":"human","name":"wren"}),
                    )
                })
                .unwrap()
                .confirming,
            Some(true)
        );
        shown.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(fixture.member.store.outbox("garden").unwrap().is_empty());
        let removal =
            serde_json::json!({"kind":"remove","computer":fixture.member_key.public().to_string()});
        assert_eq!(act(&mut fixture.founder, &network, removal), Ok(1));
        fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
        release.send(()).unwrap();
        assert_eq!(
            fixture.member.settle_confirmations(),
            vec![Err(REMOVED_HERE.into())]
        );
        assert!(fixture.member.store.outbox("garden").unwrap().is_empty());
        assert_eq!(held_list(&mut fixture.member), held);
    }
}

#[test]
fn network_write_checks_pass_on_store_errors_and_still_leave() {
    for unreadable in [false, true] {
        let (fixture, mut server, network) = scoped_leave_fixture();
        let path = radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), &network)
            .unwrap();
        if unreadable {
            rusqlite::Connection::open(&path)
                .unwrap()
                .execute_batch("DROP TABLE moderation")
                .unwrap();
        } else {
            fs::remove_file(&path).unwrap();
            fs::create_dir(&path).unwrap();
        }
        let before = room_contents(&server);
        let requests = [
            serde_json::json!({"v":1,"op":"network_rate","network":network,"minute":4,"day":40}),
            room_network_open("create_room", "birch", &network),
        ];
        for request in requests {
            let error = server.dispatch(request.clone()).unwrap_err();
            assert!(
                error == "fleet.db could not be opened" || error == "fleet.db could not be read",
                "{request}: {error}"
            );
        }
        let error = server.check_network_join(&network).unwrap_err();
        assert!(
            error == "fleet.db could not be opened" || error == "fleet.db could not be read",
            "{error}"
        );
        assert_eq!(room_contents(&server), before);
        assert_eq!(
            server
                .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
                .unwrap()
                .networks
                .unwrap()[0]
                .state,
            "member"
        );
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_leave","network":network}))
            .unwrap();
    }
}

#[test]
fn moderation_removed_network_lists_codes_without_pruning() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    fixture
        .member
        .dispatch(serde_json::json!({"v":1,"op":"network_code_create","network":network}))
        .unwrap();
    act(
        &mut fixture.founder,
        &network,
        serde_json::json!({"kind":"remove","computer":fixture.member_key.public().to_string()}),
    )
    .unwrap();
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
    // Stop the link before comparing tables so its last-seen write has finished.
    fixture
        .member
        .network_links_for_test()
        .stop_one(&network, &fixture.member.log);
    let path = radio_link::fleet_db::network_store_path(
        fixture.member.fleet_db_path.as_ref().unwrap(),
        &network,
    )
    .unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("UPDATE codes SET expires_at = 0")
        .unwrap();
    let before = network_tables(&path);
    let answer = fixture
        .member
        .dispatch(serde_json::json!({"v":1,"op":"network_code_list","network":network}))
        .unwrap();
    assert!(answer.codes.unwrap().is_empty());
    assert_eq!(network_tables(&path), before);
}

#[test]
fn deliberation_of_a_removed_network_reads_without_expiring_or_saving() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    written(
        &mut fixture.member,
        room_network_open("deliberation_convene", "panel", &network),
    )
    .unwrap();
    fixture.member.dispatch(serde_json::json!({"v":1,"op":"deliberation_time_box","room":"panel","networks":true,"author":{"kind":"human","name":"wren"},"time_box":"15m"})).unwrap();
    let mut record: serde_json::Value =
        serde_json::from_str(&fixture.member.store.deliberation("panel").unwrap().unwrap())
            .unwrap();
    record["time_box"]["convened_at"] = serde_json::json!(0.0);
    fixture
        .member
        .store
        .replace_deliberation("panel", &record.to_string())
        .unwrap();
    act(
        &mut fixture.founder,
        &network,
        serde_json::json!({"kind":"remove","computer":fixture.member_key.public().to_string()}),
    )
    .unwrap();
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
    let before = room_contents(&fixture.member);
    let answer = fixture.member.dispatch(
        serde_json::json!({"v":1,"op":"deliberation_state","room":"panel","networks":true}),
    );
    assert!(answer.is_ok(), "{answer:?}");
    assert_eq!(
        serde_json::to_value(answer.unwrap()).unwrap()["deliberation"]["outcome"],
        "open"
    );
    assert_eq!(room_contents(&fixture.member), before);
}

#[test]
fn network_write_checks_allow_a_missing_store() {
    let (fixture, mut server, network) = scoped_leave_fixture();
    let path =
        radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), &network).unwrap();
    fs::remove_file(path).unwrap();
    assert!(server.require_member_network(&network).is_ok());
    assert!(server.require_room_network(&network).is_ok());
    assert_eq!(
        server.check_network_join(&network).unwrap_err(),
        "already a member of that network"
    );
}

#[test]
fn moderation_relay_notice_removes_this_computer_until_named_a_moderator() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let own = fixture.member_key.public().to_string();
    fixture
        .member
        .dispatch(serde_json::json!({
            "v":1,"op":"register","app":"maple","app_version":"1.0",
            "members":[{"kind":"helper","name":"wren","network":network}]
        }))
        .unwrap();
    let (mut founder, key) = fixture.founder.network_store_and_key(&network).unwrap();
    let record = founder.fleet().unwrap().unwrap();
    let list = radio_link::relay_out::sign(
        &network,
        "https://relay.example",
        1,
        vec![own.clone()],
        record.body.epoch,
        record.body.version,
        &key,
    );
    let notice = radio_link::relay_out::Notice {
        network: network.clone(),
        epoch: record.body.epoch,
        record: record.body.version,
        signature: list.body.notices[0].clone(),
    };
    let (mut member, _) = fixture.member.network_store_and_key(&network).unwrap();
    assert!(member.take_relay_notice(&notice).unwrap());
    assert!(member.moderation().unwrap().is_empty());
    let listed = fixture
        .member
        .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
        .unwrap()
        .networks
        .unwrap();
    assert_eq!(
        listed.iter().find(|row| row.id == network).unwrap().state,
        "removed"
    );
    assert_eq!(
        fixture
            .member
            .dispatch(bound_write(
                "post",
                "garden",
                &serde_json::json!({"kind":"helper","name":"wren"})
            ))
            .unwrap_err(),
        "this computer was removed from that network"
    );
    let record = founder
        .change_role(&key, &own, radio_link::fleet_db::Role::Moderator, true)
        .unwrap();
    member.store_record(&record).unwrap();
    let listed = fixture
        .member
        .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
        .unwrap()
        .networks
        .unwrap();
    assert_eq!(
        listed.iter().find(|row| row.id == network).unwrap().state,
        "member"
    );
}

struct CheckFixture {
    cache: room_cache::NetworkCache,
    server: Server,
    fixture: Fixture,
    network: String,
    own: String,
    home: radio_link::SecretKey,
    member: radio_link::SecretKey,
}

impl CheckFixture {
    fn new() -> Self {
        use radio_link::room::{IncomingPush, RoomCache};
        let (fixture, mut server, network, own, home) = invite_fixture();
        let member = network_waiter(&mut server, &network, "birch");
        server
            .dispatch(serde_json::json!({
                "v":1,"op":"network_computer_accept","network":network,"computer":member.public().to_string()
            }))
            .unwrap();
        let cache = room_cache::NetworkCache::open(
            &fixture.db(),
            server.network_sync().unwrap().deliveries,
            members(&server, &network),
            network.clone(),
            (own.clone(), "maple".into()),
            crate::server::shared_links::SharedLinks::none(),
        );
        let mut push = participant_push(&home.public().to_string(), &own);
        push.room = "maple".into();
        push.participants
            .as_mut()
            .unwrap()
            .keys
            .push(member.public().to_string());
        cache
            .push(&IncomingPush {
                from: home.public(),
                from_name: "maple",
                network: &network,
                push: &push,
            })
            .unwrap();
        server
            .store
            .keep_secret(
                &network,
                &home.public().to_string(),
                "maple",
                &"ab".repeat(32),
            )
            .unwrap();
        Self {
            cache,
            server,
            fixture,
            network,
            own,
            home,
            member,
        }
    }

    fn check(
        &self,
        from: &radio_link::SecretKey,
        room: &str,
        home: &str,
        proof: radio_link::wire::Proof,
    ) -> Result<radio_link::wire::Proof, &'static str> {
        use radio_link::room::{IncomingCheck, RoomCache};
        self.cache.check(&IncomingCheck {
            from: from.public(),
            network: &self.network,
            check: &radio_link::wire::RoomCheck {
                room: room.into(),
                home: home.into(),
                proof,
            },
        })
    }

    fn proof(&self, secret: &str, by: &str, to: &str) -> radio_link::wire::Proof {
        radio_link::room_check::proof(
            secret,
            &self.network,
            &self.home.public().to_string(),
            "maple",
            by,
            to,
        )
    }

    fn rows(&self) -> i64 {
        rusqlite::Connection::open(self.fixture.db())
            .unwrap()
            .query_row("SELECT count(*) FROM room_checks", [], |row| row.get(0))
            .unwrap()
    }
}

#[test]
fn room_checks_compare_each_secret_and_answer_the_receivers_own_proof() {
    let fixture = CheckFixture::new();
    let member = fixture.member.public().to_string();
    let home = fixture.home.public().to_string();
    for (secret, differs) in [("ab".repeat(32), false), ("cd".repeat(32), true)] {
        let answer = fixture.check(
            &fixture.member,
            "maple",
            &home,
            fixture.proof(&secret, &member, &fixture.own),
        );
        assert!(
            answer.is_ok_and(
                |answer| answer == fixture.proof(&"ab".repeat(32), &fixture.own, &member)
            )
        );
        assert_eq!(
            fixture
                .server
                .store
                .differing_members("maple")
                .map(|members| !members.is_empty()),
            Ok(differs)
        );
        assert_eq!(fixture.rows(), 1);
    }
    let echoed = fixture.proof(&"ab".repeat(32), &fixture.own, &member);
    assert!(
        fixture
            .check(&fixture.member, "maple", &home, echoed)
            .is_ok()
    );
    assert_eq!(
        fixture
            .server
            .store
            .differing_members("maple")
            .map(|members| !members.is_empty()),
        Ok(true)
    );
}

#[test]
fn room_checks_refuse_every_unheld_copy_in_the_same_way_without_writing() {
    use radio_link::wire::NO_ROOM;
    let fixture = CheckFixture::new();
    let home = fixture.home.public().to_string();
    let stranger = radio_link::SecretKey::generate();
    for (from, room, home) in [
        (&stranger, "maple", home.as_str()),
        (&fixture.member, "birch", home.as_str()),
        (&fixture.member, "maple", fixture.own.as_str()),
        (&fixture.home, "maple", home.as_str()),
    ] {
        assert!(matches!(
            fixture.check(from, room, home, radio_link::wire::Proof("ab".repeat(32))),
            Err(NO_ROOM)
        ));
        assert_eq!(fixture.rows(), 0);
    }
    let conn = rusqlite::Connection::open(fixture.fixture.db()).unwrap();
    conn.execute(
        "UPDATE room_participants SET removed = 1 WHERE room = 'maple' AND key = ?1",
        [fixture.member.public().to_string()],
    )
    .unwrap();
    assert!(matches!(
        fixture.check(
            &fixture.member,
            "maple",
            &home,
            radio_link::wire::Proof("ab".repeat(32))
        ),
        Err(NO_ROOM)
    ));
    assert_eq!(fixture.rows(), 0);
    conn.execute(
        "UPDATE room_participants SET removed = 0 WHERE room = 'maple'",
        [],
    )
    .unwrap();
    conn.execute("DELETE FROM room_secrets WHERE room = 'maple'", [])
        .unwrap();
    assert!(matches!(
        fixture.check(
            &fixture.member,
            "maple",
            &home,
            radio_link::wire::Proof("ab".repeat(32))
        ),
        Err(NO_ROOM)
    ));
    assert_eq!(fixture.rows(), 0);
}

#[test]
fn room_checks_refuse_a_removed_member_before_reading_the_copy() {
    use radio_link::wire::NO_ROOM;
    let mut fixture = CheckFixture::new();
    let member = fixture.member.public().to_string();
    act(
        &mut fixture.server,
        &fixture.network,
        serde_json::json!({"kind":"remove","computer":member}),
    )
    .unwrap();
    assert!(matches!(
        fixture.check(
            &fixture.member,
            "maple",
            &fixture.home.public().to_string(),
            radio_link::wire::Proof("ab".repeat(32))
        ),
        Err(NO_ROOM)
    ));
    assert_eq!(fixture.rows(), 0);
}

#[test]
fn room_checks_answer_no_proof_when_the_outcome_cannot_be_stored() {
    use radio_link::wire::ROOM_STORE;
    let fixture = CheckFixture::new();
    let conn = rusqlite::Connection::open(fixture.fixture.db()).unwrap();
    conn.execute_batch("CREATE TRIGGER refuse_check BEFORE INSERT ON room_checks BEGIN SELECT RAISE(ABORT, 'unwritable'); END;").unwrap();
    assert!(matches!(
        fixture.check(
            &fixture.member,
            "maple",
            &fixture.home.public().to_string(),
            radio_link::wire::Proof("ab".repeat(32))
        ),
        Err(ROOM_STORE)
    ));
    assert_eq!(fixture.rows(), 0);
}

#[test]
fn room_checks_show_a_read_note_on_both_copies_only_after_a_mismatch() {
    use radio_link::room::{IncomingCheck, IncomingPush, RoomCache};
    for second_secret in [Some("ab".repeat(32)), Some("cd".repeat(32)), None] {
        let mut first = CheckFixture::new();
        let second_dir = Fixture::new();
        let second_store = second_dir.reader();
        let mut second = Server::new(
            None,
            FileLock(fs::File::create(second_dir.0.join("dispatch.lock")).unwrap()),
            second_store,
            &second_dir.db(),
            "birch".into(),
        )
        .with_link_dir(first.fixture.0.join("link"))
        .with_fleet_db(first.fixture.0.join("fleet.db"));
        let member = first.member.public().to_string();
        let home = first.home.public().to_string();
        let mut push = participant_push(&home, &member);
        push.room = "maple".into();
        push.participants
            .as_mut()
            .unwrap()
            .keys
            .push(first.own.clone());
        let cache = room_cache::NetworkCache::open(
            &second_dir.db(),
            first.server.network_sync().unwrap().deliveries,
            members(&first.server, &first.network),
            first.network.clone(),
            (member.clone(), "birch".into()),
            crate::server::shared_links::SharedLinks::none(),
        );
        cache
            .push(&IncomingPush {
                from: first.home.public(),
                from_name: "maple",
                network: &first.network,
                push: &push,
            })
            .unwrap();
        if let Some(secret) = &second_secret {
            second
                .store
                .keep_secret(&first.network, &home, "maple", secret)
                .unwrap();
        }
        assert!(
            read_answer(&mut first.server, "maple")
                .get("note")
                .is_none()
        );
        assert!(read_answer(&mut second, "maple").get("note").is_none());
        let own = first
            .server
            .network_store_and_key(&first.network)
            .unwrap()
            .1;
        let result = cache.check(&IncomingCheck {
            from: own.public(),
            network: &first.network,
            check: &radio_link::wire::RoomCheck {
                room: "maple".into(),
                home: home.clone(),
                proof: first.proof(&"ab".repeat(32), &first.own, &member),
            },
        });
        if second_secret.is_some() {
            let answer = result.unwrap();
            assert!(first.check(&first.member, "maple", &home, answer).is_ok());
        } else {
            assert!(matches!(result, Err(radio_link::wire::NO_ROOM)));
        }
        let differs = second_secret
            .as_ref()
            .is_some_and(|secret| secret != &"ab".repeat(32));
        for answer in [
            read_answer(&mut first.server, "maple"),
            read_answer(&mut second, "maple"),
        ] {
            if differs {
                assert_eq!(answer["note"], room_checks::NOTE);
            } else {
                assert!(answer.get("note").is_none());
            }
        }
        first.server.store.checked("garden", &member, true).unwrap();
        assert!(
            read_answer(&mut first.server, "garden")
                .get("note")
                .is_none()
        );
    }
}

#[test]
fn a_refused_secret_still_keeps_its_homes_removal_list() {
    use radio_link::room::{IncomingSecret, RoomCache};
    let mut fixture = CheckFixture::new();
    let member = fixture.member.public().to_string();
    fixture
        .server
        .store
        .checked("maple", &member, true)
        .unwrap();
    let frame = radio_link::wire::RoomSecret {
        room: "maple".into(),
        secret: "cd".repeat(32),
        removed: vec![2],
    };
    assert_eq!(
        fixture.cache.secret(&IncomingSecret {
            from: fixture.home.public(),
            network: &fixture.network,
            secret: &frame,
        }),
        Err(radio_link::wire::BAD_POST)
    );
    assert!(
        !fixture
            .server
            .store
            .is_participant("maple", &member)
            .unwrap()
    );
    assert!(
        fixture
            .server
            .store
            .differing_members("maple")
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        fixture.server.store.held_secret(&fixture.network, "maple"),
        Ok(Some("ab".repeat(32)))
    );
}

#[test]
fn a_copy_that_knows_fewer_places_keeps_the_secret_and_refuses_the_list() {
    use radio_link::room::{IncomingSecret, RoomCache};
    let fixture = CheckFixture::new();
    rusqlite::Connection::open(fixture.fixture.db())
        .unwrap()
        .execute("DELETE FROM room_secrets", [])
        .unwrap();
    let frame = radio_link::wire::RoomSecret {
        room: "maple".into(),
        secret: "cd".repeat(32),
        removed: vec![2, 3],
    };
    let answer = fixture.cache.secret(&IncomingSecret {
        from: fixture.home.public(),
        network: &fixture.network,
        secret: &frame,
    });
    assert_eq!(answer, Err(radio_link::wire::BAD_POST));
    let store = &fixture.server.store;
    assert_eq!(
        store.held_secret(&fixture.network, "maple"),
        Ok(Some("cd".repeat(32)))
    );
    let member = fixture.member.public().to_string();
    assert_eq!(store.is_participant("maple", &member), Ok(true));
}

#[test]
fn another_computers_secret_frame_changes_neither_secret_nor_participants() {
    use radio_link::room::{IncomingSecret, RoomCache};
    let fixture = CheckFixture::new();
    let member = fixture.member.public().to_string();
    let frame = radio_link::wire::RoomSecret {
        room: "maple".into(),
        secret: "cd".repeat(32),
        removed: vec![2],
    };
    assert_eq!(
        fixture.cache.secret(&IncomingSecret {
            from: fixture.member.public(),
            network: &fixture.network,
            secret: &frame,
        }),
        Err(radio_link::wire::NO_ROOM)
    );
    assert!(
        fixture
            .server
            .store
            .is_participant("maple", &member)
            .unwrap()
    );
    assert_eq!(
        fixture.server.store.held_secret(&fixture.network, "maple"),
        Ok(Some("ab".repeat(32)))
    );
}

#[test]
fn a_homes_removal_frame_clears_a_difference_note_until_the_participant_returns() {
    use radio_link::room::{IncomingCheck, IncomingPush, IncomingSecret, RoomCache};
    let mut first = CheckFixture::new();
    let second_dir = Fixture::new();
    let second_store = second_dir.reader();
    let mut second = Server::new(
        None,
        FileLock(fs::File::create(second_dir.0.join("dispatch.lock")).unwrap()),
        second_store,
        &second_dir.db(),
        "birch".into(),
    )
    .with_link_dir(first.fixture.0.join("link"))
    .with_fleet_db(first.fixture.0.join("fleet.db"));
    let member = first.member.public().to_string();
    let home = first.home.public().to_string();
    let mut push = participant_push(&home, &member);
    push.room = "maple".into();
    push.participants
        .as_mut()
        .unwrap()
        .keys
        .push(first.own.clone());
    let cache = room_cache::NetworkCache::open(
        &second_dir.db(),
        first.server.network_sync().unwrap().deliveries,
        members(&first.server, &first.network),
        first.network.clone(),
        (member.clone(), "birch".into()),
        crate::server::shared_links::SharedLinks::none(),
    );
    cache
        .push(&IncomingPush {
            from: first.home.public(),
            from_name: "maple",
            network: &first.network,
            push: &push,
        })
        .unwrap();
    second
        .store
        .keep_secret(&first.network, &home, "maple", &"cd".repeat(32))
        .unwrap();
    let own = first
        .server
        .network_store_and_key(&first.network)
        .unwrap()
        .1;
    let answer = cache
        .check(&IncomingCheck {
            from: own.public(),
            network: &first.network,
            check: &radio_link::wire::RoomCheck {
                room: "maple".into(),
                home: home.clone(),
                proof: first.proof(&"ab".repeat(32), &first.own, &member),
            },
        })
        .unwrap();
    assert!(first.check(&first.member, "maple", &home, answer).is_ok());
    assert_eq!(
        read_answer(&mut first.server, "maple")["note"],
        room_checks::NOTE
    );
    assert_eq!(read_answer(&mut second, "maple")["note"], room_checks::NOTE);

    let mut homed = RoomStore::open(&first.fixture.0.join("home.db")).unwrap();
    homed
        .create_room("maple", "maple", "Maple", now().unwrap(), &first.network)
        .unwrap();
    for participant in [&first.own, &member] {
        homed
            .add_participant("maple", &first.network, "maple", &home, participant)
            .unwrap();
    }
    rusqlite::Connection::open(first.fixture.0.join("home.db"))
        .unwrap()
        .execute(
            "INSERT INTO room_secrets (room, secret) VALUES ('maple', ?1)",
            [&"ab".repeat(32)],
        )
        .unwrap();
    homed
        .participant_pushed(
            &first.own,
            "maple",
            radio_rooms::Positions {
                through: 0,
                participants: 3,
            },
        )
        .unwrap();
    homed.secret_held(&first.own, "maple", &[]).unwrap();
    homed
        .remove_participant("maple", &first.network, "maple", &home, &member)
        .unwrap();
    let owed = homed
        .secret_owed(&first.own, &first.network, "maple", "")
        .unwrap()
        .unwrap();
    let frame = radio_link::wire::RoomSecret {
        room: owed.room,
        secret: owed.secret,
        removed: owed.removed,
    };
    assert_eq!(frame.removed, [2]);
    first
        .cache
        .secret(&IncomingSecret {
            from: first.home.public(),
            network: &first.network,
            secret: &frame,
        })
        .unwrap();
    homed
        .secret_held(&first.own, "maple", &frame.removed)
        .unwrap();
    assert!(
        read_answer(&mut first.server, "maple")
            .get("note")
            .is_none()
    );
    let stranger = radio_link::SecretKey::generate();
    let proof = first.proof(&"cd".repeat(32), &member, &first.own);
    assert_eq!(
        first.check(&first.member, "maple", &home, proof.clone()),
        first.check(&stranger, "maple", &home, proof)
    );
    assert_eq!(
        first.check(
            &first.member,
            "maple",
            &home,
            first.proof(&"cd".repeat(32), &member, &first.own)
        ),
        Err(radio_link::wire::NO_ROOM)
    );

    homed
        .add_participant("maple", &first.network, "maple", &home, &member)
        .unwrap();
    let owed = homed
        .secret_owed(&first.own, &first.network, "maple", "")
        .unwrap()
        .unwrap();
    let frame = radio_link::wire::RoomSecret {
        room: owed.room,
        secret: owed.secret,
        removed: owed.removed,
    };
    assert!(frame.removed.is_empty());
    first
        .cache
        .secret(&IncomingSecret {
            from: first.home.public(),
            network: &first.network,
            secret: &frame,
        })
        .unwrap();
    assert_eq!(
        read_answer(&mut first.server, "maple")["note"],
        room_checks::NOTE
    );
    assert!(
        first
            .check(
                &first.member,
                "maple",
                &home,
                first.proof(&"cd".repeat(32), &member, &first.own)
            )
            .is_ok()
    );
}

#[test]
fn a_difference_note_ignores_blocked_and_removed_members_but_keeps_other_differences() {
    for removed in [false, true] {
        let mut f = CheckFixture::new();
        let member = f.member.public().to_string();
        f.server.store.checked("maple", &member, true).unwrap();
        assert_eq!(
            read_answer(&mut f.server, "maple")["note"],
            room_checks::NOTE
        );
        let other = network_waiter(&mut f.server, &f.network, "oak");
        f.server.dispatch(serde_json::json!({"v":1, "op":"network_computer_accept", "network":f.network, "computer":other.public().to_string()})).unwrap();
        let key = other.public().to_string();
        rusqlite::Connection::open(f.fixture.db()).unwrap().execute(
            "INSERT INTO room_participants (room, key, position, removed) SELECT 'maple', ?1, MAX(position) + 1, 0 FROM room_participants WHERE room = 'maple'", [&key]).unwrap();
        f.server.store.checked("maple", &key, true).unwrap();
        let members = members(&f.server, &f.network);
        if removed {
            act(
                &mut f.server,
                &f.network,
                serde_json::json!({"kind":"remove", "computer":member}),
            )
            .unwrap();
        } else {
            members.lock().unwrap().block(&member).unwrap();
        }
        assert_eq!(
            read_answer(&mut f.server, "maple")["note"],
            room_checks::NOTE
        );
        f.server.store.checked("maple", &key, false).unwrap();
        assert!(read_answer(&mut f.server, "maple").get("note").is_none());
        f.server.store.checked("maple", &key, true).unwrap();
        assert_eq!(
            read_answer(&mut f.server, "maple")["note"],
            room_checks::NOTE
        );
    }
}

#[test]
fn a_difference_with_unreadable_standing_fails_the_read() {
    let mut f = CheckFixture::new();
    let member = f.member.public().to_string();
    f.server.store.checked("maple", &member, true).unwrap();
    assert_eq!(
        read_answer(&mut f.server, "maple")["note"],
        room_checks::NOTE
    );
    let path = radio_link::fleet_db::network_store_path(&f.fixture.0.join("fleet.db"), &f.network)
        .unwrap();
    rusqlite::Connection::open(path)
        .unwrap()
        .execute(
            "UPDATE computers SET addrs = 'invalid' WHERE key = ?1",
            [&member],
        )
        .unwrap();
    assert!(
        f.server
            .dispatch(serde_json::json!({"v":1, "op":"read", "room":"maple", "networks":true}))
            .is_err()
    );
}

fn status_answer(server: &mut Server, room: &str) -> serde_json::Value {
    serde_json::to_value(
        server
            .dispatch(serde_json::json!({
                "v":1,"op":"status","room":room,"networks":true
            }))
            .unwrap(),
    )
    .unwrap()["status"]
        .clone()
}

#[test]
fn a_hidden_status_line_disappears_without_a_push_and_undo_restores_it() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let at = now().unwrap();
    let author = Author::member("helper", "wren");
    let seq = fixture
        .founder
        .store
        .set_status(
            "garden",
            "work",
            "private status",
            &fixture.founder.host,
            &author,
            Some(at + 3600.0),
            at,
        )
        .unwrap();
    fixture
        .founder
        .store
        .set_status(
            "garden",
            "other",
            "ready",
            &fixture.founder.host,
            &author,
            None,
            at + 0.001,
        )
        .unwrap();
    fixture.founder.network_links_for_test().wake_rooms();
    fixture.wait_for(|| {
        fixture
            .member
            .store
            .status("garden", now().unwrap())
            .unwrap()
            .len()
            == 2
    });
    let before = status_answer(&mut fixture.founder, "garden");
    let copy_before = status_answer(&mut fixture.member, "garden");
    let hide = serde_json::json!({"kind":"hide","room":"garden","seq":seq});
    assert_eq!(act(&mut fixture.founder, &network, hide.clone()), Ok(1));
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
    for server in [&mut fixture.founder, &mut fixture.member] {
        let answer = status_answer(server, "garden");
        assert_eq!(answer.as_array().unwrap().len(), 1);
        assert_eq!(answer[0]["key"], "other");
        assert_eq!(answer[0]["line"], "ready");
    }
    assert_eq!(undo(&mut fixture.founder, &network, hide), Ok(0));
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 2);
    assert_eq!(status_answer(&mut fixture.founder, "garden"), before);
    assert_eq!(status_answer(&mut fixture.member, "garden"), copy_before);
}

#[path = "blocks_tests.rs"]
mod blocks_tests;
#[path = "hostile_tests.rs"]
mod hostile_tests;
#[path = "network_quote_tests.rs"]
mod network_quote_tests;
#[path = "quote_result_tests.rs"]
mod quote_result_tests;
#[path = "quote_tests.rs"]
mod quote_tests;
#[path = "shared_people_tests.rs"]
mod shared_people_tests;
#[path = "shown_tests.rs"]
mod shown_tests;

#[path = "deliberation_moderation_tests.rs"]
mod deliberation_moderation_tests;

#[test]
fn an_invited_copy_restores_a_hidden_status_from_the_lifted_message() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    written(
        &mut fixture.founder,
        room_network_open("create_room", "birch", &network),
    )
    .unwrap();
    let at = now().unwrap();
    let seq = fixture
        .founder
        .store
        .set_status(
            "birch",
            "private-key",
            "private-line",
            &fixture.founder.host,
            &Author::member("helper", "wren"),
            Some(at + 3600.0),
            at,
        )
        .unwrap();
    let before = status_answer(&mut fixture.founder, "birch");
    let hide = serde_json::json!({"kind":"hide","room":"birch","seq":seq});
    act(&mut fixture.founder, &network, hide.clone()).unwrap();
    let member = fixture.member_key.public().to_string();
    room_invite(&mut fixture.founder, "birch", &member, true).unwrap();
    fixture.wait_for(|| {
        fixture
            .member
            .store
            .since("birch", 0, 10)
            .is_ok_and(|m| m.len() == 1)
            && fixture
                .member
                .store
                .held_secret(&network, "birch")
                .unwrap()
                .is_some()
            && kept(&fixture.member, &network).len() == 1
    });
    assert_eq!(
        status_answer(&mut fixture.member, "birch"),
        serde_json::json!([])
    );
    for path in [
        &fixture.member.rooms_db_path,
        &fixture.member.rooms_db_path.with_extension("db-wal"),
    ] {
        if path.exists() {
            let bytes = fs::read(path).unwrap();
            for text in [b"private-key".as_slice(), b"private-line".as_slice()] {
                assert!(!bytes.windows(text.len()).any(|part| part == text));
            }
        }
    }
    undo(&mut fixture.founder, &network, hide).unwrap();
    fixture.wait_for(|| {
        fixture.member.store.since("birch", 0, 10).unwrap()[0].body == "private-key: private-line"
            && kept(&fixture.member, &network).len() == 2
    });
    let restored = status_answer(&mut fixture.member, "birch");
    assert_eq!(restored[0]["key"], before[0]["key"]);
    assert_eq!(restored[0]["line"], before[0]["line"]);
    assert_eq!(restored[0]["set_by"], before[0]["set_by"]);
    assert_eq!(
        restored[0]["set_at"],
        radio_rooms::millis(at) as f64 / 1000.0
    );
    assert_eq!(
        restored[0]["expires_at"],
        radio_rooms::millis(at + 3600.0) as f64 / 1000.0
    );
    assert_eq!(fixture.member.store.since("birch", 0, 10).unwrap().len(), 1);
}

#[test]
fn a_status_answer_fails_when_only_the_hidden_lookup_cannot_be_read() {
    let mut fixture = shared_room();
    let at = now().unwrap();
    fixture
        .founder
        .store
        .set_status(
            "garden",
            "work",
            "ready",
            &fixture.founder.host,
            &Author::member("helper", "wren"),
            None,
            at,
        )
        .unwrap();
    let network = fixture.network.clone();
    let hide = serde_json::json!({"kind":"hide","room":"garden","seq":2});
    act(&mut fixture.founder, &network, hide.clone()).unwrap();
    undo(&mut fixture.founder, &network, hide).unwrap();
    fixture
        .founder
        .dispatch(serde_json::json!({"v":1,"op":"network_leave","network":network}))
        .unwrap();
    assert_eq!(
        status_answer(&mut fixture.founder, "garden")[0]["line"],
        "ready"
    );
    let path = fixture.founder.network_store_file(&network).unwrap();
    rusqlite::Connection::open(path)
        .unwrap()
        .execute_batch("DROP TABLE moderation;")
        .unwrap();
    assert!(
        fixture
            .founder
            .dispatch(serde_json::json!({
                "v":1,"op":"status","room":"garden","networks":true
            }))
            .is_err()
    );
}

fn set_line(server: &mut Server, key: &str, line: &str, at: f64, expires: Option<f64>) -> u64 {
    server
        .store
        .set_status(
            "garden",
            key,
            line,
            &server.host,
            &Author::member("helper", "wren"),
            expires,
            at,
        )
        .unwrap()
}

#[test]
fn a_copy_with_the_original_restores_a_stand_in_line_as_soon_as_the_undo_arrives() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let at = now().unwrap();
    let seq = set_line(&mut fixture.founder, "work", "ready", at, Some(at + 3600.0));
    fixture.founder.network_links_for_test().wake_rooms();
    fixture.wait_for(|| {
        fixture
            .member
            .store
            .status("garden", now().unwrap())
            .unwrap()
            .len()
            == 1
    });
    let before = status_answer(&mut fixture.member, "garden");
    let home = fixture.founder_key.public().to_string();
    assert_eq!(before[0]["participant"]["fingerprint"], home[..16]);
    let hide = serde_json::json!({"kind":"hide","room":"garden","seq":seq});
    act(&mut fixture.founder, &network, hide.clone()).unwrap();
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
    say(&mut fixture.founder, "garden", "later");
    fixture.founder.network_links_for_test().wake_rooms();
    fixture.wait_for(|| {
        fixture
            .member
            .store
            .status("garden", now().unwrap())
            .unwrap()[0]
            .set_by
            .kind
            == "hidden"
    });
    assert_eq!(
        status_answer(&mut fixture.member, "garden"),
        serde_json::json!([])
    );
    let held = fixture.member.store.since("garden", 0, 10).unwrap();
    assert_eq!(held[1].body, "work: ready");
    // A home on an older Radio does not say who set the line; the message it covers does.
    rusqlite::Connection::open(&fixture.member.rooms_db_path)
        .unwrap()
        .execute("UPDATE room_status SET set_by_key = NULL", [])
        .unwrap();
    undo(&mut fixture.founder, &network, hide).unwrap();
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 2);
    assert_eq!(status_answer(&mut fixture.member, "garden"), before);
    assert_eq!(fixture.member.store.since("garden", 0, 10).unwrap(), held);
    assert_eq!(
        fixture
            .member
            .store
            .status("garden", now().unwrap())
            .unwrap()[0]
            .set_by
            .kind,
        "hidden"
    );
}

#[test]
fn a_hide_covers_only_the_status_edit_that_set_the_line() {
    for change in ["same", "clear", "replace", "expire"] {
        let mut fixture = shared_room();
        let network = fixture.network.clone();
        let at = now().unwrap();
        let expires = (change == "expire").then_some(at + 10.0);
        let seq = set_line(&mut fixture.founder, "work", "ready", at, expires);
        fixture.founder.network_links_for_test().wake_rooms();
        fixture.wait_for(|| {
            fixture
                .member
                .store
                .status("garden", now().unwrap())
                .unwrap()
                .len()
                == 1
        });
        let hide = serde_json::json!({"kind":"hide","room":"garden","seq":seq});
        act(&mut fixture.founder, &network, hide.clone()).unwrap();
        fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
        assert_eq!(
            status_answer(&mut fixture.founder, "garden"),
            serde_json::json!([])
        );
        match change {
            "same" => {
                set_line(&mut fixture.founder, "work", "ready", at + 0.1, None);
            }
            "clear" => {
                fixture
                    .founder
                    .store
                    .clear_status(
                        "garden",
                        "work",
                        &fixture.founder.host,
                        &Author::member("helper", "wren"),
                        at + 0.1,
                    )
                    .unwrap();
            }
            "replace" => {
                set_line(&mut fixture.founder, "work", "other", at + 0.1, None);
            }
            "expire" => {}
            _ => unreachable!(),
        }
        fixture.founder.network_links_for_test().wake_rooms();
        let last = fixture.founder.store.last_number("garden").unwrap();
        fixture.wait_for(|| fixture.member.store.last_number("garden").unwrap() == last);
        let copy_during = fixture.member.visible_status("garden", at + 11.0).unwrap();
        let during = fixture.founder.visible_status("garden", at + 11.0).unwrap();
        assert_eq!(
            during.len(),
            usize::from(matches!(change, "same" | "replace"))
        );
        assert_eq!(copy_during.len(), during.len());
        undo(&mut fixture.founder, &network, hide).unwrap();
        fixture.wait_for(|| kept(&fixture.member, &network).len() == 2);
        assert_eq!(
            fixture.member.visible_status("garden", at + 11.0).unwrap(),
            copy_during
        );
        assert_eq!(
            fixture.founder.visible_status("garden", at + 11.0).unwrap(),
            during
        );
    }
}

#[test]
fn a_hide_with_another_hash_leaves_the_status_line_alone() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let seq = set_line(&mut fixture.founder, "work", "ready", now().unwrap(), None);
    let conn = rusqlite::Connection::open(&fixture.founder.rooms_db_path).unwrap();
    conn.execute(
        "UPDATE messages SET body = 'other words' WHERE room = 'garden' AND seq = ?1",
        [seq as i64],
    )
    .unwrap();
    act(
        &mut fixture.founder,
        &network,
        serde_json::json!({"kind":"hide","room":"garden","seq":seq}),
    )
    .unwrap();
    conn.execute(
        "UPDATE messages SET body = 'work: ready' WHERE room = 'garden' AND seq = ?1",
        [seq as i64],
    )
    .unwrap();
    assert_eq!(
        status_answer(&mut fixture.founder, "garden")[0]["line"],
        "ready"
    );
}

#[test]
fn an_ordinary_hidden_author_status_is_answered_at_home_and_in_a_personal_copy() {
    let mut fixture = shared_room();
    fixture
        .founder
        .store
        .set_status(
            "garden",
            "hidden-2x",
            "ready",
            &fixture.founder.host,
            &Author::member("hidden", "Hidden"),
            None,
            now().unwrap(),
        )
        .unwrap();
    let answer = status_answer(&mut fixture.founder, "garden");
    assert_eq!(answer[0]["key"], "hidden-2x");
    assert_eq!(answer[0]["line"], "ready");
    assert_eq!(answer[0]["set_by"]["name"], "Hidden");

    let folder = Fixture::new();
    let mut server = room_network_server(&folder);
    let network = room_post_network(&mut server);
    let mut push = pushed_room();
    push.status.push(radio_link::wire::PushedStatus {
        key: "hidden-1xx".into(),
        line: "ready".into(),
        set_by_kind: "hidden".into(),
        set_by: "Hidden".into(),
        set_at: push.at,
        expires_at: None,
        set_by_key: None,
    });
    server
        .room_cache()
        .unwrap()
        .push(&radio_link::room::IncomingPush {
            from: radio_link::SecretKey::from_bytes(&[71; 32]).public(),
            from_name: "birch",
            network: &network,
            push: &push,
        })
        .unwrap();
    let answer = status_answer(&mut server, "garden");
    assert_eq!(answer[0]["key"], "hidden-1xx");
    assert_eq!(answer[0]["line"], push.status[0].line);
    assert_eq!(answer[0]["set_by"]["name"], "Hidden");
}

#[test]
fn without_records_a_copy_omits_stand_in_lines_and_keeps_ordinary_lines() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    set_line(&mut fixture.founder, "work", "ready", now().unwrap(), None);
    set_line(
        &mut fixture.founder,
        "other",
        "waiting",
        now().unwrap(),
        None,
    );
    fixture.founder.network_links_for_test().wake_rooms();
    fixture.wait_for(|| {
        fixture
            .member
            .store
            .status("garden", now().unwrap())
            .unwrap()
            .len()
            == 2
    });
    fixture.stop_founder_link();
    let log = fixture.member.log.clone();
    fixture
        .member
        .network_links_for_test()
        .stop_one(&network, &log);
    let conn = rusqlite::Connection::open(&fixture.member.rooms_db_path).unwrap();
    conn.execute("UPDATE room_status SET key = 'hidden-2xx', line = '-', set_by_kind = 'hidden', set_by = 'Hidden' WHERE room = 'garden' AND key = 'work'", []).unwrap();
    for server in [&mut fixture.founder, &mut fixture.member] {
        let path = server.network_store_file(&network).unwrap();
        fs::rename(&path, path.with_extension("held")).unwrap();
    }
    let answer = status_answer(&mut fixture.member, "garden");
    assert_eq!(answer.as_array().unwrap().len(), 1);
    assert_eq!(answer[0]["key"], "other");
    assert_eq!(answer[0]["line"], "waiting");
    assert_eq!(
        status_answer(&mut fixture.founder, "garden")
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn a_hidden_edit_does_not_hide_another_line_at_the_same_millisecond_on_a_new_copy() {
    same_millisecond_status_copy(false);
}

#[test]
fn a_repeated_hide_keeps_another_real_status_line_at_the_same_millisecond() {
    same_millisecond_status_copy(true);
}

fn same_millisecond_status_copy(hide_again: bool) {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    written(
        &mut fixture.founder,
        room_network_open("create_room", "birch", &network),
    )
    .unwrap();
    let at = radio_rooms::millis(now().unwrap()) as f64 / 1000.0;
    let by = Author::member("helper", "wren");
    let seq = fixture
        .founder
        .store
        .set_status(
            "birch",
            "first",
            "hidden words",
            &fixture.founder.host,
            &by,
            None,
            at,
        )
        .unwrap();
    fixture
        .founder
        .store
        .set_status(
            "birch",
            "second",
            "ready",
            &fixture.founder.host,
            &by,
            None,
            at,
        )
        .unwrap();
    act(
        &mut fixture.founder,
        &network,
        serde_json::json!({"kind":"hide","room":"birch","seq":seq}),
    )
    .unwrap();
    let member = fixture.member_key.public().to_string();
    room_invite(&mut fixture.founder, "birch", &member, true).unwrap();
    fixture.wait_for(|| {
        fixture
            .member
            .store
            .last_number("birch")
            .is_ok_and(|last| last == 2)
            && kept(&fixture.member, &network).len() == 1
            && fixture
                .member
                .store
                .held_secret(&network, "birch")
                .unwrap()
                .is_some()
    });
    let hide = serde_json::json!({"kind":"hide","room":"birch","seq":seq});
    if hide_again {
        let conn = rusqlite::Connection::open(&fixture.founder.rooms_db_path).unwrap();
        conn.execute_batch("DELETE FROM room_stand_ins WHERE room = 'birch'")
            .unwrap();
        undo(&mut fixture.founder, &network, hide.clone()).unwrap();
    } else {
        written(&mut fixture.founder, serde_json::json!({"v":1,"op":"status_clear","room":"birch","key":"first","networks":true,"author":{"kind":"human","name":"reader"}})).unwrap();
    }
    say(&mut fixture.founder, "birch", "later");
    fixture.founder.network_links_for_test().wake_rooms();
    let last = 4 - u64::from(hide_again);
    fixture.wait_for(|| fixture.member.store.last_number("birch").unwrap() == last);
    if hide_again {
        fixture.wait_for(|| kept(&fixture.member, &network).len() == 2);
        let copy = &fixture.member.store;
        let held = copy.since("birch", 0, 1).unwrap();
        assert!(hides::is_stand_in(&held[0]));
        let lines = copy.status("birch", now().unwrap()).unwrap();
        assert_eq!(lines[0].key, "first");
        act(&mut fixture.founder, &network, hide).unwrap();
        fixture.wait_for(|| kept(&fixture.member, &network).len() == 3);
    }
    let answer = status_answer(&mut fixture.member, "birch");
    assert_eq!(answer.as_array().unwrap().len(), 1);
    assert_eq!(answer[0]["key"], "second");
}

fn copy_with_status_lines() -> (RecordPushFixture, u64, f64) {
    let mut fixture = shared_room();
    let at = radio_rooms::millis(now().unwrap()) as f64 / 1000.0;
    let seq = set_line(&mut fixture.founder, "zulu", "ready", at, None);
    set_line(&mut fixture.founder, "middle", "waiting", at + 1.0, None);
    fixture.founder.network_links_for_test().wake_rooms();
    fixture.wait_for(|| fixture.member.store.last_number("garden").unwrap() == seq + 1);
    fixture.stop_founder_link();
    let log = fixture.member.log.clone();
    fixture
        .member
        .network_links_for_test()
        .stop_one(&fixture.network, &log);
    (fixture, seq, at)
}

fn status_stand_in(conn: &rusqlite::Connection, seq: u64) {
    conn.execute("UPDATE room_status SET key = ?1, line = '-', set_by_kind = 'hidden', set_by = 'Hidden' WHERE room = 'garden' AND key = 'zulu'", [format!("hidden-{seq}")]).unwrap();
}

#[test]
fn a_new_hide_omits_a_real_line_while_its_message_is_still_a_stand_in() {
    let (mut fixture, seq, _) = copy_with_status_lines();
    let network = fixture.network.clone();
    let hide = serde_json::json!({"kind":"hide","room":"garden","seq":seq});
    act(&mut fixture.founder, &network, hide.clone()).unwrap();
    undo(&mut fixture.founder, &network, hide.clone()).unwrap();
    act(&mut fixture.founder, &network, hide).unwrap();
    let records = kept(&fixture.founder, &network);
    let (mut db, _) = fixture.member.network_store_and_key(&network).unwrap();
    for record in records {
        db.apply_moderation(&record, &fixture.founder_key.public())
            .unwrap();
    }
    let conn = rusqlite::Connection::open(&fixture.member.rooms_db_path).unwrap();
    conn.execute("UPDATE messages SET author_kind = 'hidden', author = 'Hidden', body = 'A moderator hid this message.' WHERE room = 'garden' AND seq = ?1", [seq as i64]).unwrap();
    let answer = status_answer(&mut fixture.member, "garden");
    assert_eq!(answer.as_array().unwrap().len(), 1);
    assert_eq!(answer[0]["key"], "middle");
}

#[test]
fn a_restored_status_line_cannot_repeat_a_key_in_the_snapshot() {
    let (mut fixture, seq, _) = copy_with_status_lines();
    let conn = rusqlite::Connection::open(&fixture.member.rooms_db_path).unwrap();
    status_stand_in(&conn, seq);
    conn.execute(
        "UPDATE messages SET body = 'middle: other words' WHERE room = 'garden' AND seq = ?1",
        [seq as i64],
    )
    .unwrap();
    let answer = status_answer(&mut fixture.member, "garden");
    assert_eq!(answer.as_array().unwrap().len(), 1);
    assert_eq!(answer[0]["key"], "middle");
    assert_eq!(answer[0]["line"], "waiting");
}

#[test]
fn a_restored_status_line_obeys_the_status_text_bounds() {
    let (mut fixture, seq, _) = copy_with_status_lines();
    let conn = rusqlite::Connection::open(&fixture.member.rooms_db_path).unwrap();
    status_stand_in(&conn, seq);
    for text in ["x".repeat(4000), "ready\nnow".into()] {
        conn.execute(
            "UPDATE messages SET body = ?1 WHERE room = 'garden' AND seq = ?2",
            rusqlite::params![format!("zulu: {text}"), seq as i64],
        )
        .unwrap();
        let answer = status_answer(&mut fixture.member, "garden");
        assert_eq!(answer.as_array().unwrap().len(), 1);
        assert_eq!(answer[0]["key"], "middle");
    }
}

#[test]
fn status_stand_in_lines_need_the_original_message_at_the_same_time() {
    let (mut fixture, seq, at) = copy_with_status_lines();
    let conn = rusqlite::Connection::open(&fixture.member.rooms_db_path).unwrap();
    status_stand_in(&conn, seq);
    for (body, time, by) in [
        (
            "A moderator hid this message.",
            at,
            Author::member("hidden", "Hidden"),
        ),
        ("zulu: ready", at + 1.0, Author::member("helper", "wren")),
    ] {
        conn.execute(
            "UPDATE messages SET body = ?1, sent_at = ?2, author_kind = ?3, author = ?4 WHERE room = 'garden' AND seq = ?5",
            rusqlite::params![body, time, by.kind, by.name, seq as i64],
        )
        .unwrap();
        let answer = status_answer(&mut fixture.member, "garden");
        assert_eq!(answer.as_array().unwrap().len(), 1);
        assert_eq!(answer[0]["key"], "middle");
    }
}

#[test]
fn restored_status_lines_are_in_key_order() {
    let (mut fixture, seq, _) = copy_with_status_lines();
    let conn = rusqlite::Connection::open(&fixture.member.rooms_db_path).unwrap();
    status_stand_in(&conn, seq);
    let answer = status_answer(&mut fixture.member, "garden");
    assert_eq!(
        answer
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line["key"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["middle", "zulu"]
    );
}
