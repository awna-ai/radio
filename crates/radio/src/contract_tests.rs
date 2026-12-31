use super::tests::{half_close, read_timeout};
use super::*;
use serde_json::Value;
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    thread,
};

#[path = "../tests/support/contract_match.rs"]
mod contract_match;
use contract_match::{contained, exact};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn link_replay_major_one_contract() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../contract/v1"));
    let mut paths: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no contract fixtures");
    let fixtures: Vec<Value> = paths
        .iter()
        .map(|path| {
            let value: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            let object = value.as_object().unwrap();
            assert_eq!(object.len(), 3, "{}", path.display());
            assert!(
                object.contains_key("request")
                    && object.contains_key("response")
                    && object.get("exact").unwrap().is_boolean()
            );
            value
        })
        .collect();
    let (deliveries, fixtures): (Vec<_>, Vec<_>) = fixtures
        .into_iter()
        .zip(paths)
        .partition(|(_, path)| path.file_name().unwrap() == "90-deliveries.json");
    let (work_together, fixtures): (Vec<_>, Vec<_>) =
        fixtures.into_iter().partition(|(_, path)| {
            matches!(
                path.file_name().unwrap().to_str().unwrap(),
                "88-network_work_together_set.json"
                    | "89-network_work_together_set_refused.json"
                    | "91-send_network_refused.json"
                    | "92-network_direct_set.json"
                    | "93-network_direct_set_refused.json"
            )
        });
    let (rooms, fixtures): (Vec<_>, Vec<_>) = fixtures.into_iter().partition(|(_, path)| {
        path.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .split_once('-')
            .is_some_and(|(number, _)| {
                matches!(number, "78" | "79" | "80" | "81" | "82" | "83" | "84")
            })
    });
    let (network, legacy): (Vec<_>, Vec<_>) = fixtures.into_iter().partition(|(fixture, _)| {
        fixture["request"]["op"]
            .as_str()
            .unwrap()
            .starts_with("network_")
    });
    let (scoped, network): (Vec<_>, Vec<_>) = network.into_iter().partition(|(fixture, _)| {
        fixture["request"]["op"] == "network_init" && fixture["request"]["scope"].is_string()
    });
    let mut rooms = rooms;
    rooms.sort_by_key(|(_, path)| {
        let name = path.file_name().unwrap().to_str().unwrap();
        if name.starts_with("83-") {
            "85".to_owned()
        } else {
            name.to_owned()
        }
    });
    for fixture in deliveries {
        replay_contract(vec![fixture]);
    }
    for fixture in work_together {
        replay_contract(vec![fixture]);
    }
    replay_contract(rooms);
    replay_contract(legacy);
    replay_contract(network);
    for fixture in scoped {
        replay_contract(vec![fixture]);
    }
}

/// An alert whose person opens the rooms they are asked about, and leaves and deletes the network
/// they are asked about, so that later fixtures find them so,
/// and cancels everything else.
fn room_confirm() -> Arc<confirm::Confirm> {
    Arc::new(|ask: &Ask| match ask.confirm_label.as_str() {
        "Open" | "Leave" | "Delete" => confirm::Answer::Confirmed,
        _ => confirm::Answer::Cancelled,
    })
}

fn replay_contract(fixtures: Vec<(Value, PathBuf)>) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let temp = Temp(PathBuf::from(format!(
        "/tmp/rd-contract-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let socket = temp.0.join("radio.sock");
    let mut server = Server::bind(&socket, &temp.0.join("rooms.db"), "test-host".into())
        .unwrap()
        .with_link_dir(temp.0.join(".config/radio"))
        .with_fleet_db(temp.0.join("fleet.db"))
        .with_confirm(Some(room_confirm()));
    if fixtures
        .first()
        .is_some_and(|(_, path)| path.file_name().unwrap() == "91-send_network_refused.json")
    {
        server.dispatch(serde_json::json!({"v":1,"op":"register","app":"notes","app_version":"1","members":[]})).unwrap();
    }
    // Room network fixtures have their own member network, independent of leave fixtures.
    let mut network_id = None;
    if fixtures.first().is_some_and(|(fixture, _)| {
        fixture["request"]["op"] == "create_room" && fixture["request"]["network"] == "<network>"
    }) {
        let answer = server
            .dispatch(
                serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"}),
            )
            .unwrap();
        network_id = Some(answer.network.unwrap().id);
    }
    if let Some((fixture, path)) = fixtures.first()
        && matches!(
            fixture["request"]["op"].as_str(),
            Some("network_work_together_set" | "network_direct_set")
        )
    {
        let scope = match path.file_name().unwrap().to_str().unwrap() {
            "88-network_work_together_set.json" | "92-network_direct_set.json" => "internal",
            "93-network_direct_set_refused.json" => "external",
            _ => "personal",
        };
        if fixture["request"]["op"] == "network_direct_set" {
            server
                .fleet_db()
                .unwrap()
                .add_link_address("127.0.0.1".parse().unwrap())
                .unwrap();
        }
        let answer = server
            .dispatch(serde_json::json!({
                "v":1,"op":"network_init","name":"orchard","scope":scope
            }))
            .unwrap();
        network_id = Some(answer.network.unwrap().id);
    }
    if fixtures
        .first()
        .is_some_and(|(fixture, _)| fixture["request"]["op"] == "deliveries")
    {
        server.dispatch(serde_json::json!({"v":1,"op":"register","app":"notes","app_version":"1.0.0","members":[]})).unwrap();
        let mut db = server.fleet_db().unwrap();
        let network = db
            .found(
                &radio_link::SecretKey::generate(),
                "garden",
                &temp.0.join(".config/radio"),
            )
            .unwrap()
            .0
            .body
            .id;
        db.add_arrival(
            "notes",
            "letter",
            5,
            "birch",
            &"b".repeat(64),
            2.0,
            &network,
            "personal",
        )
        .unwrap();
    }
    let connections = fixtures.len();
    let worker = thread::spawn(move || {
        for _ in 0..connections {
            let (stream, _) = server.listener.as_ref().unwrap().accept().unwrap();
            server.serve_one(stream);
            server.settle_confirmations();
        }
    });
    for (fixture, path) in fixtures {
        let mut request = fixture["request"].clone();
        // The personal network has a random id, captured from its creation answer.
        if request["network"] == "<network>" {
            request["network"] =
                Value::String(network_id.clone().expect("network_init must run first"));
        }
        let mut stream = UnixStream::connect(&socket).unwrap();
        read_timeout(&stream, Duration::from_secs(5));
        // The recorded request, sent compact.
        serde_json::to_writer(&mut stream, &request).unwrap();
        stream.write_all(b"\n").unwrap();
        half_close(&stream);
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        let actual: Value = serde_json::from_str(&line).unwrap();
        if request["op"] == "network_init" && actual["ok"] == true {
            network_id = Some(actual["network"]["id"].as_str().unwrap().to_owned());
        }
        if fixture["exact"] == true {
            assert!(
                exact(&fixture["response"], &actual),
                "{}: expected {} in {}",
                path.display(),
                fixture["response"],
                actual
            );
        } else {
            assert!(
                contained(&fixture["response"], &actual, ""),
                "{}: expected {} in {}",
                path.display(),
                fixture["response"],
                actual
            );
        }
    }
    worker.join().unwrap();
}

#[test]
fn room_network_contract_fixtures_in_process() {
    let fixture = super::tests::Fixture::new();
    let mut server = super::tests::room_network_server(&fixture).with_confirm(Some(room_confirm()));
    let answer = server
        .dispatch(
            serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"}),
        )
        .unwrap();
    let network = answer.network.unwrap().id;
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../contract/v1"));
    for name in [
        "78-create_room_network.json",
        "79-list_rooms_networks.json",
        "80-read_network_room_hidden.json",
        "81-read_network_room_labelled.json",
        "82-network_leave_scoped.json",
        "84-post_left_network_room.json",
        "83-network_forget.json",
    ] {
        let fixture: Value = serde_json::from_slice(&fs::read(dir.join(name)).unwrap()).unwrap();
        let mut request = fixture["request"].clone();
        if request["network"] == "<network>" {
            request["network"] = Value::String(network.clone());
        }
        let response = match server.dispatch(request) {
            Ok(answer) => answer,
            Err(error) => failure(error),
        };
        server.settle_confirmations();
        let actual = serde_json::to_value(response).unwrap();
        if fixture["exact"] == true {
            assert_eq!(fixture["response"], actual, "{name}");
        } else {
            assert!(
                contained(&fixture["response"], &actual, ""),
                "{name}: expected {} in {}",
                fixture["response"],
                actual
            );
        }
    }
}

#[test]
fn network_switch_contract_fixtures_in_process() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../contract/v1"));
    for (name, scope) in [
        ("88-network_work_together_set.json", "internal"),
        ("89-network_work_together_set_refused.json", "personal"),
        ("92-network_direct_set.json", "internal"),
        ("93-network_direct_set_refused.json", "external"),
    ] {
        let fixture = super::tests::Fixture::new();
        let mut server = super::tests::room_network_server(&fixture)
            .with_confirm(Some(Arc::new(|_: &Ask| confirm::Answer::Cancelled)));
        let answer = server
            .dispatch(serde_json::json!({
                "v":1,"op":"network_init","name":"orchard","scope":scope
            }))
            .unwrap();
        let network = answer.network.unwrap().id;
        if name.starts_with("92-") || name.starts_with("93-") {
            server
                .fleet_db()
                .unwrap()
                .add_link_address("127.0.0.1".parse().unwrap())
                .unwrap();
        }
        let fixture: Value = serde_json::from_slice(&fs::read(dir.join(name)).unwrap()).unwrap();
        let mut request = fixture["request"].clone();
        request["network"] = Value::String(network);
        let response = match server.dispatch(request) {
            Ok(answer) => answer,
            Err(error) => failure(error),
        };
        let actual = serde_json::to_value(response).unwrap();
        if fixture["exact"] == true {
            assert_eq!(fixture["response"], actual, "{name}");
        } else {
            assert!(
                contained(&fixture["response"], &actual, ""),
                "{name}: expected {} in {}",
                fixture["response"],
                actual
            );
        }
    }
}

#[test]
fn send_network_refusal_contract_fixture_in_process() {
    let fixture = super::tests::Fixture::new();
    let mut server = super::tests::room_network_server(&fixture);
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"register","app":"notes","app_version":"1","members":[]}),
        )
        .unwrap();
    let value: Value = serde_json::from_str(include_str!(
        "../../../contract/v1/91-send_network_refused.json"
    ))
    .unwrap();
    let error = server.dispatch(value["request"].clone()).unwrap_err();
    assert_eq!(
        serde_json::to_value(failure(error)).unwrap(),
        value["response"]
    );
    assert!(server.link.is_none());
}
