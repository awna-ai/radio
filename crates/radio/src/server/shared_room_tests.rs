//! Rooms shared with a linked network: who may open one, what a list says of it, who may be in it,
//! and which members write there.
use super::link_ops_tests::{both, entry, founded, key, linked, linked_over_the_link, mark, round};
use super::*;
use radio_link::fleet_db::Scope;

const NOTHING_LINKED: &str = "those two networks aren't linked";
const NO_ROOMS: &str = "a shared computer holds no rooms of its own";
const NOT_MEMBER: &str = "that computer is not a member of the network";
const NO_CARD: &str = "that computer is not a member of the network, and no card shows it is one of the linked network";
pub(super) const CARD_ASKED: &str = "the linked network was asked to show that the computer is its member; invite it again in a minute";
const ELSEWHERE: &str = "the member is bound to another network";
const READ_ONLY: &str =
    "the link between the room's two networks doesn't count here, so the room is read only";
const NOT_ITS_NETWORK: &str = "a shared room is moderated only on the network it belongs to, by a computer that has it through that one";
const NOBODY_THERE: &str = "that computer is not a member of this network, nor in that room";
const OPENS: [&str; 2] = ["create_room", "deliberation_convene"];

/// The person opening `room` of `network`, shared with `other`.
fn open(op: &str, room: &str, network: &str, other: &str) -> serde_json::Value {
    let mut value = room_network_open(op, room, network);
    value["shared_with"] = other.into();
    value
}

fn helper(name: &str) -> serde_json::Value {
    serde_json::json!({"kind":"helper","name":name})
}

/// The rooms a list answers, each with the network it says it is shared with.
fn listed(server: &mut Server, networks: bool) -> Vec<(String, Option<String>)> {
    let rooms = server
        .dispatch(serde_json::json!({"v":1,"op":"list_rooms","networks":networks}))
        .unwrap()
        .rooms
        .unwrap();
    rooms
        .into_iter()
        .filter(|room| room.id != "test-host")
        .map(|room| (room.id, room.shared_with))
        .collect()
}

/// The linked garden and library, with the garden's room `porch` shared with the library, and three
/// helpers: `maple` of the garden, `juniper` of the library and `wren`, bound to neither.
fn porch() -> (Fixture, Server, String, String) {
    let (fixture, mut server, garden, library) = linked();
    written(&mut server, open("create_room", "porch", &garden, &library)).unwrap();
    register(&mut server, &garden, &library);
    (fixture, server, garden, library)
}

fn register(server: &mut Server, garden: &str, library: &str) {
    server
        .dispatch(serde_json::json!({
            "v":1,"op":"register","app":"lantern","app_version":"1.0","members":[
                {"kind":"helper","name":"maple","network":garden},
                {"kind":"helper","name":"juniper","network":library},
                {"kind":"helper","name":"wren"}
            ]
        }))
        .unwrap();
}

fn post(room: &str, name: &str) -> serde_json::Value {
    serde_json::json!({
        "v":1,"op":"post","room":room,"networks":true,"author":helper(name),"body":"Hello"
    })
}

fn invite(server: &mut Server, room: &str, computer: &str) -> Result<Vec<String>, String> {
    room_invite(server, room, computer, true)
}

/// A computer the person accepted into `network`.
pub(super) fn accepted(server: &mut Server, network: &str, name: &str) -> String {
    let newcomer = admitted(server, network, name);
    newcomer.public().to_string()
}

/// The same, with the key it has there.
pub(super) fn admitted(server: &mut Server, network: &str, name: &str) -> radio_link::SecretKey {
    let newcomer = radio_link::SecretKey::generate();
    joins(server, network, name, &newcomer);
    newcomer
}

/// The computer that holds `newcomer` is let into `network`.
fn joins(server: &mut Server, network: &str, name: &str, newcomer: &radio_link::SecretKey) {
    network_waits(server, network, name, newcomer);
    let computer = newcomer.public().to_string();
    server
        .dispatch(serde_json::json!({
            "v":1,"op":"network_computer_accept","network":network,"computer":computer
        }))
        .unwrap();
}

/// Hands `to` a card from the founder of `from` for its member `computer`.
fn show_card(server: &mut Server, from: &str, to: &str, computer: &str) {
    show_old_card(server, from, to, computer, 0.0);
}

/// The same, signed `days` ago.
fn show_old_card(server: &mut Server, from: &str, to: &str, computer: &str, days: f64) {
    let (theirs, founder) = server.network_store_and_key(from).unwrap();
    let at = now().unwrap();
    let cards = theirs
        .sign_member_cards(&founder, &[computer.to_owned()], at - days * 86_400.0)
        .unwrap();
    assert_eq!(cards.len(), 1);
    let mut store = server.network_store(to).unwrap();
    assert_eq!(store.apply_member_cards(&cards, at), Ok(true));
}

/// Whether the network `to` holds a card that shows `computer` is one of `from`, and one less than a
/// week old.
fn shown(server: &Server, from: &str, to: &str, computer: &str) -> (bool, bool) {
    let (from, store) = (entry(server, from), server.network_store(to).unwrap());
    let at = now().unwrap();
    let due = store
        .member_cards_due(&from, &[computer.to_owned()], at)
        .unwrap();
    let member = store.linked_member(&from, computer, at).unwrap();
    (member, due.is_empty())
}

/// Registers an alert that keeps what it says and confirms it.
fn alerts(server: &mut Server) -> Arc<Mutex<Vec<Ask>>> {
    let (confirm, asked) = answering(Answer::Confirmed);
    server.confirm = Some(confirm);
    asked
}

#[test]
fn a_room_opens_shared_with_a_linked_network_and_every_read_says_so() {
    let (_fixture, mut server, garden, library) = linked();
    for (op, room) in OPENS.into_iter().zip(["porch", "jury"]) {
        written(&mut server, open(op, room, &garden, &library)).unwrap();
        let row = server.store.room(room).unwrap().unwrap();
        assert_eq!(row.network, garden);
        assert_eq!(row.shared_with.as_ref(), Some(&library), "{op}");
    }
    written(
        &mut server,
        room_network_open("create_room", "shed", &garden),
    )
    .unwrap();
    let with = |other: Option<&String>| {
        [("jury", other), ("porch", other), ("shed", None)]
            .map(|(room, other)| (room.to_owned(), other.cloned()))
    };
    assert_eq!(listed(&mut server, true), with(Some(&library)));
    assert_eq!(listed(&mut server, false), [], "an older app sees neither");

    for op in ["read", "status"] {
        let read = |server: &mut Server, room: &str| {
            let request = serde_json::json!({"v":1,"op":op,"room":room,"networks":true});
            let answer = server.dispatch(request).unwrap();
            (answer.room_network, answer.room_shared_with)
        };
        let shared = (Some(garden.clone()), Some(library.clone()));
        assert_eq!(read(&mut server, "porch"), shared, "{op}");
        assert_eq!(read(&mut server, "shed"), (Some(garden.clone()), None));
    }
}

#[test]
fn a_room_is_shared_only_over_a_link_that_counts_here_now() {
    let id = "ab".repeat(32);
    let refused = |server: &mut Server, network: &str, other: &str, error: &str| {
        for op in OPENS {
            let answer = written(server, open(op, "porch", network, other));
            assert_eq!(answer.unwrap_err(), error, "{op} {network} {other}");
        }
        assert_eq!(listed(server, true), []);
        assert!(held_list(server).is_empty());
    };
    {
        let (_fixture, mut server, garden, library) = both();
        refused(&mut server, &garden, &library, NOTHING_LINKED);
    }

    let (_fixture, mut server, garden, library) = linked();
    let orchard = founded(&mut server, "orchard", "internal");
    let local = "a room of this computer alone is shared with no network";
    refused(&mut server, "local", &library, local);
    refused(&mut server, &garden, "library", "not a network");
    refused(&mut server, &garden, "local", "not a network");
    refused(&mut server, &garden, &id, "no such network");
    refused(&mut server, &garden, &garden, NOTHING_LINKED);
    refused(&mut server, &garden, &orchard, NOTHING_LINKED);
    refused(&mut server, &orchard, &library, NOTHING_LINKED);

    mark(&mut server, &library, "external");
    let apart = "an internal and an external network never link";
    refused(&mut server, &garden, &library, apart);
    refused(&mut server, &library, &garden, apart);
    mark(&mut server, &garden, "external");
    written(&mut server, open("create_room", "porch", &garden, &library)).unwrap();
    written(&mut server, open("create_room", "study", &library, &garden)).unwrap();

    let leave = serde_json::json!({"v":1,"op":"network_leave","network":library});
    server.dispatch(leave).unwrap();
    let left = written(&mut server, open("create_room", "shed", &garden, &library));
    assert_eq!(left.unwrap_err(), "that network was left");
    let rooms: Vec<_> = listed(&mut server, true);
    let kept = [("porch", library), ("study", garden)];
    assert_eq!(rooms, kept.map(|(room, other)| (room.into(), Some(other))));
}

#[test]
fn a_shared_computer_shares_no_room() {
    let (_fixture, mut server, garden, library) = linked();
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    let answer = written(&mut server, open("create_room", "porch", &garden, &library));
    assert_eq!(answer.unwrap_err(), NO_ROOMS);
    let refused = server.require_shared_link(&garden, &library);
    assert_eq!(
        refused.unwrap_err(),
        "a shared computer never links networks"
    );
}

#[test]
fn a_member_of_either_network_is_invited_the_linked_ones_by_a_card() {
    let (_fixture, mut server, garden, library) = porch();
    let shed = room_network_open("create_room", "shed", &garden);
    written(&mut server, shed).unwrap();
    let own = key(&server, &garden);
    let cedar = accepted(&mut server, &garden, "cedar");
    let birch = accepted(&mut server, &library, "birch");
    let stranger = radio_link::SecretKey::generate().public().to_string();

    let mut inside = vec![own, cedar.clone()];
    assert_eq!(invite(&mut server, "porch", &cedar), Ok(inside.clone()));
    let unknown = invite(&mut server, "porch", &stranger);
    assert_eq!(unknown, Err(NO_CARD.into()));
    let here = key(&server, &library);
    let already = "that is this computer, which is in the room already";
    assert_eq!(invite(&mut server, "porch", &here), Err(already.into()));

    assert_eq!(invite(&mut server, "shed", &birch), Err(NOT_MEMBER.into()));
    assert_eq!(shown(&server, &library, &garden, &birch), (false, false));
    // This computer founded the library, so it signs the card there and then.
    inside.push(birch.clone());
    assert_eq!(invite(&mut server, "porch", &birch), Ok(inside));
    assert_eq!(shown(&server, &library, &garden, &birch), (true, true));
    assert!(server.network_links_for_test().wanted.is_empty());
}

#[test]
fn a_round_shows_each_network_who_the_other_has_in_the_rooms_shared_here() {
    let (_fixture, mut server, garden, library) = porch();
    let shed = room_network_open("create_room", "shed", &garden);
    written(&mut server, shed).unwrap();
    let cedar = accepted(&mut server, &garden, "cedar");
    let maple = accepted(&mut server, &garden, "maple");
    let rowan = accepted(&mut server, &garden, "rowan");
    let birch = accepted(&mut server, &library, "birch");
    let hazel = accepted(&mut server, &library, "hazel");
    show_old_card(&mut server, &library, &garden, &birch, 8.0);
    show_old_card(&mut server, &library, &garden, &hazel, 8.0);
    for (room, computer) in [
        ("porch", &cedar),
        ("porch", &rowan),
        ("porch", &birch),
        ("shed", &maple),
    ] {
        invite(&mut server, room, computer).unwrap();
    }
    let remove = serde_json::json!({
        "v":1,"op":"room_remove","room":"porch","computer":rowan,"networks":true
    });
    server.dispatch(remove).unwrap();
    assert_eq!(shown(&server, &library, &garden, &birch), (true, false));

    mark(&mut server, &library, "external");
    round(&mut server);
    assert_eq!(shown(&server, &garden, &library, &cedar), (false, false));
    assert_eq!(shown(&server, &library, &garden, &birch), (true, false));

    mark(&mut server, &library, "internal");
    round(&mut server);
    assert_eq!(shown(&server, &garden, &library, &cedar), (true, true));
    assert_eq!(shown(&server, &library, &garden, &birch), (true, true));
    let out = shown(&server, &garden, &library, &rowan);
    assert_eq!(out, (true, true), "taken out, with a place there still");
    let none = shown(&server, &garden, &library, &maple);
    assert_eq!(none, (false, false), "in no room that is shared");
    let old = shown(&server, &library, &garden, &hazel);
    assert_eq!(old, (true, false), "in no room");
}

#[test]
fn a_computer_that_can_not_be_shown_any_more_is_not_asked_for_again() {
    let (_fixture, mut server, garden, library) = porch();
    let birch = accepted(&mut server, &library, "birch");
    let stranger = radio_link::SecretKey::generate().public().to_string();
    let pair = (library.clone(), garden.clone());
    let want = |server: &Server| {
        let keys = [birch.clone(), stranger.clone()].into();
        let mut links = server.network_links_for_test();
        links.wanted.insert(pair.clone(), keys);
    };
    want(&server);
    mark(&mut server, &library, "external");
    round(&mut server);
    assert!(server.network_links_for_test().wanted.is_empty());
    mark(&mut server, &library, "internal");
    assert_eq!(shown(&server, &library, &garden, &birch), (false, false));
    want(&server);
    round(&mut server);
    assert!(server.network_links_for_test().wanted.is_empty());
    assert_eq!(shown(&server, &library, &garden, &birch), (true, true));
    assert_eq!(shown(&server, &library, &garden, &stranger), (false, false));
}

/// Any member of the library may hand over a card that names another of them as one of the garden's.
/// Asking for a new one would tell the garden's signers who of the library is in a room.
#[test]
fn no_card_is_asked_for_that_says_the_other_networks_own_member_is_one_here() {
    let (_fixture, mut server, garden, library) = porch();
    let birch = accepted(&mut server, &library, "birch");
    let unheard = radio_link::SecretKey::generate().public().to_string();
    let (_, founder) = server.network_store_and_key(&garden).unwrap();
    let entry = entry(&server, &garden);
    let at = now().unwrap();
    let card = |subject: &String| {
        let old = at - 8.0 * 86_400.0;
        radio_link::member_card::sign_card(entry.clone(), subject.clone(), old, &founder)
    };
    let cards = [card(&birch), card(&unheard)];
    let applied = server
        .network_store(&library)
        .unwrap()
        .apply_member_cards(&cards, at);
    assert_eq!(applied, Ok(true));
    let pair = (garden.clone(), library.clone());
    let mut asked = |key: &String| {
        let keys = [key.clone()].into();
        server
            .network_links_for_test()
            .wanted
            .insert(pair.clone(), keys);
        round(&mut server);
        // What was asked for and not signed stays wanted.
        let mut links = server.network_links_for_test();
        links.wanted.remove(&pair).is_some()
    };
    assert!(!asked(&birch));
    assert!(
        asked(&unheard),
        "a member of the garden not heard of yet, perhaps"
    );
}

#[test]
fn only_somebody_new_in_a_shared_room_starts_a_round() {
    let (_fixture, mut server, garden, _library) = porch();
    let cedar = accepted(&mut server, &garden, "cedar");
    let asked = |server: &mut Server| {
        server.network_links_for_test().linking = Some(false);
        invite(server, "porch", &cedar).unwrap();
        server.network_links_for_test().linking == Some(true)
    };
    assert!(asked(&mut server));
    assert!(!asked(&mut server));
}

/// Asking may wait for a computer that is off; what another round has to pass on may not. That round
/// goes on after the two this one was at.
#[test]
fn each_round_renews_the_cards_of_one_pair_while_another_is_asked_for() {
    let (_fixture, mut server, garden, library) = porch();
    let cedar = accepted(&mut server, &garden, "cedar");
    let birch = accepted(&mut server, &library, "birch");
    show_old_card(&mut server, &library, &garden, &birch, 8.0);
    for computer in [&cedar, &birch] {
        invite(&mut server, "porch", computer).unwrap();
    }
    server.network_links_for_test().linking = Some(true);
    for expected in [1, 2] {
        server.network_sync().unwrap().link_round().unwrap();
        let renewed = [
            shown(&server, &garden, &library, &cedar),
            shown(&server, &library, &garden, &birch),
        ];
        let renewed = renewed.iter().filter(|(_, fresh)| *fresh).count();
        assert_eq!(renewed, expected);
    }
}

#[test]
fn a_card_this_computer_may_not_sign_is_asked_for_over_the_link() {
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let network = fixture.network.clone();
    let orchard = linked_over_the_link(&mut fixture);
    let hazel = accepted(&mut fixture.founder, &network, "hazel");
    let accepted_here = |fixture: &RecordPushFixture| {
        let store = fixture.member.network_store(&network).unwrap();
        let standing = store.standing(&hazel.parse().unwrap()).unwrap();
        standing == radio_link::admit::Standing::Accepted
    };
    fixture.wait_for(|| accepted_here(&fixture));
    let porch = open("create_room", "porch", &orchard, &network);
    written(&mut fixture.member, porch).unwrap();

    // Nobody who may sign one answers, so it waits, and is asked for again.
    fixture.stop_founder_link();
    let asked = Err(CARD_ASKED.into());
    assert_eq!(invite(&mut fixture.member, "porch", &hazel), asked);
    let settled = |fixture: &RecordPushFixture| {
        let links = fixture.member.network_links_for_test();
        links.linking.is_none()
    };
    fixture.wait_for(|| settled(&fixture));
    let pair = (network.clone(), orchard.clone());
    let wanted = |fixture: &RecordPushFixture| {
        let links = fixture.member.network_links_for_test();
        links
            .wanted
            .get(&pair)
            .is_some_and(|it| it.contains(&hazel))
    };
    assert!(wanted(&fixture));
    fixture.start_founder_link();
    let sync = fixture.member.network_sync().unwrap();
    fixture.wait_for(|| {
        if settled(&fixture) {
            sync.start_link_round();
        }
        shown(&fixture.member, &network, &orchard, &hazel).0
    });
    fixture.wait_for(|| settled(&fixture) && !wanted(&fixture));
    assert!(invite(&mut fixture.member, "porch", &hazel).is_ok());

    // The other way this computer signs them itself: it founded the room's network.
    let wren = key(&fixture.founder, &orchard);
    invite(&mut fixture.member, "porch", &wren).unwrap();
    fixture.wait_for(|| shown(&fixture.member, &orchard, &network, &wren).0);

    // Nobody signs one for the home itself, a plain member of this room's network.
    fixture.wait_for(|| settled(&fixture));
    let step = open("create_room", "step", &network, &orchard);
    written(&mut fixture.member, step).unwrap();
    invite(&mut fixture.member, "step", &hazel).unwrap();
    fixture.wait_for(|| settled(&fixture));
    let home = key(&fixture.member, &network);
    assert!(!shown(&fixture.member, &network, &orchard, &home).0);
}

#[test]
fn a_card_lets_no_one_in_once_the_link_or_their_membership_ended() {
    let (_fixture, mut server, garden, library) = porch();
    let birch = accepted(&mut server, &library, "birch");
    show_card(&mut server, &library, &garden, &birch);
    mark(&mut server, &library, "external");
    let apart = "an internal and an external network never link";
    assert_eq!(invite(&mut server, "porch", &birch), Err(apart.into()));
    mark(&mut server, &library, "internal");

    // Its card would count for a day yet.
    let remove = |server: &mut Server, network: &str, computer: &str| {
        let (mut store, founder) = server.network_store_and_key(network).unwrap();
        store.remove(&founder, computer, now().unwrap()).unwrap();
    };
    let rowan = accepted(&mut server, &library, "rowan");
    show_card(&mut server, &library, &garden, &rowan);
    remove(&mut server, &library, &rowan);
    assert_eq!(invite(&mut server, "porch", &rowan), Err(NOT_MEMBER.into()));

    // One the garden removed comes in by no card of the library's.
    let hazel = network_waiter(&mut server, &garden, "hazel");
    let computer = hazel.public().to_string();
    let accept = serde_json::json!({
        "v":1,"op":"network_computer_accept","network":garden,"computer":computer
    });
    server.dispatch(accept).unwrap();
    remove(&mut server, &garden, &computer);
    let (_, founder) = server.network_store_and_key(&library).unwrap();
    let card = radio_link::member_card::sign_card(
        entry(&server, &library),
        computer.clone(),
        now().unwrap(),
        &founder,
    );
    let mut store = server.network_store(&garden).unwrap();
    assert_eq!(store.apply_member_cards(&[card], now().unwrap()), Ok(true));
    drop(store);
    assert_eq!(
        invite(&mut server, "porch", &computer),
        Err(NOT_MEMBER.into())
    );
    assert!(invite(&mut server, "porch", &birch).is_ok());
}

#[test]
fn a_member_bound_to_either_network_writes_and_an_unbound_one_is_held() {
    let (_fixture, mut server, garden, library) = porch();
    for network in [&garden, &library] {
        mark(&mut server, network, "external");
    }
    for name in ["maple", "juniper"] {
        let answer = server.dispatch(post("porch", name)).unwrap();
        assert!(answer.seq.is_some(), "{name}: {answer:?}");
        assert_eq!(answer.held, None);
    }
    let held = held_id(server.dispatch(post("porch", "wren")).unwrap());
    let waits = held_list(&mut server);
    assert_eq!(waits[0]["id"], held);
    assert_eq!(waits[0]["shared_with"], library);
    assert_eq!(messages(&server, "porch").len(), 2);

    let shed = room_network_open("create_room", "shed", &garden);
    written(&mut server, shed).unwrap();
    let elsewhere = server.dispatch(post("shed", "juniper"));
    assert_eq!(elsewhere.unwrap_err(), ELSEWHERE);
}

fn by_the_person(mut write: serde_json::Value) -> serde_json::Value {
    write["author"] = serde_json::json!({"kind":"human","name":"ash"});
    write
}

fn status(room: &str, name: &str) -> serde_json::Value {
    serde_json::json!({
        "v":1,"op":"status_set","room":room,"networks":true,"author":helper(name),
        "key":"work","line":"Digging"
    })
}

fn clear(room: &str, name: &str) -> serde_json::Value {
    serde_json::json!({
        "v":1,"op":"status_clear","room":room,"networks":true,"author":helper(name),"key":"work"
    })
}

/// Asks for a held write to go, as `name` when there is one, and answers what came of it.
fn approve(server: &mut Server, id: &str, name: Option<&str>) -> Result<Response, String> {
    let mut request = serde_json::json!({"v":1,"op":"outbox_approve","id":id});
    if let Some(name) = name {
        request["as"] = helper(name);
    }
    written(server, request)
}

#[test]
fn a_members_write_is_held_while_the_link_does_not_count() {
    let (_fixture, mut server, _garden, library) = porch();
    let posted = server.dispatch(post("porch", "juniper")).unwrap();
    assert_eq!(posted.room_shared_with.as_ref(), Some(&library));
    mark(&mut server, &library, "external");
    // Nobody could be sent it, so its own network's member writes there no more than the other's.
    let mut ids = vec![];
    for write in [
        post("porch", "juniper"),
        post("porch", "maple"),
        post("porch", "wren"),
        status("porch", "juniper"),
    ] {
        ids.push(held_id(server.dispatch(write).unwrap()));
    }
    let held = held_list(&mut server);
    assert_eq!(held.len(), ids.len());
    assert!(held.iter().all(|row| row["shared_with"] == *library));
    // A clear is never held, and the person's own writes aren't either.
    let clear = clear("porch", "juniper");
    for write in [clear.clone(), by_the_person(post("porch", "ash"))] {
        let answer = server.dispatch(write.clone());
        assert_eq!(answer.unwrap_err(), READ_ONLY, "{write}");
    }
    assert_eq!(messages(&server, "porch").len(), 1, "everybody still reads");

    // Refused before the person is asked anything.
    let asked = alerts(&mut server);
    let request = serde_json::json!({"v":1,"op":"outbox_approve","id":ids[0]});
    assert_eq!(server.dispatch(request).unwrap_err(), READ_ONLY);
    assert!(asked.lock().unwrap().is_empty());
    assert_eq!(held_list(&mut server), held);

    // Once it counts again members write at once, and what is held goes as the person lets it.
    mark(&mut server, &library, "internal");
    let answer = server.dispatch(post("porch", "juniper")).unwrap();
    assert!(answer.seq.is_some());
    approve(&mut server, &ids[0], Some("juniper")).unwrap();
    approve(&mut server, &ids[3], Some("juniper")).unwrap();
    assert!(server.dispatch(clear).unwrap().ok);
    let wrote: Vec<_> = messages(&server, "porch")
        .into_iter()
        .map(|message| message.author.name)
        .collect();
    assert_eq!(wrote[..3], ["juniper", "juniper", "juniper"]);
    assert_eq!(held_list(&mut server).len(), 2);
}

/// Leaves this computer's own store of `network` unreadable.
fn unreadable(server: &Server, network: &str) {
    let index = server.index_file().unwrap();
    let path = radio_link::fleet_db::network_store_path(&index, network).unwrap();
    for ending in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ending}", path.display()));
    }
    std::fs::write(&path, "not a store").unwrap();
}

/// What can't be read may be a link that counts, so the person's list doesn't fill up with it.
#[test]
fn nothing_is_held_or_written_while_nobody_can_tell_whether_the_link_counts() {
    let (_fixture, mut server, _garden, library) = porch();
    unreadable(&server, &library);
    for name in ["maple", "juniper", "wren"] {
        assert!(server.dispatch(post("porch", name)).is_err(), "{name}");
        assert!(server.dispatch(status("porch", name)).is_err(), "{name}");
    }
    let refused = server.dispatch(by_the_person(post("porch", "ash")));
    assert_eq!(refused.unwrap_err(), READ_ONLY);
    assert!(held_list(&mut server).is_empty());
    assert!(messages(&server, "porch").is_empty());
}

/// Nothing else a write into a room kept elsewhere asks for would notice.
#[test]
fn nothing_is_queued_for_another_computer_while_nobody_can_tell_whether_the_link_counts() {
    let (_fixture, mut server, garden, library) = linked();
    register(&mut server, &garden, &library);
    let (own, home) = (
        key(&server, &garden),
        accepted(&mut server, &garden, "birch"),
    );
    let keys = [&home, &own].map(|key| key.parse().unwrap());
    let mut pushed = shared_links::tests::push(&library, &[&keys[0], &keys[1]]);
    pushed.shared.as_mut().unwrap().theirs = false;
    let rate = radio_rooms::Rate {
        minute: 100,
        day: 100,
    };
    let at = now().unwrap();
    server
        .store
        .cache_participant_push(&garden, &own, "birch", &home, &pushed, |_| None, rate, at)
        .unwrap();
    let answer = server.dispatch(post("porch", "maple")).unwrap();
    assert_eq!(answer.queued, Some(true));
    unreadable(&server, &library);
    for write in [post("porch", "maple"), status("porch", "maple")] {
        assert!(server.dispatch(write).is_err());
    }
    assert!(held_list(&mut server).is_empty());
    assert_eq!(server.store.outbox("porch").unwrap().len(), 1);

    // Of a network that was left that is said first.
    server.fleet_db().unwrap().leave_network(&garden).unwrap();
    let refused = server.dispatch(clear("porch", "maple"));
    assert_eq!(refused.unwrap_err(), "that network was left");
}

/// The person may take a while to answer the alert.
#[test]
fn an_approved_write_stays_held_when_the_link_stops_before_the_answer() {
    let (_fixture, mut server, _garden, library) = porch();
    mark(&mut server, &library, "external");
    let id = held_id(server.dispatch(post("porch", "maple")).unwrap());
    mark(&mut server, &library, "internal");
    let _asked = alerts(&mut server);
    let request = serde_json::json!({"v":1,"op":"outbox_approve","id":id});
    assert_eq!(server.dispatch(request).unwrap().confirming, Some(true));
    set_scope(&mut server, &library, Scope::External);
    let answers = server.settle_confirmations();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].as_ref().unwrap_err(), READ_ONLY);
    assert_eq!(held_list(&mut server).len(), 1);
    assert!(messages(&server, "porch").is_empty());
}

/// Marks `network` in the store alone, where a step still waits for the person.
fn set_scope(server: &mut Server, network: &str, scope: Scope) {
    let mut index = server.fleet_db().unwrap();
    index.set_network_scope(network, scope).unwrap();
}

/// Out of the other network this computer sends that one nothing, whatever it marks it from outside.
#[test]
fn a_room_homed_here_is_read_only_once_this_computer_left_the_linked_network() {
    let (_fixture, mut server, _garden, library) = porch();
    let entry = entry(&server, &library);
    let mut index = server.fleet_db().unwrap();
    index.leave_network(&library).unwrap();
    index
        .set_link_mark(&library, &entry, Scope::Internal)
        .unwrap();
    drop(index);
    let id = held_id(server.dispatch(post("porch", "maple")).unwrap());
    let refused = approve(&mut server, &id, None);
    assert_eq!(refused.unwrap_err(), READ_ONLY);
    let refused = server.dispatch(by_the_person(post("porch", "ash")));
    assert_eq!(refused.unwrap_err(), READ_ONLY);
    assert!(messages(&server, "porch").is_empty());
}

/// Who may not write there while the link counts is refused, not held, once it doesn't.
#[test]
fn a_member_bound_to_a_third_network_is_refused_whatever_the_link_does() {
    let (_fixture, mut server, _garden, library) = porch();
    let third = founded(&mut server, "orchard", "internal");
    let app = serde_json::json!({
        "v":1,"op":"register","app":"notes","app_version":"1.0","members":[
            {"kind":"helper","name":"rowan","network":third}
        ]
    });
    server.dispatch(app).unwrap();
    for scope in ["internal", "external"] {
        mark(&mut server, &library, scope);
        for write in [post("porch", "rowan"), status("porch", "rowan")] {
            assert_eq!(server.dispatch(write).unwrap_err(), ELSEWHERE, "{scope}");
        }
    }
    assert!(held_list(&mut server).is_empty());
}

#[test]
fn a_time_box_ends_a_read_only_room_only_once_it_takes_writes_again() {
    let (_fixture, mut server, garden, library) = porch();
    let mut convene = open("deliberation_convene", "jury", &garden, &library);
    convene["author"] = helper("maple");
    convene["seats"] = serde_json::json!([helper("maple"), helper("juniper")]);
    convene["time_box"] = "15m".into();
    server.dispatch(convene).unwrap();
    let kept = |server: &Server| server.store.deliberation("jury").unwrap().unwrap();
    let begun = kept(&server);
    let over = now().unwrap() + 3600.0;
    mark(&mut server, &library, "external");
    let read = server.deliberation("jury", over, true).unwrap();
    assert!(!read.view().expired);
    assert_eq!(kept(&server), begun, "reading it changes nothing");
    // Its time went by all the same, so it ends as soon as the room can be written.
    mark(&mut server, &library, "internal");
    assert!(
        server
            .deliberation("jury", over, true)
            .unwrap()
            .view()
            .expired
    );
    assert_ne!(kept(&server), begun);
}

#[test]
fn a_member_bound_to_both_networks_writes_in_no_room() {
    let (_fixture, mut server, _garden, library) = porch();
    let second = serde_json::json!({
        "v":1,"op":"register","app":"notes","app_version":"1.0","members":[
            {"kind":"helper","name":"maple","network":library}
        ]
    });
    server.dispatch(second).unwrap();
    let answer = server.dispatch(post("porch", "maple"));
    assert_eq!(answer.unwrap_err(), ELSEWHERE);
}

#[test]
fn a_member_opens_a_shared_room_as_either_networks() {
    let (_fixture, mut server, garden, library) = porch();
    for network in [&garden, &library] {
        mark(&mut server, network, "external");
    }
    for (name, room) in [("maple", "shed"), ("juniper", "study")] {
        let mut request = open("create_room", room, &garden, &library);
        request["author"] = helper(name);
        let answer = server.dispatch(request).unwrap();
        assert_eq!((answer.held, answer.confirming), (None, None), "{name}");
        let row = server.store.room(room).unwrap().unwrap();
        assert_eq!(row.shared_with.as_ref(), Some(&library));
        let mut own = room_network_open("create_room", "alone", &garden);
        own["author"] = helper(name);
        if name == "juniper" {
            assert_eq!(server.dispatch(own).unwrap_err(), ELSEWHERE);
        }
    }
}

#[test]
fn a_held_room_opens_shared_as_it_was_asked_and_only_while_the_link_counts() {
    let (_fixture, mut server, garden, library) = porch();
    for network in [&garden, &library] {
        mark(&mut server, network, "external");
    }
    for (op, room) in OPENS.into_iter().zip(["shed", "jury"]) {
        let mut request = open(op, room, &garden, &library);
        request["author"] = helper("wren");
        let id = held_id(server.dispatch(request).unwrap());
        let waits = held_list(&mut server);
        assert_eq!(waits[0]["shared_with"], library, "{op}");
        assert_eq!(server.store.room(room).unwrap(), None);

        let approve = serde_json::json!({"v":1,"op":"outbox_approve","id":id});
        mark(&mut server, &library, "internal");
        let apart = "an internal and an external network never link";
        let answer = marked(&mut server, approve.clone());
        assert_eq!(answer.unwrap_err(), apart, "{op}");
        assert_eq!(server.store.room(room).unwrap(), None);

        mark(&mut server, &library, "external");
        let asked = alerts(&mut server);
        marked(&mut server, approve).unwrap();
        let line = format!("Shared with: network {library} (library)");
        let asked = asked.lock().unwrap().pop().unwrap().message;
        assert!(asked.lines().any(|said| said == line), "{asked}");
        let row = server.store.room(room).unwrap().unwrap();
        assert_eq!(row.shared_with.as_ref(), Some(&library));
        assert!(held_list(&mut server).is_empty());
    }
}

#[test]
fn a_held_post_goes_in_as_a_member_of_either_network() {
    let (_fixture, mut server, garden, library) = porch();
    for network in [&garden, &library] {
        mark(&mut server, network, "external");
    }
    let held = |server: &mut Server| held_id(server.dispatch(post("porch", "wren")).unwrap());
    let approve = |server: &mut Server, id: &str, name: &str| {
        marked(
            server,
            serde_json::json!({"v":1,"op":"outbox_approve","id":id,"as":helper(name)}),
        )
    };
    for name in ["maple", "juniper"] {
        let id = held(&mut server);
        approve(&mut server, &id, name).unwrap();
        let last = messages(&server, "porch").pop().unwrap();
        assert_eq!(last.author.name, name);
    }
    let id = held(&mut server);
    let unbound = approve(&mut server, &id, "wren").unwrap_err();
    assert_ne!(unbound, READ_ONLY);
    mark(&mut server, &library, "internal");
    for name in ["maple", "juniper"] {
        let refused = approve(&mut server, &id, name).unwrap_err();
        assert_eq!(refused, READ_ONLY, "{name}");
    }
    mark(&mut server, &library, "external");
    approve(&mut server, &id, "juniper").unwrap();
}

#[test]
fn the_persons_alert_names_the_linked_network_and_the_link_is_checked_again() {
    let (_fixture, mut server, garden, library) = linked();
    let line = format!("Shared with: network {library} (library)");
    let asked = alerts(&mut server);
    for (op, room) in OPENS.into_iter().zip(["porch", "jury"]) {
        confirmed(&mut server, open(op, room, &garden, &library)).unwrap();
    }
    let mut write = post("porch", "ash");
    write["author"] = serde_json::json!({"kind":"human","name":"ash"});
    confirmed(&mut server, write).unwrap();
    {
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 3);
        for alert in asked.iter() {
            let said = &alert.message;
            assert!(said.lines().any(|said| said == line), "{said}");
        }
    }
    let shed = server.dispatch(open("create_room", "shed", &garden, &library));
    assert_eq!(shed.unwrap().confirming, Some(true));
    server
        .fleet_db()
        .unwrap()
        .set_network_scope(&library, Scope::External)
        .unwrap();
    let answers = server.settle_confirmations();
    assert_eq!(answers.len(), 1);
    assert!(answers[0].is_err(), "{answers:?}");
    assert_eq!(server.store.room("shed").unwrap(), None);
}

#[test]
fn a_deliberation_seats_members_of_both_and_its_result_says_which_is_whose() {
    let (_fixture, mut server, garden, library) = porch();
    let mut request = open("deliberation_convene", "jury", &garden, &library);
    request["author"] = helper("juniper");
    request["seats"] = serde_json::json!([helper("maple"), helper("juniper")]);
    let mut alone = request.clone();
    alone.as_object_mut().unwrap().remove("shared_with");
    alone["author"] = helper("maple");
    assert_eq!(server.dispatch(alone).unwrap_err(), ELSEWHERE);
    server.dispatch(request).unwrap();
    for name in ["maple", "juniper"] {
        let turn = serde_json::json!({
            "v":1,"op":"deliberation_turn","room":"jury","networks":true,"author":helper(name),
            "body":"Mine\n```deliberation\nposition: propose\ndraft: \"Plant oaks\"\n```"
        });
        server.dispatch(turn).unwrap();
    }
    let result = serde_json::json!({
        "v":1,"op":"deliberation_result","room":"jury","networks":true
    });
    let authors = server.dispatch(result).unwrap().result.unwrap().authors;
    let from: Vec<_> = authors
        .iter()
        .map(|author| (author.name.as_str(), &author.network))
        .collect();
    assert_eq!(from, [("maple", &garden), ("juniper", &library)]);
}

#[test]
fn nothing_a_seat_of_the_linked_network_does_counts_once_either_founder_unlinks() {
    for by_the_linked_one in [false, true] {
        let (_fixture, mut server, garden, library) = porch();
        let (by, with) = if by_the_linked_one {
            (&library, &garden)
        } else {
            (&garden, &library)
        };
        let mut convene = open("deliberation_convene", "jury", &garden, &library);
        convene["author"] = helper("maple");
        convene["seats"] = serde_json::json!([helper("maple"), helper("juniper")]);
        server.dispatch(convene).unwrap();
        let unlink = serde_json::json!({
            "v":1,"op":"network_link_unlink","network":by,"entry":entry(&server, with)
        });
        server.dispatch(unlink).unwrap();
        for (op, field, value) in [
            (
                "deliberation_turn",
                "body",
                "Mine\n```deliberation\nposition: propose\ndraft: \"Oaks\"\n```",
            ),
            ("post", "body", "Hello"),
            ("deliberation_time_box", "time_box", "15m"),
            ("deliberation_step", "room", "jury"),
        ] {
            let mut request = serde_json::json!({
                "v":1,"op":op,"room":"jury","networks":true,"author":helper("juniper")
            });
            request[field] = value.into();
            if op == "deliberation_turn" {
                let refused = server.dispatch(by_the_person(request.clone()));
                assert_eq!(refused.unwrap_err(), READ_ONLY);
            }
            let answer = server.dispatch(request);
            if op.ends_with("_box") || op.ends_with("_step") {
                assert_eq!(answer.unwrap_err(), READ_ONLY, "{op}");
            } else {
                let id = held_id(answer.unwrap());
                let refused = approve(&mut server, &id, None);
                assert_eq!(refused.unwrap_err(), READ_ONLY, "{op}");
            }
        }
        assert!(messages(&server, "jury").is_empty());
        let shed = written(&mut server, open("create_room", "shed", &garden, &library));
        assert_eq!(shed.unwrap_err(), NOTHING_LINKED);
    }
}

/// The id of a network is its founder's to choose, so another one can be linked under this one's.
#[test]
fn another_founders_network_under_a_known_id_shares_no_room() {
    use radio_link::fleet_db::FleetDb;
    let (_fixture, mut server, garden, library) = both();
    let home = Fixture::new();
    let founder = radio_link::SecretKey::generate();
    let mut theirs = FleetDb::open(&home.0.join("fleet.db")).unwrap();
    theirs
        .found_network(&founder, &library, "library", &home.0.join("recovery.key"))
        .unwrap();
    let (mut ours, own) = server.network_store_and_key(&garden).unwrap();
    let theirs_first = theirs.fleet().unwrap().unwrap();
    let signed = ours.link_network(&own, &theirs_first).unwrap();
    let agreed = theirs.link_network(&founder, &signed).unwrap();
    assert_eq!(ours.apply_linked_record(&agreed), Ok(true));
    assert!(ours.linked_networks().unwrap()[0].agreed);
    drop(ours);
    for op in OPENS {
        let answer = written(&mut server, open(op, "porch", &garden, &library));
        let other = "the link is not with that network as this computer knows it";
        assert_eq!(answer.unwrap_err(), other, "{op}");
    }
}

fn set_rate(server: &mut Server, network: &str, minute: u32, day: u32) {
    let request = serde_json::json!({
        "v":1,"op":"network_rate","network":network,"minute":minute,"day":day
    });
    server.dispatch(request).unwrap();
}

/// A computer of either network leaves out what is past its own network's.
#[test]
fn the_homes_own_writes_go_by_the_rates_of_both_networks() {
    let (_fixture, mut server, garden, library) = porch();
    let posted = |server: &mut Server| server.dispatch(post("porch", "maple"));
    set_rate(&mut server, &library, 1, 1);
    posted(&mut server).unwrap();
    let reached = radio_rooms::RATE_REACHED;
    assert_eq!(posted(&mut server).unwrap_err(), reached);
    set_rate(&mut server, &library, 20, 600);
    posted(&mut server).unwrap();
    set_rate(&mut server, &garden, 1, 1);
    assert_eq!(posted(&mut server).unwrap_err(), reached);
}

fn links(server: &Server) -> shared_links::SharedLinks {
    shared_links::SharedLinks::new(server.fleet_db_path.clone().unwrap())
}

#[test]
fn a_shared_room_takes_writes_over_the_link_of_the_network_each_is_in() {
    use radio_link::{
        room::{Incoming, IncomingStatus, RoomHome},
        wire::{BAD_POST, NO_ROOM, ROOM_STORE, RoomStatusEdit},
    };
    let (fixture, mut server, garden, library) = porch();
    let cedar = accepted(&mut server, &garden, "cedar");
    let birch = accepted(&mut server, &library, "birch");
    show_card(&mut server, &library, &garden, &birch);
    let larch = accepted(&mut server, &library, "larch");
    for computer in [&cedar, &birch] {
        invite(&mut server, "porch", computer).unwrap();
    }
    // A post and a status line of `kind`'s by `from` over `network`'s link, each with an id of its own.
    let sent = std::cell::Cell::new(0);
    let writes = |server: &Server, network: &str, from: &str, kind: &str| {
        let (wake, woken) = std::sync::mpsc::sync_channel(4);
        let home = room_home::NetworkHome::open(
            room_home::LinkStore::new(&fixture.db(), None),
            "test-host".into(),
            network.into(),
            key(server, network),
            wake,
            members(server, network),
            links(server),
        );
        sent.set(sent.get() + 1);
        let mut post = member_room_post();
        post.room = "porch".into();
        post.author_kind = kind.into();
        post.id = format!("{:032x}", sent.get());
        let edit = RoomStatusEdit {
            room: "porch".into(),
            id: post.id.clone(),
            author_kind: kind.into(),
            author: "wren".into(),
            key: format!("work-{}", sent.get()),
            line: Some("Digging".into()),
            expires: None,
            sent: post.sent,
            at: post.at,
        };
        let from = from.parse().unwrap();
        let posted = home.post(&Incoming {
            from,
            from_name: "elsewhere",
            network,
            post: &post,
        });
        let set = home.status(&IncomingStatus {
            from,
            from_name: "elsewhere",
            network,
            edit: &edit,
        });
        let woken = woken.try_iter().count();
        match (posted, set) {
            (Ok(_), Ok(Some(_))) => {
                assert_eq!(woken, 2);
                Ok(())
            }
            (Err(posted), Err(set)) => {
                assert_eq!((posted, woken), (set, 0));
                Err(posted)
            }
            other => panic!("{other:?}"),
        }
    };
    let held = |server: &Server| {
        let lines = server.store.status("porch", now().unwrap()).unwrap();
        (messages(server, "porch").len(), lines.len())
    };
    assert_eq!(writes(&server, &garden, &cedar, "helper"), Ok(()));
    assert_eq!(writes(&server, &library, &birch, "helper"), Ok(()));
    assert_eq!(held(&server), (4, 2));
    for (network, from, kind, why) in [
        (&library, &cedar, "helper", NO_ROOM),
        (&garden, &birch, "helper", NO_ROOM),
        (&library, &larch, "helper", NO_ROOM),
        (&library, &birch, "human", BAD_POST),
    ] {
        assert_eq!(writes(&server, network, from, kind), Err(why));
    }
    // The home's own marks decide, at each one.
    mark(&mut server, &library, "external");
    for (network, from) in [(&garden, &cedar), (&library, &birch)] {
        assert_eq!(writes(&server, network, from, "helper"), Err(NO_ROOM));
    }
    mark(&mut server, &library, "internal");
    assert_eq!(writes(&server, &library, &birch, "helper"), Ok(()));
    // A mute stops one of the linked network's as it stops one of the room's own.
    for (network, from) in [(&garden, &cedar), (&library, &birch)] {
        let mute = serde_json::json!({"kind":"mute","room":"porch","computer":from}).to_string();
        assert_eq!(moderate(&mut server, MODERATIONS[0], &garden, &mute), Ok(1));
        let answer = writes(&server, network, from, "helper");
        assert_eq!(answer, Err(BAD_POST));
        assert_eq!(moderate(&mut server, MODERATIONS[1], &garden, &mute), Ok(0));
    }
    // Whichever of the two networks has the lower rate, it holds for the members of both.
    set_rate(&mut server, &garden, 1, 1);
    for (network, from) in [(&garden, &cedar), (&library, &birch)] {
        assert_eq!(writes(&server, network, from, "helper"), Err(ROOM_STORE));
    }
    set_rate(&mut server, &garden, 20, 600);
    let (mut store, founder) = server.network_store_and_key(&library).unwrap();
    store.remove(&founder, &birch, now().unwrap()).unwrap();
    assert_eq!(
        writes(&server, &library, &birch, "helper"),
        Err(NO_ROOM),
        "removed there"
    );
    assert_eq!(writes(&server, &garden, &cedar, "helper"), Ok(()));
    assert_eq!(held(&server), (8, 4));
}

/// Over a real link: the home founded the orchard, whose room it is, and is a plain member of the
/// network the room is shared with, whose founder is the one it goes to and who writes there.
#[test]
fn a_shared_room_goes_both_ways_and_stays_as_it_was_once_the_link_ends_there() {
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let network = fixture.network.clone();
    let orchard = linked_over_the_link(&mut fixture);
    let porch = open("create_room", "porch", &orchard, &network);
    written(&mut fixture.member, porch).unwrap();
    let named = admitted(&mut fixture.member, &orchard, "hazel");
    let hazel = named.public().to_string();
    name_ops_tests::put_name(&fixture.member, &orchard, &named, "Hazel");
    let vouch = serde_json::json!({
        "v":1,"op":"network_vouch","network":orchard,"computer":hazel,"name":"Hazel"
    });
    fixture.member.dispatch(vouch).unwrap();
    let wren = fixture.founder_key.public().to_string();
    for computer in [&hazel, &wren] {
        invite(&mut fixture.member, "porch", computer).unwrap();
    }
    fixture
        .member
        .dispatch(serde_json::json!({
            "v":1,"op":"register","app":"lantern","app_version":"1.0","members":[
                {"kind":"helper","name":"maple","network":orchard}
            ]
        }))
        .unwrap();
    fixture.member.dispatch(post("porch", "maple")).unwrap();

    let copy = |fixture: &RecordPushFixture| fixture.founder.store.tail("porch", 10).unwrap();
    fixture.wait_for(|| copy(&fixture).len() == 1);
    let row = fixture.founder.store.room("porch").unwrap().unwrap();
    assert_eq!(row.network, network, "the one it came through");
    assert_eq!(row.shared_with.as_ref(), Some(&orchard));
    assert_eq!(copy(&fixture)[0].body, "Hello");
    assert!(shown(&fixture.founder, &orchard, &network, &hazel).0);
    // What that one is called there came ahead of the room, and who says so. This computer is in both
    // networks, so it shows what its own store of the other one says: only what was kept is looked at.
    let store = fixture.founder.network_store(&network).unwrap();
    let links = store.linked_networks().unwrap();
    let link = links
        .iter()
        .find(|link| (link.record.as_ref()).is_some_and(|record| record.body.id == orchard))
        .unwrap();
    let kept = store.linked_participants(&link.entry, &[hazel], now().unwrap());
    let kept = kept.unwrap().remove(0);
    assert_eq!(kept.name.as_deref(), Some("Hazel"));
    assert_eq!(kept.vouched_by, Some(key(&fixture.member, &orchard)));
    let secret = |server: &Server, network: &str| server.store.held_secret(network, "porch");
    // Drawn when it is first sent, after the room.
    fixture.wait_for(|| secret(&fixture.member, &orchard).unwrap().is_some());
    let own = secret(&fixture.member, &orchard).unwrap().unwrap();
    let linked = radio_link::moderation::linked_secret(&own, &network);
    fixture.wait_for(|| secret(&fixture.founder, &network).unwrap().as_ref() == Some(&linked));

    // What a member bound to that network writes there goes to the home unheld, and comes back.
    let app = |network: &str| {
        serde_json::json!({
            "v":1,"op":"register","app":"kettle","app_version":"1.0","members":[
                {"kind":"helper","name":"juniper","network":network},
                {"kind":"helper","name":"wren"}
            ]
        })
    };
    fixture.founder.dispatch(app(&network)).unwrap();
    let answer = fixture.founder.dispatch(post("porch", "juniper")).unwrap();
    assert_eq!((answer.queued, answer.held), (Some(true), None));
    let status = |line: &str| {
        serde_json::json!({
            "v":1,"op":"status_set","room":"porch","networks":true,"key":"work","line":line,
            "author":helper("juniper")
        })
    };
    fixture.founder.dispatch(status("Digging")).unwrap();
    let mut write = post("porch", "birch");
    write["author"] = serde_json::json!({"kind":"human","name":"birch"});
    written(&mut fixture.founder, write.clone()).unwrap();
    let waiting = |fixture: &RecordPushFixture| fixture.founder.store.outbox("porch").unwrap();
    fixture.wait_for(|| copy(&fixture).len() == 4 && waiting(&fixture).is_empty());
    let there = fixture.member.store.tail("porch", 10).unwrap();
    let authors = fixture.member.store.author_keys("porch", &there).unwrap();
    let by_wren = authors.values().filter(|author| **author == wren).count();
    assert_eq!((there.len(), by_wren), (4, 3));
    let line = |server: &Server| server.store.status("porch", now().unwrap()).unwrap();
    assert_eq!(line(&fixture.member)[0].line, "Digging");
    fixture.wait_for(|| line(&fixture.founder).len() == 1);

    // Neither the founder of the network it came through nor a record of theirs hides anything in it.
    for named in [&network, &orchard] {
        let answer = moderate(&mut fixture.founder, MODERATIONS[0], named, HIDE);
        assert_eq!(answer.unwrap_err(), NOT_ITS_NETWORK);
    }
    let (mut theirs, key) = fixture.founder.network_store_and_key(&network).unwrap();
    let store = &fixture.founder.store;
    let first = store.numbered(&network, &wren, "porch", 1);
    let first = first.unwrap().unwrap();
    let other = Some(orchard.as_str());
    let named = mutes::ModeratedRoom::new(&network, &first.home, "porch", linked, other);
    let act = radio_link::moderation::Act::Hide {
        message: hides::message_hash(&named, "porch", 1, &first),
        room: named.name,
        seq: 1,
    };
    theirs.moderate(&key, act).unwrap();
    let first = first_message(&mut fixture.founder);
    assert_eq!(
        (&first["body"], first.get("hidden")),
        (&"Hello".into(), None)
    );

    // This one's own mark ends it here, whatever the home's says. What waits then is held, but for what
    // the person wrote.
    fixture.stop_founder_link();
    fixture.founder.dispatch(post("porch", "juniper")).unwrap();
    written(&mut fixture.founder, write.clone()).unwrap();
    // The mark itself holds nothing of a member bound to the network it marks; the worker does.
    mark(&mut fixture.founder, &network, "external");
    assert!(held_list(&mut fixture.founder).is_empty());
    fixture.start_founder_link();
    fixture.wait_for(|| waiting(&fixture).len() == 1);
    for write in [
        post("porch", "juniper"),
        status("Resting"),
        post("porch", "wren"),
    ] {
        held_id(fixture.founder.dispatch(write).unwrap());
    }
    for write in [write, clear("porch", "juniper")] {
        let refused = written(&mut fixture.founder, write);
        assert_eq!(refused.unwrap_err(), READ_ONLY);
    }
    // Nor does the person let one go that was held.
    let held = held_list(&mut fixture.founder);
    assert_eq!(held.len(), 4);
    let refused = approve(&mut fixture.founder, held[0]["id"].as_str().unwrap(), None);
    assert_eq!(refused.unwrap_err(), READ_ONLY);
    assert_eq!(held_list(&mut fixture.founder), held);
    fixture.member.dispatch(post("porch", "maple")).unwrap();
    let shed = room_network_open("create_room", "shed", &network);
    written(&mut fixture.member, shed).unwrap();
    invite(&mut fixture.member, "shed", &wren).unwrap();
    let arrived = |fixture: &RecordPushFixture| fixture.founder.store.room("shed").unwrap();
    fixture.wait_for(|| arrived(&fixture).is_some());
    assert_eq!(copy(&fixture).len(), 4);
    let left = waiting(&fixture);
    assert_eq!(left.len(), 1);
    assert_eq!((left[0].seq, left[0].failed_at), (None, None));
    assert!(left[0].author.is_human());
    let at_home = |fixture: &RecordPushFixture| fixture.member.store.tail("porch", 10).unwrap();
    assert_eq!(at_home(&fixture).len(), 5);

    // Marked as one kind again, it goes, and what was held as the person lets it.
    mark(&mut fixture.founder, &network, "internal");
    fixture.wait_for(|| waiting(&fixture).iter().all(|row| row.seq == Some(6)));
    assert_eq!(at_home(&fixture).len(), 6);
    let first = held[0]["id"].as_str().unwrap();
    approve(&mut fixture.founder, first, Some("juniper")).unwrap();
    fixture.wait_for(|| at_home(&fixture).len() == 7);
    assert_eq!(held_list(&mut fixture.founder).len(), 3);

    // It stops counting while the person is asked: neither goes.
    let _asked = alerts(&mut fixture.founder);
    let approval = serde_json::json!({"v":1,"op":"outbox_approve","id":held[1]["id"]});
    for request in [approval, by_the_person(clear("porch", "birch"))] {
        let answer = fixture.founder.dispatch(request).unwrap();
        assert_eq!(answer.confirming, Some(true));
    }
    set_scope(&mut fixture.founder, &network, Scope::External);
    for answer in fixture.founder.settle_confirmations() {
        assert_eq!(answer.unwrap_err(), READ_ONLY);
    }
    assert_eq!(held_list(&mut fixture.founder).len(), 3);
    assert!(waiting(&fixture).iter().all(|row| row.seq.is_some()));
}

/// Asks for `act`, or for its undo, and answers how many records of it stand.
fn moderate(server: &mut Server, op: &str, network: &str, act: &str) -> Result<u64, String> {
    let act: serde_json::Value = serde_json::from_str(act).unwrap();
    let request = serde_json::json!({"v":1,"op":op,"network":network,"act":act});
    Ok(server.dispatch(request)?.moderation.unwrap().standing)
}

/// What a read of `porch` answers for message 1.
fn first_message(server: &mut Server) -> serde_json::Value {
    let read = serde_json::json!({"v":1,"op":"read","room":"porch","since":0,"networks":true});
    serde_json::to_value(server.dispatch(read).unwrap()).unwrap()["messages"][0].clone()
}

const HIDE: &str = r#"{"kind":"hide","room":"porch","seq":1}"#;
const MODERATIONS: [&str; 2] = ["network_moderate", "network_moderate_undo"];

/// Its records go to every member of its own network, so none has the key of a member of the linked one.
#[test]
fn a_shared_room_is_moderated_on_the_network_it_belongs_to() {
    use radio_link::moderation::{Act, SharedMessage, linked_secret, linked_subject, room_name};
    let (_fixture, mut server, garden, library) = porch();
    let cedar = accepted(&mut server, &garden, "cedar");
    let birch_key = admitted(&mut server, &library, "birch");
    let birch = birch_key.public().to_string();
    show_card(&mut server, &library, &garden, &birch);
    for computer in [&cedar, &birch] {
        invite(&mut server, "porch", computer).unwrap();
    }
    server.dispatch(post("porch", "maple")).unwrap();
    let mute = |computer: &str| {
        serde_json::json!({"kind":"mute","room":"porch","computer":computer}).to_string()
    };
    for op in MODERATIONS {
        for act in [HIDE, &mute(&birch), &mute(&cedar)] {
            let answer = moderate(&mut server, op, &library, act);
            assert_eq!(answer.unwrap_err(), NOT_ITS_NETWORK, "{op} {act}");
        }
    }
    // One of the linked network's who isn't in the room is as unknown here as a made-up key.
    let aspen = accepted(&mut server, &library, "aspen");
    let answer = moderate(&mut server, MODERATIONS[0], &garden, &mute(&aspen));
    assert_eq!(answer.unwrap_err(), NOBODY_THERE);
    let answer = moderate(&mut server, MODERATIONS[1], &garden, &mute(&aspen));
    assert_eq!(answer.unwrap_err(), "nothing to undo");
    let own = server.network_store_and_key(&garden).unwrap().1.public();
    let answer = moderate(
        &mut server,
        MODERATIONS[0],
        &garden,
        &mute(&own.to_string()),
    );
    assert_eq!(answer.unwrap_err(), "the founder can't be moderated");
    let records = |server: &Server, network: &str| {
        let (db, _) = server.network_store_and_key(network).unwrap();
        db.moderation().unwrap()
    };
    assert_eq!(records(&server, &garden), []);

    assert_eq!(moderate(&mut server, MODERATIONS[0], &garden, HIDE), Ok(1));
    assert_eq!(first_message(&mut server)["hidden"], true);
    let (own, store) = (own.to_string(), &server.store);
    let secret = store.room_secret(&garden, "porch").unwrap().unwrap();
    let held = store.numbered(&garden, &own, "porch", 1).unwrap().unwrap();
    assert_eq!(held.author, own);
    // Its members know the home by two keys, so what it wrote is hashed with neither.
    let name = room_name(&secret, &garden, &own, "porch");
    let message = SharedMessage {
        secret: &linked_secret(&secret, &library),
        home: &name,
        room: "porch",
        seq: 1,
        author: &name,
        kind: held.kind,
        sent_at: held.sent_at,
        body: &held.body,
    }
    .hash();
    let seq = 1;
    let hidden = Act::Hide {
        room: name,
        seq,
        message,
    };
    assert_eq!(records(&server, &garden)[0].body.act, hidden);
    assert_eq!(moderate(&mut server, MODERATIONS[1], &garden, HIDE), Ok(0));
    assert_eq!(first_message(&mut server).get("hidden"), None);

    for (op, standing) in MODERATIONS.into_iter().zip([1, 0]) {
        let answer = moderate(&mut server, op, &garden, &mute(&birch));
        assert_eq!(answer, Ok(standing), "{op}");
    }
    let room = room_name(&secret, &garden, &own, "porch");
    let muted = Act::MuteLinked {
        subject: linked_subject(&linked_secret(&secret, &library), &room, &birch),
        room,
        after: 1,
    };
    let kept = records(&server, &garden);
    assert_eq!(kept[kept.len() - 2].body.act, muted);
    assert!(!serde_json::to_string(&kept).unwrap().contains(&birch));

    // Let into the room's own network too, birch is muted by key from then on, and both are undone.
    assert_eq!(
        moderate(&mut server, MODERATIONS[0], &garden, &mute(&birch)),
        Ok(1)
    );
    joins(&mut server, &garden, "birch", &birch_key);
    for (op, standing) in MODERATIONS.into_iter().zip([2, 0]) {
        let answer = moderate(&mut server, op, &garden, &mute(&birch));
        assert_eq!(answer, Ok(standing), "{op}");
    }
    for (op, standing) in MODERATIONS.into_iter().zip([1, 0]) {
        let answer = moderate(&mut server, op, &garden, &mute(&cedar));
        assert_eq!(answer, Ok(standing), "{op}");
    }
    assert_eq!(records(&server, &library), []);
}

#[test]
fn a_quote_into_a_shared_room_says_who_else_may_read_it() {
    let (_fixture, mut server, garden, library) = linked();
    let orchard = founded(&mut server, "orchard", "external");
    written(&mut server, open("create_room", "porch", &garden, &library)).unwrap();
    let grove = room_network_open("create_room", "grove", &orchard);
    written(&mut server, grove).unwrap();
    let person = serde_json::json!({"kind":"human","name":"ash"});
    let mut write = post("grove", "ash");
    write["author"] = person.clone();
    written(&mut server, write).unwrap();
    let asked = alerts(&mut server);
    let quote = serde_json::json!({
        "v":1,"op":"quote_post","from":"grove","room":"porch","network":garden,"author":person
    });
    confirmed(&mut server, quote).unwrap();
    let alert = asked.lock().unwrap().pop().unwrap().message;
    let line = format!("Shared with: network {library} (library)");
    assert!(alert.lines().any(|said| said == line), "{alert}");
}
