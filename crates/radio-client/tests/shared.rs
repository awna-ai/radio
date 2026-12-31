use radio_client::Request;
use serde_json::json;

#[test]
fn network_join_defaults_to_ordinary_and_round_trips_shared() {
    let old = json!({"op":"network_join","code":"rj1.example"});
    let ordinary: Request = serde_json::from_value(old.clone()).unwrap();
    assert!(matches!(
        &ordinary,
        Request::NetworkJoin { shared: false, .. }
    ));
    assert_eq!(serde_json::to_value(&ordinary).unwrap(), old);
    let explicit: Request =
        serde_json::from_value(json!({"op":"network_join","code":"rj1.example","shared":false}))
            .unwrap();
    assert_eq!(explicit, ordinary);
    assert_eq!(serde_json::to_value(explicit).unwrap(), old);
    let shared = json!({"op":"network_join","code":"rj1.example","shared":true});
    let request: Request = serde_json::from_value(shared.clone()).unwrap();
    assert_ne!(request, ordinary);
    assert_eq!(serde_json::to_value(request).unwrap(), shared);
}

#[test]
fn network_join_round_trips_optional_personal_port() {
    for port in [None, Some(7400)] {
        let mut value = json!({"op":"network_join","code":"rj1.example","shared":true});
        if let Some(port) = port {
            value["port"] = json!(port);
        }
        let request: Request = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), value);
    }
}

#[test]
fn later_personal_port_is_minor_32() {
    assert_eq!(radio_client::PROTOCOL_MINOR, 83);
}

#[test]
fn network_join_carries_a_name_only_when_one_is_given() {
    let mut value = json!({"op":"network_join","code":"rn1.example"});
    let request: Request = serde_json::from_value(value.clone()).unwrap();
    assert!(matches!(&request, Request::NetworkJoin { name: None, .. }));
    assert_eq!(serde_json::to_value(request).unwrap(), value);
    value["name"] = json!("Lee Park");
    let request: Request = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(request).unwrap(), value);
}

#[test]
fn a_computer_carries_its_own_word_that_it_is_a_shared_one() {
    let mut value = json!({"id":"ab","state":"accepted","trusted":false,"last_seen":null});
    let silent: radio_client::Computer = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(silent.shared, None);
    assert_eq!(serde_json::to_value(silent).unwrap(), value);
    value["shared"] = json!(true);
    let one: radio_client::Computer = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(one.shared, Some(true));
    assert_eq!(serde_json::to_value(one).unwrap(), value);
}

#[test]
fn a_waiting_computer_carries_what_to_show_of_it() {
    let mut value = json!({"id":"ab","state":"pending","trusted":false,"last_seen":null});
    let older: radio_client::Computer = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(older.participant, None);
    assert_eq!(serde_json::to_value(older).unwrap(), value);
    value["participant"] = json!({
        "fingerprint":"0123456789abcdef","name":"Lee Park","duplicate_name":true
    });
    let one: radio_client::Computer = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(one).unwrap(), value);
}
