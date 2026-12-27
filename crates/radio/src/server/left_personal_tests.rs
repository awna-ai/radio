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
    server
        .dispatch(room_network_open("create_room", "garden", network))
        .unwrap();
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
        .execute_batch("DROP TABLE left_personal; PRAGMA user_version = 33;")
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
