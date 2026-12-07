use radio_client::{OPS, PROTOCOL_MINOR, Request};
use serde_json::json;

#[test]
fn work_together_request_round_trips_and_refuses_bad_fields() {
    for on in [true, false] {
        let value = json!({"op":"network_work_together_set","network":"garden","on":on});
        let request = serde_json::from_value::<Request>(value.clone());
        assert!(request.is_ok(), "{request:?}");
        assert_eq!(serde_json::to_value(request.unwrap()).unwrap(), value);
        let mut unknown = value;
        unknown["extra"] = json!(true);
        assert!(serde_json::from_value::<Request>(unknown).is_err());
    }
    for value in [
        json!({"op":"network_work_together_set","network":"garden"}),
        json!({"op":"network_work_together_set","network":"garden","on":"true"}),
        json!({"op":"network_work_together_set","network":"garden","on":1}),
        json!({"op":"network_work_together_set","on":true}),
    ] {
        assert!(serde_json::from_value::<Request>(value).is_err());
    }
}

#[test]
fn work_together_op_is_appended_in_minor_twenty_four() {
    assert_eq!(PROTOCOL_MINOR, 34);
    assert_eq!(OPS.len(), 62);
    assert_eq!(OPS[60], "network_work_together_set");
    assert_eq!(OPS.last(), Some(&"network_direct_set"));
    assert_eq!(OPS[59], "network_relay_known");
}
