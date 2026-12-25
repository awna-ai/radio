use radio_client::{OPS, PROTOCOL_MINOR, Request, Response};
use serde_json::json;

const ROLE_OPS: [&str; 4] = [
    "network_admitter_add",
    "network_admitter_remove",
    "network_moderator_add",
    "network_moderator_remove",
];

#[test]
fn network_codes_minor_and_ops_are_available() {
    assert_eq!(PROTOCOL_MINOR, 52);
    for op in ROLE_OPS {
        assert!(OPS.contains(&op), "{op}");
    }
}

#[test]
fn network_code_uses_round_trip_and_refuse_bad_types() {
    for uses in [1, 3, 1000] {
        let value = json!({"op":"network_code_create","network":"garden","uses":uses});
        let request: Request = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), value);
    }
    for uses in [json!(-1), json!(1.5), json!("3"), json!(4294967296_u64)] {
        assert!(
            serde_json::from_value::<Request>(json!({
                "op":"network_code_create","network":"garden","uses":uses
            }))
            .is_err()
        );
    }
    let value = json!({"op":"network_code_create","network":"garden"});
    let request: Request = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(request).unwrap(), value);
}

#[test]
fn network_role_requests_round_trip_and_refuse_unknown_fields() {
    for op in ROLE_OPS {
        let value = json!({"op":op,"network":"garden","computer":"a".repeat(64)});
        let request: Request = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), value);
        let mut extra = value;
        extra["extra"] = true.into();
        assert!(serde_json::from_value::<Request>(extra).is_err());
    }
}

#[test]
fn network_roles_answer_round_trips_and_preserves_absence() {
    for list in ["admitters", "moderators"] {
        for computers in [None, Some(vec![]), Some(vec!["a".repeat(64)])] {
            let mut value = json!({"ok":true,"network":{
                "id":"garden","name":"garden","scope":"internal","state":"member",
                "work_together":false,"version":2
            }});
            if let Some(computers) = computers {
                value["network"][list] = json!(computers);
            }
            let response: Response = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(response).unwrap(), value);
        }
    }
}

#[test]
fn network_relay_requests_round_trip_without_debugging_the_token() {
    let secret = "temporary-relay-secret";
    for value in [
        json!({"op":"network_relay_add","network":"garden","url":"https://relay.example","token":secret}),
        json!({"op":"network_relay_remove","network":"garden","url":"https://relay.example"}),
        json!({"op":"network_relay_list","network":"garden"}),
    ] {
        let request: Request = serde_json::from_value(value.clone()).unwrap();
        assert!(!format!("{request:?}").contains(secret));
        assert_eq!(serde_json::to_value(request).unwrap(), value);
        let mut extra = value;
        extra["extra"] = true.into();
        assert!(serde_json::from_value::<Request>(extra).is_err());
    }
    for op in [
        "network_relay_add",
        "network_relay_remove",
        "network_relay_list",
    ] {
        assert!(OPS.contains(&op));
    }
}

#[test]
fn network_relay_answers_preserve_lists_and_removal_outcomes() {
    for relays in [None, Some(vec![]), Some(vec!["https://relay.example"])] {
        for told in [None, Some(false), Some(true)] {
            let mut value = json!({"ok":true,"network":{
                "id":"garden","name":"garden","scope":"internal","state":"member",
                "work_together":false,"version":2
            }});
            if let Some(ref relays) = relays {
                value["network"]["relays"] = json!(relays);
            }
            if let Some(told) = told {
                value["relay_told"] = json!(told);
            }
            let response: Response = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(response).unwrap(), value);
        }
    }
}

#[test]
fn network_join_waiting_is_an_additive_answer() {
    assert_eq!(PROTOCOL_MINOR, 52);
    let answer: Response =
        serde_json::from_value(serde_json::json!({"ok":true,"waiting":true})).unwrap();
    assert_eq!(
        serde_json::to_value(answer).unwrap(),
        serde_json::json!({"ok":true,"waiting":true})
    );
    assert_eq!(
        serde_json::to_value(Response::default())
            .unwrap()
            .get("waiting"),
        None
    );
}
