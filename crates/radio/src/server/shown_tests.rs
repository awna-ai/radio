//! Whom an answer says a message, a status line or a room's place belongs to.
use super::blocks_tests::{member_says, status_conversation};
use super::*;
use radio_client::{NetworkParticipant, Participant};

/// Signs a name for this computer in the network.
fn name(server: &mut Server, network: &str, name: &str) {
    let request = serde_json::json!({"v":1,"op":"network_name_set","network":network,"name":name});
    server.dispatch(request).unwrap();
}

/// What `read` answers of `garden`, by number.
fn authors(server: &mut Server) -> Vec<(u64, Option<Participant>)> {
    let read = serde_json::json!({"v":1,"op":"read","room":"garden","networks":true});
    let messages = server.dispatch(read).unwrap().messages.unwrap();
    messages
        .into_iter()
        .map(|message| (message.seq, message.participant))
        .collect()
}

/// What `status` answers of `garden`, by line.
fn setters(server: &mut Server) -> Vec<(String, Option<Participant>)> {
    let status = serde_json::json!({"v":1,"op":"status","room":"garden","networks":true});
    let lines = server.dispatch(status).unwrap().status.unwrap();
    lines
        .into_iter()
        .map(|line| (line.key, line.participant))
        .collect()
}

/// Everything the list of the network's participants says of one computer.
fn listed(server: &mut Server, network: &str, computer: &str) -> Participant {
    let list = serde_json::json!({"v":1,"op":"network_participant_list","network":network});
    let listed = server.dispatch(list).unwrap().network_participants.unwrap();
    listed
        .into_iter()
        .find(|one| one.computer == computer)
        .unwrap()
        .participant
}

/// Someone who is no member: a fingerprint and nothing more.
fn stranger(key: &str) -> Participant {
    Participant {
        fingerprint: key[..16].into(),
        same_fingerprint: false,
        name: None,
        vouched_by: None,
        duplicate_name: false,
        network: None,
    }
}

fn room_change(server: &mut Server, op: &str, computer: &str) -> Response {
    server
        .dispatch(serde_json::json!({
            "v":1,"op":op,"room":"garden","computer":computer,"networks":true
        }))
        .unwrap()
}

#[test]
fn both_computers_say_whose_each_message_and_line_is() {
    let mut fixture = status_conversation();
    let network = fixture.network.clone();
    let home = fixture.founder_key.public().to_string();
    let member = fixture.member_key.public().to_string();
    // Both say the same name, so each is flagged; only the member's is vouched for.
    name(&mut fixture.founder, &network, "wren");
    name(&mut fixture.member, &network, "Wren");
    fixture.wait_for(|| {
        let db = fixture.founder.network_store(&network).unwrap();
        db.participants()
            .unwrap()
            .iter()
            .all(|it| it.name.is_some())
    });
    fixture
        .founder
        .dispatch(serde_json::json!({
            "v":1,"op":"network_vouch","network":network,"computer":member,"name":"Wren"
        }))
        .unwrap();
    fixture.wait_for(|| {
        let db = fixture.member.network_store(&network).unwrap();
        db.participants()
            .unwrap()
            .iter()
            .any(|it| it.vouched_by.is_some())
    });
    let shown = |name: &str, key: &str, vouched_by: Option<&String>| {
        Some(Participant {
            name: Some(name.into()),
            vouched_by: vouched_by.cloned(),
            duplicate_name: true,
            ..stranger(key)
        })
    };
    let (ours, theirs) = (
        shown("wren", &home, None),
        shown("Wren", &member, Some(&home)),
    );
    for server in [&mut fixture.founder, &mut fixture.member] {
        // The home's post, then the event of each line.
        assert_eq!(
            authors(server),
            [(1, ours.clone()), (2, ours.clone()), (3, theirs.clone())]
        );
        assert_eq!(
            setters(server),
            [
                ("home".into(), ours.clone()),
                ("member".into(), theirs.clone())
            ]
        );
        assert_eq!(ours, Some(listed(server, &network, &home)));
        assert_eq!(theirs, Some(listed(server, &network, &member)));
    }
}

#[test]
fn a_computer_that_left_the_network_keeps_its_fingerprint_and_no_name() {
    let mut fixture = status_conversation();
    let network = fixture.network.clone();
    let member = fixture.member_key.public().to_string();
    member_says(&mut fixture, "a1", "one");
    name(&mut fixture.member, &network, "birch");
    fixture.wait_for(|| {
        let db = fixture.founder.network_store(&network).unwrap();
        db.participants()
            .unwrap()
            .iter()
            .any(|it| it.name.is_some())
    });
    let named = authors(&mut fixture.founder)[3].1.clone().unwrap();
    assert_eq!(named.name.as_deref(), Some("birch"));
    fixture
        .founder
        .dispatch(serde_json::json!({
            "v":1,"op":"network_moderate","network":network,
            "act":{"kind":"remove","computer":member}
        }))
        .unwrap();
    let gone = Some(stranger(&member));
    assert_eq!(authors(&mut fixture.founder)[3], (4, gone.clone()));
    assert_eq!(setters(&mut fixture.founder)[1], ("member".into(), gone));
}

/// Two keys that start the same are told apart wherever one answer shows both, whether or not
/// either is still a member.
#[test]
fn a_former_member_with_the_same_first_digits_is_shown_whole_beside_the_other() {
    let (_fixture, server, network, own, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    let twin = |digits: &str, end: &str| format!("{}{}", &digits[..16], end.repeat(48));
    let (cedars, gone, too) = (
        twin(&cedar, "0"),
        "1".repeat(64),
        twin(&"1".repeat(64), "2"),
    );
    let db = server.network_store(&network).unwrap();
    let keys = [&cedars, &cedar, &own, &gone, &too].map(String::clone);
    let named = name_ops::named(&db, &keys, None).unwrap();
    let computers: Vec<_> = named.iter().map(|one| &one.computer).collect();
    assert_eq!(
        computers,
        keys.iter().collect::<Vec<_>>(),
        "in the order asked"
    );
    for (one, same) in named.iter().zip([true, true, false, true, true]) {
        let whole = if same { 64 } else { 16 };
        assert_eq!(one.participant.same_fingerprint, same, "{}", one.computer);
        assert_eq!(one.participant.fingerprint, one.computer[..whole]);
        assert_eq!(one.own, one.computer == own);
    }
    let former = name_ops::named(&db, &[cedars], None).unwrap();
    assert!(
        former[0].participant.same_fingerprint,
        "a member it does not ask of counts"
    );
    let alone = name_ops::named(&db, std::slice::from_ref(&cedar), None).unwrap();
    assert!(!alone[0].participant.same_fingerprint);
    assert_eq!(name_ops::named(&db, &[], None), Ok(vec![]));
}

#[test]
fn an_invitation_and_a_removal_say_who_is_in_the_room() {
    let (_fixture, mut server, network, own, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    name(&mut server, &network, "wren");
    let one = |server: &mut Server, key: &str| NetworkParticipant {
        computer: key.into(),
        own: key == own,
        participant: listed(server, &network, key),
    };
    let (ours, theirs) = (one(&mut server, &own), one(&mut server, &cedar));
    assert_eq!(ours.participant.name.as_deref(), Some("wren"));
    let invited = room_change(&mut server, "room_invite", &cedar);
    assert_eq!(invited.participants, Some(vec![own.clone(), cedar.clone()]));
    assert_eq!(invited.room_participants, Some(vec![ours.clone(), theirs]));
    // The change is made whether or not the names can be read afterwards.
    let index = server.fleet_db_path.clone().unwrap();
    let store = radio_link::fleet_db::network_store_path(&index, &network).unwrap();
    let conn = rusqlite::Connection::open(store).unwrap();
    let rename = |from: &str, to: &str| {
        conn.execute(&format!("ALTER TABLE {from} RENAME TO {to}"), [])
            .unwrap();
    };
    rename("participant_records", "set_aside");
    let unnamed = room_change(&mut server, "room_invite", &cedar);
    assert_eq!(unnamed.participants, invited.participants);
    assert_eq!(unnamed.room_participants, None);
    rename("set_aside", "participant_records");
    let removed = room_change(&mut server, "room_remove", &cedar);
    assert_eq!(removed.participants, Some(vec![own.clone()]));
    assert_eq!(removed.room_participants, Some(vec![ours]));
}

#[test]
fn a_room_of_the_persons_own_names_no_participant() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = room_post_network(&mut server);
    for (room, network) in [("garden", network.as_str()), ("local", "local")] {
        let host = server.host.clone();
        let wren = Author::member("helper", "wren");
        let at = now().unwrap();
        server
            .store
            .create_room(room, &host, "Garden", at, network)
            .unwrap();
        server
            .store
            .set_status(room, "work", "ready", &host, &wren, None, at)
            .unwrap();
        for (op, list) in [("read", "messages"), ("status", "status")] {
            let ask = serde_json::json!({"v":1,"op":op,"room":room,"networks":true});
            let answer = serde_json::to_value(server.dispatch(ask).unwrap()).unwrap();
            let rows = answer[list].as_array().unwrap();
            assert_eq!(rows.len(), 1, "{room} {op}");
            assert!(rows[0].get("participant").is_none(), "{room} {op}");
        }
    }
}

/// A home on an older Radio does not say who set a line.
#[test]
fn a_copy_that_was_not_told_who_set_a_line_names_nobody() {
    let mut fixture = status_conversation();
    let conn = rusqlite::Connection::open(&fixture.member.rooms_db_path).unwrap();
    conn.execute(
        "UPDATE room_status SET set_by_key = NULL WHERE key = 'home'",
        [],
    )
    .unwrap();
    let lines = setters(&mut fixture.member);
    assert_eq!(lines[0], ("home".into(), None));
    assert!(lines[1].1.is_some());
}

/// Two computers' members may have one kind and name; the home would refuse the edit, so it is
/// refused before it is queued.
#[test]
fn a_copy_refuses_an_edit_of_another_computers_line_at_once() {
    let mut fixture = status_conversation();
    let register = serde_json::json!({
        "v":1,"op":"register","app":"notes","app_version":"1",
        "members":[{"kind":"helper","name":"wren"}]
    });
    fixture.member.dispatch(register).unwrap();
    let helper = serde_json::json!({"kind":"helper","name":"wren"});
    let mut edit = |key: &str, op: &str| {
        let mut request = serde_json::json!({
            "v":1,"op":op,"room":"garden","networks":true,"author":helper,"key":key
        });
        if op == "status_set" {
            request["line"] = "done".into();
        }
        fixture.member.dispatch(request).map(|answer| answer.queued)
    };
    for op in ["status_set", "status_clear"] {
        assert_eq!(edit("home", op), Err(radio_rooms::OWNED.into()), "{op}");
        assert_eq!(edit("member", op), Ok(Some(true)), "{op}");
    }
}

/// Rooms from before participants were kept hold only what this computer wrote, or took as its home.
#[test]
fn a_room_kept_here_without_participants_is_this_computers_own() {
    let mut fixture = status_conversation();
    let home = fixture.founder_key.public().to_string();
    let conn = rusqlite::Connection::open(&fixture.founder.rooms_db_path).unwrap();
    conn.execute("DELETE FROM room_participants", []).unwrap();
    let ours = Some(stranger(&home));
    assert_eq!(authors(&mut fixture.founder)[0], (1, ours.clone()));
    assert_eq!(setters(&mut fixture.founder)[0], ("home".into(), ours));
}

#[test]
fn a_hidden_message_still_says_whose_it_is() {
    let mut fixture = status_conversation();
    let network = fixture.network.clone();
    let home = Some(stranger(&fixture.founder_key.public().to_string()));
    let hide = serde_json::json!({"kind":"hide","room":"garden","seq":1});
    let request = serde_json::json!({
        "v":1,"op":"network_moderate","network":network,"act":hide
    });
    fixture.founder.dispatch(request).unwrap();
    let read = serde_json::json!({"v":1,"op":"read","room":"garden","networks":true});
    let messages = fixture.founder.dispatch(read).unwrap().messages.unwrap();
    assert!(messages[0].hidden.is_some());
    assert_eq!(messages[0].participant, home);
}
