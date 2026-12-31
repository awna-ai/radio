//! Which of its two networks each person in a shared room is from, in what the room's answers say of
//! them and in a quote, and which way a quote goes when a room is of two networks (SECURITY N6, N12).
use super::link_ops_tests::{founded, key, linked, mark};
use super::name_ops_tests::put_name;
use super::quote_tests::{fenced, numbers, person, read_as};
use super::*;
use serde_json::{Value, json};

const UP: &str = "a quote comes only from a less trusted network's room";

#[test]
fn an_invitation_compares_the_names_of_everybody_it_would_let_in() {
    let mut porch = Porch::new();
    let (garden, library) = (porch.garden.clone(), porch.library.clone());
    let cedar = porch.member(&garden, "Elm Lee");
    let birch = porch.member(&library, "elm lee");
    let (confirm, seen) = answering(Answer::Confirmed);
    porch.server.confirm = Some(confirm);
    let invite = json!({
        "v":1,"op":"room_invite","room":"porch","computers":[cedar,birch],"networks":true
    });
    // Each is alone with that name in its own network, and neither is in the room yet.
    confirmed(&mut porch.server, invite).unwrap();
    let ask = seen.lock().unwrap().pop().unwrap();
    for (name, computer, network) in [("Elm Lee", cedar, "garden"), ("elm lee", birch, "library")] {
        let line = format!(
            "“{name}”, {}, nobody has vouched for this name, and somebody else goes by it, from {network}",
            &computer[..16]
        );
        assert!(
            ask.message.lines().any(|one| one == line),
            "{}",
            ask.message
        );
    }
}

/// The one the person has in mind may be in neither the room nor the invitation.
#[test]
fn an_invitation_names_a_lookalike_who_is_not_in_the_room() {
    let mut porch = Porch::new();
    let (garden, library) = (porch.garden.clone(), porch.library.clone());
    porch.member(&garden, "Rae Nguyen");
    porch.member(&library, "Hazel");
    let sly = porch.member(&library, "rae nguyen");
    let twin = porch.member(&garden, "hazel");
    let (confirm, seen) = answering(Answer::Confirmed);
    porch.server.confirm = Some(confirm);
    for (computer, network) in [(sly, "library"), (twin, "garden")] {
        let invite = json!({
            "v":1,"op":"room_invite","room":"porch","computer":computer,"networks":true
        });
        confirmed(&mut porch.server, invite).unwrap();
        let ask = seen.lock().unwrap().pop().unwrap();
        let end = format!("somebody else goes by it, from {network}");
        let line = ask.message.lines().nth(2).unwrap();
        assert!(line.ends_with(&end), "{line}");
    }
}

/// A founder names their own network, so the linked one may be called what this one is.
#[test]
fn an_invitation_tells_two_networks_of_one_name_apart() {
    let mut porch = Porch::new();
    let (garden, library) = (porch.garden.clone(), porch.library.clone());
    let sly = porch.member(&library, "Rae");
    let index = porch.server.fleet_db_path.clone().unwrap();
    rusqlite::Connection::open(index)
        .unwrap()
        .execute("UPDATE networks SET name = 'garden'", [])
        .unwrap();
    let (confirm, seen) = answering(Answer::Confirmed);
    porch.server.confirm = Some(confirm);
    let invite = json!({
        "v":1,"op":"room_invite","room":"porch","computer":sly,"networks":true
    });
    confirmed(&mut porch.server, invite).unwrap();
    let ask = seen.lock().unwrap().pop().unwrap();
    let (ours, theirs) = (
        format!("garden ({}…)", &garden[..8]),
        format!("garden ({}…)", &library[..8]),
    );
    let lines: Vec<_> = ask.message.lines().collect();
    assert!(
        lines[0].ends_with(&format!("in {ours} (internal), shared with {theirs}")),
        "{lines:?}"
    );
    assert!(lines[2].ends_with(&format!(", from {theirs}")), "{lines:?}");
}

/// The garden and the library, linked, and `porch`, a room of the garden's shared with the library.
struct Porch {
    _fixture: Fixture,
    server: Server,
    garden: String,
    library: String,
}

impl Porch {
    fn new() -> Self {
        let (fixture, mut server, garden, library) = linked();
        let mut open = room_network_open("create_room", "porch", &garden);
        open["shared_with"] = library.clone().into();
        written(&mut server, open).unwrap();
        server.confirm = Some(answering(Answer::Confirmed).0);
        Self {
            _fixture: fixture,
            server,
            garden,
            library,
        }
    }

    /// A computer accepted into `network`, which goes by `name` there.
    fn member(&mut self, network: &str, name: &str) -> String {
        let newcomer = network_waiter(&mut self.server, network, "elsewhere");
        let computer = newcomer.public().to_string();
        let accept = json!({
            "v":1,"op":"network_computer_accept","network":network,"computer":computer
        });
        self.server.dispatch(accept).unwrap();
        put_name(&self.server, network, &newcomer, name);
        computer
    }

    /// Lets it into the porch, and answers what that says of everyone there.
    fn invite(&mut self, computer: &str) -> Vec<Value> {
        let invite = json!({
            "v":1,"op":"room_invite","room":"porch","computer":computer,"networks":true
        });
        let answer = written(&mut self.server, invite).unwrap();
        let people = serde_json::to_value(answer.room_participants).unwrap();
        people.as_array().unwrap().clone()
    }

    /// The home writes, then each of these computers over its own network's link.
    fn say(&mut self, writers: &[(&str, &str)]) {
        let (host, at) = (self.server.host.clone(), now().unwrap());
        let wren = Author::member("helper", "wren");
        let opener = key(&self.server, &self.garden);
        let store = &mut self.server.store;
        store.post("porch", &host, &wren, "Hello", at).unwrap();
        for (nth, (network, computer)) in writers.iter().enumerate() {
            let id = format!("{nth:032x}");
            store
                .post_from_participant(
                    "porch",
                    network,
                    &host,
                    computer,
                    &id,
                    "elsewhere",
                    &wren,
                    "Hello",
                    at,
                    at,
                    &opener,
                    radio_rooms::Rate {
                        minute: 20,
                        day: 600,
                    },
                    false,
                )
                .unwrap();
        }
    }

    fn participants(&mut self) -> Vec<Value> {
        let read = json!({"v":1,"op":"read","room":"porch","networks":true});
        let answer = serde_json::to_value(self.server.dispatch(read).unwrap()).unwrap();
        let messages = answer["messages"].as_array().unwrap();
        messages
            .iter()
            .map(|message| message["participant"].clone())
            .collect()
    }

    /// Whether this computer marks the garden and the library as these.
    fn marks(&mut self, garden: &str, library: &str) {
        let (one, other) = (self.garden.clone(), self.library.clone());
        mark(&mut self.server, &one, garden);
        mark(&mut self.server, &other, library);
    }

    /// Asks to quote all of `from` into `room`, and answers what the person is shown.
    fn quote(&mut self, from: &str, room: &str, network: Option<&str>) -> Result<String, String> {
        let (confirm, asked) = answering(Answer::Confirmed);
        self.server.confirm = Some(confirm);
        let mut quote = json!({
            "v":1,"op":"quote_post","from":from,"room":room,"author":person(),
            "assistants_may_read":true
        });
        if let Some(network) = network {
            quote["network"] = network.into();
        }
        confirmed(&mut self.server, quote)?;
        let mut asked = asked.lock().unwrap();
        Ok(asked.pop().unwrap().message)
    }

    fn hearth(&mut self) {
        let open = json!({"v":1,"op":"create_room","room":"hearth","title":"Hearth"});
        self.server.dispatch(open).unwrap();
    }

    /// An external network's room with a message in it.
    fn grove(&mut self) {
        let orchard = founded(&mut self.server, "orchard", "external");
        let open = room_network_open("create_room", "grove", &orchard);
        written(&mut self.server, open).unwrap();
        let (host, wren) = (self.server.host.clone(), Author::member("helper", "wren"));
        let at = now().unwrap();
        let store = &mut self.server.store;
        store.post("grove", &host, &wren, "Mint", at).unwrap();
    }
}

#[test]
fn everyone_in_a_shared_room_is_shown_with_their_own_network_and_name() {
    let mut porch = Porch::new();
    let (garden, library) = (porch.garden.clone(), porch.library.clone());
    let cedar = porch.member(&garden, "Elm Lee");
    let birch = porch.member(&library, "elm lee");
    let hazel = porch.member(&library, "Hazel");
    // In the library and not in the room, under the name the home has in the garden.
    porch.member(&library, "ash");
    let named = json!({"v":1,"op":"network_name_set","network":garden,"name":"ash"});
    porch.server.stepped(named).unwrap();
    let vouch = json!({
        "v":1,"op":"network_vouch","network":library,"computer":birch,"name":"elm lee"
    });
    porch.server.dispatch(vouch).unwrap();
    let home = key(&porch.server, &garden);
    for computer in [&cedar, &birch] {
        porch.invite(computer);
    }
    let people = porch.invite(&hazel);
    porch.say(&[(&garden, &cedar), (&library, &birch), (&library, &hazel)]);

    let founder = key(&porch.server, &library);
    let shown = [
        json!({"fingerprint":home[..16],"name":"ash","network":garden}),
        // Two of the room's people whose names read the same, though each is alone in its network.
        json!({"fingerprint":cedar[..16],"name":"Elm Lee","duplicate_name":true,"network":garden}),
        json!({
            "fingerprint":birch[..16],"name":"elm lee","vouched_by":founder,"duplicate_name":true,
            "network":library
        }),
        json!({"fingerprint":hazel[..16],"name":"Hazel","network":library}),
    ];
    assert_eq!(porch.participants(), shown);
    let invited: Vec<_> = people
        .iter()
        .map(|one| one["participant"].clone())
        .collect();
    assert_eq!(invited, shown);

    let line = json!({
        "v":1,"op":"status_set","room":"porch","networks":true,"key":"work","line":"Digging",
        "author":person()
    });
    written(&mut porch.server, line).unwrap();
    let status = json!({"v":1,"op":"status","room":"porch","networks":true});
    let status = serde_json::to_value(porch.server.dispatch(status).unwrap()).unwrap();
    assert_eq!(status["status"][0]["participant"], shown[0]);

    // One that a network removed keeps its network, and nothing else.
    let (mut store, key) = porch.server.network_store_and_key(&library).unwrap();
    store.remove(&key, &birch, now().unwrap()).unwrap();
    let gone = json!({"fingerprint":birch[..16],"network":library});
    assert_eq!(porch.participants()[2], gone);

    // The garden removes a key that never was its member: still the library's, by its name there.
    let remove = json!({"kind":"remove","computer":hazel});
    act(&mut porch.server, &garden, remove).unwrap();
    assert_eq!(porch.participants()[3], shown[3]);

    let remove = json!({
        "v":1,"op":"room_remove","room":"porch","computer":birch,"networks":true
    });
    let left = porch.server.dispatch(remove).unwrap().room_participants;
    let left = serde_json::to_value(left).unwrap();
    let left: Vec<_> = left.as_array().unwrap().iter().collect();
    let left: Vec<_> = left.iter().map(|one| &one["participant"]).collect();
    let mut cedars = shown[1].clone();
    cedars.as_object_mut().unwrap().remove("duplicate_name");
    assert_eq!(left, [&shown[0], &cedars, &shown[3]]);
}

#[test]
fn a_room_of_one_network_says_of_nobody_which_they_are_from() {
    let mut porch = Porch::new();
    let garden = porch.garden.clone();
    let shed = room_network_open("create_room", "shed", &garden);
    written(&mut porch.server, shed).unwrap();
    let (host, wren) = (porch.server.host.clone(), Author::member("helper", "wren"));
    let at = now().unwrap();
    let store = &mut porch.server.store;
    store.post("shed", &host, &wren, "Hello", at).unwrap();
    let read = json!({"v":1,"op":"read","room":"shed","networks":true});
    let answer = serde_json::to_value(porch.server.dispatch(read).unwrap()).unwrap();
    let home = key(&porch.server, &garden);
    let shown = json!({"fingerprint":home[..16]});
    assert_eq!(answer["messages"][0]["participant"], shown);
}

#[test]
fn a_quote_from_a_shared_room_says_which_network_each_author_is_from() {
    let mut porch = Porch::new();
    let (garden, library) = (porch.garden.clone(), porch.library.clone());
    let birch = porch.member(&library, "Hazel");
    porch.invite(&birch);
    porch.say(&[(&library, &birch)]);
    porch.hearth();
    let home = key(&porch.server, &garden);
    let alert = porch.quote("porch", "hearth", None).unwrap();
    let quote = read_as(&mut porch.server, Some(person()))[0]["quote"].clone();
    assert_eq!(
        (&quote["network"], &quote["network_name"]),
        (&json!(garden), &json!("garden"))
    );
    assert_eq!(
        (&quote["shared_with"], &quote["shared_with_name"]),
        (&json!(library), &json!("library"))
    );
    assert_eq!(numbers(&quote), [1, 2]);
    let from = |at: usize| quote["messages"][at]["participant"]["network"].clone();
    assert_eq!((from(0), from(1)), (json!(garden), json!(library)));

    let read = read_as(&mut porch.server, None);
    let (_, inside) = fenced(read[0]["body"].as_str().unwrap());
    let alert: Vec<_> = alert.lines().map(str::to_owned).collect();
    for lines in [inside, alert] {
        let shared = format!("From: shared with network {library} (library)");
        assert!(lines.contains(&shared), "{lines:?}");
        for (computer, network, name) in [
            (&home, &garden, "which has no name"),
            (&birch, &library, "which calls itself “Hazel”, unverified"),
        ] {
            let whose = format!(
                "from the computer with fingerprint {} of network {network}, {name}, by ",
                &computer[..16]
            );
            assert!(
                lines.iter().any(|line| line.contains(&whose)),
                "{whose} in {lines:?}"
            );
        }
    }
}

/// A room is as trusted as the less trusted of its two networks, and what is quoted from it goes only
/// where both of them may.
#[test]
fn a_quote_from_a_shared_room_goes_up_from_both_networks() {
    let mut porch = Porch::new();
    porch.say(&[]);
    porch.hearth();
    let meadow = founded(&mut porch.server, "meadow", "internal");
    let barn = room_network_open("create_room", "barn", &meadow);
    written(&mut porch.server, barn).unwrap();
    for (garden, library, scope, into_internal) in [
        ("internal", "internal", "internal", false),
        ("internal", "external", "external", false),
        ("external", "internal", "external", false),
        ("external", "external", "external", true),
    ] {
        porch.marks(garden, library);
        porch.quote("porch", "hearth", None).unwrap();
        let read = read_as(&mut porch.server, Some(person()));
        assert_eq!(read.last().unwrap()["quote"]["scope"], scope);
        let into = porch.quote("porch", "barn", Some(&meadow)).map(drop);
        let expected = if into_internal {
            Ok(())
        } else {
            Err(UP.to_owned())
        };
        assert_eq!(into, expected, "{garden} with {library}");
    }
}

/// What this computer takes a linked network for that it isn't in: the person's mark of it, or unknown.
#[test]
fn a_shared_room_whose_other_network_has_no_mark_is_of_an_unknown_scope() {
    let mut porch = Porch::new();
    porch.hearth();
    let (garden, other) = (porch.garden.clone(), "ef".repeat(32));
    let (host, wren) = (porch.server.host.clone(), Author::member("helper", "wren"));
    let belongs = radio_rooms::Belongs {
        network: &garden,
        shared_with: Some(&other),
    };
    let at = now().unwrap();
    let store = &mut porch.server.store;
    store
        .create_room("thorn", &host, "Thorn", at, belongs)
        .unwrap();
    store.post("thorn", &host, &wren, "Mint", at).unwrap();
    // Somebody of the other network, whom nothing here shows.
    let (stranger, id) = ("12".repeat(32), "0".repeat(32));
    let rate = radio_rooms::Rate {
        minute: 20,
        day: 600,
    };
    store
        .post_from_participant(
            "thorn",
            &other,
            &host,
            &stranger,
            &id,
            "elsewhere",
            &wren,
            "Sage",
            at,
            at,
            &stranger,
            rate,
            false,
        )
        .unwrap();
    for (mark, scope) in [
        (None, "unknown"),
        (Some(radio_link::fleet_db::Scope::External), "external"),
        (Some(radio_link::fleet_db::Scope::Internal), "internal"),
    ] {
        if let Some(mark) = mark {
            let mut index = porch.server.fleet_db().unwrap();
            index.set_link_mark(&other, &"ab".repeat(32), mark).unwrap();
        }
        let alert = porch.quote("thorn", "hearth", None).unwrap();
        let whose = format!(
            "fingerprint {} of a network that isn't known, which has no name",
            &stranger[..16]
        );
        assert!(alert.contains(&whose), "{alert}");
        let read = read_as(&mut porch.server, Some(person()));
        let quote = &read.last().unwrap()["quote"];
        assert_eq!(
            (&quote["scope"], &quote["shared_with"]),
            (&json!(scope), &json!(other))
        );
        assert_eq!(quote.get("shared_with_name"), None);
        assert_eq!(quote["messages"][1]["participant"].get("network"), None);
    }
}

#[test]
fn a_quote_in_a_shared_room_is_shown_only_while_both_networks_are_internal_here() {
    let mut porch = Porch::new();
    porch.grove();
    let garden = porch.garden.clone();
    porch.quote("grove", "porch", Some(&garden)).unwrap();
    for (library, shown) in [("internal", true), ("external", false), ("internal", true)] {
        porch.marks("internal", library);
        for reader in [None, Some(person())] {
            let mut read = json!({"v":1,"op":"read","room":"porch","networks":true});
            if let Some(reader) = &reader {
                read["reader"] = reader.clone();
            }
            let answer = serde_json::to_value(porch.server.dispatch(read).unwrap()).unwrap();
            let last = &answer["messages"][0];
            assert_eq!(last["kind"] == "quote", shown, "{library}");
            assert_eq!(last.get("quote").is_some(), shown && reader.is_some());
            if !shown {
                assert_eq!(last["body"], radio_rooms::QUOTE_BODY);
            }
        }
    }
    // Nobody is asked to bring one in that would not be shown.
    porch.marks("internal", "external");
    let refused = porch.quote("grove", "porch", Some(&garden));
    let error = refused.unwrap_err();
    assert!(error.contains("the room is read only"), "{error}");
}
