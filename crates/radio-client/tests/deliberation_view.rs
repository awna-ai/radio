use radio_client::Deliberation;
use serde_json::json;

#[test]
fn deliberation_view_round_trips_deadline_and_counted_rounds() {
    let value = json!({"kind":"text","seats":[],"round":1,"posted":[],"outcome":"open",
        "time_box":"1h","time_box_ends":5600.0,"turns":[{"round":1,"seqs":[2,4]},{"round":2,"seqs":[6]}]});
    let view: Deliberation = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(view).unwrap(), value);
}
