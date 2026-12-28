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
    let hosts = |answer: Response| {
        let messages = answer.messages.unwrap();
        messages
            .into_iter()
            .map(|message| message.author_host)
            .collect::<Vec<_>>()
    };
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
