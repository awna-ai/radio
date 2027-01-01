//! Names and vouches over the socket: what each op signs, refuses and answers, and that a signed one
//! reaches the other computers.
use super::*;
use radio_client::NetworkParticipant;
use radio_link::participant::Record;

const NOT_AN_ADMITTER: &str = "only the founder or an admitter does that";

fn change(server: &mut Server, request: serde_json::Value) -> Result<NetworkParticipant, String> {
    let answer = server.stepped(request)?;
    assert_eq!(answer.network_participants, None);
    Ok(answer.network_participant.unwrap())
}

fn name(server: &mut Server, network: &str, name: &str) -> Result<NetworkParticipant, String> {
    let request = serde_json::json!({"v":1,"op":"network_name_set","network":network,"name":name});
    change(server, request)
}

fn vouch(
    server: &mut Server,
    network: &str,
    computer: &str,
    name: &str,
) -> Result<NetworkParticipant, String> {
    change(
        server,
        serde_json::json!({
            "v":1,"op":"network_vouch","network":network,"computer":computer,"name":name
        }),
    )
}

fn take_back(
    server: &mut Server,
    network: &str,
    computer: &str,
) -> Result<NetworkParticipant, String> {
    change(
        server,
        serde_json::json!({
            "v":1,"op":"network_vouch_remove","network":network,"computer":computer
        }),
    )
}

fn page(
    server: &mut Server,
    network: &str,
    fields: serde_json::Value,
) -> Result<Vec<NetworkParticipant>, String> {
    let mut request = serde_json::json!({"v":1,"op":"network_participant_list","network":network});
    let fields = fields.as_object().unwrap().clone();
    request.as_object_mut().unwrap().extend(fields);
    let answer = server.dispatch(request)?;
    assert_eq!(answer.network_participant, None);
    Ok(answer.network_participants.unwrap())
}

pub(super) fn list(server: &mut Server, network: &str) -> Vec<NetworkParticipant> {
    page(server, network, serde_json::json!({})).unwrap()
}

/// What a list says of one computer.
fn of(listed: Vec<NetworkParticipant>, computer: &str) -> NetworkParticipant {
    listed
        .into_iter()
        .find(|participant| participant.computer == computer)
        .unwrap()
}

/// Its name, and whose vouch for it counts.
fn shown(one: NetworkParticipant) -> (Option<String>, Option<String>) {
    (one.participant.name, one.participant.vouched_by)
}

/// Every name and vouch this computer keeps for the network, as signed.
fn signed(server: &Server, network: &str) -> Vec<Record> {
    let db = server.network_store(network).unwrap();
    db.participant_page(0).unwrap().records
}

pub(super) fn put_name(server: &Server, network: &str, key: &radio_link::SecretKey, name: &str) {
    let body = radio_link::participant::NameBody {
        network: network.into(),
        key: key.public().to_string(),
        version: 1,
        name: name.into(),
    };
    let record = Record::Name(radio_link::participant::sign_name(body, key));
    let mut db = server.network_store(network).unwrap();
    assert_eq!(db.apply_participant(&record, &key.public()), Ok(true));
}

#[test]
fn a_name_is_signed_cleaned_and_listed_and_the_same_one_signs_nothing() {
    let (_fixture, mut server, network, own, cedar) = invite_fixture();
    let before = list(&mut server, &network);
    assert_eq!(before.len(), 2);
    let cedar = of(before.clone(), &cedar.public().to_string());
    let ours = of(before, &own);
    assert!(ours.own && !cedar.own);
    assert_eq!(ours.participant.fingerprint, own[..16]);
    assert!(!ours.participant.same_fingerprint);
    assert_eq!(shown(ours), (None, None));

    let named = name(&mut server, &network, "  wren \t of the orchard ").unwrap();
    assert_eq!(
        named.participant.name.as_deref(),
        Some("wren of the orchard")
    );
    assert_eq!(of(list(&mut server, &network), &own), named);
    let kept = signed(&server, &network);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].signer(), own);

    let again = name(&mut server, &network, "wren of the orchard");
    assert_eq!(again, Ok(named));
    assert_eq!(signed(&server, &network), kept);
    for not_a_name in ["", "  ", "wr\u{200b}en", &"a".repeat(65)] {
        let answer = name(&mut server, &network, not_a_name);
        assert_eq!(answer, Err("not a display name".into()), "{not_a_name:?}");
    }
    assert_eq!(signed(&server, &network), kept);
}

#[test]
fn a_vouch_counts_for_the_name_shown_until_it_is_taken_back() {
    let (_fixture, mut server, network, own, cedar_key) = invite_fixture();
    let cedar = cedar_key.public().to_string();
    let changed = Err("that computer shows another name".into());
    assert_eq!(vouch(&mut server, &network, &cedar, "cedar"), changed);
    put_name(&server, &network, &cedar_key, "cedar");
    let unverified = (Some("cedar".into()), None);
    let listed = of(list(&mut server, &network), &cedar);
    assert_eq!(shown(listed), unverified, "a name is only its own word");

    assert_eq!(vouch(&mut server, &network, &cedar, "maple"), changed);
    let vouched = vouch(&mut server, &network, &cedar, "cedar").unwrap();
    assert_eq!(vouched.computer, cedar);
    assert_eq!(shown(vouched), (Some("cedar".into()), Some(own)));
    let kept = signed(&server, &network);
    vouch(&mut server, &network, &cedar, "cedar").unwrap();
    assert_eq!(signed(&server, &network), kept, "a repeat signs nothing");

    let without = take_back(&mut server, &network, &cedar).unwrap();
    assert_eq!(shown(without), unverified);
    let kept = signed(&server, &network);
    take_back(&mut server, &network, &cedar).unwrap();
    assert_eq!(signed(&server, &network), kept);
}

#[test]
fn a_vouch_never_given_cannot_be_taken_back() {
    let (_fixture, mut server, network, _own, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    let answer = take_back(&mut server, &network, &cedar);
    assert_eq!(answer, Err("nothing to take back".into()));
}

#[test]
fn two_keys_that_start_the_same_are_listed_whole_and_flagged() {
    let (fixture, mut server, network, own, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    let twin = format!("{}{}", &cedar[..16], "0".repeat(48));
    let store = fixture.0.join("networks").join(format!("{network}.db"));
    rusqlite::Connection::open(store)
        .unwrap()
        .execute(
            "INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added)
            VALUES (?1, 'twin', 'accepted', NULL, 0, '[]', 0)",
            [&twin],
        )
        .unwrap();
    let listed = list(&mut server, &network);
    for key in [&cedar, &twin] {
        let one = of(listed.clone(), key).participant;
        assert_eq!((&one.fingerprint, one.same_fingerprint), (key, true));
    }
    assert!(!of(listed, &own).participant.same_fingerprint);
}

/// Every key of a network, in pages of one and in one of the largest.
#[test]
fn the_list_is_read_in_pages_and_the_flags_are_the_whole_networks() {
    let (_fixture, mut server, network, _own, cedar_key) = invite_fixture();
    put_name(&server, &network, &cedar_key, "Wren");
    name(&mut server, &network, "wren").unwrap();
    let whole = list(&mut server, &network);
    let first = page(&mut server, &network, serde_json::json!({"limit":1})).unwrap();
    assert_eq!(first, whole[..1]);
    let after = &first[0].computer;
    for rest in [
        serde_json::json!({"after":after,"limit":1000}),
        serde_json::json!({"after":after}),
    ] {
        let second = page(&mut server, &network, rest).unwrap();
        assert_eq!(second, whole[1..]);
        assert!(second[0].participant.duplicate_name);
    }
    let last = serde_json::json!({"after":whole[1].computer});
    assert_eq!(page(&mut server, &network, last), Ok(vec![]));
    for limit in [0, 1001] {
        let answer = page(&mut server, &network, serde_json::json!({"limit":limit}));
        assert_eq!(answer, Err("not a limit".into()), "{limit}");
    }
}

#[test]
fn the_largest_page_of_participants_fits_the_client_cap() {
    let one = NetworkParticipant {
        computer: "a".repeat(64),
        own: true,
        participant: radio_client::Participant {
            fingerprint: "a".repeat(64),
            same_fingerprint: true,
            name: Some("\"".repeat(radio_link::participant::NAME_MAX)),
            vouched_by: Some("a".repeat(64)),
            duplicate_name: true,
            network: Some("a".repeat(64)),
        },
    };
    let answer = Response {
        network_participants: Some(vec![one; name_ops::PAGE_MAX]),
        ..success()
    };
    assert!(fits_the_client(&answer));
}

#[test]
fn a_vouch_refuses_a_stranger_itself_and_a_key_that_is_none() {
    let (_fixture, mut server, network, own, _cedar) = invite_fixture();
    let stranger = radio_link::SecretKey::generate().public().to_string();
    let upper = own.to_uppercase();
    for (computer, refusal) in [
        (stranger.as_str(), "not a member"),
        (own.as_str(), "nobody vouches for themselves"),
        ("cedar", "not a computer key"),
        (upper.as_str(), "not a computer key"),
    ] {
        let given = vouch(&mut server, &network, computer, "wren");
        assert_eq!(given, Err(refusal.into()), "{computer}");
        let taken = take_back(&mut server, &network, computer);
        assert_eq!(taken, Err(refusal.into()), "{computer}");
    }
    assert!(signed(&server, &network).is_empty());
}

#[test]
fn two_names_that_read_the_same_are_flagged_on_both() {
    let (_fixture, mut server, network, own, cedar_key) = invite_fixture();
    put_name(&server, &network, &cedar_key, "Wren");
    let named = name(&mut server, &network, "wren").unwrap();
    assert!(named.participant.duplicate_name);
    let cedar = of(list(&mut server, &network), &cedar_key.public().to_string());
    assert!(cedar.participant.duplicate_name);
    let named = name(&mut server, &network, "maple").unwrap();
    assert_eq!(named.computer, own);
    let listed = list(&mut server, &network);
    assert!(listed.iter().all(|one| !one.participant.duplicate_name));
}

#[test]
fn the_personal_network_a_left_one_and_an_unknown_one_sign_nothing() {
    let (_fixture, mut server, network, _own, cedar_key) = invite_fixture();
    let cedar = cedar_key.public().to_string();
    let personal = server
        .dispatch(serde_json::json!({"v":1,"op":"fleet_init","name":"home"}))
        .unwrap()
        .fleet
        .unwrap()
        .id;
    let every = |server: &mut Server, network: &str| {
        [
            name(server, network, "wren"),
            vouch(server, network, &cedar, "cedar"),
            take_back(server, network, &cedar),
        ]
    };
    let listing = |server: &mut Server, network: &str| page(server, network, serde_json::json!({}));
    let refusal = "the personal network's computers go by their own names";
    for answer in every(&mut server, &personal) {
        assert_eq!(answer, Err(refusal.into()));
    }
    assert_eq!(listing(&mut server, &personal), Err(refusal.into()));
    for answer in every(&mut server, "unknown") {
        assert_eq!(answer, Err("no such network".into()));
    }
    assert_eq!(
        listing(&mut server, "unknown"),
        Err("no such network".into())
    );

    put_name(&server, &network, &cedar_key, "cedar");
    server
        .stepped(serde_json::json!({"v":1,"op":"network_leave","network":network}))
        .unwrap();
    for answer in every(&mut server, &network) {
        assert_eq!(answer, Err("that network was left".into()));
    }
    // Its rooms can still be read, so who wrote them can still be asked.
    let listed = list(&mut server, &network);
    assert_eq!(listed.len(), 2);
    assert_eq!(shown(of(listed, &cedar)), (Some("cedar".into()), None));
}

/// A moderator's removal leaves the network's record here, and the founder's own takes it away.
#[test]
fn a_removed_computer_signs_nothing_and_still_lists_the_others() {
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let network = fixture.network.clone();
    let member = fixture.member_key.public().to_string();
    let founder = fixture.founder_key.public().to_string();
    let removal = serde_json::json!({
        "v":1,"op":"network_moderate","network":network,"act":{"kind":"remove","computer":member}
    });
    fixture.founder.dispatch(removal).unwrap();
    fixture.wait_for(|| {
        let (db, _) = fixture.member.network_store_and_key(&network).unwrap();
        !db.network_members().unwrap().contains(&member)
    });
    let refused = name(&mut fixture.member, &network, "birch");
    let removed = "this computer was removed from that network";
    assert_eq!(refused, Err(removed.into()));
    let listed = list(&mut fixture.member, &network);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].computer, founder);

    let mut fixture = moderation_tests::removed_member();
    let network = fixture.network.clone();
    let refused = name(&mut fixture.member, &network, "birch");
    assert_eq!(refused, Err(removed.into()));
    assert_eq!(
        page(&mut fixture.member, &network, serde_json::json!({})),
        Ok(vec![])
    );
}

#[test]
fn names_and_vouches_reach_the_other_computers() {
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let network = fixture.network.clone();
    let member = fixture.member_key.public().to_string();
    let founder = fixture.founder_key.public().to_string();
    let vouched = vouch(&mut fixture.member, &network, &founder, "wren");
    assert_eq!(vouched, Err(NOT_AN_ADMITTER.into()));

    name(&mut fixture.member, &network, "birch").unwrap();
    fixture.wait_for(|| signed(&fixture.founder, &network).len() == 1);
    let listed = of(list(&mut fixture.founder, &network), &member);
    assert_eq!(shown(listed), (Some("birch".into()), None));

    vouch(&mut fixture.founder, &network, &member, "birch").unwrap();
    fixture.wait_for(|| signed(&fixture.member, &network).len() == 2);
    let listed = of(list(&mut fixture.member, &network), &member);
    assert_eq!(shown(listed), (Some("birch".into()), Some(founder)));
    take_back(&mut fixture.founder, &network, &member).unwrap();
    fixture.wait_for(|| {
        let (db, _) = fixture.member.network_store_and_key(&network).unwrap();
        db.participants()
            .unwrap()
            .iter()
            .all(|one| one.vouched_by.is_none())
    });
}

/// A founder that holds the pushes of its names and vouches back, and a member whose start-up read is
/// done, so nothing else brings it one for minutes.
fn held_names() -> RecordPushFixture {
    let fixture = RecordPushFixture::with_relay_count(1);
    fixture.wait_for(|| {
        let links = fixture.member.network_links_for_test();
        links.moderation_rounds_for_test(&fixture.network) >= 1
    });
    fixture
        .founder
        .network_links_for_test()
        .hold_for_test::<Record>(&fixture.network);
    fixture
}

fn waiting(fixture: &RecordPushFixture) -> Option<Vec<Record>> {
    let mut links = fixture.founder.network_links_for_test();
    links.waiting_for_test(&fixture.network)
}

/// An app that changes a name while a push runs uses up none of what the members take but for the
/// last one, and one that sets the same again uses up nothing.
#[test]
fn what_is_signed_while_a_push_runs_goes_after_it_the_newest_of_each_only() {
    let mut fixture = held_names();
    let network = fixture.network.clone();
    let member = fixture.member_key.public().to_string();
    for new in ["wren", "maple", "cedar"] {
        name(&mut fixture.founder, &network, new).unwrap();
        assert_eq!(waiting(&fixture), Some(signed(&fixture.founder, &network)));
    }
    put_name(&fixture.founder, &network, &fixture.member_key, "birch");
    vouch(&mut fixture.founder, &network, &member, "birch").unwrap();
    let both = waiting(&fixture).unwrap();
    assert_eq!(both.len(), 2, "a vouch does not replace the name");

    let sync = fixture.founder.network_sync().unwrap();
    assert!(network_links::hand_over_waiting::<Record>(&sync, &network));
    let held = signed(&fixture.member, &network);
    assert!(both.iter().all(|record| held.contains(record)));
    name(&mut fixture.founder, &network, "cedar").unwrap();
    vouch(&mut fixture.founder, &network, &member, "birch").unwrap();
    assert_eq!(waiting(&fixture), Some(vec![]), "signed already");
    assert!(!network_links::hand_over_waiting::<Record>(&sync, &network));
    assert_eq!(waiting(&fixture), None, "the push ended");
}

#[test]
fn a_removal_has_a_push_apart_from_the_names() {
    let mut fixture = held_names();
    let network = fixture.network.clone();
    let member = fixture.member_key.public().to_string();
    let removal = serde_json::json!({
        "v":1,"op":"network_moderate","network":network,"act":{"kind":"remove","computer":member}
    });
    fixture.founder.dispatch(removal).unwrap();
    fixture.wait_for(|| {
        let (db, _) = fixture.member.network_store_and_key(&network).unwrap();
        !db.network_members().unwrap().contains(&member)
    });
    assert_eq!(waiting(&fixture), Some(vec![]), "the names are still held");
}

fn computers(server: &mut Server, network: &str) -> Vec<Computer> {
    let list = serde_json::json!({"v":1,"op":"network_computer_list","network":network});
    server.dispatch(list).unwrap().computers.unwrap()
}

fn computer_of(server: &mut Server, network: &str, key: &radio_link::SecretKey) -> Computer {
    let id = key.public().to_string();
    let mut computers = computers(server, network).into_iter();
    computers.find(|one| one.id == id).unwrap()
}

/// A computer that waits to be let in, and asked under `name`.
fn waits_as(server: &mut Server, network: &str, name: &str) -> radio_link::SecretKey {
    let key = network_waiter(server, network, "cedar");
    let chosen = radio_link::participant::own_name(&key, network, name, 1.0).unwrap();
    let mut db = server.network_store(network).unwrap();
    assert_eq!(db.keep_join_name(&key.public(), &chosen), Ok(true));
    key
}

fn let_in(server: &mut Server, network: &str, key: &radio_link::SecretKey) {
    let accept = serde_json::json!({
        "v":1,"op":"network_computer_accept","network":network,"computer":key.public().to_string()
    });
    server.dispatch(accept).unwrap();
}

#[test]
fn a_waiting_computer_is_listed_by_its_fingerprint_and_the_name_it_asked_with() {
    let (_fixture, mut server, network, _own, cedar) = invite_fixture();
    put_name(&server, &network, &cedar, "Wren");
    let named = waits_as(&mut server, &network, "wren");
    let nameless = network_waiter(&mut server, &network, "cedar");

    let one = computer_of(&mut server, &network, &named);
    assert_eq!(one.state, "pending");
    let called = radio_link::wire::short_name(&one.id);
    assert_eq!(
        one.name,
        Some(called),
        "a computer name, not the chosen one"
    );
    let one = one.participant.unwrap();
    assert_eq!(one.fingerprint, named.public().to_string()[..16]);
    assert_eq!(one.name.as_deref(), Some("wren"));
    assert!(one.duplicate_name, "it reads as a member's");
    assert_eq!(one.vouched_by, None);
    let one = computer_of(&mut server, &network, &nameless);
    let one = one.participant.unwrap();
    assert_eq!(one.fingerprint, nameless.public().to_string()[..16]);
    assert_eq!((one.name, one.duplicate_name), (None, false));
    let member = computer_of(&mut server, &network, &cedar);
    assert_eq!(member.participant, None, "a member is in the participants");
    assert_eq!(list(&mut server, &network).len(), 2, "no waiting one is");

    let_in(&mut server, &network, &named);
    let key = named.public().to_string();
    assert_eq!(
        shown(of(list(&mut server, &network), &key)),
        (Some("wren".into()), None)
    );
    let listed = computer_of(&mut server, &network, &named);
    assert_eq!(listed.participant, None);
}

/// A network that was left keeps its store, and who waited there when it was.
#[test]
fn a_left_network_still_lists_who_waited() {
    let (_fixture, mut server, network, _own, _cedar) = invite_fixture();
    let named = waits_as(&mut server, &network, "wren");
    server
        .stepped(serde_json::json!({"v":1,"op":"network_leave","network":network}))
        .unwrap();
    let one = computer_of(&mut server, &network, &named);
    assert_eq!(one.participant.unwrap().name.as_deref(), Some("wren"));
}

#[test]
fn letting_a_computer_in_hands_its_name_to_the_others() {
    let mut fixture = held_names();
    let network = fixture.network.clone();
    let nameless = network_waiter(&mut fixture.founder, &network, "cedar");
    let_in(&mut fixture.founder, &network, &nameless);
    assert_eq!(waiting(&fixture), Some(vec![]));
    let named = waits_as(&mut fixture.founder, &network, "wren");
    assert_eq!(waiting(&fixture), Some(vec![]), "not before it is let in");
    let_in(&mut fixture.founder, &network, &named);
    let handed = waiting(&fixture).unwrap();
    assert_eq!(handed, signed(&fixture.founder, &network));
    assert_eq!(handed[0].signer(), named.public().to_string());
}

#[test]
fn a_join_asks_with_the_name_and_shows_it_once_let_in() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let mut joiner = source.joiner(&fixture);
    let network = source.code.network.clone();
    let asked = source.ask_as(&mut joiner, "  Lee \t Park ").unwrap();
    assert_eq!(asked.waiting, Some(true));
    let waiting = source.db.lock().unwrap().waiting_participants().unwrap();
    let names: Vec<_> = waiting.into_values().map(|one| one.name).collect();
    assert_eq!(names, [Some("Lee Park".to_owned())]);

    source.accept();
    let joined = source.ask_as(&mut joiner, "Lee Park").unwrap();
    assert!(joined.network.is_some());
    let own = list(&mut joiner, &network)
        .into_iter()
        .find(|one| one.own)
        .unwrap();
    assert_eq!(shown(own), (Some("Lee Park".into()), None));
}

#[test]
fn a_join_that_names_nobody_shows_no_name() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let mut joiner = source.joiner(&fixture);
    let network = source.code.network.clone();
    source.ask(&mut joiner).unwrap();
    source.accept();
    source.ask(&mut joiner).unwrap();
    let listed = list(&mut joiner, &network);
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().all(|one| one.participant.name.is_none()));
}

#[test]
fn a_join_under_no_display_name_or_into_the_personal_network_asks_nobody() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let mut joiner = source
        .joiner(&fixture)
        .with_network_ask(Arc::new(|_, _, _, _, _, _| panic!("the ask must not run")));
    let before = network_tables(&fixture.0.join("fleet.db"));
    for not_a_name in ["", "  ", "wr\u{200b}en", &"a".repeat(65)] {
        let answer = source.ask_as(&mut joiner, not_a_name);
        assert_eq!(answer.unwrap_err(), "not a display name", "{not_a_name:?}");
    }
    let key = radio_link::SecretKey::generate();
    let hints = radio_link::code::Hints {
        direct: vec!["127.0.0.1:9".parse().unwrap()],
    };
    let personal = radio_link::code::JoinCode::new("ab".repeat(32), key.public(), hints).unwrap();
    let join = serde_json::json!({
        "v":1,"op":"network_join","code":personal.encode(),"name":"Lee Park"
    });
    let refused = "the personal network's computers go by their own names";
    assert_eq!(joiner.dispatch(join).unwrap_err(), refused);
    assert_eq!(network_tables(&fixture.0.join("fleet.db")), before);
    assert!(!fixture.0.join("link/joining").exists());
}

fn block(server: &mut Server, network: &str, computer: &str) -> Result<Response, String> {
    server.dispatch(serde_json::json!({
        "v":1,"op":"network_computer_block","network":network,"computer":computer
    }))
}

#[test]
fn a_computer_that_waits_is_refused_here_and_can_still_be_let_in() {
    let (_fixture, mut server, network, _own, cedar) = invite_fixture();
    let lee = waits_as(&mut server, &network, "Lee Park");
    let twin = waits_as(&mut server, &network, "lee park");
    let id = lee.public().to_string();
    let answer = block(&mut server, &network, &id).unwrap();
    assert_eq!(answer.network.unwrap().id, network);
    let refused = answer.computer.unwrap();
    assert_eq!(
        (refused.id.as_str(), refused.state.as_str()),
        (id.as_str(), "blocked")
    );
    let listed = computer_of(&mut server, &network, &lee);
    assert_eq!(listed.state, "blocked");
    let shown = listed.participant.expect("whom this computer refused");
    assert_eq!(shown.name.as_deref(), Some("Lee Park"));
    let waiting = computer_of(&mut server, &network, &twin);
    assert!(!waiting.participant.unwrap().duplicate_name);
    // Nobody is told, and it is no member.
    assert!(
        list(&mut server, &network)
            .iter()
            .all(|one| one.computer != id)
    );

    let_in(&mut server, &network, &lee);
    assert_eq!(computer_of(&mut server, &network, &lee).state, "accepted");
    let not_waiting = Err("that computer is not waiting to join here".into());
    for member in [&lee, &cedar] {
        let answer = block(&mut server, &network, &member.public().to_string());
        assert_eq!(answer, not_waiting);
        assert_eq!(computer_of(&mut server, &network, member).state, "accepted");
    }
}

#[test]
fn nobody_is_refused_in_a_network_that_was_left() {
    let (_fixture, mut server, network, _own, _cedar) = invite_fixture();
    let lee = waits_as(&mut server, &network, "Lee Park");
    server
        .stepped(serde_json::json!({"v":1,"op":"network_leave","network":network}))
        .unwrap();
    let answer = block(&mut server, &network, &lee.public().to_string());
    assert_eq!(answer, Err("that network was left".into()));
}

fn admits(server: &mut Server, network: &str) -> Option<bool> {
    let listed = server
        .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
        .unwrap();
    let mut networks = listed.networks.unwrap().into_iter();
    networks.find(|one| one.id == network).unwrap().admits
}

#[test]
fn the_list_says_whether_this_computer_lets_others_in() {
    let (_fixture, mut server, network, _own, _cedar) = invite_fixture();
    let personal = server
        .dispatch(serde_json::json!({"v":1,"op":"fleet_init","name":"home"}))
        .unwrap()
        .fleet
        .unwrap()
        .id;
    assert_eq!(admits(&mut server, &network), Some(true), "its founder");
    assert_eq!(admits(&mut server, &personal), None);
    server
        .stepped(serde_json::json!({"v":1,"op":"network_leave","network":network}))
        .unwrap();
    assert_eq!(admits(&mut server, &network), None, "it left");
}

#[test]
fn a_member_lets_others_in_once_the_founder_names_it() {
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let network = fixture.network.clone();
    let member = fixture.member_key.public().to_string();
    assert_eq!(admits(&mut fixture.member, &network), Some(false));
    assert_eq!(admits(&mut fixture.founder, &network), Some(true));
    fixture
        .founder
        .dispatch(serde_json::json!({
            "v":1,"op":"network_admitter_add","network":network,"computer":member
        }))
        .unwrap();
    fixture.wait_for(|| {
        let store = fixture.member.network_store(&network).unwrap();
        store.admits() == Ok(true)
    });
    assert_eq!(admits(&mut fixture.member, &network), Some(true));
}

#[test]
fn a_computer_is_refused_over_the_running_link_too() {
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let network = fixture.network.clone();
    let lee = network_waiter(&mut fixture.founder, &network, "cedar");
    let id = lee.public().to_string();
    let answer = block(&mut fixture.founder, &network, &id).unwrap();
    assert_eq!(answer.computer.unwrap().state, "blocked");
    let listed = computer_of(&mut fixture.founder, &network, &lee);
    assert_eq!(listed.state, "blocked");
    let member = fixture.member_key.public().to_string();
    let answer = block(&mut fixture.founder, &network, &member);
    assert_eq!(
        answer,
        Err("that computer is not waiting to join here".into())
    );
}
