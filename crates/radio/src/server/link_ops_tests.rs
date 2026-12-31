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
const UNSAID: &str = "say whether the network this computer joined is internal or external first";
const LINK_MOVED: &str = "the networks changed while you were asked; ask again";
const SHARED: &str = "a shared computer never links networks";
const NOT_ASKED: &str = "that network didn't ask to link";
const NOT_LINKED: &str = "the network isn't linked with that one, and hasn't asked it";
const NO_RECORD: &str = "this computer has no record of that network under that founder";
const FOUNDER_ONLY: &str = "only the network's founder links it with another";

type Answered = Result<(Vec<NetworkLink>, Vec<NetworkLinkAsk>), String>;

/// Sends `request`, and has the person say yes where it asks them.
fn send(server: &mut Server, mut request: serde_json::Value) -> Answered {
    request["v"] = 1.into();
    let answer = written(server, request)?;
    assert!(answer.ok);
    Ok((
        answer.network_links.unwrap(),
        answer.network_link_asks.unwrap(),
    ))
}

pub(super) fn request(server: &mut Server, network: &str, other: &str) -> Answered {
    send(
        server,
        serde_json::json!({"op":"network_link_request","network":network,"other":other}),
    )
}

/// `op` is `accept` or `decline`.
pub(super) fn answer(
    server: &mut Server,
    op: &str,
    network: &str,
    computer: &str,
    entry: &str,
) -> Answered {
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

pub(super) fn founded(server: &mut Server, name: &str, scope: &str) -> String {
    server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":name,"scope":scope}))
        .unwrap()
        .network
        .unwrap()
        .id
}

pub(super) fn entry(server: &Server, network: &str) -> String {
    let record = server.network_store(network).unwrap().fleet().unwrap();
    record.unwrap().body.link_entry()
}

pub(super) fn key(server: &Server, network: &str) -> String {
    let (_, key) = server.network_store_and_key(network).unwrap();
    key.public().to_string()
}

pub(super) fn mark(server: &mut Server, network: &str, scope: &str) {
    marked(
        server,
        serde_json::json!({"v":1,"op":"network_scope_set","network":network,"scope":scope}),
    )
    .unwrap();
}

/// As if a round ran already, so an op starts none and a test runs each one itself.
pub(super) fn quiet(server: &Server) {
    server.network_links_for_test().linking = Some(false);
}

/// One round by itself, with no other asked for meanwhile.
pub(super) fn round(server: &mut Server) {
    quiet(server);
    server.network_sync().unwrap().link_round().unwrap();
}

/// A computer that founded two networks, `garden` and `library`, and marks both internal.
pub(super) fn both() -> (Fixture, Server, String, String) {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let garden = founded(&mut server, "garden", "internal");
    let library = founded(&mut server, "library", "internal");
    quiet(&server);
    (fixture, server, garden, library)
}

/// Garden and library, linked on both sides.
pub(super) fn linked() -> (Fixture, Server, String, String) {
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

/// The id of an ask's network is the asker's to choose, the personal network's too, whose store is no
/// other's: one member's ask must not keep the founder from the answers about the rest.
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
fn a_network_links_with_one_this_computer_is_in_and_never_with_itself() {
    let (_fixture, mut server, garden, _) = both();
    let home = founded(&mut server, "home", "personal");
    let unknown = Err("no such network".to_owned());
    let nowhere = "ab".repeat(32);
    assert_eq!(request(&mut server, &nowhere, &garden), unknown);
    assert_eq!(request(&mut server, &garden, &nowhere), unknown);
    for network in [&garden, &home] {
        let itself = request(&mut server, network, network);
        assert_eq!(itself, Err("a network can't be linked with itself".into()));
    }
}

/// The personal network's entry, and the key this computer has in it.
pub(super) fn home_entry_and_key(server: &mut Server, home: &str) -> (String, String) {
    let record = server.linking_store(home).unwrap().fleet().unwrap();
    let key = server.linking_key(home).unwrap().public().to_string();
    (record.unwrap().body.link_entry(), key)
}

#[test]
fn the_personal_network_asks_and_is_asked_as_an_internal_one() {
    let (_fixture, mut server, garden, library) = both();
    let home = founded(&mut server, "home", "personal");
    let (own, computer) = home_entry_and_key(&mut server, &home);
    quiet(&server);

    let (_, asks) = request(&mut server, &home, &garden).unwrap();
    assert_eq!(asks[0].why_not, None);
    round(&mut server);
    let asker = key(&server, &garden);
    answer(&mut server, "accept", &garden, &asker, &own).unwrap();
    round(&mut server);
    assert_eq!(one(&mut server, &home), (true, true, None));
    assert_eq!(one(&mut server, &garden), (true, true, None));
    assert!(told(&server, &garden));

    // The other way, the ask is from the key this computer has in the personal network.
    request(&mut server, &library, &home).unwrap();
    round(&mut server);
    let asking = entry(&server, &library);
    assert_eq!(list(&mut server, &home).1[0].computer, computer);
    answer(&mut server, "accept", &home, &computer, &asking).unwrap();
    round(&mut server);
    assert_eq!(list(&mut server, &home).0.len(), 2);
    assert_eq!(one(&mut server, &library), (true, true, None));

    let asked = entry(&server, &garden);
    unlink(&mut server, &home, &asked).unwrap();
    round(&mut server);
    assert!(!told(&server, &garden));
    assert_eq!(one(&mut server, &home), (true, true, None), "library's");
}

#[test]
fn the_personal_network_never_links_with_an_external_one() {
    let (_fixture, mut server, garden, library) = both();
    let home = founded(&mut server, "home", "personal");
    let (own, _) = home_entry_and_key(&mut server, &home);
    quiet(&server);
    mark(&mut server, &library, "external");
    let refused = Err(OTHER_SCOPE.to_owned());
    assert_eq!(request(&mut server, &home, &library), refused);
    assert_eq!(request(&mut server, &library, &home), refused);

    request(&mut server, &home, &garden).unwrap();
    round(&mut server);
    mark(&mut server, &garden, "external");
    let asker = key(&server, &garden);
    let accepted = answer(&mut server, "accept", &garden, &asker, &own);
    assert_eq!(accepted, refused);
    mark(&mut server, &garden, "internal");
    answer(&mut server, "accept", &garden, &asker, &own).unwrap();
    round(&mut server);
    assert_eq!(one(&mut server, &home), (true, true, None));
    mark(&mut server, &garden, "external");
    let apart = (true, false, Some("other_scope".into()));
    assert_eq!(one(&mut server, &home), apart);
    assert_eq!(one(&mut server, &garden), apart);
}

#[test]
fn a_shared_computer_links_no_personal_network_and_carries_nothing_of_it() {
    let (_fixture, mut server, garden, library) = both();
    let home = founded(&mut server, "home", "personal");
    let (own, _) = home_entry_and_key(&mut server, &home);
    quiet(&server);
    request(&mut server, &home, &garden).unwrap();
    round(&mut server);
    let (mut db, founder) = server.network_store_and_key(&garden).unwrap();
    db.agree_to_link(&founder, &founder.public().to_string(), &own)
        .unwrap();
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    let refused = Err(SHARED.to_owned());
    assert_eq!(request(&mut server, &home, &library), refused);
    assert_eq!(request(&mut server, &library, &home), refused);
    round(&mut server);
    let (links, asks) = list(&mut server, &home);
    assert_eq!((links.len(), asks.len()), (0, 1), "nothing is signed");
    assert_eq!(asks[0].why_not.as_deref(), Some("shared"));
}

/// Two computers of one person over their real link: `birch`, which founded their personal network, and
/// `cedar`; with that network's id.
pub(super) fn two_computers() -> (Fixture, Fixture, Server, Server, String) {
    let start = |files: &Fixture, host: &str| {
        let mut server = Server::bind(&files.socket(), &files.db(), host.into())
            .unwrap()
            .with_link_dir(files.0.join("link"))
            .with_fleet_db(files.0.join("fleet.db"))
            .with_link_port(0);
        let address = "127.0.0.1".into();
        server.apply(Request::LinkAddressAdd { address }).unwrap();
        server
    };
    let (home_files, other_files) = (Fixture::new(), Fixture::new());
    let (mut founder, mut member) = (start(&home_files, "birch"), start(&other_files, "cedar"));
    let home = founded(&mut founder, "home", "personal");
    founder.start_link().unwrap();
    let node = radio_link::key::load_or_create(&home_files.0.join("link")).unwrap();
    let hints = radio_link::code::Hints {
        direct: founder.link.as_ref().unwrap().addrs(),
    };
    let made = founder
        .fleet_db()
        .unwrap()
        .create_code(&node, None, None, hints, now().unwrap());
    let code = made.unwrap().0.encode();
    member.apply(Request::Join { code }).unwrap();
    (home_files, other_files, founder, member, home)
}

/// Two computers of one person: the one in the garden asks for it, and the founder of the personal
/// network, which isn't in the garden, agrees by a mark it makes.
#[test]
fn the_personal_networks_founder_agrees_over_its_link() {
    let (home_files, other_files, mut founder, mut member, home) = two_computers();
    let garden = founded(&mut member, "garden", "internal");
    let (asking, asked) = (
        entry(&member, &garden),
        home_entry_and_key(&mut member, &home).0,
    );

    let sync = member.network_sync().unwrap();
    assert!(sync.linking(&home).is_some());
    let none = sync.linking(&garden).is_none();
    assert!(none, "the garden has no relay, and nothing of it goes home");

    let (_, asks) = request(&mut member, &garden, &home).unwrap();
    assert_eq!(asks[0].why_not, None);
    let index = |files: &Fixture| FleetDb::open_existing(&files.0.join("fleet.db")).unwrap();
    wait_for_record_push(|| !index(&home_files).link_asks().unwrap().is_empty());
    let (_, asks) = list(&mut founder, &home);
    assert_eq!(asks[0].why_not.as_deref(), Some("no_mark"));
    let computer = asks[0].computer.clone();
    let accept = |server: &mut Server| answer(server, "accept", &home, &computer, &asking);
    assert_eq!(accept(&mut founder), Err(NO_MARK.into()));
    let lines = question(&mut founder, link_mark(&home, &asking, "internal"));
    for line in [
        "Your mark of it: personal, which counts as internal",
        "Its links then count on this computer with networks you mark internal and with your \
         personal network, and with no others.",
    ] {
        assert!(lines.iter().any(|it| it == line), "{lines:?}");
    }
    let lines = question(&mut founder, link_mark(&home, &asking, "external"));
    let external = "Its links then count on this computer with networks you mark external, and with \
                    no others.";
    assert!(lines.iter().any(|it| it == external), "{lines:?}");
    marked(&mut founder, link_mark(&home, &asking, "internal")).unwrap();
    let lines = question(&mut founder, link_accept(&home, &computer, &asking));
    let shows = "Whoever is in such a room sees each computer of yours that is in it.";
    assert_eq!(lines.last().unwrap(), shows);
    accept(&mut founder).unwrap();

    let agreed = |db: FleetDb| db.linked_networks().unwrap().iter().any(|link| link.agreed);
    wait_for_record_push(|| agreed(member.network_store(&garden).unwrap()));
    wait_for_record_push(|| agreed(index(&home_files)));
    assert_eq!(one(&mut founder, &home), (true, true, None));
    assert_eq!(one(&mut member, &home), (true, true, None));
    assert_eq!(one(&mut member, &garden), (true, true, None));

    unlink(&mut member, &garden, &asked).unwrap();
    wait_for_record_push(|| !agreed(index(&home_files)));
    unlink(&mut founder, &home, &asking).unwrap();
    let links = || index(&other_files).linked_networks().unwrap();
    wait_for_record_push(|| links().is_empty());
}

/// A computer that founded `orchard` and is a member, not the founder, of another network.
fn member_and_founder() -> (NetworkJoinFixture, Fixture, Server, String, String) {
    let source = NetworkJoinFixture::new();
    let home = Fixture::new();
    let mut server = source.joiner(&home);
    assert_eq!(source.ask(&mut server).unwrap().waiting, Some(true));
    source.accept();
    let joined = source.ask(&mut server).unwrap().network.unwrap().id;
    server.settle_confirmations().remove(0).unwrap();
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

/// The network `orchard`, founded by the fixture's member and linked with the fixture's own, whose
/// founder is a member of both.
pub(super) fn linked_over_the_link(fixture: &mut RecordPushFixture) -> String {
    let network = fixture.network.clone();
    let orchard = founded(&mut fixture.member, "orchard", "internal");
    let asker = fixture.member_key.public().to_string();
    let asking = entry(&fixture.member, &orchard);
    request(&mut fixture.member, &orchard, &network).unwrap();
    fixture.wait_for(|| {
        let store = fixture.founder.network_store(&network).unwrap();
        !store.link_asks().unwrap().is_empty()
    });
    joins(fixture, &orchard);
    answer(&mut fixture.founder, "accept", &network, &asker, &asking).unwrap();
    let agreed = |server: &Server, network: &str| {
        let links = server.network_store(network).unwrap().linked_networks();
        links.unwrap().iter().any(|link| link.agreed)
    };
    fixture.wait_for(|| {
        agreed(&fixture.member, &orchard)
            && agreed(&fixture.member, &network)
            && agreed(&fixture.founder, &network)
    });
    orchard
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

/// `orchard`, a network this computer isn't in: its founder's own store, and the member `cedar` of
/// `garden` that founded it.
struct Orchard {
    home: Fixture,
    db: FleetDb,
    founder: radio_link::SecretKey,
    cedar: String,
    entry: String,
}

/// Orchard, with its ask to link with `garden` waiting there.
fn orchard(server: &mut Server, garden: &str) -> Orchard {
    let cedar = network_waiter(server, garden, "cedar").public();
    let computer = cedar.to_string();
    server
        .dispatch(serde_json::json!({
            "v":1,"op":"network_computer_accept","network":garden,"computer":computer
        }))
        .unwrap();
    let home = Fixture::new();
    let founder = radio_link::SecretKey::generate();
    let id = radio_link::fleet::new_network_id().unwrap();
    let mut db = FleetDb::open(&home.0.join("fleet.db")).unwrap();
    db.found_network(&founder, &id, "orchard", &home.0.join("recovery.key"))
        .unwrap();
    let mut store = server.network_store(garden).unwrap();
    let theirs = store.fleet().unwrap().unwrap();
    let ask = db.ask_to_link(&founder, &cedar, &theirs).unwrap();
    assert_eq!(store.take_link_ask(&ask, &cedar), Ok(true));
    Orchard {
        home,
        db,
        founder,
        cedar: computer,
        entry: ask.body.record.body.link_entry(),
    }
}

impl Orchard {
    fn id(&self) -> String {
        self.db.fleet().unwrap().unwrap().body.id
    }

    /// Its founder hears that garden's agreed, signs too, and garden's members are shown that.
    fn sign(&mut self, server: &Server, garden: &str) {
        let mut store = server.network_store(garden).unwrap();
        let theirs = store.fleet().unwrap().unwrap();
        let record = self.db.settle_link_ask(&self.founder, &theirs).unwrap();
        assert_eq!(store.apply_linked_record(&record.unwrap()), Ok(true));
    }

    /// Its recovery key names another founder, and garden's members are shown that. Answers the ask
    /// to link that the new founder makes through cedar.
    fn recovers(&self, server: &Server, garden: &str) -> LinkAsk {
        use radio_link::fleet::{Signer, sign};
        let text = fs::read_to_string(self.home.0.join("recovery.key")).unwrap();
        let text = text.trim();
        let bytes: [u8; 32] =
            std::array::from_fn(|n| u8::from_str_radix(&text[2 * n..2 * n + 2], 16).unwrap());
        let mut body = self.db.fleet().unwrap().unwrap().body;
        body.epoch += 1;
        let founder = radio_link::SecretKey::generate();
        body.founder = founder.public().to_string();
        let recovery = radio_link::SecretKey::from_bytes(&bytes);
        let mut store = server.network_store(garden).unwrap();
        let record = sign(body.clone(), Signer::Recovery, &recovery);
        assert_eq!(store.apply_linked_record(&record), Ok(true));
        body.version += 1;
        let body = radio_link::link_ask::LinkAskBody {
            from: self.cedar.clone(),
            to: store.fleet().unwrap().unwrap().body.link_entry(),
            record: sign(body, Signer::Founder, &founder),
        };
        radio_link::link_ask::sign_ask(body, &founder)
    }
}

/// What the alert says, line by line, when `asking` is asked and then not confirmed.
#[track_caller]
fn question(server: &mut Server, asking: serde_json::Value) -> Vec<String> {
    let (confirm, asked) = answering(Answer::Cancelled);
    server.confirm = Some(confirm);
    server.dispatch(asking).unwrap();
    assert!(server.settle_confirmations().is_empty());
    server.confirm = None;
    let message = asked.lock().unwrap().remove(0).message;
    message.lines().map(str::to_owned).collect()
}

pub(super) fn link_mark(network: &str, entry: &str, scope: &str) -> serde_json::Value {
    serde_json::json!({
        "v":1,"op":"network_link_mark","network":network,"entry":entry,"scope":scope
    })
}

/// Why the one ask that waits in a network can't be agreed to here.
#[track_caller]
fn asked_why(server: &mut Server, network: &str) -> Option<String> {
    let (_, asks) = list(server, network);
    assert_eq!(asks.len(), 1, "{asks:?}");
    asks[0].why_not.clone()
}

fn link_request(network: &str, other: &str) -> serde_json::Value {
    serde_json::json!({"v":1,"op":"network_link_request","network":network,"other":other})
}

fn link_accept(network: &str, computer: &str, entry: &str) -> serde_json::Value {
    serde_json::json!({
        "v":1,"op":"network_link_accept","network":network,"computer":computer,"entry":entry
    })
}

#[test]
fn a_founder_asks_and_agrees_only_in_radios_own_alert() {
    let (_fixture, mut server, garden, library) = both();
    let (asker, asks) = (key(&server, &library), entry(&server, &garden));
    let asked_entry = entry(&server, &library);
    let version = |server: &Server, network: &str| {
        let record = server.network_store(network).unwrap().fleet().unwrap();
        record.unwrap().body.version
    };
    let nothing = (vec![], vec![]);
    let effect = "The members of each are then shown the other's name, founder and relays, and its \
                  admitters, moderators and links as codes that name no one. A computer in both can \
                  open rooms the two share.";
    let before = (version(&server, &garden), version(&server, &library));

    let request = link_request(&garden, &library);
    let lines = question(&mut server, request.clone());
    let garden_founder = key(&server, &garden);
    assert_eq!(
        lines,
        [
            format!("Network: {garden} (garden)"),
            "Your mark of it: internal".into(),
            format!("Other network: {library}"),
            "Its name for itself: “library”".into(),
            format!("Its founder, by fingerprint: {}", &asker[..16]),
            format!("Link: {asked_entry}"),
            "Your network asks that one's founder to link the two. They are linked once its founder \
             has said yes."
                .into(),
            effect.into(),
        ]
    );
    assert_eq!(list(&mut server, &garden), nothing, "the person said no");
    let (confirm, asked) = answering(Answer::Confirmed);
    server.confirm = Some(confirm);
    let answer = server.dispatch(request.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(&answer).unwrap(),
        serde_json::json!({"ok":true,"confirming":true})
    );
    let again = server.dispatch(request).unwrap_err();
    assert_eq!(again, "that change already waits for confirmation");
    assert_eq!(list(&mut server, &garden), nothing, "not applied yet");
    let applied = server.settle_confirmations().remove(0).unwrap();
    assert_eq!(applied.network_link_asks.unwrap().len(), 1);
    let ask = asked.lock().unwrap().remove(0);
    assert_eq!(ask.header, "Link your network with another?");
    assert_eq!(ask.confirm_label, "Link");
    round(&mut server);

    let accept = link_accept(&library, &asker, &asks);
    let lines = question(&mut server, accept.clone());
    assert_eq!(
        lines,
        [
            format!("Network: {library} (library)"),
            "Your mark of it: internal".into(),
            format!("Other network: {garden}"),
            "Its name for itself: “garden”".into(),
            format!("Its founder, by fingerprint: {}", &garden_founder[..16]),
            format!("Link: {asks}"),
            format!(
                "It asked to link, from the computer {}. Your yes links the two.",
                &asker[..16]
            ),
            effect.into(),
        ]
    );
    round(&mut server);
    assert_eq!(list(&mut server, &library).0, [], "the person said no");
    let after = (version(&server, &garden), version(&server, &library));
    assert_eq!(after, before, "nobody signed a record");
    marked(&mut server, accept).unwrap();
    assert_eq!(list(&mut server, &library).0.len(), 1);
}

#[test]
fn without_an_alert_nothing_is_linked_and_a_link_can_still_end() {
    let (_fixture, mut server, garden, library) = both();
    request(&mut server, &garden, &library).unwrap();
    round(&mut server);
    let (asker, asks) = (key(&server, &library), entry(&server, &garden));
    server.confirm = None;
    let accept = link_accept(&library, &asker, &asks);
    assert_eq!(server.dispatch(accept).unwrap_err(), NO_CONFIRM);
    let request = link_request(&library, &garden);
    assert_eq!(server.dispatch(request).unwrap_err(), NO_CONFIRM);
    assert_eq!(list(&mut server, &library).0, []);

    // No alert is asked for these two: they only take away.
    answer(&mut server, "accept", &library, &asker, &asks).unwrap();
    round(&mut server);
    server.confirm = None;
    let unlink = serde_json::json!({
        "v":1,"op":"network_link_unlink","network":library,"entry":asks
    });
    let ended = server.dispatch(unlink).unwrap();
    assert_eq!(
        (ended.confirming, ended.network_links),
        (None, Some(vec![]))
    );
    let (cedar, ask) = stranger(&mut server, &garden, &"ab".repeat(32));
    let decline = serde_json::json!({
        "v":1,"op":"network_link_decline","network":garden,"computer":cedar,
        "entry":ask.body.record.body.link_entry()
    });
    let declined = server.dispatch(decline).unwrap();
    assert_eq!(declined.confirming, None);
    assert_eq!(declined.network_link_asks, Some(vec![]));
}

/// The person answered another question than the one Radio would ask now.
#[test]
fn a_link_confirmed_after_the_networks_changed_is_not_signed() {
    let (_fixture, mut server, garden, library) = both();
    server.confirm = Some(answering(Answer::Confirmed).0);
    let remark = |server: &mut Server, network: &str, scope| {
        let mut index = server.fleet_db().unwrap();
        index.set_network_scope(network, scope).unwrap();
    };
    server.dispatch(link_request(&garden, &library)).unwrap();
    remark(&mut server, &library, Scope::External);
    let refused = server.settle_confirmations().remove(0).unwrap_err();
    assert_eq!(refused, OTHER_SCOPE);

    remark(&mut server, &library, Scope::Internal);
    server.dispatch(link_request(&garden, &library)).unwrap();
    for network in [&garden, &library] {
        remark(&mut server, network, Scope::External);
    }
    let refused = server.settle_confirmations().remove(0).unwrap_err();
    assert_eq!(refused, LINK_MOVED);
    assert_eq!(list(&mut server, &garden), (vec![], vec![]));
}

/// As if this computer had joined `network` and the person had not said its scope.
fn unsaid(server: &Server, network: &str) {
    let conn = rusqlite::Connection::open(server.fleet_db_path.as_ref().unwrap()).unwrap();
    conn.execute("INSERT INTO unsaid_scopes (id) VALUES (?1)", [network])
        .unwrap();
}

/// External is what a joined network is by default, so two of them would link with nobody asked.
#[test]
fn a_link_of_a_network_whose_scope_the_person_has_not_said_does_not_count() {
    for which in 0..2 {
        let (_fixture, mut server, garden, library) = linked();
        for network in [&garden, &library] {
            mark(&mut server, network, "external");
        }
        assert_eq!(one(&mut server, &garden), (true, true, None));
        let joined = [&garden, &library][which];
        unsaid(&server, joined);
        let waits = (true, false, Some("no_mark".into()));
        assert_eq!(one(&mut server, &garden), waits);
        assert_eq!(one(&mut server, &library), waits);
        let refused = server.require_shared_link(&garden, &library);
        assert_eq!(refused.unwrap_err(), UNSAID);
        let refused = server.dispatch(link_request(&garden, &library));
        assert_eq!(refused.unwrap_err(), UNSAID);
        // Saying external, which it is already, is enough.
        mark(&mut server, joined, "external");
        assert_eq!(one(&mut server, &garden), (true, true, None));
    }
}

/// It is no longer in it, so what counts is the mark they make from outside.
#[test]
fn a_network_left_before_the_person_said_its_scope_goes_by_the_mark_they_make_then() {
    let (_fixture, mut server, garden, library) = linked();
    let theirs = entry(&server, &library);
    let mut index = server.fleet_db().unwrap();
    index.set_network_scope(&library, Scope::External).unwrap();
    drop(index);
    unsaid(&server, &library);
    server
        .dispatch(serde_json::json!({"v":1,"op":"network_leave","network":library}))
        .unwrap();
    let left = (true, false, Some("no_mark".into()));
    assert_eq!(one(&mut server, &garden), left);
    let lines = question(&mut server, link_mark(&garden, &theirs, "internal"));
    let nobody_did = "It was marked external while this computer was in it.";
    assert!(!lines.iter().any(|line| line == nobody_did), "{lines:?}");
    marked(&mut server, link_mark(&garden, &theirs, "internal")).unwrap();
    assert_eq!(one(&mut server, &garden), (true, true, None));
}

/// The alert is never shown for a link that can't be signed.
#[test]
fn what_refuses_a_link_refuses_it_before_the_alert() {
    let (_fixture, mut server, garden, _) = both();
    let first = orchard(&mut server, &garden);
    marked(&mut server, link_mark(&garden, &first.entry, "internal")).unwrap();
    answer(&mut server, "accept", &garden, &first.cedar, &first.entry).unwrap();
    let (birch, ask) = stranger(&mut server, &garden, &"ab".repeat(32));
    let second = ask.body.record.body.link_entry();
    marked(&mut server, link_mark(&garden, &second, "internal")).unwrap();
    let path = network_store_path(&server.index_file().unwrap(), &garden).unwrap();
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute("DELETE FROM linked_networks", []).unwrap();
    drop(conn);
    let (confirm, asked) = answering(Answer::Confirmed);
    server.confirm = Some(confirm);
    for (request, refused) in [
        (
            link_request(&garden, &garden),
            "a network can't be linked with itself",
        ),
        (
            link_accept(&garden, &birch, &second),
            "a network linked before isn't known on this computer; unlink it first",
        ),
    ] {
        assert_eq!(server.dispatch(request).unwrap_err(), refused);
    }
    assert!(server.settle_confirmations().is_empty());
    assert!(asked.lock().unwrap().is_empty());
}

/// The other network's record may change between the last look at the question and the signature.
#[test]
fn an_ask_is_signed_only_for_the_entry_the_person_was_shown() {
    let (_fixture, mut server, garden, library) = both();
    let shown = |entry: &str| Ask {
        confirm_label: "Link".into(),
        header: "Link your network with another?".into(),
        message: format!("Network: {garden}\nLink: {entry}"),
    };
    let refused = server.network_link_request(&garden, &library, &shown(&"ab".repeat(32)));
    assert_eq!(refused.unwrap_err(), LINK_MOVED);
    assert_eq!(list(&mut server, &garden).1, [], "nothing is signed");
    let now = shown(&entry(&server, &library));
    let asked = server.network_link_request(&garden, &library, &now);
    assert_eq!(asked.unwrap().network_link_asks.unwrap().len(), 1);
}

/// Signing needs the links of a running Radio, so there is no other way in.
#[test]
fn a_link_is_not_signed_at_the_command_line() {
    let (request, accept) = (
        serde_json::json!({"op":"network_link_request","network":"garden","other":"orchard"}),
        serde_json::json!({"op":"network_link_accept","network":"garden","computer":"cedar","entry":"ab"}),
    );
    for op in [request, accept] {
        let op: Request = serde_json::from_value(op).unwrap();
        assert!(!marks::changes_mark(&op));
        assert!(marks::asks_person(&op));
    }
}

#[test]
fn a_mark_of_another_network_is_made_only_in_radios_own_alert() {
    let (_fixture, mut server, garden, _) = both();
    let orchard = orchard(&mut server, &garden);
    let no_mark = Some("no_mark".to_owned());
    let asking = link_mark(&garden, &orchard.entry, "internal");
    server.confirm = Some(answering(Answer::Cancelled).0);
    assert_eq!(
        server.dispatch(asking.clone()).unwrap().confirming,
        Some(true)
    );
    assert!(server.settle_confirmations().is_empty());
    assert_eq!(asked_why(&mut server, &garden), no_mark);

    let (confirm, asked) = answering(Answer::Confirmed);
    server.confirm = Some(confirm);
    assert_eq!(
        server.dispatch(asking.clone()).unwrap().confirming,
        Some(true)
    );
    let again = server.dispatch(link_mark(&garden, &orchard.entry, "external"));
    let waits = "that change already waits for confirmation";
    assert_eq!(again.unwrap_err(), waits);
    assert_eq!(
        asked_why(&mut server, &garden),
        no_mark,
        "not before it is applied"
    );
    assert!(server.settle_confirmations().remove(0).is_ok());
    assert_eq!(asked_why(&mut server, &garden), None);
    marked(&mut server, link_mark(&garden, &orchard.entry, "external")).unwrap();
    assert_eq!(asked_why(&mut server, &garden), Some("other_scope".into()));

    let asked = asked.lock().unwrap();
    let founder = orchard.founder.public().to_string();
    let lines = |now: &str, new: &str| {
        format!(
            "Network: {garden} (garden)\nYour mark of it: internal\nOther network: {}\n\
             Its name for itself: “orchard”\nIts founder, by fingerprint: {}\nLink: {}\n\
             Mark: the other network, which this computer isn't in\nNow: {now}\nNew: {new}\n\
             Its links then count on this computer with networks you mark {new}, and with no others.\n\
             It asked to link. Your network can agree only while both marks are the same.",
            orchard.id(),
            &founder[..16],
            orchard.entry
        )
    };
    let ask = |message: String| Ask {
        confirm_label: "Change".into(),
        header: "Change your mark of another network?".into(),
        message,
    };
    assert_eq!(
        *asked,
        [
            ask(lines("no mark", "internal")),
            ask(lines("internal", "external"))
        ]
    );
}

#[test]
fn a_founder_who_is_not_in_the_asking_network_agrees_by_the_mark_they_made() {
    let (_fixture, mut server, garden, _) = both();
    let mut orchard = orchard(&mut server, &garden);
    let accept =
        |server: &mut Server| answer(server, "accept", &garden, &orchard.cedar, &orchard.entry);
    assert_eq!(accept(&mut server), Err(NO_MARK.into()));
    marked(&mut server, link_mark(&garden, &orchard.entry, "external")).unwrap();
    assert_eq!(accept(&mut server), Err(OTHER_SCOPE.into()));
    let answered = marked(&mut server, link_mark(&garden, &orchard.entry, "internal")).unwrap();
    assert_eq!(answered.network_link_asks.unwrap()[0].why_not, None);
    let (links, asks) = accept(&mut server).unwrap();
    assert_eq!((links.len(), asks.len()), (1, 0));
    let unsigned = (false, false, Some("not_agreed".into()));
    assert_eq!(one(&mut server, &garden), unsigned);

    orchard.sign(&server, &garden);
    assert_eq!(one(&mut server, &garden), (true, true, None));
    // The mark of the link itself, and this network's own, are read each time.
    marked(&mut server, link_mark(&garden, &orchard.entry, "external")).unwrap();
    let apart = (true, false, Some("other_scope".into()));
    assert_eq!(one(&mut server, &garden), apart);
    mark(&mut server, &garden, "external");
    assert_eq!(one(&mut server, &garden), (true, true, None));
}

#[test]
fn a_mark_is_for_the_founder_it_named() {
    let (_fixture, mut server, garden, _) = both();
    let mut orchard = orchard(&mut server, &garden);
    marked(&mut server, link_mark(&garden, &orchard.entry, "internal")).unwrap();
    answer(
        &mut server,
        "accept",
        &garden,
        &orchard.cedar,
        &orchard.entry,
    )
    .unwrap();
    orchard.sign(&server, &garden);
    assert_eq!(one(&mut server, &garden), (true, true, None));

    let both_not = "Your network links with that id under another founder or recovery key already, \
        and can't link with both.";
    let says = |lines: Vec<String>| lines.iter().any(|line| line == both_not);
    let own = question(&mut server, link_mark(&garden, &orchard.entry, "internal"));
    assert!(!says(own));

    // Somebody else's record under the same id is another entry, with no mark.
    let (_, ask) = stranger(&mut server, &garden, &orchard.id());
    let other = ask.body.record.body.link_entry();
    assert_ne!(other, orchard.entry);
    assert_eq!(asked_why(&mut server, &garden), Some("no_mark".into()));
    let theirs = question(&mut server, link_mark(&garden, &other, "internal"));
    assert!(says(theirs));

    // One question about a network waits at a time, whichever link it is asked for.
    server.confirm = Some(answering(Answer::Confirmed).0);
    server
        .dispatch(link_mark(&garden, &orchard.entry, "internal"))
        .unwrap();
    let again = server.dispatch(link_mark(&garden, &other, "internal"));
    assert_eq!(
        again.unwrap_err(),
        "that change already waits for confirmation"
    );
}

#[test]
fn a_network_this_computer_is_in_goes_by_its_own_mark_alone() {
    let (_fixture, mut server, garden, library) = linked();
    let theirs = entry(&server, &library);
    let own = "this computer has that network in its own list, and its mark there counts";
    let refused = server.dispatch(link_mark(&garden, &theirs, "external"));
    assert_eq!(refused.unwrap_err(), own);
    assert_eq!(one(&mut server, &garden), (true, true, None));

    // One it left goes by the mark the person makes then.
    server
        .dispatch(serde_json::json!({"v":1,"op":"network_leave","network":library}))
        .unwrap();
    let left = (true, false, Some("no_mark".into()));
    assert_eq!(one(&mut server, &garden), left);
    marked(&mut server, link_mark(&garden, &theirs, "internal")).unwrap();
    assert_eq!(one(&mut server, &garden), (true, true, None));
}

/// As internal beside one link and external beside another, it would join the two kinds.
#[test]
fn a_network_marked_for_another_link_loses_the_mark_it_had() {
    let (_fixture, mut server, garden, library) = both();
    let orchard = orchard(&mut server, &garden);
    marked(&mut server, link_mark(&garden, &orchard.entry, "internal")).unwrap();
    assert_eq!(asked_why(&mut server, &garden), None);

    mark(&mut server, &library, "external");
    let (_, ask) = stranger(&mut server, &library, &orchard.id());
    let other = ask.body.record.body.link_entry();
    let lines = question(&mut server, link_mark(&library, &other, "external"));
    let ends = format!(
        "Now: no mark for this link. Your mark of that network for the link {}, internal, ends",
        orchard.entry
    );
    assert!(lines.contains(&ends), "{lines:?}");
    assert_eq!(asked_why(&mut server, &garden), None, "not confirmed");
    marked(&mut server, link_mark(&library, &other, "external")).unwrap();
    assert_eq!(asked_why(&mut server, &library), None);
    assert_eq!(asked_why(&mut server, &garden), Some("no_mark".into()));
}

#[test]
fn the_question_says_that_the_other_network_was_external_here() {
    let (_fixture, mut server, garden, _) = both();
    let orchard = orchard(&mut server, &garden);
    let external = "It was marked external while this computer was in it.".to_owned();
    let asking = || link_mark(&garden, &orchard.entry, "internal");
    assert!(!question(&mut server, asking()).contains(&external));
    let mut index = server.fleet_db().unwrap();
    index
        .add_network(&orchard.id(), "orchard", Scope::External)
        .unwrap();
    index.leave_network(&orchard.id()).unwrap();
    drop(index);
    assert!(question(&mut server, asking()).contains(&external));
    let mut index = server.fleet_db().unwrap();
    index.forget_network(&orchard.id()).unwrap();
    drop(index);
    assert!(question(&mut server, asking()).contains(&external));
}

/// They may be a personal network's, left with no keys to know it by; a join is refused for them too.
#[test]
fn a_network_whose_rooms_nothing_is_known_of_takes_no_mark() {
    let (_fixture, mut server, garden, _) = both();
    let orchard = orchard(&mut server, &garden);
    let id = orchard.id();
    let mut index = server.fleet_db().unwrap();
    index.add_network(&id, "orchard", Scope::Internal).unwrap();
    drop(index);
    written(&mut server, room_network_open("create_room", "shed", &id)).unwrap();
    server.fleet_db().unwrap().leave_network(&id).unwrap();
    question(&mut server, link_mark(&garden, &orchard.entry, "internal"));
    server.fleet_db().unwrap().forget_network(&id).unwrap();
    let refused = server.dispatch(link_mark(&garden, &orchard.entry, "internal"));
    let unknown =
        "this computer still holds rooms of a network with that id, and not that network's keys";
    assert_eq!(refused.unwrap_err(), unknown);
}

/// Library was asked, and this computer left it and marked it from outside. Only a member of the
/// asked network could ask, so nothing is signed or handed over for that ask.
#[test]
fn an_ask_to_a_network_this_computer_left_is_not_brought_back_by_a_mark() {
    for agreed in [false, true] {
        let (_fixture, mut server, garden, library) = both();
        request(&mut server, &garden, &library).unwrap();
        let theirs = entry(&server, &library);
        let asks = server.network_store(&garden).unwrap().open_link_asks();
        let asks = asks.unwrap().into_iter();
        let read_before: Vec<_> = asks
            .map(|(other, ask)| ((garden.clone(), other), ask))
            .collect();
        assert_eq!(read_before.len(), 1);
        if agreed {
            round(&mut server);
            let (asker, asking) = (key(&server, &library), entry(&server, &garden));
            answer(&mut server, "accept", &library, &asker, &asking).unwrap();
        }
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_leave","network":library}))
            .unwrap();
        let mut index = server.fleet_db().unwrap();
        index
            .set_link_mark(&library, &theirs, Scope::Internal)
            .unwrap();
        drop(index);
        assert_eq!(asked_why(&mut server, &garden), Some("no_mark".into()));
        let path = server.index_file().unwrap();
        let index = FleetDb::open_existing(&path).unwrap();
        let marks = link_ops::Marks {
            index: &index,
            index_path: &path,
        };
        let sync = server.network_sync().unwrap();
        server.network_links_for_test().handed = None;
        assert_eq!(sync.settle(&marks, &garden), Ok(()));
        assert_eq!(list(&mut server, &garden).0, [], "nothing is signed");
        if !agreed {
            sync.hand_asks(&marks, read_before);
            assert_eq!(server.network_links_for_test().handed, None, "not tried");
        }
    }
}

#[test]
fn a_mark_of_another_network_is_refused_before_the_alert() {
    let (_fixture, mut server, garden, _) = both();
    let orchard = orchard(&mut server, &garden);
    let home = founded(&mut server, "home", "personal");
    let nowhere = "ab".repeat(32);
    let (confirm, asked) = answering(Answer::Confirmed);
    server.confirm = Some(confirm);
    let kind = "a network's scope is internal or external";
    for (network, entry, scope, refused) in [
        (&garden, &nowhere, "internal", NOT_LINKED),
        (&garden, &orchard.entry, "personal", kind),
        (&garden, &orchard.entry, "public", "not a scope"),
        (&nowhere, &orchard.entry, "internal", "no such network"),
        (&home, &orchard.entry, "internal", NOT_LINKED),
    ] {
        let answer = server.dispatch(link_mark(network, entry, scope));
        assert_eq!(answer.unwrap_err(), refused);
    }
    let mut index = server.fleet_db().unwrap();
    index.set_shared_computer(true).unwrap();
    drop(index);
    let shared = server.dispatch(link_mark(&garden, &orchard.entry, "internal"));
    assert_eq!(shared.unwrap_err(), SHARED);
    assert!(server.settle_confirmations().is_empty());
    assert!(asked.lock().unwrap().is_empty());
}

/// The question names the founder the link is for, so there is none without that founder's record.
#[test]
fn a_link_whose_network_is_not_known_here_can_not_be_marked() {
    let (_fixture, mut server, garden, _) = both();
    let orchard = orchard(&mut server, &garden);
    marked(&mut server, link_mark(&garden, &orchard.entry, "internal")).unwrap();
    answer(
        &mut server,
        "accept",
        &garden,
        &orchard.cedar,
        &orchard.entry,
    )
    .unwrap();
    let path = network_store_path(&server.index_file().unwrap(), &garden).unwrap();
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute("DELETE FROM linked_networks", []).unwrap();
    let unknown = server.dispatch(link_mark(&garden, &orchard.entry, "external"));
    assert_eq!(unknown.unwrap_err(), NO_RECORD);
}

/// The newest record names a founder the link isn't for, so the question can't show it as the link's.
#[test]
fn a_link_whose_network_has_another_founder_since_can_not_be_marked() {
    let (_fixture, mut server, garden, _) = both();
    let mut orchard = orchard(&mut server, &garden);
    marked(&mut server, link_mark(&garden, &orchard.entry, "internal")).unwrap();
    answer(
        &mut server,
        "accept",
        &garden,
        &orchard.cedar,
        &orchard.entry,
    )
    .unwrap();
    orchard.sign(&server, &garden);
    let lines = question(&mut server, link_mark(&garden, &orchard.entry, "external"));
    assert!(!lines.iter().any(|line| line.starts_with("It asked")));
    let ask = orchard.recovers(&server, &garden);
    let ended = (false, false, Some("not_agreed".into()));
    assert_eq!(one(&mut server, &garden), ended);
    let refused = server.dispatch(link_mark(&garden, &orchard.entry, "external"));
    assert_eq!(refused.unwrap_err(), NO_RECORD);

    // The new founder asks: that link would take the ended one's place, so nothing speaks against it.
    let mut store = server.network_store(&garden).unwrap();
    let cedar = orchard.cedar.parse().unwrap();
    assert_eq!(store.take_link_ask(&ask, &cedar), Ok(true));
    let new = ask.body.record.body.link_entry();
    let lines = question(&mut server, link_mark(&garden, &new, "internal"));
    let against = lines
        .iter()
        .any(|line| line.contains("can't link with both"));
    assert!(!against, "{lines:?}");
    marked(&mut server, link_mark(&garden, &new, "internal")).unwrap();
    let (links, asks) = answer(&mut server, "accept", &garden, &orchard.cedar, &new).unwrap();
    assert_eq!((links.len(), asks.len()), (1, 0));
    assert_eq!(links[0].entry, new);
}

#[test]
fn a_mark_whose_question_changed_while_it_was_asked_is_not_made() {
    let (_fixture, mut server, garden, _) = both();
    let orchard = orchard(&mut server, &garden);
    server.confirm = Some(answering(Answer::Confirmed).0);
    server
        .dispatch(link_mark(&garden, &orchard.entry, "internal"))
        .unwrap();
    let mut index = server.fleet_db().unwrap();
    index.set_network_scope(&garden, Scope::External).unwrap();
    drop(index);
    let settled = server.settle_confirmations().remove(0);
    let moved = "the mark changed while you were asked; ask again";
    assert_eq!(settled.unwrap_err(), moved);
    assert_eq!(asked_why(&mut server, &garden), Some("no_mark".into()));

    // This computer joined it meanwhile, so it has its own mark now.
    server
        .dispatch(link_mark(&garden, &orchard.entry, "internal"))
        .unwrap();
    let mut index = server.fleet_db().unwrap();
    index
        .add_network(&orchard.id(), "orchard", Scope::External)
        .unwrap();
    drop(index);
    let settled = server.settle_confirmations().remove(0);
    let own = "this computer has that network in its own list, and its mark there counts";
    assert_eq!(settled.unwrap_err(), own);
}

#[test]
fn marking_another_network_does_not_take_the_founder() {
    let (_source, _home, mut member, joined, _) = member_and_founder();
    member.confirm = Some(answering(Answer::Confirmed).0);
    let nothing = member.dispatch(link_mark(&joined, &"ab".repeat(32), "internal"));
    assert_eq!(
        nothing.unwrap_err(),
        NOT_LINKED,
        "not that it isn't the founder"
    );
}

#[test]
fn another_network_is_marked_at_the_command_line_while_radio_is_stopped() {
    let (fixture, mut server, garden, _) = both();
    let orchard = orchard(&mut server, &garden);
    let stopped = Stopped {
        socket: fixture.socket(),
        rooms_db: fixture.db(),
        link_dir: server.link_dir.clone().unwrap(),
        fleet_db: server.fleet_db_path.clone().unwrap(),
    };
    let request = || Request::NetworkLinkMark {
        network: garden.clone(),
        entry: orchard.entry.clone(),
        scope: "internal".into(),
    };
    drop(server);
    let mut index = FleetDb::open(&stopped.fleet_db).unwrap();
    index.set_shared_computer(true).unwrap();
    drop(index);
    let refused = stopped.change_mark(request(), |_| panic!("asked"));
    assert_eq!(refused.unwrap_err(), SHARED);
    let mut index = FleetDb::open(&stopped.fleet_db).unwrap();
    index.set_shared_computer(false).unwrap();
    drop(index);
    let refused = stopped.change_mark(request(), |_| false);
    assert_eq!(refused.unwrap_err(), "nothing was changed");
    let answer = stopped.change_mark(request(), |question| {
        assert!(question.starts_with("Change your mark of another network?\n\nNetwork: "));
        assert!(question.contains("\nNow: no mark\nNew: internal\n"));
        true
    });
    let asks = answer.unwrap().network_link_asks.unwrap();
    assert_eq!(asks[0].why_not, None);
}
