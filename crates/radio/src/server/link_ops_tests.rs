//! Links between networks over the socket: who may ask and agree, by which marks, what a list says,
//! and what the background round does between two networks this computer is in.
use super::*;
use radio_client::{NetworkLink, NetworkLinkAsk};
use radio_link::{
    fleet_db::{FleetDb, Scope, network_store_path},
    link_ask::LinkAsk,
};

const OTHER_SCOPE: &str = "an internal and an external network never link";
const NO_MARK: &str = "this computer isn't in that network, so it has no mark for it";
const SHARED: &str = "a shared computer never links networks";
const NOT_ASKED: &str = "that network didn't ask to link";
const NOT_LINKED: &str = "the network isn't linked with that one, and hasn't asked it";
const FOUNDER_ONLY: &str = "only the network's founder links it with another";

type Answered = Result<(Vec<NetworkLink>, Vec<NetworkLinkAsk>), String>;

fn send(server: &mut Server, mut request: serde_json::Value) -> Answered {
    request["v"] = 1.into();
    let answer = server.dispatch(request)?;
    assert!(answer.ok);
    Ok((
        answer.network_links.unwrap(),
        answer.network_link_asks.unwrap(),
    ))
}

fn request(server: &mut Server, network: &str, other: &str) -> Answered {
    send(
        server,
        serde_json::json!({"op":"network_link_request","network":network,"other":other}),
    )
}

/// `op` is `accept` or `decline`.
fn answer(server: &mut Server, op: &str, network: &str, computer: &str, entry: &str) -> Answered {
    send(
        server,
        serde_json::json!({
            "op":format!("network_link_{op}"),"network":network,"computer":computer,"entry":entry
        }),
    )
}

fn unlink(server: &mut Server, network: &str, entry: &str) -> Answered {
    send(
        server,
        serde_json::json!({"op":"network_link_unlink","network":network,"entry":entry}),
    )
}

fn list(server: &mut Server, network: &str) -> (Vec<NetworkLink>, Vec<NetworkLinkAsk>) {
    send(
        server,
        serde_json::json!({"op":"network_link_list","network":network}),
    )
    .unwrap()
}

/// The one link of a network, with what a list says of whether it counts.
#[track_caller]
fn one(server: &mut Server, network: &str) -> (bool, bool, Option<String>) {
    let (links, _) = list(server, network);
    assert_eq!(links.len(), 1, "{links:?}");
    let link = links.into_iter().next().unwrap();
    (link.agreed, link.counts, link.why_not)
}

/// Whether the copy that a network's own store keeps of the other's record names it.
fn told(server: &Server, network: &str) -> bool {
    let links = server.network_store(network).unwrap().linked_networks();
    links.unwrap()[0].agreed
}

fn founded(server: &mut Server, name: &str, scope: &str) -> String {
    server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":name,"scope":scope}))
        .unwrap()
        .network
        .unwrap()
        .id
}

fn entry(server: &Server, network: &str) -> String {
    let record = server.network_store(network).unwrap().fleet().unwrap();
    record.unwrap().body.link_entry()
}

fn key(server: &Server, network: &str) -> String {
    let (_, key) = server.network_store_and_key(network).unwrap();
    key.public().to_string()
}

fn mark(server: &mut Server, network: &str, scope: &str) {
    marked(
        server,
        serde_json::json!({"v":1,"op":"network_scope_set","network":network,"scope":scope}),
    )
    .unwrap();
}

/// As if a round ran already, so an op starts none and a test runs each one itself.
fn quiet(server: &Server) {
    server.network_links_for_test().linking = Some(false);
}

/// One round by itself, with no other asked for meanwhile.
fn round(server: &mut Server) {
    quiet(server);
    server.network_sync().unwrap().link_round().unwrap();
}

/// A computer that founded two networks, `garden` and `library`, and marks both internal.
fn both() -> (Fixture, Server, String, String) {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let garden = founded(&mut server, "garden", "internal");
    let library = founded(&mut server, "library", "internal");
    quiet(&server);
    (fixture, server, garden, library)
}

/// Garden and library, linked on both sides.
fn linked() -> (Fixture, Server, String, String) {
    let (fixture, mut server, garden, library) = both();
    request(&mut server, &garden, &library).unwrap();
    round(&mut server);
    let asker = key(&server, &library);
    let asks = entry(&server, &garden);
    answer(&mut server, "accept", &library, &asker, &asks).unwrap();
    round(&mut server);
    (fixture, server, garden, library)
}

/// Another network, called `orchard` with the id `id`, and its ask to link with the one `store` is
/// of, from the member `from` there.
fn stranger_ask(store: &FleetDb, from: &radio_link::EndpointId, id: &str) -> LinkAsk {
    let home = Fixture::new();
    let founder = radio_link::SecretKey::generate();
    let mut db = FleetDb::open(&home.0.join("fleet.db")).unwrap();
    db.found_network(&founder, id, "orchard", &home.0.join("recovery.key"))
        .unwrap();
    let theirs = store.fleet().unwrap().unwrap();
    db.ask_to_link(&founder, from, &theirs).unwrap()
}

/// A member `cedar` of `network` that founded another one and asks to link the two.
fn stranger(server: &mut Server, network: &str, id: &str) -> (String, LinkAsk) {
    let cedar = network_waiter(server, network, "cedar").public();
    let computer = cedar.to_string();
    server
        .dispatch(serde_json::json!({
            "v":1,"op":"network_computer_accept","network":network,"computer":computer
        }))
        .unwrap();
    let mut store = server.network_store(network).unwrap();
    let ask = stranger_ask(&store, &cedar, id);
    assert_eq!(store.take_link_ask(&ask, &cedar), Ok(true));
    (computer, ask)
}

#[test]
fn an_ask_that_is_agreed_to_links_the_two_networks_on_both_sides() {
    let (_fixture, mut server, garden, library) = both();
    let (asking, asked) = (entry(&server, &garden), entry(&server, &library));
    let asker = key(&server, &library);
    let (links, asks) = request(&mut server, &garden, &library).unwrap();
    assert_eq!(links, []);
    let mut own = NetworkLinkAsk {
        own: true,
        network: library.clone(),
        name: Some("library".into()),
        founder: Some(key(&server, &library)),
        computer: asker.clone(),
        entry: asking.clone(),
        to: asked.clone(),
        delivered: None,
        why_not: None,
    };
    assert_eq!(asks, std::slice::from_ref(&own));
    assert_eq!(list(&mut server, &library), (vec![], vec![]));

    round(&mut server);
    own.delivered = Some(true);
    assert_eq!(list(&mut server, &garden).1, [own]);
    let waits = NetworkLinkAsk {
        own: false,
        network: garden.clone(),
        name: Some("garden".into()),
        founder: Some(key(&server, &garden)),
        computer: asker.clone(),
        entry: asking.clone(),
        to: asked.clone(),
        delivered: None,
        why_not: None,
    };
    assert_eq!(list(&mut server, &library).1, [waits]);

    let (links, asks) = answer(&mut server, "accept", &library, &asker, &asking).unwrap();
    assert_eq!(asks, []);
    let mut link = NetworkLink {
        entry: asking,
        network: Some(garden.clone()),
        name: Some("garden".into()),
        founder: Some(key(&server, &garden)),
        agreed: false,
        counts: false,
        why_not: Some("not_agreed".into()),
    };
    assert_eq!(links, std::slice::from_ref(&link));
    let unsigned = list(&mut server, &garden).0;
    assert_eq!(unsigned, [], "the asker has not signed yet");

    round(&mut server);
    link.agreed = true;
    link.counts = true;
    link.why_not = None;
    assert_eq!(list(&mut server, &library), (vec![link], vec![]));
    let (links, asks) = list(&mut server, &garden);
    assert_eq!(asks, []);
    assert_eq!(links[0].entry, asked);
    assert_eq!(links[0].network, Some(library.clone()));
    assert_eq!(one(&mut server, &garden), (true, true, None));

    let again = request(&mut server, &garden, &library);
    assert_eq!(again, Err("those networks are linked already".into()));
}

#[test]
fn a_mixed_pair_is_refused_when_asking_and_when_agreeing() {
    let (_fixture, mut server, garden, library) = both();
    mark(&mut server, &library, "external");
    let refused = Err(OTHER_SCOPE.to_owned());
    assert_eq!(request(&mut server, &garden, &library), refused);
    assert_eq!(request(&mut server, &library, &garden), refused);
    assert_eq!(list(&mut server, &garden), (vec![], vec![]));

    mark(&mut server, &garden, "external");
    request(&mut server, &garden, &library).unwrap();
    round(&mut server);
    mark(&mut server, &garden, "internal");
    let (asker, asks) = (key(&server, &library), entry(&server, &garden));
    let why = |asks: Vec<NetworkLinkAsk>| asks[0].why_not.clone();
    let other_scope = Some("other_scope".to_owned());
    assert_eq!(why(list(&mut server, &library).1), other_scope);
    assert_eq!(why(list(&mut server, &garden).1), other_scope);
    let accepted = answer(&mut server, "accept", &library, &asker, &asks);
    assert_eq!(accepted, refused);
    assert_eq!(list(&mut server, &library).0, []);

    mark(&mut server, &garden, "external");
    answer(&mut server, "accept", &library, &asker, &asks).unwrap();
}

#[test]
fn a_founder_who_marked_the_two_apart_since_asking_signs_nothing() {
    let (_fixture, mut server, garden, library) = both();
    request(&mut server, &garden, &library).unwrap();
    round(&mut server);
    let (asker, asks) = (key(&server, &library), entry(&server, &garden));
    answer(&mut server, "accept", &library, &asker, &asks).unwrap();
    mark(&mut server, &library, "external");
    round(&mut server);
    let (links, asks) = list(&mut server, &garden);
    assert_eq!(links, []);
    assert_eq!(asks.len(), 1, "the ask stays open");

    mark(&mut server, &library, "internal");
    round(&mut server);
    assert_eq!(one(&mut server, &garden), (true, true, None));
}

#[test]
fn every_mark_is_checked_again_when_the_links_are_listed() {
    let (_fixture, mut server, garden, library) = linked();
    for network in [&garden, &library] {
        assert_eq!(one(&mut server, network), (true, true, None));
    }
    mark(&mut server, &garden, "external");
    for network in [&garden, &library] {
        let apart = (true, false, Some("other_scope".into()));
        assert_eq!(one(&mut server, network), apart);
    }
    mark(&mut server, &library, "external");
    assert_eq!(one(&mut server, &garden), (true, true, None));

    server
        .dispatch(serde_json::json!({"v":1,"op":"network_leave","network":library}))
        .unwrap();
    let left = (true, false, Some("no_mark".into()));
    assert_eq!(one(&mut server, &garden), left);
    let refused = Err("that network was left".to_owned());
    assert_eq!(request(&mut server, &garden, &library), refused);
    assert_eq!(unlink(&mut server, &library, "ab"), refused);
}

#[test]
fn a_network_this_computer_is_not_in_has_no_mark() {
    let (_fixture, mut server, garden, _) = both();
    let id = radio_link::fleet::new_network_id().unwrap();
    let (cedar, ask) = stranger(&mut server, &garden, &id);
    let theirs = ask.body.record.body.link_entry();
    let (_, asks) = list(&mut server, &garden);
    assert_eq!(asks[0].name.as_deref(), Some("orchard"));
    assert_eq!(asks[0].why_not.as_deref(), Some("no_mark"));
    let accepted = answer(&mut server, "accept", &garden, &cedar, &theirs);
    assert_eq!(accepted, Err(NO_MARK.into()));
    assert_eq!(list(&mut server, &garden).0, []);
}

#[test]
fn another_founders_record_under_a_known_id_borrows_no_mark() {
    let (_fixture, mut server, garden, library) = both();
    let (cedar, ask) = stranger(&mut server, &garden, &library);
    let theirs = ask.body.record.body.link_entry();
    assert_ne!(theirs, entry(&server, &library));
    let (_, asks) = list(&mut server, &garden);
    assert_eq!(asks[0].network, library);
    assert_eq!(asks[0].why_not.as_deref(), Some("no_mark"));
    let accepted = answer(&mut server, "accept", &garden, &cedar, &theirs);
    assert_eq!(accepted, Err(NO_MARK.into()));
}

/// The id of an ask's network is the asker's to choose, and the personal one has no store like the
/// others': one member's ask must not keep the founder from the answers about the rest.
#[test]
fn an_ask_under_the_personal_networks_id_waits_like_any_other() {
    let (_fixture, mut server, garden, library) = linked();
    let home = founded(&mut server, "home", "personal");
    let (cedar, ask) = stranger(&mut server, &garden, &home);
    let theirs = ask.body.record.body.link_entry();
    let (links, asks) = list(&mut server, &garden);
    assert_eq!(links[0].network, Some(library));
    assert!(links[0].counts);
    assert_eq!(asks[0].network, home);
    assert_eq!(asks[0].why_not.as_deref(), Some("no_mark"));
    let accepted = answer(&mut server, "accept", &garden, &cedar, &theirs);
    assert_eq!(accepted, Err(NO_MARK.into()));
    let (links, asks) = answer(&mut server, "decline", &garden, &cedar, &theirs).unwrap();
    assert_eq!((links.len(), asks.len()), (1, 0));
}

/// The founder can still see and end the link, and the asks beside it.
#[test]
fn a_network_whose_store_cannot_be_read_links_nothing_and_hides_nothing() {
    let (_fixture, mut server, garden, library) = linked();
    let meadow = founded(&mut server, "meadow", "internal");
    quiet(&server);
    request(&mut server, &garden, &meadow).unwrap();
    let asked = entry(&server, &library);
    let index = server.index_file().unwrap();
    for network in [&library, &meadow] {
        let store = network_store_path(&index, network).unwrap();
        fs::rename(&store, store.with_extension("away")).unwrap();
    }
    let unread = (true, false, Some("no_mark".into()));
    assert_eq!(one(&mut server, &garden), unread);
    let (_, asks) = list(&mut server, &garden);
    assert_eq!(asks[0].network, meadow);
    assert_eq!(asks[0].name, None);
    assert_eq!(asks[0].why_not.as_deref(), Some("no_mark"));
    let (links, asks) = unlink(&mut server, &garden, &asked).unwrap();
    assert_eq!((links.len(), asks.len()), (0, 1));
}

#[test]
fn a_shared_computer_links_nothing_and_carries_nothing() {
    let (_fixture, mut server, garden, library) = both();
    request(&mut server, &garden, &library).unwrap();
    round(&mut server);
    let (asker, asks) = (key(&server, &library), entry(&server, &garden));
    let share = |server: &mut Server, shared| {
        let mut index = server.fleet_db().unwrap();
        index.set_shared_computer(shared).unwrap();
    };
    share(&mut server, true);
    let refused = Err(SHARED.to_owned());
    assert_eq!(request(&mut server, &library, &garden), refused);
    let accepted = answer(&mut server, "accept", &library, &asker, &asks);
    assert_eq!(accepted, refused);
    let (_, waiting) = list(&mut server, &library);
    assert_eq!(waiting[0].why_not.as_deref(), Some("shared"));

    // Agreed to all the same: the asking side signs nothing here, and is shown nothing.
    let (mut db, own) = server.network_store_and_key(&library).unwrap();
    db.agree_to_link(&own, &asker, &asks).unwrap();
    round(&mut server);
    assert_eq!(list(&mut server, &garden).0, []);
    share(&mut server, false);
    round(&mut server);
    assert_eq!(one(&mut server, &garden), (true, true, None));

    share(&mut server, true);
    let shared = (true, false, Some("shared".into()));
    assert_eq!(one(&mut server, &garden), shared);
    unlink(&mut server, &library, &asks).unwrap();
    assert_eq!(list(&mut server, &library).0, []);
    round(&mut server);
    let shared = (false, false, Some("shared".into()));
    assert_eq!(one(&mut server, &garden), shared);
    assert!(told(&server, &garden), "nothing was passed on");
}

/// The ask is closed here all the same; the other founder's network hears nothing from this one.
#[test]
fn a_shared_computer_that_takes_an_ask_back_does_not_tell_the_other_network() {
    let (_fixture, mut server, garden, library) = both();
    request(&mut server, &garden, &library).unwrap();
    round(&mut server);
    let asked = entry(&server, &library);
    let mut index = server.fleet_db().unwrap();
    index.set_shared_computer(true).unwrap();
    drop(index);
    let taken_back = unlink(&mut server, &garden, &asked);
    assert_eq!(taken_back, Ok((vec![], vec![])));
    assert_eq!(list(&mut server, &library).1.len(), 1);
}

#[test]
fn only_networks_other_than_personal_link_and_never_one_with_itself() {
    let (_fixture, mut server, garden, _) = both();
    let home = founded(&mut server, "home", "personal");
    let personal = Err("the personal network can't be linked yet".to_owned());
    assert_eq!(request(&mut server, &home, &garden), personal);
    assert_eq!(request(&mut server, &garden, &home), personal);
    let unknown = Err("no such network".to_owned());
    let nowhere = "ab".repeat(32);
    assert_eq!(request(&mut server, &nowhere, &garden), unknown);
    assert_eq!(request(&mut server, &garden, &nowhere), unknown);
    let itself = request(&mut server, &garden, &garden);
    assert_eq!(itself, Err("a network can't be linked with itself".into()));
}

/// A computer that founded `orchard` and is a member, not the founder, of another network.
fn member_and_founder() -> (NetworkJoinFixture, Fixture, Server, String, String) {
    let source = NetworkJoinFixture::new();
    let home = Fixture::new();
    let mut server = source.joiner(&home);
    assert_eq!(source.ask(&mut server).unwrap().waiting, Some(true));
    source.accept();
    let joined = source.ask(&mut server).unwrap().network.unwrap().id;
    let orchard = founded(&mut server, "orchard", "internal");
    wait_for_record_push(|| server.network_links_for_test().linking.is_none());
    quiet(&server);
    (source, home, server, joined, orchard)
}

#[test]
fn only_a_founder_links_its_network() {
    let (_source, _home, mut member, joined, orchard) = member_and_founder();
    let refused = Err(FOUNDER_ONLY.to_owned());
    assert_eq!(request(&mut member, &joined, &orchard), refused);
    for op in ["accept", "decline"] {
        assert_eq!(answer(&mut member, op, &joined, "cedar", "ab"), refused);
    }
    assert_eq!(unlink(&mut member, &joined, "ab"), refused);
    assert_eq!(list(&mut member, &joined), (vec![], vec![]));
}

#[test]
fn an_answer_is_to_the_ask_that_was_shown() {
    let (_fixture, mut server, garden, library) = both();
    request(&mut server, &garden, &library).unwrap();
    round(&mut server);
    let (asker, asks) = (key(&server, &library), entry(&server, &garden));
    let not_asked = Err(NOT_ASKED.to_owned());
    for op in ["accept", "decline"] {
        for (computer, entry) in [(&asker, &asker), (&asks, &asks)] {
            let answered = answer(&mut server, op, &library, computer, entry);
            assert_eq!(answered, not_asked);
        }
    }
    let declined = answer(&mut server, "decline", &library, &asker, &asks);
    assert_eq!(declined, Ok((vec![], vec![])));

    // The asker isn't told, and what was declined is not handed over again, after a restart either.
    round(&mut server);
    assert_eq!(list(&mut server, &library).1, []);
    server.network_links_for_test().handing.clear();
    server.network_links_for_test().handed = None;
    round(&mut server);
    assert_eq!(server.network_links_for_test().handed, None, "not tried");
    assert_eq!(list(&mut server, &library).1, []);
    let (_, own) = list(&mut server, &garden);
    assert_eq!(own[0].delivered, None, "after a restart nobody knows");
    request(&mut server, &garden, &library).unwrap();
    round(&mut server);
    assert_eq!(list(&mut server, &library).1.len(), 1);
}

#[test]
fn an_ask_waits_for_a_founder_that_cannot_be_reached() {
    let (_source, _home, mut server, joined, orchard) = member_and_founder();
    let log = Log::none();
    server.network_links_for_test().stop_one(&joined, &log);
    request(&mut server, &orchard, &joined).unwrap();
    round(&mut server);
    let tried = server.network_links_for_test().handed.clone();
    assert_eq!(tried, Some((orchard.clone(), joined)));
    let (_, asks) = list(&mut server, &orchard);
    assert_eq!(asks[0].delivered, None);
    assert_eq!(asks[0].why_not, None);
}

#[test]
fn a_refused_ask_is_not_handed_over_again() {
    let (_fixture, mut server, garden, library) = both();
    // Four asks of this member's wait there already, the most it may have.
    let own = key(&server, &library).parse().unwrap();
    let mut store = server.network_store(&library).unwrap();
    for _ in 0..4 {
        let id = radio_link::fleet::new_network_id().unwrap();
        let ask = stranger_ask(&store, &own, &id);
        assert_eq!(store.take_link_ask(&ask, &own), Ok(true));
    }
    request(&mut server, &garden, &library).unwrap();
    round(&mut server);
    assert_eq!(list(&mut server, &garden).1[0].delivered, Some(false));
    let first = store.link_asks().unwrap()[0].body.record.body.id.clone();
    assert_eq!(store.take_back_link_ask(&own, &first), Ok(true));
    round(&mut server);
    assert_eq!(list(&mut server, &garden).1[0].delivered, Some(false));
    assert_eq!(list(&mut server, &library).1.len(), 3);
}

#[test]
fn unlinking_takes_back_an_open_ask() {
    let (_fixture, mut server, garden, library) = both();
    let asked = entry(&server, &library);
    let unknown = unlink(&mut server, &garden, &asked);
    assert_eq!(unknown, Err(NOT_LINKED.into()));
    request(&mut server, &garden, &library).unwrap();
    round(&mut server);
    assert_eq!(list(&mut server, &library).1.len(), 1);
    let taken_back = unlink(&mut server, &garden, &asked);
    assert_eq!(taken_back, Ok((vec![], vec![])));
    assert_eq!(list(&mut server, &library).1, [], "the founder was told");
    assert!(server.network_links_for_test().handing.is_empty());
}

/// One yes answers both: neither founder is left with an ask from a network it is linked with.
#[test]
fn agreeing_takes_back_an_ask_the_other_way() {
    let (_fixture, mut server, garden, library) = both();
    request(&mut server, &garden, &library).unwrap();
    request(&mut server, &library, &garden).unwrap();
    round(&mut server);
    for network in [&garden, &library] {
        let (_, asks) = list(&mut server, network);
        assert_eq!(asks.iter().filter(|ask| !ask.own).count(), 1);
    }
    let (asker, asks) = (key(&server, &library), entry(&server, &garden));
    answer(&mut server, "accept", &library, &asker, &asks).unwrap();
    let handing: Vec<_> = {
        let links = server.network_links_for_test();
        links.handing.keys().cloned().collect()
    };
    assert_eq!(handing, [(garden.clone(), library.clone())]);
    let (_, asks) = list(&mut server, &garden);
    assert!(asks.iter().all(|ask| ask.own), "taken back: {asks:?}");
    round(&mut server);
    for network in [&garden, &library] {
        assert_eq!(one(&mut server, network), (true, true, None));
        assert_eq!(list(&mut server, network).1, []);
    }
}

#[test]
fn unlinking_ends_the_link_for_both() {
    let (_fixture, mut server, garden, library) = linked();
    let (asking, asked) = (entry(&server, &garden), entry(&server, &library));
    assert_eq!(unlink(&mut server, &garden, &asked), Ok((vec![], vec![])));
    // This computer holds the record that ended it, though library's store was not told yet.
    assert!(told(&server, &library));
    let ended = (false, false, Some("not_agreed".into()));
    assert_eq!(one(&mut server, &library), ended);
    round(&mut server);
    assert!(!told(&server, &library));
    assert_eq!(one(&mut server, &library), ended);
    let other = unlink(&mut server, &library, &asking);
    assert_eq!(other, Ok((vec![], vec![])));
    round(&mut server);
    assert_eq!(list(&mut server, &garden), (vec![], vec![]));
}

/// The newest record decides, whichever of the two ways it came here.
#[test]
fn a_store_that_is_behind_the_copy_does_not_end_a_link() {
    let (_fixture, mut server, garden, library) = both();
    let old = server.network_store(&library).unwrap().fleet().unwrap();
    let old = old.unwrap().body;
    request(&mut server, &garden, &library).unwrap();
    round(&mut server);
    let (asker, asks) = (key(&server, &library), entry(&server, &garden));
    answer(&mut server, "accept", &library, &asker, &asks).unwrap();
    round(&mut server);
    let own = server.network_store(&library).unwrap().fleet().unwrap();
    let own = own.unwrap().body;
    assert!(own.version > old.version);
    let path = server.index_file().unwrap();
    let index = server.fleet_db().unwrap();
    let marks = link_ops::Marks {
        index: &index,
        index_path: &path,
    };
    // Library's store names garden, and no network under another entry.
    assert_eq!(marks.ended(&old, &asks), Ok(false));
    assert_eq!(marks.ended(&old, &asker), Ok(true));
    assert_eq!(
        marks.ended(&own, &asker),
        Ok(false),
        "no newer than the copy"
    );
}

/// The other founder's yes stands until that founder takes it back.
#[test]
fn linking_again_after_one_side_ended_it_needs_no_new_yes() {
    let (_fixture, mut server, garden, library) = linked();
    let asked = entry(&server, &library);
    unlink(&mut server, &garden, &asked).unwrap();
    round(&mut server);
    request(&mut server, &garden, &library).unwrap();
    round(&mut server);
    for network in [&garden, &library] {
        assert_eq!(one(&mut server, network), (true, true, None));
        assert_eq!(list(&mut server, network).1, []);
    }
}

/// A record says that a link has ended, whatever this computer calls the two networks.
#[test]
fn an_ending_is_passed_on_between_networks_marked_apart() {
    let (_fixture, mut server, garden, library) = linked();
    let asked = entry(&server, &library);
    mark(&mut server, &garden, "external");
    unlink(&mut server, &garden, &asked).unwrap();
    assert!(told(&server, &library));
    round(&mut server);
    assert!(!told(&server, &library));
}

/// The one before it may take minutes, and this computer may leave a network meanwhile.
#[test]
fn nothing_is_shown_of_a_network_left_since_the_round_began() {
    let (_fixture, mut server, garden, library) = linked();
    let asked = entry(&server, &library);
    unlink(&mut server, &garden, &asked).unwrap();
    let path = server.index_file().unwrap();
    let sync = server.network_sync().unwrap();
    let index = FleetDb::open_existing(&path).unwrap();
    let marks = link_ops::Marks {
        index: &index,
        index_path: &path,
    };
    let read_before = [garden.clone(), library.clone()];
    server
        .dispatch(serde_json::json!({"v":1,"op":"network_leave","network":garden}))
        .unwrap();
    sync.show_linked(&marks, &library, &read_before).unwrap();
    assert!(told(&server, &library), "garden's record stays here");
}

#[test]
fn a_link_is_not_signed_while_a_relay_change_signs_the_next_record() {
    let (_fixture, mut server, garden, library) = both();
    let busy = "a relay change for this network is still running";
    let held = server.relay_guard(&garden, false).unwrap();
    let asked = request(&mut server, &garden, &library);
    assert_eq!(asked, Err(busy.into()));
    drop(held);
    request(&mut server, &garden, &library).unwrap();
    round(&mut server);
    let (asker, asks) = (key(&server, &library), entry(&server, &garden));
    let asked = entry(&server, &library);
    let held = server.relay_guard(&library, false).unwrap();
    let accepted = answer(&mut server, "accept", &library, &asker, &asks);
    assert_eq!(accepted, Err(busy.into()));
    drop(held);
    answer(&mut server, "accept", &library, &asker, &asks).unwrap();

    let held = server.relay_guard(&garden, false).unwrap();
    round(&mut server);
    assert_eq!(list(&mut server, &garden).0, []);
    let refused = unlink(&mut server, &garden, &asked);
    assert_eq!(refused, Err(busy.into()));
    let (_, asks) = list(&mut server, &garden);
    assert_eq!(asks.len(), 1, "the ask is still open");
    // Nothing is read first: what is signed meanwhile may be the very link to end.
    let nothing = unlink(&mut server, &garden, "ab");
    assert_eq!(nothing, Err(busy.into()));
    drop(held);
    round(&mut server);
    assert_eq!(one(&mut server, &garden), (true, true, None));
}

#[test]
fn a_round_asked_for_while_one_runs_starts_over_and_then_ends() {
    let (_fixture, mut server, garden, library) = both();
    let sync = server.network_sync().unwrap();
    sync.start_link_round();
    assert_eq!(server.network_links_for_test().linking, Some(true));
    server.network_links_for_test().linking = None;

    request(&mut server, &garden, &library).unwrap();
    wait_for_record_push(|| server.network_links_for_test().linking.is_none());
    assert_eq!(list(&mut server, &library).1.len(), 1, "a round ran");
    let (asker, asks) = (key(&server, &library), entry(&server, &garden));
    answer(&mut server, "accept", &library, &asker, &asks).unwrap();
    wait_for_record_push(|| server.network_links_for_test().linking.is_none());
    assert_eq!(one(&mut server, &garden), (true, true, None));
}

/// Handing over may wait for a computer that is off; what another round has to pass on may not. That
/// round goes on after the ask this one was at, so one founder can't keep the others' waiting.
#[test]
fn each_round_hands_over_one_ask_while_another_is_asked_for() {
    let (_fixture, mut server, garden, library) = both();
    let meadow = founded(&mut server, "meadow", "internal");
    let willow = founded(&mut server, "willow", "internal");
    for other in [&library, &meadow, &willow] {
        request(&mut server, &garden, other).unwrap();
    }
    server.network_links_for_test().linking = Some(true);
    let mut tried = std::collections::BTreeSet::new();
    for _ in 0..3 {
        server.network_sync().unwrap().link_round().unwrap();
        let (_, asks) = list(&mut server, &garden);
        let arrived = asks.iter().filter(|ask| ask.delivered == Some(true));
        assert_eq!(arrived.count(), 1);
        let mut links = server.network_links_for_test();
        tried.insert(links.handed.clone().unwrap().1);
        // As if that founder never answered.
        for handing in links.handing.values_mut() {
            handing.delivered = None;
        }
    }
    assert_eq!(tried, [library, meadow, willow].into());
}

/// The one before it may take minutes, and the ask or a mark may change meanwhile.
#[test]
fn an_ask_is_looked_at_again_right_before_it_is_handed_over() {
    let (_fixture, mut server, garden, library) = both();
    let path = server.index_file().unwrap();
    let sync = server.network_sync().unwrap();
    let index = FleetDb::open_existing(&path).unwrap();
    let marks = link_ops::Marks {
        index: &index,
        index_path: &path,
    };
    let open = |server: &Server| {
        let store = server.network_store(&garden).unwrap();
        let asks = store.open_link_asks().unwrap().into_iter();
        asks.map(|(other, ask)| ((garden.clone(), other), ask))
            .collect::<Vec<_>>()
    };
    request(&mut server, &garden, &library).unwrap();
    let read_before = open(&server);
    let asked = entry(&server, &library);
    unlink(&mut server, &garden, &asked).unwrap();
    sync.hand_asks(&marks, read_before);
    assert_eq!(server.network_links_for_test().handed, None, "not tried");
    assert_eq!(list(&mut server, &library).1, [], "taken back");

    request(&mut server, &garden, &library).unwrap();
    let read_before = open(&server);
    mark(&mut server, &library, "external");
    sync.hand_asks(&marks, read_before);
    assert_eq!(list(&mut server, &library).1, [], "marked apart");
}

/// The word that an ask is taken back may get there before the ask itself does.
#[test]
fn an_ask_taken_back_on_its_way_is_taken_back_there_too() {
    let (_fixture, mut server, garden, library) = both();
    for _ in 0..50 {
        request(&mut server, &garden, &library).unwrap();
        quiet(&server);
        server.network_links_for_test().handed = None;
        let sync = server.network_sync().unwrap();
        let handing = std::thread::spawn(move || sync.link_round().unwrap());
        let mut on_its_way = false;
        while !handing.is_finished() {
            let mut links = server.network_links_for_test();
            if links.handed.is_some() {
                let mut asks = links.handing.drain();
                on_its_way = asks.any(|(_, handing)| handing.delivered.is_none());
                break;
            }
            drop(links);
            std::thread::yield_now();
        }
        handing.join().unwrap();
        if on_its_way {
            assert_eq!(list(&mut server, &library).1, []);
            return;
        }
    }
    panic!("no ask was caught on its way");
}

/// A link that stops holds the links until its work ends, and that work may read the index.
#[test]
fn a_list_that_waits_for_the_links_does_not_hold_the_index() {
    let (_fixture, mut server, garden, _) = both();
    list(&mut server, &garden);
    let index = server.fleet_db.clone().unwrap();
    let links = server.network_links.clone();
    let (sender, receiver) = std::sync::mpsc::channel();
    let stopping = std::thread::spawn(move || {
        let _links = links.lock().unwrap();
        sender.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        index.try_lock().is_ok()
    });
    receiver.recv().unwrap();
    list(&mut server, &garden);
    assert!(stopping.join().unwrap());
}

#[test]
fn the_serve_loop_starts_a_round_and_makes_no_index_for_it() {
    let (_fixture, mut server, garden, library) = both();
    request(&mut server, &garden, &library).unwrap();
    server.network_links_for_test().linking = None;
    server.link_networks();
    wait_for_record_push(|| server.network_links_for_test().linking.is_none());
    assert_eq!(list(&mut server, &library).1.len(), 1);
    // Not due again for minutes.
    quiet(&server);
    server.link_networks();
    assert_eq!(server.network_links_for_test().linking, Some(false));

    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    server.link_networks();
    assert!(!fixture.0.join("fleet.db").exists());
}

/// Makes the founder of `fixture.network` a member of `network`, which the fixture's member founded.
fn joins(fixture: &mut RecordPushFixture, network: &str) {
    use radio_link::membership::{self, NetworkJoinAnswer};
    let (mut db, founder) = fixture.member.network_store_and_key(network).unwrap();
    let dir = fixture.founder.link_dir.clone().unwrap();
    let joiner = radio_link::key::create_network_key(&dir, network).unwrap();
    let (time, inviter) = (now().unwrap(), founder.public().to_string());
    let (code, _) = db
        .create_network_code(&founder, None, None, None, time)
        .unwrap();
    let consent = membership::consent(&joiner, network, &inviter, "wren", &[]);
    let own = joiner.public();
    let ask = |db: &mut FleetDb| {
        db.admit_network(&founder, &code, &own, "wren", &[], &consent, time)
            .unwrap()
    };
    ask(&mut db);
    let waiting = waiting_computer(&db);
    db.admit_accept(&founder, &waiting, time).unwrap();
    let NetworkJoinAnswer::Admitted { view } = ask(&mut db) else {
        panic!("not admitted")
    };
    let index = fixture.founder.fleet_db_path.clone().unwrap();
    FleetDb::open(&network_store_path(&index, network).unwrap())
        .unwrap()
        .joined_network(&own, &code, &view, time)
        .unwrap();
    let mut index = fixture.founder.fleet_db().unwrap();
    index
        .add_network(network, "orchard", Scope::Internal)
        .unwrap();
}

#[test]
fn two_founders_link_their_networks_over_the_link() {
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let network = fixture.network.clone();
    let orchard = founded(&mut fixture.member, "orchard", "internal");
    let asker = fixture.member_key.public().to_string();
    let asking = entry(&fixture.member, &orchard);
    let asked = entry(&fixture.member, &network);
    request(&mut fixture.member, &orchard, &network).unwrap();
    let store = |server: &Server, network: &str| server.network_store(network).unwrap();
    fixture.wait_for(|| {
        let asks = store(&fixture.founder, &network).link_asks();
        !asks.unwrap().is_empty()
    });
    // Taken back, it goes there too; then it is asked again.
    unlink(&mut fixture.member, &orchard, &asked).unwrap();
    fixture.wait_for(|| {
        let asks = store(&fixture.founder, &network).link_asks();
        asks.unwrap().is_empty()
    });
    request(&mut fixture.member, &orchard, &network).unwrap();
    fixture.wait_for(|| {
        let asks = store(&fixture.founder, &network).link_asks();
        !asks.unwrap().is_empty()
    });
    let accept = |server: &mut Server| answer(server, "accept", &network, &asker, &asking);
    assert_eq!(accept(&mut fixture.founder), Err(NO_MARK.into()));

    joins(&mut fixture, &orchard);
    let (links, _) = accept(&mut fixture.founder).unwrap();
    assert!(!links[0].agreed);
    let agreed = |server: &Server, network: &str| {
        let links = store(server, network).linked_networks().unwrap();
        links.iter().any(|link| link.agreed)
    };
    fixture.wait_for(|| agreed(&fixture.member, &orchard));
    fixture.wait_for(|| agreed(&fixture.founder, &network));
    assert_eq!(one(&mut fixture.member, &orchard), (true, true, None));
    assert_eq!(one(&mut fixture.founder, &network), (true, true, None));

    // The asker unlinks; its computer, in both, brings that to the other founder.
    unlink(&mut fixture.member, &orchard, &asked).unwrap();
    fixture.wait_for(|| !agreed(&fixture.founder, &network));
}
