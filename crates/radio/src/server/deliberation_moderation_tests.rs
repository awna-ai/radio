use super::*;

fn panel(finished: bool) -> RecordPushFixture {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let mut open = room_network_open("deliberation_convene", "birch", &network);
    open["seats"] = serde_json::json!([
        {"kind":"human","name":"wren"}, {"kind":"human","name":"maple"}
    ]);
    fixture.founder.dispatch(open).unwrap();
    if finished {
        for _ in 0..2 {
            for name in ["wren", "maple"] {
                fixture
                    .founder
                    .dispatch(serde_json::json!({
                        "v":1,"op":"deliberation_turn","room":"birch","networks":true,
                        "author":{"kind":"human","name":name},
                        "body":format!("```deliberation\nposition: propose\ndraft: \"{name}\"\n```")
                    }))
                    .unwrap();
            }
        }
    }
    fixture
}

fn result(server: &mut Server) -> Result<serde_json::Value, String> {
    server
        .dispatch(serde_json::json!({
            "v":1,"op":"deliberation_result","room":"birch","networks":true
        }))
        .map(|answer| serde_json::to_value(answer).unwrap())
}

#[test]
fn a_hidden_deliberation_turn_refuses_the_whole_result_and_undo_restores_it() {
    for seq in [1, 4] {
        let mut fixture = panel(true);
        let before = result(&mut fixture.founder).unwrap();
        let network = fixture.network.clone();
        let hide = serde_json::json!({"kind":"hide","room":"birch","seq":seq});
        assert_eq!(act(&mut fixture.founder, &network, hide.clone()), Ok(1));
        assert_eq!(
            result(&mut fixture.founder),
            Err("a moderator hid a turn of this deliberation".into())
        );
        assert!(
            fixture
                .founder
                .dispatch(serde_json::json!({
                    "v":1,"op":"deliberation_state","room":"birch","networks":true
                }))
                .is_ok()
        );
        assert_eq!(undo(&mut fixture.founder, &network, hide), Ok(0));
        assert_eq!(
            serde_json::to_vec(&result(&mut fixture.founder).unwrap()).unwrap(),
            serde_json::to_vec(&before).unwrap()
        );
    }
}

#[test]
fn a_hidden_post_that_was_not_a_turn_leaves_the_result_alone() {
    let mut fixture = panel(true);
    let before = result(&mut fixture.founder).unwrap();
    let network = fixture.network.clone();
    for name in ["wren", "birch"] {
        let seq = fixture
            .founder
            .store
            .post(
                "birch",
                &fixture.founder.host,
                &Author::member("human", name),
                "ordinary post",
                now().unwrap(),
            )
            .unwrap();
        let hide = serde_json::json!({"kind":"hide","room":"birch","seq":seq});
        act(&mut fixture.founder, &network, hide).unwrap();
        assert_eq!(result(&mut fixture.founder), Ok(before.clone()));
    }
}

#[test]
fn an_old_deliberation_record_still_refuses_a_hidden_seats_post() {
    let mut fixture = panel(true);
    let mut record: serde_json::Value = serde_json::from_str(
        &fixture
            .founder
            .store
            .deliberation("birch")
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    record.as_object_mut().unwrap().remove("turns");
    fixture
        .founder
        .store
        .replace_deliberation("birch", &record.to_string())
        .unwrap();
    let network = fixture.network.clone();
    act(
        &mut fixture.founder,
        &network,
        serde_json::json!({"kind":"hide","room":"birch","seq":1}),
    )
    .unwrap();
    assert_eq!(
        result(&mut fixture.founder),
        Err("a moderator hid a turn of this deliberation".into())
    );
}

#[test]
fn a_wrong_hash_leaves_the_deliberation_result_alone() {
    let mut fixture = panel(true);
    let before = result(&mut fixture.founder).unwrap();
    let network = fixture.network.clone();
    act(
        &mut fixture.founder,
        &network,
        serde_json::json!({"kind":"hide","room":"birch","seq":1}),
    )
    .unwrap();
    rusqlite::Connection::open(&fixture.founder.rooms_db_path)
        .unwrap()
        .execute(
            "UPDATE messages SET body = 'other words' WHERE room = 'birch' AND seq = 1",
            [],
        )
        .unwrap();
    assert_eq!(result(&mut fixture.founder), Ok(before));
}

#[test]
fn a_deliberation_result_fails_when_its_hidden_lookup_cannot_be_read() {
    let mut fixture = panel(true);
    let network = fixture.network.clone();
    let hide = serde_json::json!({"kind":"hide","room":"birch","seq":1});
    act(&mut fixture.founder, &network, hide.clone()).unwrap();
    undo(&mut fixture.founder, &network, hide).unwrap();
    fixture
        .founder
        .dispatch(serde_json::json!({
            "v":1,"op":"network_leave","network":network
        }))
        .unwrap();
    assert!(result(&mut fixture.founder).is_ok());
    let path = fixture.founder.network_store_file(&network).unwrap();
    rusqlite::Connection::open(path)
        .unwrap()
        .execute_batch("DROP TABLE moderation;")
        .unwrap();
    assert!(result(&mut fixture.founder).is_err());
}

#[test]
fn no_finished_round_precedes_a_hidden_post() {
    let mut fixture = panel(false);
    fixture
        .founder
        .dispatch(serde_json::json!({
            "v":1,"op":"deliberation_turn","room":"birch","networks":true,
            "author":{"kind":"human","name":"wren"},
            "body":"```deliberation\nposition: propose\ndraft: \"maple\"\n```"
        }))
        .unwrap();
    let network = fixture.network.clone();
    act(
        &mut fixture.founder,
        &network,
        serde_json::json!({"kind":"hide","room":"birch","seq":1}),
    )
    .unwrap();
    assert_eq!(
        result(&mut fixture.founder),
        Err(crate::deliberation::NO_ROUND.into())
    );
}

#[test]
fn a_hidden_status_edit_by_a_seat_is_not_a_deliberation_turn() {
    let mut fixture = panel(true);
    let before = result(&mut fixture.founder).unwrap();
    let mut record: serde_json::Value = serde_json::from_str(
        &fixture
            .founder
            .store
            .deliberation("birch")
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    record.as_object_mut().unwrap().remove("turns");
    fixture
        .founder
        .store
        .replace_deliberation("birch", &record.to_string())
        .unwrap();
    let seq = fixture
        .founder
        .store
        .set_status(
            "birch",
            "garden",
            "ready",
            &fixture.founder.host,
            &Author::member("human", "wren"),
            None,
            now().unwrap(),
        )
        .unwrap();
    let network = fixture.network.clone();
    act(
        &mut fixture.founder,
        &network,
        serde_json::json!({"kind":"hide","room":"birch","seq":seq}),
    )
    .unwrap();
    assert_eq!(result(&mut fixture.founder), Ok(before));
}
