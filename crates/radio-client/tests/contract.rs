use std::fs;

fn contract_number(label: &str) -> u32 {
    let contract = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../CONTRACT.md"))
        .expect("CONTRACT.md must be readable");
    let prefix = format!("{label}: ");
    let values: Vec<_> = contract
        .lines()
        .filter_map(|line| line.strip_prefix(&prefix))
        .collect();
    assert_eq!(values.len(), 1, "expected exactly one {label}: line");
    values[0]
        .parse()
        .unwrap_or_else(|_| panic!("{label} must be a u32"))
}

#[test]
fn contract_major_matches_the_crate() {
    assert_eq!(
        contract_number("Protocol major"),
        radio_client::PROTOCOL_MAJOR
    );
}

#[test]
fn contract_minor_matches_the_crate() {
    assert_eq!(
        contract_number("Protocol minor"),
        radio_client::PROTOCOL_MINOR
    );
}

#[test]
fn cached_rooms_are_available_in_protocol_minor() {
    assert_eq!(radio_client::PROTOCOL_MINOR, 77);
    assert_eq!(contract_number("Protocol minor"), 77);
}

#[test]
fn file_ops_and_protocol_minor_are_available() {
    for op in [
        "send",
        "delivery_folder_set",
        "delivery_folder_clear",
        "deliveries",
    ] {
        assert!(radio_client::OPS.contains(&op), "{op}");
    }
    assert_eq!(radio_client::PROTOCOL_MINOR, 77);
}

#[test]
fn file_requests_round_trip_and_refuse_unknown_fields() {
    use radio_client::Request;
    use serde_json::json;
    for value in [
        json!({"op":"send","app":"notes","computer":"garden","name":"letter","file":"/letter"}),
        json!({"op":"delivery_folder_set","app":"notes","folder":"/inbox"}),
        json!({"op":"delivery_folder_set","app":"notes","folder":"/inbox","personal_only":true}),
        json!({"op":"delivery_folder_clear","app":"notes"}),
        json!({"op":"deliveries","app":"notes"}),
        json!({"op":"deliveries","app":"notes","after":0,"limit":100}),
        json!({"op":"deliveries","app":"notes","after":u64::MAX,"limit":500}),
    ] {
        let request: Request = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), value);
        let mut unknown = value;
        unknown["extra"] = true.into();
        assert!(serde_json::from_value::<Request>(unknown).is_err());
    }
    for value in [json!(-1), json!(1.5), json!("1")] {
        assert!(
            serde_json::from_value::<Request>(
                json!({"op":"deliveries","app":"notes","after":value})
            )
            .is_err()
        );
    }
}

#[test]
fn delivery_answers_round_trip() {
    let value = serde_json::json!({"ok":true,"size":5,"deliveries":[{"id":7,"computer":"birch","key":"b".repeat(64),"name":"letter","size":5,"at":1700000000.5,"network":"a".repeat(64),"scope":"internal"}]});
    let response: radio_client::Response = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(response).unwrap(), value);
}

#[test]
fn deliveries_from_an_older_daemon_still_parse() {
    let value = serde_json::json!({"ok":true,"deliveries":[{"id":7,"computer":"birch","key":"b".repeat(64),"name":"letter","size":5,"at":2.0}]});
    let response: radio_client::Response = serde_json::from_value(value).unwrap();
    let encoded = serde_json::to_value(response).unwrap();
    assert_eq!(encoded["deliveries"][0]["network"], "");
    assert_eq!(encoded["deliveries"][0]["scope"], "");
}

#[test]
fn delivery_type_round_trips_and_accepts_future_fields() {
    let value = serde_json::json!({"id":7,"computer":"birch","key":"b".repeat(64),"name":"letter","size":5,"at":1700000000.5,"network":"a".repeat(64),"scope":"internal"});
    let delivery: radio_client::Delivery = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(&delivery).unwrap(), value);
    let mut future = value;
    future["later"] = true.into();
    assert_eq!(
        serde_json::from_value::<radio_client::Delivery>(future).unwrap(),
        delivery
    );
}

#[test]
fn deliberation_contract_round_trips() {
    use radio_client::{Request, Response};
    use serde_json::json;
    assert_eq!(radio_client::PROTOCOL_MINOR, 77);
    assert_eq!(
        &radio_client::OPS[33..39],
        &[
            "deliberation_convene",
            "deliberation_turn",
            "deliberation_state",
            "deliberation_result",
            "deliberation_time_box",
            "deliberation_step"
        ]
    );
    let seat = json!({"kind":"helper","name":"juniper"});
    for value in [
        json!({"op":"deliberation_convene","room":"council","title":"Council","author":seat,"kind":"list","n":2,"seats":[seat, {"kind":"helper","name":"fern"}]}),
        json!({"op":"deliberation_convene","room":"council","title":"Council","author":seat,"kind":"text","seats":[]}),
        json!({"op":"deliberation_convene","room":"council","title":"Council","author":seat,"kind":"text","seats":[],"time_box":"15m"}),
        json!({"op":"deliberation_turn","room":"council","author":seat,"body":"turn"}),
        json!({"op":"deliberation_state","room":"council"}),
        json!({"op":"deliberation_result","room":"council"}),
    ] {
        let request: Request = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), value);
        let mut unknown = value;
        unknown["extra"] = true.into();
        assert!(serde_json::from_value::<Request>(unknown).is_err());
    }
    for value in [
        json!({"ok":true,"seq":3,"deliberation":{"kind":"list","n":2,"seats":[seat],"round":1,"posted":[],"outcome":"agreed"}}),
        json!({"ok":true,"deliberation":{"kind":"text","seats":[seat],"round":0,"posted":[seat],"outcome":"open"}}),
        json!({"ok":true,"deliberation":{"kind":"text","seats":[seat],"round":1,"posted":[],"outcome":"open","time_box":"1h","expired":true}}),
        json!({"ok":true,"markdown":"# m\n","result":{"label":"Proposal for the principals, not a decision","outcome":"agreed","kind":"list:2","answer":["a","b"],"groups":[{"members":["fern","juniper"],"weight":1.0,"answer":["a","b"]}],"dissent":[{"member":"fern","holdout":false,"objections":"none"}],"trajectory":{"D":[0.0],"rounds":1}}}),
        json!({"ok":true,"result":{"label":"l","outcome":"open","kind":"text","answer":null,"groups":[{"members":["fern"],"weight":0.5,"answer":"draft"}],"dissent":[],"trajectory":{"D":[1.0,0.5],"rounds":2}}}),
    ] {
        let response: Response = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(response).unwrap(), value);
    }
}

#[test]
fn setting_a_deliberations_time_box_is_an_additive_request() {
    use radio_client::Request;
    use serde_json::json;
    let value = json!({"op":"deliberation_time_box","room":"council","author":{"kind":"human","name":"moss"},"time_box":"15m"});
    let request = serde_json::from_value::<Request>(value.clone());
    assert!(request.is_ok(), "{request:?}");
    assert_eq!(serde_json::to_value(request.unwrap()).unwrap(), value);
    for field in ["room", "author", "time_box"] {
        let mut missing = value.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(serde_json::from_value::<Request>(missing).is_err());
    }
    let mut extra = value.clone();
    extra["extra"] = json!(true);
    assert!(serde_json::from_value::<Request>(extra).is_err());
    let mut wrong_type = value;
    wrong_type["time_box"] = json!(15);
    assert!(serde_json::from_value::<Request>(wrong_type).is_err());
    assert_eq!(radio_client::PROTOCOL_MINOR, 77);
    assert_eq!(radio_client::OPS.get(37), Some(&"deliberation_time_box"));
}

#[test]
fn stepping_an_open_round_round_trips() {
    use radio_client::Request;
    use serde_json::json;
    let value = json!({"op":"deliberation_step","room":"council","author":{"kind":"helper","name":"juniper"}});
    let request = serde_json::from_value::<Request>(value.clone());
    assert!(request.is_ok(), "{request:?}");
    assert_eq!(serde_json::to_value(request.unwrap()).unwrap(), value);
    assert_eq!(radio_client::PROTOCOL_MINOR, 77);
    assert_eq!(radio_client::OPS.get(38), Some(&"deliberation_step"));
}

#[test]
fn room_network_contract_round_trips() {
    use radio_client::{Request, Response};
    use serde_json::json;
    for op in ["create_room", "deliberation_convene"] {
        let mut value = if op == "create_room" {
            json!({"op":op,"room":"orchard","title":"Orchard"})
        } else {
            json!({"op":op,"room":"orchard","title":"Orchard","author":{"kind":"human","name":"wren"},"kind":"text","seats":[]})
        };
        value["network"] = json!("ab".repeat(32));
        let request: Request = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), value);
    }
    for mut value in [
        json!({"op":"post","room":"orchard","author":{"kind":"human","name":"wren"},"body":"hello"}),
        json!({"op":"status_set","room":"orchard","key":"busy","line":"working","author":{"kind":"human","name":"wren"}}),
        json!({"op":"status_clear","room":"orchard","key":"busy","author":{"kind":"human","name":"wren"}}),
        json!({"op":"read","room":"orchard"}),
        json!({"op":"status","room":"orchard"}),
        json!({"op":"list_rooms"}),
        json!({"op":"deliberation_turn","room":"orchard","author":{"kind":"human","name":"wren"},"body":"hello"}),
        json!({"op":"deliberation_state","room":"orchard"}),
        json!({"op":"deliberation_result","room":"orchard"}),
        json!({"op":"deliberation_time_box","room":"orchard","author":{"kind":"human","name":"wren"},"time_box":"15m"}),
        json!({"op":"deliberation_step","room":"orchard","author":{"kind":"human","name":"wren"}}),
    ] {
        value["networks"] = json!(true);
        let request: Request = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), value);
        value["networks"] = json!("yes");
        assert!(serde_json::from_value::<Request>(value).is_err());
    }
    for value in [
        json!({"ok":true,"messages":[],"room_network":"local","room_scope":"local"}),
        json!({"ok":true,"messages":[],"room_network":"ab".repeat(32),"room_scope":"internal"}),
        json!({"ok":true,"rooms":[{"id":"orchard","home":"node-a","title":"Orchard","created":1.0,"last_seq":0,"network":"local","scope":"local"}]}),
    ] {
        let response: Response = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(response).unwrap(), value);
    }
}

#[test]
fn a_write_may_name_the_rooms_network() {
    use radio_client::Request;
    use serde_json::json;
    for write in [
        json!({"op":"post","room":"orchard","author":{"kind":"human","name":"wren"},"body":"hello"}),
        json!({"op":"status_set","room":"orchard","key":"busy","line":"working","author":{"kind":"human","name":"wren"}}),
        json!({"op":"status_clear","room":"orchard","key":"busy","author":{"kind":"human","name":"wren"}}),
    ] {
        let unnamed: Request = serde_json::from_value(write.clone()).unwrap();
        assert_eq!(serde_json::to_value(unnamed).unwrap(), write);
        for network in ["local".to_owned(), "ab".repeat(32)] {
            let mut named = write.clone();
            named["network"] = json!(network);
            let request: Request = serde_json::from_value(named.clone()).unwrap();
            assert_eq!(serde_json::to_value(request).unwrap(), named);
        }
        let mut wrong_type = write;
        wrong_type["network"] = json!(true);
        assert!(serde_json::from_value::<Request>(wrong_type).is_err());
    }
}

#[test]
fn network_forget_is_an_additive_strict_request() {
    use radio_client::Request;
    use serde_json::json;
    let value = json!({"op":"network_forget","network":"ab".repeat(32)});
    let request: Request = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(request).unwrap(), value);
    for invalid in [
        json!({"op":"network_forget"}),
        json!({"op":"network_forget","network":1}),
        json!({"op":"network_forget","network":"garden","extra":true}),
    ] {
        assert!(serde_json::from_value::<Request>(invalid).is_err());
    }
    assert_eq!(radio_client::PROTOCOL_MINOR, 77);
    let leave = radio_client::OPS
        .iter()
        .position(|op| *op == "network_leave")
        .unwrap();
    assert_eq!(radio_client::OPS[leave + 1], "network_forget");
}

#[test]
fn relay_weight_requests_and_answers_round_trip() {
    use radio_client::{Request, Response};
    use serde_json::json;
    for value in [
        json!({"op":"network_relay_add","network":"garden","url":"https://a.example","token":"rt1.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","weight":3}),
        json!({"op":"network_relay_weight","network":"garden","url":"https://a.example","weight":2}),
    ] {
        let request = serde_json::from_value::<Request>(value.clone());
        assert!(request.is_ok(), "{request:?}");
        assert_eq!(serde_json::to_value(request.unwrap()).unwrap(), value);
        let mut extra = value.clone();
        extra["extra"] = json!(true);
        assert!(serde_json::from_value::<Request>(extra).is_err());
        for weight in [json!(-1), json!(1.5), json!("2"), json!(65536)] {
            let mut invalid = value.clone();
            invalid["weight"] = weight;
            assert!(serde_json::from_value::<Request>(invalid).is_err());
        }
    }
    for field in ["network", "url", "weight"] {
        let mut missing = json!({"op":"network_relay_weight","network":"garden","url":"https://a.example","weight":2});
        missing.as_object_mut().unwrap().remove(field);
        assert!(serde_json::from_value::<Request>(missing).is_err());
    }
    let value = json!({"ok":true,"network":{"id":"ab".repeat(32),"name":"garden","scope":"internal","state":"member","work_together":false,"version":2,"relays":["https://a.example"],"relay_weights":[3]}});
    let response: Response = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(response).unwrap(), value);
    assert!(radio_client::OPS.contains(&"network_relay_weight"));
}

#[test]
fn network_rate_requests_and_answers_round_trip() {
    use radio_client::{NetworkRate, Request, Response};
    use serde_json::json;
    for value in [
        json!({"op":"network_rate","network":"garden"}),
        json!({"op":"network_rate","network":"garden","minute":40,"day":1200}),
    ] {
        let request: Request = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), value);
        let mut extra = value;
        extra["extra"] = json!(true);
        assert!(serde_json::from_value::<Request>(extra).is_err());
    }
    for minute in [json!(-1), json!(1.5), json!("40"), json!(4_294_967_296_u64)] {
        let value = json!({"op":"network_rate","network":"garden","minute":minute,"day":1200});
        assert!(serde_json::from_value::<Request>(value).is_err());
    }
    let mut value = json!({"ok":true,"network":{"id":"ab".repeat(32),"name":"garden","scope":"internal","state":"member","work_together":false,"version":2,"rate":{"minute":40,"day":1200}}});
    let response: Response = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(&response).unwrap(), value);
    let rate = response.network.unwrap().rate;
    assert_eq!(
        rate,
        Some(NetworkRate {
            minute: 40,
            day: 1200
        })
    );
    value["network"].as_object_mut().unwrap().remove("rate");
    let older: Response = serde_json::from_value(value).unwrap();
    assert_eq!(older.network.unwrap().rate, None);
}

#[test]
fn app_requests_keep_the_old_wire_form_and_round_trip_a_network() {
    use radio_client::Request;
    for old in [
        r#"{"op":"send","app":"notes","computer":"garden","name":"letter","file":"/letter"}"#,
        r#"{"op":"message","app":"notes","computer":"garden","body":"hi"}"#,
        r#"{"op":"keep","app":"notes","computers":[]}"#,
        r#"{"op":"kept","app":"notes"}"#,
    ] {
        let request: Request = serde_json::from_str(old).unwrap();
        assert_eq!(serde_json::to_string(&request).unwrap(), old);
        let mut value: serde_json::Value = serde_json::from_str(old).unwrap();
        value["network"] = "ab".repeat(32).into();
        let request: Request = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), value);
    }
}

#[test]
fn network_direct_port_is_optional_in_both_directions() {
    use radio_client::{Request, Response};
    use serde_json::json;
    assert!(radio_client::OPS.contains(&"network_direct_set"));
    for value in [
        json!({"op":"network_direct_set","network":"garden"}),
        json!({"op":"network_direct_set","network":"garden","port":null}),
    ] {
        let request: Request = serde_json::from_value(value).unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            json!({"op":"network_direct_set","network":"garden","port":null})
        );
    }
    for port in [None, Some(7400)] {
        let mut value = json!({"ok":true,"network":{"id":"a".repeat(64),"name":"orchard","scope":"internal","state":"member","work_together":false}});
        if let Some(port) = port {
            value["network"]["direct_port"] = json!(port);
        }
        let answer: Response = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(answer).unwrap(), value);
    }
}

#[test]
fn a_room_names_the_linked_network_it_is_shared_with() {
    use radio_client::{HeldPost, Request, Response, Room};
    use serde_json::json;
    let other = "cd".repeat(32);
    for mut value in [
        json!({"op":"create_room","room":"porch","title":"Porch","network":"ab".repeat(32)}),
        json!({
            "op":"deliberation_convene","room":"jury","title":"Jury","network":"ab".repeat(32),
            "author":{"kind":"human","name":"sam"},"kind":"text","n":null,"seats":[]
        }),
    ] {
        let alone = serde_json::from_value::<Request>(value.clone()).unwrap();
        let written = serde_json::to_value(alone).unwrap();
        assert!(written.get("shared_with").is_none(), "{written}");
        value["shared_with"] = json!(other);
        let shared = serde_json::from_value::<Request>(value).unwrap();
        assert_eq!(serde_json::to_value(shared).unwrap()["shared_with"], other);
    }

    // An answer from before minor 68 says nothing of it, and neither does one about any other room.
    let mut room = json!({"id":"porch","home":"node-a","title":"Porch","created":1.0,"last_seq":0});
    let alone = serde_json::from_value::<Room>(room.clone()).unwrap();
    assert_eq!(alone.shared_with, None);
    assert_eq!(serde_json::to_value(alone).unwrap(), room);
    room["shared_with"] = json!(other);
    let shared = serde_json::from_value::<Room>(room.clone()).unwrap();
    assert_eq!(shared.shared_with.as_ref(), Some(&other));
    assert_eq!(serde_json::to_value(shared).unwrap(), room);

    let read = json!({"ok":true,"room_shared_with":other});
    let answer = serde_json::from_value::<Response>(read).unwrap();
    assert_eq!(answer.room_shared_with.as_ref(), Some(&other));
    let held = json!({
        "id":"a","room":"porch","network":"ab","shared_with":other,"kind":"post",
        "author":{"kind":"helper","name":"wren"},"body":"Hello","leak_check":"not_run","held_at":1.0
    });
    let held = serde_json::from_value::<HeldPost>(held).unwrap();
    assert_eq!(held.shared_with, Some(other));
}
