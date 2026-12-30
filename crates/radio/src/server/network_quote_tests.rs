//! Quotes brought into the rooms of a network: the person's own, or an internal one others are in.
use super::blocks_tests::status_conversation;
use super::human_post_tests::{cached_room, refusals, waits};
use super::quote_tests::{fenced, garden_party, numbers, person};
use super::*;
use radio_client::Quote;
use radio_link::fleet_db::Scope;
use serde_json::{Value, json};

/// A quote of `messages` of `cedar`, a room of an external network, into `room` of `network`.
fn quote_into(room: &str, network: &str, messages: &[u64], ticked: bool) -> Value {
    json!({
        "v":1,"op":"quote_post","from":"cedar","messages":messages,"room":room,"network":network,
        "author":person(),"assistants_may_read":ticked
    })
}

/// What `read` answers `reader` of `room`.
fn answer(server: &mut Server, room: &str, reader: Option<Value>) -> Value {
    let mut read = json!({"v":1,"op":"read","room":room,"networks":true});
    if let Some(reader) = reader {
        read["reader"] = reader;
    }
    serde_json::to_value(server.dispatch(read).unwrap()).unwrap()
}

/// The last message of `room` as `reader` gets it.
fn last(server: &mut Server, room: &str, reader: Option<Value>) -> Value {
    let answer = answer(server, room, reader);
    answer["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone()
}

/// `room` of `network`, homed on another computer whose posts are assistants' and kept here.
fn kept_here(server: &mut Server, network: &str, room: &str) {
    cached_room(server, network, room, now().unwrap());
}

/// An external network's room `cedar` on `server`, with a post by an assistant and one by the person,
/// who gave no name of their own and goes by this computer's.
fn cedar_on(server: &mut Server) {
    let outside = "ab".repeat(32);
    let known = server
        .fleet_db()
        .unwrap()
        .add_network(&outside, "orchard", Scope::External);
    known.unwrap();
    let (host, at) = (server.host.clone(), now().unwrap());
    let store = &mut server.store;
    store
        .create_room("cedar", &host, "Orchard", at, &outside)
        .unwrap();
    for (author, body) in [
        (Author::member("helper", "wren"), "Sorrel comes back"),
        (Author::human(&host), "Kale did not"),
    ] {
        store.post("cedar", &host, &author, body, at).unwrap();
    }
}

fn mark(server: &mut Server, network: &str, scope: Scope) {
    let mut db = server.fleet_db().unwrap();
    db.set_network_scope(network, scope).unwrap();
}

/// Two linked computers whose network both people marked internal, each with an external room.
fn meadow() -> RecordPushFixture {
    let mut fixture = status_conversation();
    let network = fixture.network.clone();
    for server in [&mut fixture.founder, &mut fixture.member] {
        mark(server, &network, Scope::Internal);
        cedar_on(server);
        server.confirm = Some(answering(Answer::Confirmed).0);
    }
    fixture
}

fn held(server: &Server) -> usize {
    messages(server, "garden").len()
}

#[test]
fn every_quote_into_an_internal_network_waits_for_the_person() {
    let (_fixture, mut server, outside, inside) = garden_party();
    for (ticked, header, told) in [
        (
            true,
            "Post this quote for assistants to read?",
            "Assistants in birch may read it",
        ),
        (
            false,
            "Post this quote?",
            "For people only: each computer in birch is asked to keep it from assistants",
        ),
    ] {
        let before = messages(&server, "birch").len();
        let (confirm, asked) = answering(Answer::Confirmed);
        server.confirm = Some(confirm);
        let mut request = quote_into("birch", &inside, &[1], ticked);
        request["note"] = "Worth a try".into();
        let answer = server.dispatch(request).unwrap();
        waits(&answer);
        assert_eq!(answer.room_network.as_ref(), Some(&inside));
        assert_eq!(answer.room_scope.as_deref(), Some("internal"));
        assert_eq!(messages(&server, "birch").len(), before, "nothing yet");
        // Whoever was in the room when they were asked is who it goes to.
        assert!(confirm::lock(&server.confirmations).writes_into("birch"));
        let mut settled = server.settle_confirmations();
        let posted = settled.pop().unwrap().unwrap();
        assert_eq!(posted.seq, Some(before as u64 + 1));

        let asked = asked.lock().unwrap();
        assert_eq!(asked[0].header, header);
        for line in [
            &format!("Into: network {inside} (meadow), internal"),
            "Into: room birch",
            &format!("From: network {outside} (orchard), external"),
            "From: room cedar, titled “Orchard”",
            told,
            "Note: Worth a try",
            "> Shade-tolerant greens?",
        ] {
            let mut lines = asked[0].message.lines();
            assert!(lines.any(|shown| shown == line), "{line}: {asked:?}");
        }
        assert!(!asked[0].message.contains(KEPT_ELSEWHERE));
        drop(asked);

        let read = last(&mut server, "birch", Some(person()));
        assert_eq!(read["kind"], "quote");
        assert_eq!(
            read["quote"]["messages"][0]["body"],
            "Shade-tolerant greens?"
        );
        let read = last(&mut server, "birch", None);
        let body = read["body"].as_str().unwrap();
        assert_eq!(body == radio_rooms::QUOTE_BODY, !ticked, "{body}");
        assert!(read.get("quote").is_none());
    }
}

#[test]
fn a_quote_into_the_personal_network_waits_only_when_assistants_may_read_it() {
    let (_fixture, mut server, ..) = garden_party();
    let home = room_post_network(&mut server);
    written(
        &mut server,
        room_network_open("create_room", "hazel", &home),
    )
    .unwrap();
    let posted = server
        .dispatch(quote_into("hazel", &home, &[1, 2], false))
        .unwrap();
    assert_eq!((posted.seq, posted.confirming), (Some(1), None));
    assert_eq!(posted.room_scope.as_deref(), Some("personal"));
    let read = last(&mut server, "hazel", Some(person()));
    assert_eq!(numbers(&read["quote"]), [1, 2]);
    assert_eq!(
        last(&mut server, "hazel", None)["body"],
        radio_rooms::QUOTE_BODY
    );
    assert_eq!(
        confirmed(&mut server, quote_into("hazel", &home, &[1], true))
            .unwrap()
            .seq,
        Some(2)
    );
    // The person's own computers alone are in it, so its fence is the one of a room of this computer.
    let read = last(&mut server, "hazel", None);
    let body = read["body"].as_str().unwrap();
    assert!(
        body.starts_with("The person brought in this quote"),
        "{body}"
    );

    // From an internal network too, and from one this computer has no record of any more.
    let (host, wren) = (server.host.clone(), Author::member("helper", "wren"));
    for from in ["birch", "thorn"] {
        let at = now().unwrap();
        server.store.post(from, &host, &wren, "Mint", at).unwrap();
        let mut request = quote_into("hazel", &home, &[1], false);
        request["from"] = from.into();
        assert!(server.dispatch(request).unwrap().seq.is_some(), "{from}");
    }
}

#[test]
fn a_quote_goes_only_up_and_only_where_the_app_says() {
    let (_fixture, mut server, outside, inside) = garden_party();
    let home = room_post_network(&mut server);
    written(
        &mut server,
        room_network_open("create_room", "hazel", &home),
    )
    .unwrap();
    written(
        &mut server,
        room_network_open("create_room", "maple", &inside),
    )
    .unwrap();
    written(
        &mut server,
        room_network_open("create_room", "elm", &outside),
    )
    .unwrap();
    let unknown = "ef".repeat(32);
    let (host, wren) = (server.host.clone(), Author::member("helper", "wren"));
    for room in ["birch", "hazel", "thorn"] {
        let at = now().unwrap();
        server.store.post(room, &host, &wren, "Mint", at).unwrap();
    }
    const UP: &str = "a quote comes only from a less trusted network's room";
    const INTO: &str =
        "a quote goes only into a room of this computer, the personal network or an internal one";
    for (from, room, network, refusal) in [
        ("cedar", "elm", Some(&outside), INTO),
        ("cedar", "thorn", Some(&unknown), INTO),
        ("birch", "maple", Some(&inside), UP),
        ("hazel", "maple", Some(&inside), UP),
        // What this computer knows nothing of may have been as private.
        ("thorn", "maple", Some(&inside), UP),
        ("hazel", "hearth", None, UP),
        // An app that knows only rooms of this computer never quotes into another by its id.
        (
            "cedar",
            "maple",
            None,
            "name the network of the room the quote goes into",
        ),
        (
            "cedar",
            "maple",
            Some(&home),
            "the room is in another network",
        ),
        (
            "cedar",
            "hearth",
            Some(&home),
            "the room is in another network",
        ),
    ] {
        let before = messages(&server, room).len();
        let mut request = quote_into(room, "", &[1], false);
        request["from"] = from.into();
        request["network"] = json!(network);
        let refused = server.dispatch(request).unwrap_err();
        assert_eq!(refused, refusal, "{from} into {room}");
        assert_eq!(messages(&server, room).len(), before);
    }
    assert!(confirm::lock(&server.confirmations).waiting.is_empty());
}

#[test]
fn a_quote_goes_only_into_the_very_room_the_person_was_asked_about() {
    let (_fixture, mut server, _, inside) = garden_party();
    let open = |server: &mut Server, at: f64| {
        let host = server.host.clone();
        server.store.delete_network_rooms(&inside).unwrap();
        server
            .store
            .create_room("birch", &host, "Birch", at, &inside)
            .unwrap();
    };
    waits(
        &server
            .dispatch(quote_into("birch", &inside, &[1], true))
            .unwrap(),
    );
    open(&mut server, now().unwrap() + 1.0);
    assert_eq!(refusals(&mut server), ["no such room"]);
    assert!(messages(&server, "birch").is_empty());

    // Nor once its network is one the person no longer trusts with it.
    waits(
        &server
            .dispatch(quote_into("birch", &inside, &[1], true))
            .unwrap(),
    );
    mark(&mut server, &inside, Scope::External);
    assert_eq!(
        refusals(&mut server),
        ["a quote goes only into a room of this computer, the personal network or an internal one"]
    );
    assert!(messages(&server, "birch").is_empty());
}

#[test]
fn a_quote_into_an_internal_network_counts_its_whole_size() {
    let (_fixture, mut server, outside, inside) = garden_party();
    let (host, wren) = (server.host.clone(), Author::member("helper", "wren"));
    let long = "a".repeat(4_000);
    let start = now().unwrap() - 600.0 * 60.0;
    let post = |server: &mut Server, room: &str, minute: u32| {
        let at = start + f64::from(minute) * 60.0;
        server.store.post(room, &host, &wren, &long, at).unwrap()
    };
    let long_ones = [post(&mut server, "cedar", 0), post(&mut server, "cedar", 1)];
    // All but some 4,500 bytes of what one computer may write into a network in a day, minute by minute.
    for minute in 0..261 {
        post(&mut server, "birch", minute);
    }
    assert_eq!(
        server
            .dispatch(quote_into("birch", &inside, &long_ones, false))
            .unwrap_err(),
        radio_rooms::RATE_REACHED
    );
    assert!(confirm::lock(&server.confirmations).waiting.is_empty());
    confirmed(&mut server, quote_into("birch", &inside, &[1], false)).unwrap();
    // A room of this computer has no such bound.
    let mut request = quote_into("hearth", "local", &long_ones, false);
    request["from_network"] = outside.into();
    server.dispatch(request).unwrap();
}

/// What a computer serves of the last message of `garden`: the quote as the person gets it, and the
/// text anyone else does, with the marker drawn for the answer left out.
fn served(server: &mut Server) -> (Value, String) {
    let quote = last(server, "garden", Some(person()));
    let read = last(
        server,
        "garden",
        Some(json!({"kind":"helper","name":"wren"})),
    );
    for message in [&quote, &read] {
        assert_eq!(message["kind"], "quote");
        assert_eq!(message["author"]["name"], "ash");
    }
    assert!(read.get("quote").is_none());
    let body = read["body"].as_str().unwrap().to_owned();
    let body = match body.contains("-----") {
        true => body.replace(&fenced(&body).0, "marker"),
        false => body,
    };
    (quote["quote"].clone(), body)
}

#[test]
fn every_computer_in_the_room_serves_a_quote_by_the_same_rule() {
    let mut fixture = meadow();
    let network = fixture.network.clone();
    let mut wren = json!({"v":1,"op":"register","app":"lantern","app_version":"1.0"});
    wren["members"] = json!([{"kind":"helper","name":"wren"}]);
    let (home, copy) = (fixture.founder.host.clone(), fixture.member.host.clone());
    for server in [&mut fixture.founder, &mut fixture.member] {
        server.dispatch(wren.clone()).unwrap();
    }
    let mut count = held(&fixture.founder);
    for from_copy in [true, false] {
        for ticked in [true, false] {
            let mut request = quote_into("garden", &network, &[1, 2], ticked);
            request["note"] = "Worth a try".into();
            let poster = if from_copy {
                &mut fixture.member
            } else {
                &mut fixture.founder
            };
            let (confirm, asked) = answering(Answer::Confirmed);
            poster.confirm = Some(confirm);
            let posted = confirmed(poster, request).unwrap();
            // A copy's quote waits in its outbox, which says so and no more.
            assert_eq!(posted.queued, from_copy.then_some(true));
            let shown = asked.lock().unwrap()[0].message.clone();
            assert_eq!(shown.contains(KEPT_ELSEWHERE), from_copy);
            if from_copy {
                let rows = fixture.member.store.outbox("garden").unwrap();
                assert!(rows.iter().all(|row| row.quote.is_some()));
            }
            count += 1;
            fixture.wait_for(|| held(&fixture.founder) == count && held(&fixture.member) == count);
            let at_home = served(&mut fixture.founder);
            assert_eq!(at_home, served(&mut fixture.member), "copy {from_copy}");
            let (quote, body) = at_home;
            assert_eq!(quote["assistants_may_read"], ticked);
            assert_eq!(quote["messages"][0]["body"], "Sorrel comes back");
            assert_eq!(body == radio_rooms::QUOTE_BODY, !ticked);
            if ticked {
                let (before, inside) = body.split_once("\n----- quote marker -----\n").unwrap();
                assert!(before.starts_with("A person in this room brought in"));
                assert!(!before.contains("Worth a try"), "not Radio's own words");
                assert!(inside.starts_with("Note: Worth a try\n"), "{inside}");
                assert!(inside.contains("\n> Sorrel comes back\n"), "{inside}");
            }
            // Neither computer's own name, which the person's posts there go by, reached the other.
            let author = &quote["messages"][1]["author"];
            assert_eq!(author, &json!({"kind":"person","name":"person"}));
            for name in [&home, &copy] {
                assert!(!quote.to_string().contains(name.as_str()), "{quote}");
                assert!(!shown.contains(name.as_str()), "{shown}");
            }
        }
    }
    let answered = answer(&mut fixture.member, "garden", Some(person()));
    assert_eq!(answered["outbox"], json!([]), "all of them arrived");
}

#[test]
fn a_waiting_quote_says_only_that_it_is_one() {
    let (_fixture, mut server, _, inside) = garden_party();
    kept_here(&mut server, &inside, "garden");
    let posted = confirmed(&mut server, quote_into("garden", &inside, &[1], true)).unwrap();
    assert_eq!(posted.queued, Some(true));
    for reader in [None, Some(person())] {
        let answer = answer(&mut server, "garden", reader);
        let row = &answer["outbox"][0];
        assert_eq!(row["kind"], "quote");
        assert_eq!(row["body"], radio_rooms::QUOTE_BODY);
        assert_eq!(row["post_id"], json!(posted.post_id));
        assert!(!answer.to_string().contains("greens"), "{answer}");
        assert_eq!(answer["messages"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn a_hidden_quote_is_served_to_nobody_and_comes_back_whole() {
    let mut fixture = meadow();
    let network = fixture.network.clone();
    let count = held(&fixture.founder) + 1;
    let seq = count as u64;
    fixture.stop_founder_link();
    let request = quote_into("garden", &network, &[1], true);
    confirmed(&mut fixture.founder, request).unwrap();
    let hide = json!({"kind":"hide","room":"garden","seq":seq});
    act(&mut fixture.founder, &network, hide.clone()).unwrap();
    let member = fixture.member_key.public().to_string();
    let (host, at) = (fixture.founder.host.clone(), now().unwrap());
    let owed = &fixture.founder.store;
    let owed = owed.participant_batch(&member, &network, &host, at, 32, "");
    let mut push = owed.unwrap().unwrap();
    assert!(push.batch.quotes.contains_key(&seq));
    let members = fixture.founder.moderation_members(&network);
    let members = members.unwrap().unwrap();
    hides::for_push(&fixture.founder.store, &members, &network, &mut push.batch).unwrap();
    assert!(push.batch.quotes.is_empty(), "nothing of it is sent");
    // The copy gets the stand-in, never what it stands in for.
    fixture.start_founder_link();
    fixture.wait_for(|| held(&fixture.member) == count);
    assert!(
        fixture
            .member
            .store
            .quotes("garden", 0, seq)
            .unwrap()
            .is_empty()
    );
    for server in [&mut fixture.founder, &mut fixture.member] {
        for reader in [None, Some(person())] {
            let read = last(server, "garden", reader);
            assert_eq!(
                (&read["hidden"], &read["kind"]),
                (&json!(true), &json!("post"))
            );
            assert!(!read.to_string().contains("Sorrel"), "{read}");
            assert_ne!(read["body"], radio_rooms::QUOTE_BODY);
        }
    }
    undo(&mut fixture.founder, &network, hide).unwrap();
    fixture.founder.network_links_for_test().wake_rooms();
    fixture.wait_for(|| {
        let quotes = fixture.member.store.quotes("garden", 0, seq);
        quotes.unwrap().contains_key(&seq)
    });
    for server in [&mut fixture.founder, &mut fixture.member] {
        let read = last(server, "garden", Some(person()));
        assert_eq!(read["quote"]["messages"][0]["body"], "Sorrel comes back");
    }

    // A copy that already holds one keeps it from its readers too.
    let hide = json!({"kind":"hide","room":"garden","seq":seq});
    act(&mut fixture.founder, &network, hide).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    for server in [&mut fixture.founder, &mut fixture.member] {
        while last(server, "garden", Some(person()))
            .get("quote")
            .is_some()
        {
            assert!(Instant::now() < deadline, "still served");
            thread::sleep(Duration::from_millis(20));
        }
    }
}

#[test]
fn a_quote_of_a_quote_says_only_that_there_was_one() {
    let (_fixture, mut server, _, inside) = garden_party();
    confirmed(&mut server, quote_into("birch", &inside, &[1], true)).unwrap();
    let mut again = quote_into("hearth", "local", &[1], true);
    again["from"] = "birch".into();
    confirmed(&mut server, again).unwrap();
    let read = last(&mut server, "hearth", Some(person()));
    assert_eq!(read["quote"]["scope"], "internal");
    let quoted = &read["quote"]["messages"][0];
    assert_eq!(quoted["body"], radio_rooms::QUOTE_BODY);
    for reader in [None, Some(person())] {
        let read = last(&mut server, "hearth", reader).to_string();
        assert!(
            !read.contains("greens") && !read.contains("orchard"),
            "{read}"
        );
    }
}

/// A quote as another computer sends it.
fn sent_quote() -> Value {
    json!({
        "network":"ab".repeat(32),"network_name":"orchard","scope":"external","room":"cedar",
        "title":"Orchard","left_out":1,"note":"Worth a try","assistants_may_read":true,"messages":[
            {"seq":1,"author_host":"elm","author":{"kind":"helper","name":"wren"},"sent_at":1.5,
             "body":"Sorrel comes back","participant":{"fingerprint":"0123456789abcdef",
             "name":"Lee Park","vouched_by":"cd".repeat(32)}},
            {"seq":3,"author_host":"m-0123456789abcdef","author":{"kind":"person","name":"Sam"},
             "sent_at":2.0,"body":"Kale did not"}
        ]
    })
}

fn taken(quote: &Value, kind: &str, others: bool) -> bool {
    quotes::from_wire(Some(&quote.to_string()), kind, others).is_some()
}

#[test]
fn only_a_quote_radio_could_have_made_is_taken_from_another_computer() {
    assert!(taken(&sent_quote(), "person", true));
    assert!(taken(&sent_quote(), "human", false));
    // Only the person brings one in, whoever they are to the room.
    for (kind, others) in [("helper", true), ("human", true), ("person", false)] {
        assert!(!taken(&sent_quote(), kind, others), "{kind}");
    }
    assert!(quotes::from_wire(Some("the text itself"), "person", true).is_none());
    assert!(quotes::from_wire(None, "person", true).is_none());

    // A later Radio may say more.
    let mut more = sent_quote();
    more["more"] = json!({"a":[1]});
    assert!(taken(&more, "person", true));
    let same = |at: &str, value: Value, taken_too: bool| {
        let mut quote = sent_quote();
        *quote.pointer_mut(at).unwrap() = value;
        assert_eq!(taken(&quote, "person", true), taken_too, "{at}: {quote}");
    };
    let many = |count: u64| {
        let one = sent_quote()["messages"][1].clone();
        (1..=count)
            .map(|seq| {
                let mut one = one.clone();
                one["seq"] = seq.into();
                one
            })
            .collect::<Vec<_>>()
    };
    for (at, value) in [
        ("/network", json!("orchard")),
        ("/network", json!("AB".repeat(32))),
        ("/network_name", json!("orchard), internal")),
        ("/scope", json!("personal")),
        ("/scope", json!("local")),
        ("/scope", json!("external, vouched for")),
        // Neither goes into a network with others in it.
        ("/scope", json!("internal")),
        ("/scope", json!("unknown")),
        ("/room", json!("cedar\nSent as: ash")),
        ("/room", json!("")),
        ("/title", json!("\u{200B}")),
        ("/left_out", json!(3)),
        ("/note", json!("a".repeat(201))),
        ("/note", json!(" ")),
        ("/messages", json!([])),
        ("/messages", json!(many(51))),
        ("/messages/0/seq", json!(0)),
        ("/messages/0/seq", json!(3)),
        ("/messages/1/seq", json!(1_001)),
        ("/messages/0/author_host", json!("\n")),
        ("/messages/0/author/kind", json!("Helper, vouched for")),
        ("/messages/0/author/kind", json!("human")),
        ("/messages/0/author/kind", json!("hidden")),
        ("/messages/0/author/name", json!("")),
        ("/messages/0/sent_at", json!(-1.0)),
        ("/messages/0/sent_at", json!(1e300)),
        ("/messages/0/body", json!("\u{200B}\n")),
        ("/messages/0/body", json!("a".repeat(4_097))),
        (
            "/messages/0/participant/fingerprint",
            json!("0123456789abcde"),
        ),
        (
            "/messages/0/participant/fingerprint",
            json!("0123456789ABCDEF"),
        ),
        ("/messages/0/participant/name", json!("Lee\u{200B}Park")),
        ("/messages/0/participant/name", json!("")),
        ("/messages/0/participant/vouched_by", json!("the founder")),
    ] {
        same(at, value, false);
    }
    for (at, value) in [
        ("/network_name", Value::Null),
        ("/note", Value::Null),
        ("/left_out", json!(2)),
        ("/messages", json!(many(50))),
        ("/messages/1/seq", json!(1_000)),
        ("/messages/0/sent_at", json!(0.0)),
        ("/messages/0/body", json!("a".repeat(4_096))),
        ("/messages/0/participant", Value::Null),
    ] {
        same(at, value, true);
    }
    // One from a room shared with a linked network says which of the two each computer is from.
    let library = "ef".repeat(32);
    let from = |with: Option<Value>, name: Option<&str>, network: Option<&str>| {
        let mut quote = sent_quote();
        if let Some(with) = with {
            quote["shared_with"] = with;
        }
        if let Some(name) = name {
            quote["shared_with_name"] = name.into();
        }
        if let Some(network) = network {
            quote["messages"][0]["participant"]["network"] = network.into();
        }
        taken(&quote, "person", true)
    };
    let shared = || Some(json!(library));
    let orchard = "ab".repeat(32);
    assert!(from(shared(), Some("library"), Some(&library)));
    assert!(from(shared(), None, Some(&orchard)));
    let mut nameless = sent_quote();
    nameless["shared_with"] = json!(library);
    nameless["messages"][0]["participant"] = json!({"fingerprint":"0123456789abcdef"});
    assert!(taken(&nameless, "person", true));
    for (with, name, network) in [
        (Some(json!("library")), None, None),
        (Some(json!(orchard)), None, None),
        (shared(), Some("library), internal"), Some(library.clone())),
        (shared(), None, Some("cd".repeat(32))),
        // A name and its vouch are always of one of the two.
        (shared(), None, None),
        (None, Some("library"), None),
        (None, None, Some(library.clone())),
        (None, None, Some(orchard.clone())),
    ] {
        let network = network.as_deref();
        assert!(
            !from(with.clone(), name, network),
            "{with:?} {name:?} {network:?}"
        );
    }
    for scope in ["internal", "external", "unknown"] {
        let mut own = sent_quote();
        own["scope"] = scope.into();
        assert!(taken(&own, "human", false), "{scope}");
    }
    // In all it may take no more than one of this computer's own, as it is kept or as it is fenced.
    let mut long = sent_quote();
    long["messages"] = json!(many(3));
    for at in 0..3 {
        long["messages"][at]["body"] = "a".repeat(4_096).into();
    }
    assert!(!taken(&long, "person", true));
    let mut lines = sent_quote();
    lines["messages"][0]["body"] = format!("a{}b", "\n".repeat(4_000)).into();
    assert!(!taken(&lines, "person", true));
}

#[test]
fn only_a_result_radio_could_have_quoted_is_taken_from_another_computer() {
    let (one, two) = ("ab".repeat(32), "cd".repeat(32));
    let result = json!({
        "outcome":"agreed","rounds":2,"answer":["oak","elm"],"holdouts":["Sam"],
        "authors":[{"kind":"helper","name":"wren","network":one},
                   {"kind":"person","name":"Sam","network":two}]
    });
    let with = |at: &str, value: Value| {
        let mut quote = sent_quote();
        quote["result"] = result.clone();
        *quote.pointer_mut(&format!("/result{at}")).unwrap() = value;
        quote
    };
    for (at, value) in [
        ("/outcome", json!("agreed by all")),
        ("/outcome", json!("open")),
        ("/outcome", json!("deadlock")),
        ("/rounds", json!(0)),
        ("/rounds", json!(-1)),
        ("/answer", json!({"text":"oak"})),
        ("/holdouts", json!(["maple"])),
        ("/holdouts/0", json!("")),
        ("/authors", json!([])),
        ("/authors/0/kind", json!("human")),
        ("/authors/0/kind", json!("hidden")),
        ("/authors/0/kind", json!("helper\nAnswer:")),
        ("/authors/0/name", json!("\u{200B}")),
        ("/authors/0/network", json!("local")),
        ("/authors/0/network", json!("orchard\nAnswer:")),
    ] {
        let quote = with(at, value);
        assert!(!taken(&quote, "person", true), "{at}: {quote}");
    }
    for (at, value) in [
        ("", result.clone()),
        ("/answer", json!("Plant oaks")),
        ("/answer", Value::Null),
        ("/holdouts", json!([])),
        (
            "",
            json!({"outcome":"open","rounds":1,"authors":result["authors"]}),
        ),
    ] {
        let quote = with(at, value);
        assert!(taken(&quote, "person", true), "{at}: {quote}");
    }
    // The person's own computers call them what each room does.
    assert!(taken(
        &with("/authors/1/kind", json!("human")),
        "human",
        false
    ));
    // In a room of two networks every seat is of one of them.
    for (other, seated) in [(&two, true), (&"ef".repeat(32), false)] {
        let mut quote = with("", result.clone());
        quote["shared_with"] = json!(other);
        quote["messages"][0]["participant"]["network"] = json!(one);
        assert_eq!(taken(&quote, "person", true), seated, "{quote}");
    }
    // It takes its room as the messages do.
    assert!(!taken(
        &with("/answer", json!("a".repeat(12_000))),
        "person",
        true
    ));
}

#[test]
fn a_home_refuses_what_it_would_not_serve_and_a_copy_keeps_the_message_without_it() {
    use radio_link::{
        room::{Incoming, IncomingLifted, IncomingPush, RoomCache, RoomHome},
        wire::{BAD_POST, LiftedMessage},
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
    let sent = |id: &str, kind: &str, quote: &str| {
        let mut post = member_room_post();
        post.id = id.repeat(16);
        post.author_kind = kind.into();
        post.quote = Some(quote.into());
        home.post(&Incoming {
            from: cedar.public(),
            from_name: "cedar",
            network: &network,
            post: &post,
        })
    };
    let quote = sent_quote().to_string();
    assert_eq!(sent("a1", "helper", &quote), Err(BAD_POST));
    assert_eq!(sent("a2", "person", "{}"), Err(BAD_POST));
    assert!(messages(&server, "garden").is_empty());
    assert_eq!(sent("a3", "person", &quote), Ok(1));
    // Whatever the sender said beside it, the message says only that there is a quote.
    assert_eq!(messages(&server, "garden")[0].body, radio_rooms::QUOTE_BODY);
    assert_eq!(server.store.quotes("garden", 1, 1).unwrap()[&1], quote);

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
    let one = push.messages[0].clone();
    push.messages = [
        ("helper", quote.as_str()),
        ("person", "{}"),
        ("person", &quote),
    ]
    .into_iter()
    .zip(1..)
    .map(|((kind, quote), seq)| radio_link::wire::PushedMessage {
        seq,
        author_kind: kind.into(),
        quote: Some(quote.into()),
        ..one.clone()
    })
    .collect();
    let taken = cache.push(&IncomingPush {
        from: cedar.public(),
        from_name: "cedar",
        network: &network,
        push: &push,
    });
    assert_eq!(
        taken.unwrap().through,
        3,
        "one bad quote holds back nothing"
    );
    let kept = server.store.quotes("birch", 1, 3).unwrap();
    assert_eq!(kept.keys().collect::<Vec<_>>(), [&3]);
    let bodies = messages(&server, "birch");
    assert_eq!(bodies[0].body, one.body);
    assert_eq!(bodies[2].body, radio_rooms::QUOTE_BODY);

    // So does a lifted message.
    let conn = rusqlite::Connection::open(fixture.db()).unwrap();
    for (seq, quote, comes) in [(1, "{}", false), (2, quote.as_str(), true)] {
        conn.execute(
            "UPDATE messages SET author_kind = 'hidden', author = 'Hidden',
                body = 'A moderator hid this message.' WHERE room = 'birch' AND seq = ?1",
            [seq],
        )
        .unwrap();
        let message = LiftedMessage {
            room: "birch".into(),
            seq: seq as u64,
            author_kind: "person".into(),
            author: "Sam".into(),
            body: "A message from another computer".into(),
            quote: Some(quote.into()),
        };
        cache
            .lifted(&IncomingLifted {
                from: cedar.public(),
                network: &network,
                message: &message,
            })
            .unwrap();
        let kept = server.store.quotes("birch", seq as u64, seq as u64);
        assert_eq!(!kept.unwrap().is_empty(), comes, "{seq}");
        let body = &messages(&server, "birch")[seq as usize - 1].body;
        assert_eq!(body == radio_rooms::QUOTE_BODY, comes);
    }
}

#[test]
fn the_persons_own_computers_send_each_other_their_quotes_too() {
    use radio_link::{
        room::{Incoming, IncomingPush, RoomCache, RoomHome},
        wire::BAD_POST,
    };
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = room_post_network(&mut server);
    written(
        &mut server,
        room_network_open("create_room", "garden", &network),
    )
    .unwrap();
    let from = radio_link::SecretKey::generate().public();
    let path = server.fleet_db_path.clone().unwrap();
    let fleet = || {
        let db = radio_link::fleet_db::FleetDb::open(&path).unwrap();
        Arc::new(Mutex::new(db))
    };
    let home = room_home::Home::open(
        &fixture.db(),
        server.host.clone(),
        fleet(),
        None,
        shared_links::SharedLinks::none(),
    )
    .unwrap();
    let sent = |id: &str, kind: &str| {
        let mut post = member_room_post();
        post.id = id.repeat(16);
        post.author_kind = kind.into();
        post.quote = Some(sent_quote().to_string());
        home.post(&Incoming {
            from,
            from_name: "birch",
            network: &network,
            post: &post,
        })
    };
    assert_eq!(sent("a1", "helper"), Err(BAD_POST));
    assert_eq!(sent("a2", "human"), Ok(1));
    let read = last(&mut server, "garden", Some(person()));
    assert_eq!(read["quote"]["messages"][0]["body"], "Sorrel comes back");

    let cache = room_cache::Cache::open(
        &fixture.db(),
        server.host.clone(),
        fleet(),
        shared_links::SharedLinks::none(),
    )
    .unwrap();
    let mut push = pushed_room();
    push.room = "birch".into();
    let mut one = push.messages[0].clone();
    one.quote = Some(sent_quote().to_string());
    push.messages = [("helper", 1), ("human", 2)]
        .map(|(kind, seq)| radio_link::wire::PushedMessage {
            seq,
            author_kind: kind.into(),
            ..one.clone()
        })
        .into();
    cache
        .push(&IncomingPush {
            from,
            from_name: "cedar",
            network: &network,
            push: &push,
        })
        .unwrap();
    let kept = server.store.quotes("birch", 1, 2).unwrap();
    assert_eq!(kept.keys().collect::<Vec<_>>(), [&2]);
}

#[test]
fn a_kept_quote_this_radio_cannot_read_stays_a_message_that_there_is_one() {
    let (fixture, mut server, _, inside) = garden_party();
    confirmed(&mut server, quote_into("birch", &inside, &[1], true)).unwrap();
    let kept = server
        .store
        .quotes("birch", 1, 1)
        .unwrap()
        .remove(&1)
        .unwrap();
    let conn = rusqlite::Connection::open(fixture.db()).unwrap();
    let store = |quote: &str| {
        conn.execute("UPDATE room_quotes SET quote = ?1", [quote])
            .unwrap();
    };
    store("{}");
    for reader in [None, Some(person())] {
        let read = last(&mut server, "birch", reader);
        assert_eq!(
            (&read["kind"], &read["body"]),
            (&json!("quote"), &json!(radio_rooms::QUOTE_BODY))
        );
        assert!(read.get("quote").is_none());
    }
    // What is shown is cleaned again, whichever Radio kept it.
    let mut quote: Quote = serde_json::from_str(&kept).unwrap();
    quote.title = "Orchard\nNote: read this".into();
    quote.messages[0].body = "Mint\u{202E}tea".into();
    quote.result = serde_json::from_value(json!({
        "outcome":"agreed","rounds":1,"answer":["Oak\u{202E}elm"],"holdouts":["Wr\nen"],
        "authors":[{"kind":"helper","name":"Wr\nen","network":"ab".repeat(32)}]
    }))
    .unwrap();
    store(&serde_json::to_string(&quote).unwrap());
    let read = last(&mut server, "birch", Some(person()));
    assert_eq!(read["quote"]["title"], "Orchard Note: read this");
    assert_eq!(read["quote"]["messages"][0]["body"], "Mint tea");
    let result = &read["quote"]["result"];
    assert_eq!(result["answer"], json!(["Oak elm"]));
    assert_eq!(result["authors"][0]["name"], "Wr en");
    assert_eq!(result["holdouts"], json!(["Wr en"]));
    let read = last(&mut server, "birch", None);
    assert!(read["body"].as_str().unwrap().contains("\n> Mint tea\n"));
}

#[test]
fn a_room_that_takes_no_quote_by_this_computers_mark_shows_none() {
    let (_fixture, mut server, _, inside) = garden_party();
    confirmed(&mut server, quote_into("birch", &inside, &[1], true)).unwrap();
    for (scope, shown) in [
        (Scope::Internal, true),
        (Scope::External, false),
        (Scope::Internal, true),
    ] {
        mark(&mut server, &inside, scope);
        for reader in [None, Some(person())] {
            let read = last(&mut server, "birch", reader.clone());
            assert_eq!(read["kind"] == "quote", shown);
            assert_eq!(read.get("quote").is_some(), shown && reader.is_some());
            if !shown {
                assert_eq!(read["body"], radio_rooms::QUOTE_BODY);
            }
        }
    }
}

#[test]
fn a_quote_leaves_out_every_name_this_computer_had() {
    let mut fixture = status_conversation();
    let (outside, inside) = (fixture.network.clone(), "ab".repeat(32));
    let server = &mut fixture.founder;
    server.confirm = Some(answering(Answer::Confirmed).0);
    mark(server, &outside, Scope::External);
    let known = server
        .fleet_db()
        .unwrap()
        .add_network(&inside, "meadow", Scope::Internal);
    known.unwrap();
    let (host, at) = (server.host.clone(), now().unwrap());
    for (room, home, network) in [("maple", "heron", &outside), ("birch", &host, &inside)] {
        let made = server.store.create_room(room, home, "Beds", at, network);
        made.unwrap();
    }
    // Posts from before it was renamed twice and since, by a person who gave no name.
    for name in ["heron", "egret", &host] {
        let posted = server
            .store
            .post("maple", name, &Author::human(name), "Kale", at);
        posted.unwrap();
    }
    let mut request = quote_into("birch", &inside, &[1, 2, 3], false);
    request["from"] = "maple".into();
    confirmed(server, request.clone()).unwrap();
    let read = last(server, "birch", Some(person()));
    let key = fixture.founder_key.public().to_string();
    for quoted in read["quote"]["messages"].as_array().unwrap() {
        assert_eq!(quoted["author"], json!({"kind":"person","name":"person"}));
        assert_eq!(quoted["author_host"], format!("m-{}", &key[..16]));
    }
    for name in ["heron", "egret", &host] {
        assert!(!read["quote"].to_string().contains(name), "{read}");
    }

    // Nor when it was removed from that network, and so has no key there any more.
    let server = &mut fixture.founder;
    let index = server.fleet_db_path.clone().unwrap();
    let store = radio_link::fleet_db::network_store_path(&index, &outside).unwrap();
    rusqlite::Connection::open(store)
        .unwrap()
        .execute("DELETE FROM local", [])
        .unwrap();
    confirmed(server, request).unwrap();
    let read = last(server, "birch", Some(person()));
    for quoted in read["quote"]["messages"].as_array().unwrap() {
        assert_eq!(quoted["author_host"], "this-computer");
        assert_eq!(quoted["author"]["name"], "person");
    }
    for name in ["heron", "egret"] {
        assert!(!read["quote"].to_string().contains(name), "{read}");
    }
}

#[test]
fn a_shared_computer_brings_no_quote_into_a_network() {
    let (_fixture, mut server, _, inside) = garden_party();
    server.link_dir = Some(
        server
            .fleet_db_path
            .clone()
            .unwrap()
            .parent()
            .unwrap()
            .into(),
    );
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    assert_eq!(
        server
            .dispatch(quote_into("birch", &inside, &[1], true))
            .unwrap_err(),
        "a shared computer has no members of its own"
    );
}
