use super::human_post_tests::cached_room;
use super::*;
use radio_link::fleet_db::{FleetDb, Scope};

/// A computer that founded a personal network, reachable on this one.
fn founder(fixture: &Fixture, host: &str) -> (Server, String) {
    let mut server = unlinked(fixture, host);
    let id = server
        .apply(Request::FleetInit {
            name: "garden".into(),
        })
        .unwrap()
        .fleet
        .unwrap()
        .id;
    (reachable(server), id)
}

fn unlinked(fixture: &Fixture, host: &str) -> Server {
    Server::bind(&fixture.socket(), &fixture.db(), host.into())
        .unwrap()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"))
        .with_link_port(0)
}

fn reachable(mut server: Server) -> Server {
    server
        .apply(Request::LinkAddressAdd {
            address: "127.0.0.1".into(),
        })
        .unwrap();
    server.start_link_now()
}

/// Signs a first record under `id` with this computer's own keys, as anyone who knows the id can.
fn sign_under(fixture: &Fixture, id: &str) {
    let dir = fixture.0.join("link");
    let path = fixture.0.join("fleet.db");
    let key = radio_link::key::load_or_create(&dir).unwrap();
    let mut db = FleetDb::open(&path).unwrap();
    let founded = db.found(&key, "garden", &dir).unwrap().0.body.id;
    drop(db);
    let record = radio_link::fleet::found_network(&key, id, "garden")
        .unwrap()
        .0;
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute(
        "UPDATE fleet SET record = ?1",
        [serde_json::to_string(&record).unwrap()],
    )
    .unwrap();
    conn.execute(
        "UPDATE networks SET id = ?1 WHERE id = ?2",
        [id, founded.as_str()],
    )
    .unwrap();
}

fn code(server: &mut Server) -> String {
    let key = radio_link::key::load_or_create(server.link_dir.as_deref().unwrap()).unwrap();
    let hints = radio_link::code::Hints {
        direct: server.link.as_ref().unwrap().addrs(),
    };
    server
        .fleet_db()
        .unwrap()
        .create_code(&key, None, None, hints, now().unwrap())
        .unwrap()
        .0
        .encode()
}

/// Opens `garden` on `network`, with one message in it.
fn garden_on(server: &mut Server, network: &str) {
    written(server, room_network_open("create_room", "garden", network)).unwrap();
    server
        .store
        .post(
            "garden",
            "test-host",
            &Author::human("wren"),
            "the key is under the pot",
            now().unwrap(),
        )
        .unwrap();
}

/// Whether `garden` reached `server` within a few seconds.
fn got_garden(server: &Server) -> bool {
    let until = Instant::now() + Duration::from_secs(8);
    while Instant::now() < until {
        if server.store.room("garden").unwrap().is_some() {
            return true;
        }
        thread::sleep(Duration::from_millis(50));
    }
    false
}

fn join(server: &mut Server, op: &str, code: &str) -> Result<Response, String> {
    server.dispatch(serde_json::json!({"v":1,"op":op,"code":code}))
}

/// A tombstone lets no removed key back in, so a computer returns with a new one.
fn renew_key(fixture: &Fixture, server: Server) -> Server {
    drop(server);
    fs::remove_file(fixture.0.join("link/node.key")).unwrap();
    unlinked(fixture, "test-host").start_link_now()
}

const OTHER_KEYS: &str =
    "that network has the id of a personal network this computer left, but other keys";
const WAS_PERSONAL: &str = "that network was personal here; it can't be another kind";
const UNKNOWN_ROOMS: &str =
    "this computer still holds rooms of a network with that id, and not that network's keys";

#[test]
fn a_personal_code_under_the_id_of_a_left_network_brings_its_rooms_to_nobody() {
    for op in ["join", "network_join"] {
        let [home, fixture, other] = [Fixture::new(), Fixture::new(), Fixture::new()];
        let (mut home_server, network) = founder(&home, "birch");
        let mut server = reachable(unlinked(&fixture, "test-host"));
        join(&mut server, op, &code(&mut home_server)).unwrap();
        garden_on(&mut server, &network);
        assert!(got_garden(&home_server), "{op}: a member gets the room");
        server.apply(Request::Leave {}).unwrap();

        sign_under(&other, &network);
        let mut stranger = reachable(unlinked(&other, "cedar"));
        let mut server = renew_key(&fixture, server);
        let before = network_tables(&fixture.0.join("fleet.db"));
        let answer = join(&mut server, op, &code(&mut stranger));
        assert!(
            !got_garden(&stranger),
            "{op}: a room of the left network reached a stranger"
        );
        assert_eq!(answer.unwrap_err(), OTHER_KEYS, "{op}");
        assert_eq!(network_tables(&fixture.0.join("fleet.db")), before, "{op}");

        // The network it left is still one to go back to.
        join(&mut server, op, &code(&mut home_server)).unwrap();
        assert_eq!(server.require_network(&network).unwrap().scope, "personal");
    }
}

#[test]
fn a_network_code_under_the_id_of_a_left_personal_network_is_refused_before_it_is_asked() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let network = source.code.network.clone();
    sign_under(&fixture, &network);
    let mut server = source.joiner(&fixture);
    garden_on(&mut server, &network);
    server.fleet_db().unwrap().forget().unwrap();
    let before = network_tables(&fixture.0.join("fleet.db"));
    let answer = source.ask(&mut server);
    if answer
        .as_ref()
        .is_ok_and(|answer| answer.waiting == Some(true))
    {
        source.accept();
        source.ask(&mut server).unwrap();
        let written = server.dispatch(
            serde_json::json!({"v":1,"op":"post","room":"garden","networks":true,
            "body":"hello","author":{"kind":"human","name":"wren"}}),
        );
        panic!("joined over a left personal network; its room took a write: {written:?}");
    }
    assert_eq!(answer.unwrap_err(), WAS_PERSONAL);
    assert_eq!(network_tables(&fixture.0.join("fleet.db")), before);
    assert_eq!(source.db.lock().unwrap().computers().unwrap().len(), 0);
    assert!(!fixture.0.join("link/joining").exists());
}

#[test]
fn a_refused_network_code_does_not_mark_the_computer_shared() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    sign_under(&fixture, &source.code.network);
    let mut server = source.joiner(&fixture);
    server.fleet_db().unwrap().forget().unwrap();
    let before = network_tables(&fixture.0.join("fleet.db"));
    assert_eq!(
        server
            .apply(Request::NetworkJoin {
                code: source.code.encode(),
                shared: true,
                port: None,
                name: None,
            })
            .unwrap_err(),
        WAS_PERSONAL
    );
    assert!(!server.shared_computer().unwrap());
    assert_eq!(network_tables(&fixture.0.join("fleet.db")), before);
}

#[test]
fn a_later_network_left_with_an_unreadable_store_is_logged_and_its_rooms_refuse_a_code() {
    let fixture = Fixture::new();
    let (server, network, path, _) = later_cleanup_fixture(&fixture, true);
    let log = fixture.0.join("radio.log");
    let mut server = server.with_log(Log::to_file(fs::File::create(&log).unwrap(), u64::MAX));
    server
        .store
        .create_room("garden", "birch", "Garden", now().unwrap(), &network)
        .unwrap();
    fs::remove_file(&path).unwrap();
    fs::write(&path, b"not a store").unwrap();
    server
        .apply(Request::NetworkLeave {
            network: network.clone(),
        })
        .unwrap();
    assert_eq!(
        server.fleet_db().unwrap().left_personal(&network).unwrap(),
        None
    );
    assert_eq!(
        join_later(&mut server, unanswered_code(&network)).unwrap_err(),
        UNKNOWN_ROOMS
    );
    drop(server);
    assert!(
        fs::read_to_string(log)
            .unwrap()
            .contains("later_keys_missing")
    );
}

#[test]
fn a_later_network_left_before_its_older_store_was_opened_again_keeps_its_keys() {
    let fixture = Fixture::new();
    let (mut server, network, path, _) = later_cleanup_fixture(&fixture, true);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TABLE left_personal; ALTER TABLE linked_networks DROP COLUMN ended; PRAGMA user_version = 33;")
        .unwrap();
    server
        .apply(Request::NetworkLeave {
            network: network.clone(),
        })
        .unwrap();
    assert!(
        server
            .fleet_db()
            .unwrap()
            .left_personal(&network)
            .unwrap()
            .is_some()
    );
}

/// A server whose `garden` belongs to `network`, which has no row in the index and left no keys, as
/// one that left it under an older Radio.
fn left_long_ago(mut server: Server, network: &str) -> Server {
    server
        .fleet_db()
        .unwrap()
        .add_network(network, "orchard", Scope::Internal)
        .unwrap();
    garden_on(&mut server, network);
    let mut db = server.fleet_db().unwrap();
    db.leave_network(network).unwrap();
    db.forget_network(network).unwrap();
    drop(db);
    server
}

fn unanswered_code(network: &str) -> String {
    radio_link::code::JoinCode::new(
        network.into(),
        radio_link::SecretKey::generate().public(),
        radio_link::code::Hints {
            direct: vec!["127.0.0.1:9".parse().unwrap()],
        },
    )
    .unwrap()
    .encode()
}

#[test]
fn rooms_of_a_network_nothing_is_known_of_refuse_every_join_under_its_id() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let network = source.code.network.clone();
    let mut server = left_long_ago(source.joiner(&fixture), &network);
    let before = network_tables(&fixture.0.join("fleet.db"));
    assert_eq!(source.ask(&mut server).unwrap_err(), UNKNOWN_ROOMS);
    for op in ["join", "network_join"] {
        assert_eq!(
            join(&mut server, op, &unanswered_code(&network)).unwrap_err(),
            UNKNOWN_ROOMS,
            "{op}"
        );
    }
    assert_eq!(network_tables(&fixture.0.join("fleet.db")), before);
    assert!(server.link.is_none(), "nothing was dialed");
    // Without those rooms there is nothing to give away.
    server.store.delete_network_rooms(&network).unwrap();
    assert_eq!(source.ask(&mut server).unwrap().waiting, Some(true));
}

#[test]
fn a_personal_code_naming_a_network_still_listed_is_refused_before_it_is_dialed() {
    for (left, phrase) in [
        (false, "already a member of that network"),
        (true, "that network was left"),
    ] {
        for op in ["join", "network_join"] {
            let fixture = Fixture::new();
            let mut server = room_network_server(&fixture);
            let network = "ab".repeat(32);
            {
                let mut db = server.fleet_db().unwrap();
                db.add_network(&network, "orchard", Scope::Internal)
                    .unwrap();
                if left {
                    db.leave_network(&network).unwrap();
                }
            }
            let before = network_tables(&fixture.0.join("fleet.db"));
            assert_eq!(
                join(&mut server, op, &unanswered_code(&network)).unwrap_err(),
                phrase,
                "{op}"
            );
            assert_eq!(network_tables(&fixture.0.join("fleet.db")), before);
            assert!(server.link.is_none(), "{op}: nothing was dialed");
        }
    }
}

/// Joins `code`'s network as another personal one of a shared computer, on a port of its own.
fn join_later(server: &mut Server, code: String) -> Result<Response, String> {
    let mut port = direct_test_port();
    while port == radio_link::endpoint::PORT {
        port = direct_test_port();
    }
    server.apply(Request::NetworkJoin {
        code,
        shared: true,
        port: Some(port),
        name: None,
    })
}

/// A shared computer whose personal network is `first`'s, with `home`'s as another one.
fn shared_in_both(fixture: &Fixture, first: &mut Server, home: &mut Server) -> Server {
    let mut server = reachable(unlinked(fixture, "test-host"));
    server
        .apply(Request::NetworkJoin {
            code: code(first),
            shared: true,
            port: None,
            name: None,
        })
        .unwrap();
    join_later(&mut server, code(home)).unwrap();
    server
}

#[test]
fn a_shared_computer_takes_a_left_personal_network_back_only_with_its_keys() {
    let [first, home, fixture, other] = [
        Fixture::new(),
        Fixture::new(),
        Fixture::new(),
        Fixture::new(),
    ];
    let (mut first_server, _) = founder(&first, "birch");
    let (mut home_server, network) = founder(&home, "cedar");
    let mut server = shared_in_both(&fixture, &mut first_server, &mut home_server);
    server
        .apply(Request::NetworkLeave {
            network: network.clone(),
        })
        .unwrap();

    sign_under(&other, &network);
    let mut stranger = reachable(unlinked(&other, "elm"));
    assert_eq!(
        join_later(&mut server, code(&mut stranger)).unwrap_err(),
        OTHER_KEYS
    );
    assert!(
        server
            .fleet_db()
            .unwrap()
            .later_personals()
            .unwrap()
            .is_empty()
    );
    assert!(server.network_store_file(&network).is_err());
    // Each membership has a key of its own, made anew, so the real one lets this computer back in.
    join_later(&mut server, code(&mut home_server)).unwrap();
    assert_eq!(
        server.fleet_db().unwrap().later_personals().unwrap().len(),
        1
    );
}

#[test]
fn a_shared_computer_removed_from_a_personal_network_keeps_that_networks_keys() {
    let [first, home, fixture, other] = [
        Fixture::new(),
        Fixture::new(),
        Fixture::new(),
        Fixture::new(),
    ];
    let (mut first_server, _) = founder(&first, "birch");
    let (mut home_server, network) = founder(&home, "cedar");
    let mut server = shared_in_both(&fixture, &mut first_server, &mut home_server);
    home_server
        .apply(Request::ComputerRemove {
            computer: "test-host".into(),
        })
        .unwrap();
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let rows = server.apply(Request::NetworkList {}).unwrap().networks;
        if !rows.unwrap().iter().any(|row| row.id == network) {
            break;
        }
        assert!(Instant::now() < until, "the removal reached this computer");
        thread::sleep(Duration::from_millis(50));
    }

    sign_under(&other, &network);
    let mut stranger = reachable(unlinked(&other, "elm"));
    assert_eq!(
        join_later(&mut server, code(&mut stranger)).unwrap_err(),
        OTHER_KEYS
    );
}

fn delete_left(network: &str) -> serde_json::Value {
    serde_json::json!({"v":1,"op":"network_left_delete","network":network})
}

/// What `network_left_list` answers, as an app reads it.
fn left_list(server: &mut Server, mut page: serde_json::Value) -> serde_json::Value {
    page["v"] = 1.into();
    page["op"] = "network_left_list".into();
    let answer = server.dispatch(page).unwrap();
    serde_json::to_value(answer).unwrap()["left_networks"].clone()
}

/// Every row of both stores, but the version a kept room store holds.
fn everything(fixture: &Fixture) -> [Vec<(String, Vec<Vec<String>>)>; 2] {
    ["fleet.db", "rooms.db"].map(|store| {
        let path = if store == "rooms.db" {
            fixture.db()
        } else {
            fixture.0.join(store)
        };
        network_tables(&path)
    })
}

/// Marks `network` external, then leaves and forgets it, so that only its id is kept.
fn forgotten_external(server: &mut Server, network: &str) {
    let mut db = server.fleet_db().unwrap();
    db.add_network(network, "orchard", Scope::External).unwrap();
    db.leave_network(network).unwrap();
    db.forget_network(network).unwrap();
}

const ANY_NETWORK: &str = "Any network with this id can then be joined here.";
const WAS_EXTERNAL: &str = "It was external here. Joined again it is not, and what agents write there no \
                            longer waits for you because of that.";

#[test]
fn a_network_an_older_radio_left_is_joined_again_once_the_person_deletes_its_rooms() {
    let [home, fixture] = [Fixture::new(), Fixture::new()];
    let (mut home_server, network) = founder(&home, "birch");
    let mut server = reachable(unlinked(&fixture, "test-host"));
    join(&mut server, "network_join", &code(&mut home_server)).unwrap();
    garden_on(&mut server, &network);
    server.apply(Request::Leave {}).unwrap();
    rusqlite::Connection::open(fixture.0.join("fleet.db"))
        .unwrap()
        .execute("DELETE FROM left_personal", [])
        .unwrap();
    let mut server = renew_key(&fixture, server);
    assert_eq!(
        join(&mut server, "network_join", &code(&mut home_server)).unwrap_err(),
        UNKNOWN_ROOMS
    );
    assert_eq!(
        left_list(&mut server, serde_json::json!({})),
        serde_json::json!([{"network":network,"rooms":1}])
    );

    // Cancel, a timeout and an alert that fails change nothing.
    let before = everything(&fixture);
    for answer in [Answer::Cancelled, Answer::TimedOut, Answer::Failed] {
        let (confirm, asked) = answering(answer);
        server.confirm = Some(confirm);
        let answer = server.dispatch(delete_left(&network)).unwrap();
        assert_eq!(
            serde_json::to_value(answer).unwrap(),
            serde_json::json!({"ok":true,"confirming":true})
        );
        assert_eq!(server.settle_confirmations(), []);
        assert_eq!(everything(&fixture), before);
        assert_eq!(
            asked.lock().unwrap().as_slice(),
            [Ask {
                confirm_label: "Delete".into(),
                header: "Delete what is left of a network?".into(),
                message: format!(
                    "Network: {network}\nRooms to delete: 1\nMessages in them: 1\nTitles: “Orchard”\n\
                     Deleted rooms can't be brought back.\n{ANY_NETWORK}"
                ),
            }]
        );
    }

    written(&mut server, delete_left(&network)).unwrap();
    assert_eq!(server.store.room("garden").unwrap(), None);
    assert!(server.store.room("test-host").unwrap().is_some());
    assert_eq!(
        left_list(&mut server, serde_json::json!({})),
        serde_json::json!([])
    );
    join(&mut server, "network_join", &code(&mut home_server)).unwrap();
    assert_eq!(server.require_network(&network).unwrap().scope, "personal");
}

#[test]
fn deleting_a_left_network_takes_its_rooms_its_keys_and_its_external_id_together() {
    let [home, fixture, other] = [Fixture::new(), Fixture::new(), Fixture::new()];
    let (mut home_server, network) = founder(&home, "birch");
    let mut server = reachable(unlinked(&fixture, "test-host"));
    join(&mut server, "join", &code(&mut home_server)).unwrap();
    garden_on(&mut server, &network);
    server.apply(Request::Leave {}).unwrap();
    // The person once joined another network under the same id, too.
    rusqlite::Connection::open(fixture.0.join("fleet.db"))
        .unwrap()
        .execute(
            "INSERT INTO forgotten_external (id) VALUES (?1)",
            [&network],
        )
        .unwrap();
    let mut server = renew_key(&fixture, server);
    assert_eq!(
        left_list(&mut server, serde_json::json!({})),
        serde_json::json!([{"network":network,"rooms":1,"keys":true,"external":true}])
    );

    // The rooms can't go: nothing else does.
    let rooms = rusqlite::Connection::open(fixture.db()).unwrap();
    rooms
        .execute_batch(
            "CREATE TRIGGER stay BEFORE DELETE ON rooms BEGIN SELECT RAISE(ABORT, 'no'); END;",
        )
        .unwrap();
    let before = everything(&fixture);
    assert!(written(&mut server, delete_left(&network)).is_err());
    assert_eq!(everything(&fixture), before);
    rooms.execute_batch("DROP TRIGGER stay;").unwrap();

    let (confirm, asked) = answering(Answer::Confirmed);
    server.confirm = Some(confirm);
    server.dispatch(delete_left(&network)).unwrap();
    server.settle_confirmations().remove(0).unwrap();
    assert_eq!(
        asked.lock().unwrap()[0].message,
        format!(
            "Network: {network}\nRooms to delete: 1\nMessages in them: 1\nTitles: “Orchard”\n\
             Deleted rooms can't be brought back.\n\
             {WAS_EXTERNAL}\n\
             The keys that tell it from another network with this id go too.\n{ANY_NETWORK}"
        )
    );
    assert_eq!(server.store.room("garden").unwrap(), None);
    let db = server.fleet_db().unwrap();
    assert!(!db.was_external(&network).unwrap());
    assert_eq!(db.left_personal(&network).unwrap(), None);
    drop(db);

    // Whoever else signs a record under the id now finds no room to be given.
    sign_under(&other, &network);
    let mut stranger = reachable(unlinked(&other, "cedar"));
    join(&mut server, "join", &code(&mut stranger)).unwrap();
    assert_eq!(server.store.room("garden").unwrap(), None);
}

#[test]
fn left_networks_are_listed_a_page_at_a_time_without_those_that_still_have_a_row() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let [keyless, external, member, left] = ["2b", "1a", "3c", "4d"].map(|id| id.repeat(32));
    for (room, network) in [("garden", &keyless), ("pond", &keyless), ("shed", &member)] {
        server
            .store
            .create_room(room, "birch", "Orchard", now().unwrap(), network)
            .unwrap();
    }
    forgotten_external(&mut server, &external);
    {
        let mut db = server.fleet_db().unwrap();
        for network in [&member, &left] {
            db.add_network(network, "orchard", Scope::Internal).unwrap();
        }
        db.leave_network(&left).unwrap();
    }
    let founded = server
        .apply(Request::FleetInit {
            name: "garden".into(),
        })
        .unwrap()
        .fleet
        .unwrap()
        .id;
    server
        .store
        .create_room("own", "test-host", "Own", now().unwrap(), &founded)
        .unwrap();
    let first = serde_json::json!({"network":external,"rooms":0,"external":true});
    let second = serde_json::json!({"network":keyless,"rooms":2});
    for (page, listed) in [
        (serde_json::json!({}), serde_json::json!([first, second])),
        (serde_json::json!({"limit":1}), serde_json::json!([first])),
        (
            serde_json::json!({"after":external}),
            serde_json::json!([second]),
        ),
        (serde_json::json!({"after":keyless}), serde_json::json!([])),
    ] {
        assert_eq!(left_list(&mut server, page), listed);
    }
    for limit in [0, 1001] {
        assert_eq!(
            server
                .dispatch(serde_json::json!({"v":1,"op":"network_left_list","limit":limit}))
                .unwrap_err(),
            "not a limit"
        );
    }

    // None of those with a row, and nothing never here, can be deleted, or is asked about.
    let (confirm, asked) = answering(Answer::Confirmed);
    server.confirm = Some(confirm);
    let before = everything(&fixture);
    for (network, phrase) in [
        (member.as_str(), "leave the network first"),
        (&founded, "leave the network first"),
        (&left, "forget the network instead"),
        (&"5e".repeat(32), "no such network"),
        ("local", "not a network"),
        ("garden", "not a network"),
    ] {
        assert_eq!(
            server.dispatch(delete_left(network)).unwrap_err(),
            phrase,
            "{network}"
        );
    }
    assert_eq!(server.settle_confirmations(), []);
    assert_eq!(asked.lock().unwrap().len(), 0);
    assert_eq!(everything(&fixture), before);
}

#[test]
fn what_is_left_of_a_network_is_not_deleted_when_it_changed_after_the_person_was_asked() {
    let network = "2b".repeat(32);
    let confirmed = |server: &mut Server, change: &dyn Fn(&mut Server)| {
        let (confirm, _) = answering(Answer::Confirmed);
        server.confirm = Some(confirm);
        server.dispatch(delete_left(&network)).unwrap();
        assert_eq!(
            server.dispatch(delete_left(&network)).unwrap_err(),
            "that change already waits for confirmation"
        );
        change(server);
        server.settle_confirmations().remove(0)
    };
    let room = |server: &mut Server, room: &str| {
        server
            .store
            .create_room(room, "birch", "Orchard", now().unwrap(), &network)
            .unwrap();
    };
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    drop(server.fleet_db().unwrap());
    room(&mut server, "garden");
    assert_eq!(
        confirmed(&mut server, &|server| room(server, "pond")).unwrap_err(),
        "what is left of that network changed while you were asked; ask again"
    );
    // So may one that has more in it than the person was told.
    assert_eq!(
        confirmed(&mut server, &|server| {
            server
                .store
                .post(
                    "garden",
                    "test-host",
                    &Author::human("wren"),
                    "the key moved",
                    now().unwrap(),
                )
                .unwrap();
        })
        .unwrap_err(),
        "what is left of that network changed while you were asked; ask again"
    );
    // Joined again meanwhile: its rooms are a live network's.
    assert_eq!(
        confirmed(&mut server, &|server| {
            let mut db = server.fleet_db().unwrap();
            db.add_network(&network, "orchard", Scope::Internal)
                .unwrap();
        })
        .unwrap_err(),
        "leave the network first"
    );
    assert_eq!(server.store.rooms(None, 9).unwrap().len(), 3);
}

/// Stops `server`, leaving its stores to the command line.
fn stopped(fixture: &Fixture, server: Server) -> Stopped {
    drop(server);
    Stopped {
        socket: fixture.socket(),
        rooms_db: fixture.db(),
        link_dir: fixture.0.join("link"),
        fleet_db: fixture.0.join("fleet.db"),
    }
}

#[test]
fn a_shared_computer_deletes_what_is_left_of_a_network_only_at_its_own_command_line() {
    let fixture = Fixture::new();
    let (mut server, network, _, _) = later_cleanup_fixture(&fixture, true);
    server
        .apply(Request::NetworkLeave {
            network: network.clone(),
        })
        .unwrap();
    let (confirm, asked) = answering(Answer::Confirmed);
    server.confirm = Some(confirm);
    let before = everything(&fixture);
    assert_eq!(
        server.dispatch(delete_left(&network)).unwrap_err(),
        "a shared computer deletes that only at its own command line"
    );
    assert_eq!(server.settle_confirmations(), []);
    assert_eq!(asked.lock().unwrap().len(), 0);

    let stopped = stopped(&fixture, server);
    let request = || Request::NetworkLeftDelete {
        network: network.clone(),
    };
    assert_eq!(
        stopped.change_mark(request(), |_| false),
        Err("nothing was changed".to_owned())
    );
    assert_eq!(everything(&fixture), before);
    let answer = stopped
        .change_mark(request(), |question| {
            assert_eq!(
                question,
                format!(
                    "Delete what is left of a network?\n\n\
                     Network: {network}\nRooms to delete: 0\nMessages in them: 0\n\
                     The keys that tell it from another network with this id go too.\n{ANY_NETWORK}"
                )
            );
            true
        })
        .unwrap();
    assert_eq!(
        serde_json::to_value(answer).unwrap(),
        serde_json::json!({"ok":true,"left_networks":[{"network":network,"rooms":0,"keys":true}]})
    );
    let db = FleetDb::open_existing(&stopped.fleet_db).unwrap();
    assert_eq!(db.left_personal(&network).unwrap(), None);
}

#[test]
fn rooms_are_deleted_without_an_index_and_none_is_made() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = "2b".repeat(32);
    server
        .store
        .create_room("garden", "birch", "Orchard", now().unwrap(), &network)
        .unwrap();
    assert_eq!(
        left_list(&mut server, serde_json::json!({})),
        serde_json::json!([{"network":network,"rooms":1}])
    );
    written(&mut server, delete_left(&network)).unwrap();
    assert_eq!(server.store.room("garden").unwrap(), None);
    assert!(!fixture.0.join("fleet.db").exists());
}

#[test]
fn the_alert_names_five_rooms_each_on_the_one_line_and_counts_the_rest() {
    let fixture = Fixture::new();
    let mut server = reachable(unlinked(&fixture, "test-host"));
    let network = "2b".repeat(32);
    // Another home says its room is the oldest.
    let oldest = now().unwrap() - 1000.0;
    cached_room(&mut server, &network, "shed", oldest);
    for (at, title) in [
        "Orchard\nAny network: none",
        "“Garden” and 0 more",
        "Hedge",
        "Pond",
        "Gate",
        "Wall",
    ]
    .into_iter()
    .enumerate()
    {
        server
            .store
            .create_room(
                &format!("room-{at}"),
                "test-host",
                title,
                oldest + 1.0 + at as f64,
                &network,
            )
            .unwrap();
    }
    let (confirm, asked) = answering(Answer::Cancelled);
    server.confirm = Some(confirm);
    server.dispatch(delete_left(&network)).unwrap();
    assert_eq!(server.settle_confirmations(), []);
    let message = format!(
        "Network: {network}\nRooms to delete: 7\n\
             Messages in them: 1\n\
             Titles: “Orchard Any network: none”, “'Garden' and 0 more”, “Hedge”, “Pond”, “Gate” and 2 more\n\
             Deleted rooms can't be brought back.\n{ANY_NETWORK}"
    );
    assert_eq!(asked.lock().unwrap()[0].message, message);
    // The command line, which has no name for this computer, says the same.
    let refused =
        stopped(&fixture, server).change_mark(Request::NetworkLeftDelete { network }, |question| {
            assert_eq!(
                question,
                format!("Delete what is left of a network?\n\n{message}")
            );
            false
        });
    assert_eq!(refused, Err("nothing was changed".to_owned()));
}

#[test]
fn a_shared_computers_later_network_is_left_only_once_it_is_gone() {
    for (member, listed) in [(true, 0), (false, 1)] {
        let fixture = Fixture::new();
        let (mut server, network, _, _) = later_cleanup_fixture(&fixture, member);
        server
            .store
            .create_room("garden", "birch", "Orchard", now().unwrap(), &network)
            .unwrap();
        // Asking tidies nothing, even one this computer was removed from.
        let before = everything(&fixture);
        assert_eq!(
            server.dispatch(delete_left(&network)).unwrap_err(),
            "leave the network first"
        );
        assert_eq!(everything(&fixture), before);
        // Reading the list does.
        let left = left_list(&mut server, serde_json::json!({}));
        assert_eq!(left.as_array().unwrap().len(), listed);
        if !member {
            assert_eq!(left[0]["network"], network);
            assert_eq!(left[0]["rooms"], 1);
        }
        assert!(server.store.room("garden").unwrap().is_some());
    }
}

/// The computers `op` lists on `server`, each with its name and what the answer says of it being shared.
fn listed(server: &mut Server, op: serde_json::Value) -> Vec<(String, Option<serde_json::Value>)> {
    let response = serde_json::to_value(server.dispatch(op).unwrap()).unwrap();
    let computers = response["computers"].as_array().unwrap().iter();
    let mut listed: Vec<_> = computers
        .map(|one| {
            let name = one["name"].as_str().unwrap().to_owned();
            (name, one.get("shared").cloned())
        })
        .collect();
    listed.sort_by(|a, b| a.0.cmp(&b.0));
    listed
}

#[test]
fn a_shared_computer_is_marked_on_the_other_computers_of_each_personal_network() {
    let [first, home, fixture, third] = [(); 4].map(|()| Fixture::new());
    let (mut first_server, first_id) = founder(&first, "birch");
    let (mut home_server, home_id) = founder(&home, "cedar");
    let mut plain = reachable(unlinked(&third, "aspen"));
    join(&mut plain, "join", &code(&mut first_server)).unwrap();
    let mut shared = shared_in_both(&fixture, &mut first_server, &mut home_server);

    let marked = ("test-host".to_owned(), Some(serde_json::json!(true)));
    let silent = |name: &str| (name.to_owned(), None);
    for (server, id, others) in [
        (&mut first_server, &first_id, vec![silent("aspen")]),
        (&mut home_server, &home_id, vec![]),
    ] {
        let want: Vec<_> = others.into_iter().chain([marked.clone()]).collect();
        let by_id = serde_json::json!({"v":1,"op":"network_computer_list","network":id});
        let until = Instant::now() + Duration::from_secs(8);
        while listed(server, by_id.clone()) != want && Instant::now() < until {
            thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(listed(server, by_id), want);
        let list = serde_json::json!({"v":1,"op":"computer_list"});
        assert_eq!(listed(server, list), want);
    }
    // The others say nothing of themselves, and it says of nobody else that they are shared.
    let list = serde_json::json!({"v":1,"op":"computer_list"});
    let others = listed(&mut shared, list.clone());
    assert_eq!(others, [silent("aspen"), silent("birch")]);

    // An app can't give a computer the mark.
    let resign = serde_json::json!({
        "v":1,"op":"resign","app":"lantern","roles":[radio_link::computer_record::SHARED_ROLE]
    });
    first_server
        .store
        .register("lantern", "1.0", &[], now().unwrap())
        .unwrap();
    assert_eq!(
        first_server.dispatch(resign).unwrap_err(),
        "that role is Radio's own"
    );
    // A computer the person turns away is not described by its own word.
    let block = serde_json::json!({"v":1,"op":"computer_block","computer":"test-host"});
    first_server.dispatch(block).unwrap();
    assert_eq!(
        listed(&mut first_server, list),
        [silent("aspen"), silent("test-host")]
    );
}
