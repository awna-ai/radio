//! What this computer is called in a network that is not the person's own: by its key there, in what
//! it answers and in what it sends (SECURITY N12).
use super::*;
use radio_link::wire::short_name;

fn homes(server: &mut Server) -> Vec<(String, String)> {
    let request = serde_json::json!({"v":1,"op":"list_rooms","networks":true});
    let rooms = server.dispatch(request).unwrap().rooms.unwrap();
    rooms.into_iter().map(|room| (room.id, room.home)).collect()
}

fn read(server: &mut Server, room: &str) -> Response {
    server
        .dispatch(serde_json::json!({"v":1,"op":"read","room":room,"networks":true}))
        .unwrap()
}

fn say(server: &mut Server, room: &str, body: &str) -> Response {
    let who = serde_json::json!({"kind":"human","name":"wren"});
    human_posted(
        server,
        serde_json::json!({
            "v":1,"op":"post","room":room,"networks":true,"author":who,"body":body
        }),
    )
}

#[test]
fn a_room_of_a_network_says_this_computer_by_its_key() {
    let (_fixture, mut server, _, own, _) = invite_fixture();
    say(&mut server, "garden", "hello");
    server
        .dispatch(serde_json::json!({
            "v":1,"op":"post","room":"test-host","author":{"kind":"human","name":"wren"},"body":"mine"
        }))
        .unwrap();
    let named = short_name(&own);
    assert_eq!(
        homes(&mut server),
        [
            ("garden".to_owned(), named.clone()),
            ("test-host".to_owned(), "test-host".to_owned()),
        ],
        "a room on this computer alone still says its name"
    );
    assert_eq!(hosts(read(&mut server, "garden")), [named]);
    assert_eq!(hosts(read(&mut server, "test-host")), ["test-host"]);
}

#[test]
fn a_room_of_the_personal_network_keeps_this_computers_name() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = "ab".repeat(32);
    server
        .fleet_db()
        .unwrap()
        .add_network(&network, "orchard", radio_link::fleet_db::Scope::Internal)
        .unwrap();
    server
        .store
        .create_room("garden", "test-host", "Garden", 1.0, &network)
        .unwrap();
    // Straight into the index: only founding or joining makes the personal network's row.
    rusqlite::Connection::open(fixture.0.join("fleet.db"))
        .unwrap()
        .execute("UPDATE networks SET scope = 'personal'", [])
        .unwrap();
    assert!(
        homes(&mut server).contains(&("garden".to_owned(), "test-host".to_owned())),
        "the person's own computers go by their names"
    );
}

#[test]
fn a_network_whose_store_is_gone_never_brings_the_name_back() {
    let (fixture, mut server, network, ..) = invite_fixture();
    say(&mut server, "garden", "hello");
    let store =
        radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), &network).unwrap();
    fs::remove_file(&store).unwrap();
    assert!(homes(&mut server).contains(&("garden".to_owned(), "this-computer".to_owned())));
    let messages = read(&mut server, "garden").messages.unwrap();
    assert_eq!(messages[0].author_host, "this-computer");
}

fn hosts(answer: Response) -> Vec<String> {
    let messages = answer.messages.unwrap();
    messages.into_iter().map(|one| one.author_host).collect()
}

#[test]
fn a_computer_started_under_a_new_name_keeps_the_rooms_of_its_networks() {
    let fixture = Fixture::new();
    let network = "ab".repeat(32);
    let mut server = fixture.bind();
    for (room, network) in [("garden", network.as_str()), ("shed", "local")] {
        server
            .store
            .create_room(room, "test-host", "Room", 1.0, network)
            .unwrap();
    }
    drop(server);
    let server = Server::bind(&fixture.socket(), &fixture.db(), "heron".into()).unwrap();
    let homes = ["garden", "shed", "test-host", "heron"]
        .map(|room| server.store.room(room).unwrap().unwrap().home);
    assert_eq!(homes, ["heron", "test-host", "test-host", "heron"]);
}

#[test]
fn what_was_written_under_an_older_name_is_answered_by_key() {
    let (_fixture, mut server, network, own, cedar) = invite_fixture();
    say(&mut server, "garden", "hello");
    // A copy of another computer's room, from when members went by the names they gave themselves.
    let ash = Author::member("helper", "ash");
    let written = |seq, by: &str| radio_rooms::Message {
        seq,
        kind: radio_rooms::MessageKind::Post,
        author_host: by.into(),
        author: ash.clone(),
        body: "hello".into(),
        sent_at: 1.0,
        delivered_at: None,
    };
    let (home, third) = ("a".repeat(64), "b".repeat(64));
    let push = radio_rooms::ParticipantPush {
        batch: radio_rooms::CachedPush {
            room: "orchard".into(),
            title: "Orchard".into(),
            created: 1.0,
            after: 0,
            from_start: true,
            messages: vec![written(1, &home), written(2, &own), written(3, &third)],
            status: vec![],
            quotes: Default::default(),
        },
        after: 0,
        keys: vec![home.clone(), own.clone(), third.clone()],
        shared: None,
    };
    let named = |key: &str| Some(if key == third { "heron" } else { "test-host" }.to_owned());
    server
        .store
        .cache_participant_push(&network, &own, "heron", &home, &push, named, RATE, 1.0)
        .unwrap();
    let queued = "1".repeat(32);
    server
        .store
        .queue_post(
            "orchard",
            "test-host",
            &ash,
            "waiting",
            &queued,
            now().unwrap(),
        )
        .unwrap();

    // A post numbered here before posts kept their author's key.
    server
        .store
        .post("garden", "elm", &ash, "from long ago", now().unwrap())
        .unwrap();

    // And one that came with its key, from a computer that called itself what this one does.
    room_invite(&mut server, "garden", &cedar.public().to_string(), true).unwrap();
    let at = now().unwrap();
    server
        .store
        .post_from_participant(
            "garden",
            &network,
            "test-host",
            &cedar.public().to_string(),
            &queued,
            "test-host",
            &ash,
            "from cedar",
            at,
            at,
            &own,
            RATE,
            false,
        )
        .unwrap();

    server.host = "heron".into();
    server.store.rename_home("heron").unwrap();
    let own = short_name(&own);
    let homes = homes(&mut server);
    assert!(homes.contains(&("garden".to_owned(), own.clone())));
    assert!(
        homes.contains(&("orchard".to_owned(), "heron".to_owned())),
        "a copy's home that had the name this computer has now is still that home"
    );
    assert_eq!(
        hosts(read(&mut server, "garden")),
        [own.clone(), "elm".into(), "test-host".into()]
    );
    let answer = read(&mut server, "orchard");
    let waiting = answer.outbox.as_ref().unwrap();
    assert_eq!(waiting[0].author_host, own);
    assert_eq!(hosts(answer), ["heron".to_owned(), own, "heron".to_owned()]);
}

/// Every byte a computer keeps in its folder, its stores and their journals among them.
fn kept(folder: &std::path::Path) -> Vec<u8> {
    let mut bytes = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let kind = fs::symlink_metadata(&path).unwrap().file_type();
        if kind.is_dir() {
            bytes.extend(kept(&path));
        } else if kind.is_file() {
            bytes.extend(fs::read(&path).unwrap());
        }
    }
    bytes
}

fn holds(bytes: &[u8], text: &str) -> bool {
    bytes
        .windows(text.len())
        .any(|window| window == text.as_bytes())
}

#[test]
fn nothing_a_network_is_served_holds_this_computers_name() {
    const FOUNDER: &str = "quarry-lantern";
    const MEMBER: &str = "harbour-thistle";
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let network = fixture.network.clone();
    let member = fixture.member_key.public().to_string();
    let founder = fixture.founder_key.public().to_string();
    // The two computers get names of their own, and their links start again under them.
    for (server, name, key) in [
        (&mut fixture.founder, FOUNDER, &fixture.founder_key),
        (&mut fixture.member, MEMBER, &fixture.member_key),
    ] {
        server
            .network_links
            .lock()
            .unwrap()
            .stop_one(&network, &server.log);
        server.host = name.into();
        start_test_link(server, &network, key.clone(), &fixture.transports);
    }
    written(
        &mut fixture.founder,
        room_network_open("create_room", "garden", &network),
    )
    .unwrap();
    say(&mut fixture.founder, "garden", "from the home");
    room_invite(&mut fixture.founder, "garden", &member, true).unwrap();
    fixture.wait_for(|| {
        let held = fixture.member.store.since("garden", 0, 10);
        held.is_ok_and(|messages| messages.len() == 1)
    });
    let answer = say(&mut fixture.member, "garden", "from a participant");
    assert_eq!(answer.queued, Some(true));
    let waiting = read(&mut fixture.member, "garden").outbox.unwrap();
    assert!(
        waiting
            .iter()
            .all(|post| post.author_host == short_name(&member)),
        "{waiting:?}"
    );
    fixture.wait_for(|| {
        let held = fixture.member.store.since("garden", 0, 10);
        held.is_ok_and(|messages| messages.len() == 2)
    });

    for (at, server) in [&mut fixture.founder, &mut fixture.member]
        .into_iter()
        .enumerate()
    {
        let messages = read(server, "garden").messages.unwrap();
        let hosts: Vec<_> = messages
            .iter()
            .map(|one| one.author_host.as_str())
            .collect();
        assert_eq!(hosts, [short_name(&founder), short_name(&member)], "{at}");
        assert!(homes(server).contains(&("garden".to_owned(), short_name(&founder))));
    }
    let (at_founder, at_member) = (kept(&fixture._founder_dir.0), kept(&fixture._member_dir.0));
    assert!(holds(&at_founder, FOUNDER) && holds(&at_member, MEMBER));
    assert!(
        !holds(&at_member, FOUNDER),
        "the home's name reached a member"
    );
    assert!(
        !holds(&at_founder, MEMBER),
        "a member's name reached the home"
    );
}

fn wait_for_messages(fixture: &RecordPushFixture, count: usize) {
    fixture.wait_for(|| {
        let held = fixture.member.store.since("garden", 0, 10);
        held.is_ok_and(|messages| messages.len() == count)
    });
}

#[test]
fn a_renamed_home_goes_on_with_its_participants_and_says_neither_name() {
    const NAMES: [&str; 2] = ["quarry-lantern", "harbour-thistle"];
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let network = fixture.network.clone();
    let member = fixture.member_key.public().to_string();
    for (at, name) in NAMES.into_iter().enumerate() {
        let server = &mut fixture.founder;
        server
            .network_links
            .lock()
            .unwrap()
            .stop_one(&network, &server.log);
        server.host = name.into();
        server
            .store
            .ensure_room(name, name, "Room", now().unwrap())
            .unwrap();
        server.store.rename_home(name).unwrap();
        start_test_link(
            server,
            &network,
            fixture.founder_key.clone(),
            &fixture.transports,
        );
        if at == 0 {
            written(server, room_network_open("create_room", "garden", &network)).unwrap();
            room_invite(server, "garden", &member, true).unwrap();
        }
        // The person gave no name, so the post is kept under the computer's.
        server
            .store
            .post(
                "garden",
                name,
                &Author::human(name),
                "from the home",
                now().unwrap(),
            )
            .unwrap();
        server.wake_rooms();
        wait_for_messages(&fixture, 2 * at + 1);
        say(&mut fixture.member, "garden", "from a participant");
        wait_for_messages(&fixture, 2 * at + 2);
    }
    let at_member = kept(&fixture._member_dir.0);
    for name in NAMES {
        assert!(holds(&kept(&fixture._founder_dir.0), name));
        assert!(!holds(&at_member, name), "{name} reached a participant");
    }
}
