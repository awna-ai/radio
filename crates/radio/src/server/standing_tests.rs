use super::*;
use serde_json::json;

fn name_set(network: &str, name: &str) -> serde_json::Value {
    json!({"v":1,"op":"network_name_set","network":network,"name":name})
}

fn leave(network: &str) -> serde_json::Value {
    json!({"v":1,"op":"network_leave","network":network})
}

fn forget(network: &str) -> serde_json::Value {
    json!({"v":1,"op":"network_forget","network":network})
}

/// A computer in `orchard`, which it founded, whose person answers every alert with `answer`.
fn standing(scope: &str, answer: Answer) -> (Fixture, Server, String, Arc<Mutex<Vec<Ask>>>) {
    let fixture = Fixture::new();
    let (confirm, asked) = answering(answer);
    let mut server = room_network_server(&fixture).with_confirm(Some(confirm));
    let founded = server
        .dispatch(json!({"v":1,"op":"network_init","name":"orchard","scope":scope}))
        .unwrap();
    (fixture, server, founded.network.unwrap().id, asked)
}

fn state(server: &mut Server, network: &str) -> String {
    server.require_network(network).unwrap().state
}

/// The name this computer shows in `network`.
fn shown(server: &Server, network: &str) -> Option<String> {
    let db = server.network_store_reader(network).unwrap();
    let key = db.own_network_key().unwrap().unwrap();
    db.participant_name(&key)
        .unwrap()
        .map(|record| record.body.name)
}

fn founder_line(server: &Server, network: &str) -> String {
    let record = server
        .network_store_reader(network)
        .unwrap()
        .fleet()
        .unwrap()
        .unwrap();
    let founder = radio_link::participant::fingerprint(&record.body.founder);
    format!("Its founder, by fingerprint: {founder}")
}

/// Dispatches `request`, which must only ask, and answers what the person was shown.
fn asks(server: &mut Server, request: serde_json::Value) -> serde_json::Value {
    let answer = server.dispatch(request.clone()).unwrap();
    let answer = serde_json::to_value(answer).unwrap();
    assert_eq!(answer, json!({"ok":true,"confirming":true}), "{request}");
    answer
}

#[test]
fn a_name_a_leave_and_a_delete_change_nothing_until_the_person_says_yes() {
    for scope in ["internal", "external"] {
        let (_fixture, mut server, network, asked) = standing(scope, Answer::Confirmed);
        store_room(&mut server, "garden", &network);
        let founder = founder_line(&server, &network);
        let of = format!("Network: {network} (orchard)\n{founder}\n");

        asks(&mut server, name_set(&network, "  ash  of the\tgarden "));
        assert_eq!(shown(&server, &network), None);
        let named = server.settle_confirmations().remove(0).unwrap();
        assert_eq!(
            named
                .network_participant
                .unwrap()
                .participant
                .name
                .as_deref(),
            Some("ash of the garden")
        );
        assert_eq!(
            shown(&server, &network).as_deref(),
            Some("ash of the garden")
        );

        asks(&mut server, leave(&network));
        assert_eq!(state(&mut server, &network), "member");
        let left = server.settle_confirmations().remove(0).unwrap();
        assert_eq!(left.network.unwrap().id, network);
        assert_eq!(state(&mut server, &network), "left");
        assert!(server.store.room("garden").unwrap().is_some());

        asks(&mut server, forget(&network));
        assert_eq!(state(&mut server, &network), "left");
        assert!(server.store.room("garden").unwrap().is_some());
        let forgotten = server.settle_confirmations().remove(0).unwrap();
        assert_eq!(forgotten.network.unwrap().state, "left");
        assert!(server.require_network(&network).is_err());
        assert!(server.store.room("garden").unwrap().is_none());

        let external = if scope == "external" {
            "\nIt stays marked external, should this computer join it again."
        } else {
            ""
        };
        assert_eq!(
            asked.lock().unwrap().as_slice(),
            [
                Ask {
                    confirm_label: "Change".into(),
                    header: "Change this computer's name in a network?".into(),
                    message: format!(
                        "{of}Scope: {scope}\nNow: no name\nNew: ash of the garden\n\
                         Everyone in that network is sent it. A name can be changed, never taken away."
                    ),
                },
                Ask {
                    confirm_label: "Leave".into(),
                    header: "Leave a network?".into(),
                    message: format!(
                        "{of}Its rooms stay on this computer, read only.\n\
                         To come back, this computer needs a new code.\n\
                         Radio doesn't tell the others, so this computer stays in their lists.\n\
                         This computer founded it. Once it leaves, nobody can change its relays or who lets \
                         people in, or link it with another network. A linked network's founder can still \
                         end that link."
                    ),
                },
                Ask {
                    confirm_label: "Delete".into(),
                    header: "Delete a network this computer left?".into(),
                    message: format!(
                        "{of}This computer's keys there go too.\n\
                         The network's recovery key is still in a file here, and that file goes too. Put the \
                         key in a password manager first.{external}\n\
                         Rooms to delete: 1\nMessages in them: 0\nTitles: “Orchard”\n\
                         Deleted rooms can't be brought back."
                    ),
                },
            ],
            "{scope}"
        );
    }
}

#[test]
fn a_cancelled_timed_out_or_failed_alert_leaves_this_computer_as_it_stood() {
    for answer in [Answer::Cancelled, Answer::TimedOut, Answer::Failed] {
        let (_fixture, mut server, network, asked) = standing("internal", answer);
        store_room(&mut server, "garden", &network);
        asks(&mut server, name_set(&network, "ash"));
        assert!(server.settle_confirmations().is_empty());
        asks(&mut server, leave(&network));
        assert!(server.settle_confirmations().is_empty());
        assert_eq!(shown(&server, &network), None, "{answer:?}");
        assert_eq!(state(&mut server, &network), "member", "{answer:?}");
        server.fleet_db().unwrap().leave_network(&network).unwrap();
        asks(&mut server, forget(&network));
        assert!(server.settle_confirmations().is_empty());
        assert_eq!(state(&mut server, &network), "left", "{answer:?}");
        assert!(server.store.room("garden").unwrap().is_some());
        assert_eq!(asked.lock().unwrap().len(), 3);
    }
}

#[test]
fn where_nobody_can_be_asked_the_socket_changes_none_of_the_three() {
    for shared in [false, true] {
        let (_fixture, mut server, network, asked) = standing("internal", Answer::Confirmed);
        let refusal = if shared {
            server
                .fleet_db()
                .unwrap()
                .set_shared_computer(true)
                .unwrap();
            "a shared computer changes that only at its own command line"
        } else {
            server.confirm = None;
            NO_CONFIRM
        };
        for request in [name_set(&network, "ash"), leave(&network)] {
            assert_eq!(server.dispatch(request).unwrap_err(), refusal);
        }
        assert_eq!(shown(&server, &network), None);
        assert_eq!(state(&mut server, &network), "member");
        server.fleet_db().unwrap().leave_network(&network).unwrap();
        assert_eq!(server.dispatch(forget(&network)).unwrap_err(), refusal);
        assert_eq!(state(&mut server, &network), "left");
        assert!(asked.lock().unwrap().is_empty());
    }
}

#[test]
fn what_radio_would_refuse_is_refused_before_anybody_is_asked() {
    let (_fixture, mut server, network, asked) = standing("internal", Answer::Confirmed);
    let unknown = "cd".repeat(32);
    for (request, error) in [
        (name_set(&network, "ash\u{200B}"), "not a display name"),
        (name_set(&network, " "), "not a display name"),
        (name_set(&unknown, "ash"), "no such network"),
        (leave(&unknown), "no such network"),
        (forget("garden"), "not a network"),
        (forget(&unknown), "no such network"),
        (forget(&network), "leave the network first"),
    ] {
        assert_eq!(
            server.dispatch(request.clone()).unwrap_err(),
            error,
            "{request}"
        );
    }
    let guard = server.relay_guard(&network, false).unwrap();
    let running = "a relay change for this network is still running";
    assert_eq!(server.dispatch(leave(&network)).unwrap_err(), running);
    drop(guard);
    server.fleet_db().unwrap().leave_network(&network).unwrap();
    let guard = server.relay_guard(&network, false).unwrap();
    assert_eq!(server.dispatch(forget(&network)).unwrap_err(), running);
    drop(guard);
    for request in [name_set(&network, "ash"), leave(&network)] {
        assert_eq!(
            server.dispatch(request).unwrap_err(),
            "that network was left"
        );
    }
    assert!(server.settle_confirmations().is_empty());
    assert!(asked.lock().unwrap().is_empty());

    let (_fixture, mut server, network, asked) = personal(Some(Answer::Confirmed));
    for (request, error) in [
        (name_set(&network, "ash"), name_ops::PERSONAL),
        (
            forget(&network),
            "the personal network is never forgotten; leave it instead",
        ),
    ] {
        assert_eq!(server.dispatch(request).unwrap_err(), error);
    }
    assert!(server.settle_confirmations().is_empty());
    assert!(asked.lock().unwrap().is_empty());
}

#[test]
fn a_delete_says_how_many_drafts_go_with_it() {
    let (_fixture, mut server, network, _) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    // One waits for this network, one for another that stays.
    for room in ["cedar", "birch"] {
        let mut post = held_write("post", room, &wren);
        post["drafted_from"] = serde_json::json!("local");
        held_id(server.dispatch(post).unwrap());
    }
    server.fleet_db().unwrap().leave_network(&network).unwrap();
    let (confirm, asked) = answering(Answer::Cancelled);
    server.confirm = Some(confirm);
    asks(&mut server, forget(&network));
    server.settle_confirmations();
    let message = asked.lock().unwrap().remove(0).message;
    assert!(
        message.contains("\nDrafts that wait for your review, deleted too: 1\n"),
        "{message}"
    );
    assert_eq!(held_list(&mut server).len(), 2);
}

#[test]
fn one_alert_waits_for_each_of_the_three_in_a_network() {
    let (_fixture, server, network, _) = standing("internal", Answer::Confirmed);
    let (confirm, shown_alert, release) = holding();
    let mut server = server.with_confirm(Some(confirm));
    asks(&mut server, name_set(&network, "ash"));
    shown_alert.recv_timeout(Duration::from_secs(10)).unwrap();
    asks(&mut server, leave(&network));
    for request in [name_set(&network, "birch"), leave(&network)] {
        assert_eq!(
            server.dispatch(request).unwrap_err(),
            "that change already waits for confirmation"
        );
    }
    drop(release);
    assert!(server.settle_confirmations().is_empty());
}

const MOVED: &str = "what you were asked about has changed; ask again";

/// Asks with an alert that stays open, changes something meanwhile, and answers what the yes did.
fn meanwhile(
    server: &mut Server,
    request: serde_json::Value,
    change: impl FnOnce(&mut Server),
) -> Result<Response, String> {
    let (shown_tx, shown_alert) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let released = Mutex::new(released);
    server.confirm = Some(Arc::new(move |_: &Ask| {
        let _ = shown_tx.send(());
        let _ = released.lock().unwrap().recv();
        Answer::Confirmed
    }));
    asks(server, request);
    shown_alert.recv_timeout(Duration::from_secs(10)).unwrap();
    change(server);
    drop(release);
    server.settle_confirmations().remove(0)
}

#[test]
fn a_yes_counts_only_for_what_the_person_was_shown() {
    let (_fixture, mut server, network, _) = standing("internal", Answer::Confirmed);
    store_room(&mut server, "garden", &network);
    let set = |server: &mut Server, name: &str| {
        let (mut db, key) = server.network_store_and_key(&network).unwrap();
        db.set_participant_name(&key, name, now().unwrap()).unwrap();
    };
    let answer = meanwhile(&mut server, name_set(&network, "ash"), |server| {
        set(server, "birch");
    });
    assert_eq!(answer.unwrap_err(), MOVED);
    assert_eq!(shown(&server, &network).as_deref(), Some("birch"));
    // The person was told it is internal, and it is not any more.
    let answer = meanwhile(&mut server, name_set(&network, "ash"), |server| {
        server
            .fleet_db()
            .unwrap()
            .set_network_scope(&network, radio_link::fleet_db::Scope::External)
            .unwrap();
    });
    assert_eq!(answer.unwrap_err(), MOVED);
    assert_eq!(shown(&server, &network).as_deref(), Some("birch"));

    server.fleet_db().unwrap().leave_network(&network).unwrap();
    let answer = meanwhile(&mut server, forget(&network), |server| {
        store_room(server, "orchard", &network);
    });
    assert_eq!(answer.unwrap_err(), MOVED);
    assert_eq!(state(&mut server, &network), "left");
    assert!(server.store.room("garden").unwrap().is_some());
    assert!(server.store.room("orchard").unwrap().is_some());
}

/// A computer in a personal network of its own, `garden`, that can reach nobody else.
fn personal(answer: Option<Answer>) -> (Fixture, Server, String, Arc<Mutex<Vec<Ask>>>) {
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"))
        .with_link_port(0);
    let network = server
        .dispatch(json!({"v":1,"op":"network_init","name":"garden"}))
        .unwrap()
        .network
        .unwrap()
        .id;
    let (confirm, asked) = answering(answer.unwrap_or(Answer::Confirmed));
    server.confirm = answer.map(|_| confirm);
    (fixture, server, network, asked)
}

fn linked(server: &mut Server) {
    server
        .fleet_db()
        .unwrap()
        .add_link_address("127.0.0.1".parse().unwrap())
        .unwrap();
}

#[test]
fn leaving_the_personal_network_asks_by_either_op() {
    for by_id in [true, false] {
        let request = |network: &str| {
            if by_id {
                leave(network)
            } else {
                json!({"v":1,"op":"leave"})
            }
        };
        let (_fixture, mut server, network, asked) = personal(Some(Answer::Cancelled));
        assert_eq!(
            server.dispatch(request(&network)).unwrap_err(),
            "this computer has no link address"
        );
        linked(&mut server);
        asks(&mut server, request(&network));
        assert!(server.settle_confirmations().is_empty());
        assert_eq!(state(&mut server, &network), "member");
        assert_eq!(
            asked.lock().unwrap().as_slice(),
            [Ask {
                confirm_label: "Leave".into(),
                header: "Leave your personal network?".into(),
                message: format!(
                    "Network: {network} (garden)\n\
                     Your other computers in it are told, and this one forgets them.\n\
                     To come back, this computer needs a new code from one of them."
                ),
            }]
        );
        server.confirm = Some(answering(Answer::Confirmed).0);
        asks(&mut server, request(&network));
        let left = server.settle_confirmations().remove(0).unwrap();
        assert_eq!(left.network.unwrap().id, network);
        assert_eq!(left.delivered, Some(0));
        assert!(server.require_network(&network).is_err());
        assert_eq!(
            server.dispatch(json!({"v":1,"op":"leave"})).unwrap_err(),
            "not in a fleet"
        );
    }
}

#[test]
fn leaving_the_personal_network_needs_no_alert_where_nobody_can_be_asked() {
    for shared in [false, true] {
        for by_id in [true, false] {
            let (_fixture, mut server, network, asked) =
                personal(shared.then_some(Answer::Cancelled));
            linked(&mut server);
            server
                .fleet_db()
                .unwrap()
                .set_shared_computer(shared)
                .unwrap();
            let answer = server
                .dispatch(if by_id {
                    leave(&network)
                } else {
                    json!({"v":1,"op":"leave"})
                })
                .unwrap();
            assert_eq!(answer.confirming, None, "{shared} {by_id}");
            assert_eq!(answer.delivered, Some(0));
            assert!(server.require_network(&network).is_err());
            assert!(asked.lock().unwrap().is_empty());
        }
    }
}

#[test]
fn with_radio_stopped_the_command_line_asks_for_the_three() {
    let (fixture, mut server, network, asked) = standing("internal", Answer::Confirmed);
    store_room(&mut server, "garden", &network);
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    let stopped = marks_tests::stopped(&fixture, server);
    for (request, header) in [
        (
            name_set(&network, "ash"),
            "Change this computer's name in a network?",
        ),
        (leave(&network), "Leave a network?"),
        (forget(&network), "Delete a network this computer left?"),
    ] {
        let request = marks_tests::typed(request);
        assert!(changes_mark(&request));
        assert_eq!(
            stopped.change_mark(request.clone(), |_| false),
            Err("nothing was changed".to_owned())
        );
        let answer = stopped.change_mark(request, |question| {
            assert!(question.starts_with(&format!("{header}\n\nNetwork: {network} (orchard)\n")));
            true
        });
        assert!(answer.unwrap().ok);
        if header.starts_with("Change") {
            let server = stopped.open().unwrap();
            assert_eq!(shown(&server, &network).as_deref(), Some("ash"));
        }
    }
    let mut server = stopped.open().unwrap();
    assert!(server.require_network(&network).is_err());
    assert!(server.store.room("garden").unwrap().is_none());
    assert!(asked.lock().unwrap().is_empty());
}

#[test]
fn the_personal_network_is_left_only_while_radio_runs() {
    let (fixture, mut server, network, _) = personal(None);
    linked(&mut server);
    let stopped = marks_tests::stopped(&fixture, server);
    assert_eq!(
        stopped.change_mark(marks_tests::typed(leave(&network)), |_| panic!("asked")),
        Err(radio_client::NOT_RUNNING.to_owned())
    );
    assert_eq!(state(&mut stopped.open().unwrap(), &network), "member");
}
