use super::*;

/// The four requests that change a mark, each with the word its alert's `Mark:` line uses.
fn mark_requests(network: &str) -> [(serde_json::Value, &'static str); 4] {
    [
        (
            serde_json::json!({"v":1,"op":"network_work_together_set","network":network,"on":true}),
            "working together",
        ),
        (
            serde_json::json!({"v":1,"op":"network_direct_set","network":network,"port":7400}),
            "connection",
        ),
        (
            serde_json::json!({"v":1,"op":"network_scope_set","network":network,"scope":"external"}),
            "scope",
        ),
        (
            serde_json::json!({"v":1,"op":"network_relay_known","url":"https://relay.example"}),
            "a relay you trust",
        ),
    ]
}

/// Every mark as the stores keep it: scope, this computer's agreement, direct port, relays.
fn marks(server: &mut Server, network: &str) -> (String, bool, Option<u16>, Vec<String>) {
    let row = server.fleet_db().unwrap().network(network).unwrap();
    let on = server
        .network_store_reader(network)
        .unwrap()
        .own_work_together()
        .unwrap()
        .is_some_and(|record| record.body.on);
    (
        row.scope.as_str().to_owned(),
        on,
        row.direct_port,
        server.fleet_db().unwrap().known_relays().unwrap(),
    )
}

fn marks_fixture(answer: Answer) -> (Fixture, Server, String, Arc<Mutex<Vec<Ask>>>) {
    let (fixture, server, network) = relay_fixture();
    let (confirm, asked) = answering(answer);
    let mut server = server.with_confirm(Some(confirm));
    server
        .fleet_db()
        .unwrap()
        .add_link_address("127.0.0.1".parse().unwrap())
        .unwrap();
    (fixture, server, network, asked)
}

/// Lets a computer named `name` into `network` as this computer, its founder, does.
fn let_in(server: &mut Server, network: &str, name: &str) -> radio_link::SecretKey {
    let created = server
        .dispatch(serde_json::json!({"v":1,"op":"network_code_create","network":network}))
        .unwrap();
    let code = radio_link::code::NetworkCode::parse(created.code.as_deref().unwrap()).unwrap();
    let newcomer = radio_link::SecretKey::generate();
    let (mut db, founder) = server.network_store_and_key(network).unwrap();
    let consent = radio_link::membership::consent(
        &newcomer,
        network,
        &founder.public().to_string(),
        name,
        &[],
    );
    db.admit_network(
        &founder,
        &code,
        &newcomer.public(),
        name,
        &[],
        &consent,
        now().unwrap(),
    )
    .unwrap();
    drop(db);
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"network_computer_accept","network":network,"computer":newcomer.public().to_string()}),
        )
        .unwrap();
    newcomer
}

#[test]
fn each_mark_over_the_socket_changes_nothing_until_confirmed() {
    let (_fixture, mut server, network, asked) = marks_fixture(Answer::Confirmed);
    for (at, (request, _)) in mark_requests(&network).into_iter().enumerate() {
        let before = marks(&mut server, &network);
        let answer = server.dispatch(request.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(&answer).unwrap(),
            serde_json::json!({"ok":true,"confirming":true}),
            "{request}"
        );
        assert_eq!(marks(&mut server, &network), before, "{request}");
        let settled = server.settle_confirmations();
        assert_eq!(settled.len(), 1, "{request}");
        assert!(settled[0].is_ok(), "{request}: {settled:?}");
        assert_ne!(marks(&mut server, &network), before, "{request}");
        assert!(server.settle_confirmations().is_empty());
        assert_eq!(asked.lock().unwrap().len(), at + 1);
    }
    // Marking external turned working together and the direct connection off.
    assert_eq!(
        marks(&mut server, &network),
        (
            "external".to_owned(),
            false,
            None,
            vec!["https://relay.example/".to_owned()]
        )
    );
}

#[test]
fn a_cancelled_timed_out_or_failed_alert_changes_no_mark() {
    for answer in [Answer::Cancelled, Answer::TimedOut, Answer::Failed] {
        let (_fixture, mut server, network, asked) = marks_fixture(answer);
        let before = marks(&mut server, &network);
        for (request, _) in mark_requests(&network) {
            server.dispatch(request).unwrap();
        }
        assert!(server.settle_confirmations().is_empty(), "{answer:?}");
        assert_eq!(asked.lock().unwrap().len(), 4, "{answer:?}");
        assert_eq!(marks(&mut server, &network), before, "{answer:?}");
    }
}

#[test]
fn with_no_alert_every_mark_is_refused_and_the_relay_list_still_answers() {
    let (_fixture, server, network, _) = marks_fixture(Answer::Confirmed);
    let mut server = server.with_confirm(None);
    let before = marks(&mut server, &network);
    for (request, _) in mark_requests(&network) {
        assert_eq!(server.dispatch(request).unwrap_err(), NO_CONFIRM);
    }
    assert!(server.settle_confirmations().is_empty());
    assert_eq!(marks(&mut server, &network), before);
    assert_eq!(
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_relay_known"}))
            .unwrap()
            .known_relays,
        Some(vec![])
    );
}

#[test]
fn a_shared_computers_marks_never_change_over_the_socket() {
    let (_fixture, mut server, network, asked) = marks_fixture(Answer::Confirmed);
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    let before = marks(&mut server, &network);
    for (request, _) in mark_requests(&network) {
        assert_eq!(
            server.dispatch(request).unwrap_err(),
            "a shared computer's marks change only at its own command line"
        );
    }
    assert!(server.settle_confirmations().is_empty());
    assert!(asked.lock().unwrap().is_empty());
    assert_eq!(marks(&mut server, &network), before);
}

#[test]
fn a_marks_alert_names_the_network_and_the_old_and_new_value() {
    let (_fixture, mut server, network, asked) = marks_fixture(Answer::Confirmed);
    let cedar = let_in(&mut server, &network, "asked-under");
    let key = cedar.public().to_string();
    let body = radio_link::participant::NameBody {
        network: network.clone(),
        key: key.clone(),
        version: 1,
        name: "cedar".into(),
    };
    let name =
        radio_link::participant::Record::Name(radio_link::participant::sign_name(body, &cedar));
    let (mut db, _) = server.network_store_and_key(&network).unwrap();
    assert_eq!(db.apply_participant(&name, &cedar.public()), Ok(true));
    drop(db);
    for (request, _) in mark_requests(&network) {
        server.dispatch(request).unwrap();
        server.settle_confirmations();
    }
    server
        .dispatch(serde_json::json!({"v":1,"op":"network_relay_known","url":"https://relay.example/","known":false}))
        .unwrap();
    server.settle_confirmations();
    let asked = asked.lock().unwrap();
    let named = format!("Network: {network} (orchard)");
    let (_, own) = server.network_store_and_key(&network).unwrap();
    let founder = &own.public().to_string()[..16];
    let expected = [
        (
            "Change working together?",
            format!(
                "{named}\nMark: working together\nNow: off\nNew: on\n\
                 Members, by fingerprint and the name each gives itself:\n\
                 this computer\n{} cedar",
                &key[..16]
            ),
        ),
        (
            "Change a network's connection?",
            format!("{named}\nMark: connection\nNow: relays only\nNew: direct on port 7400"),
        ),
        (
            "Change a network's scope?",
            format!(
                "{named}\nIts founder, by fingerprint: {founder}\nMark: scope\nNow: internal\nNew: external\n\
                 This also turns working together off.\n\
                 This also turns the direct connection off."
            ),
        ),
        (
            "Change a relay you trust?",
            "Relay: https://relay.example/\nMark: a relay you trust\nNow: no\nNew: yes".into(),
        ),
        (
            "Change a relay you trust?",
            "Relay: https://relay.example/\nMark: a relay you trust\nNow: yes\nNew: no".into(),
        ),
    ];
    assert_eq!(asked.len(), expected.len());
    for (ask, (header, message)) in asked.iter().zip(expected) {
        assert_eq!(ask.confirm_label, "Change");
        assert_eq!(ask.header, header);
        assert_eq!(ask.message, message);
    }
}

#[test]
fn an_agreement_for_an_earlier_list_of_members_says_so() {
    let (_fixture, mut server, network, asked) = marks_fixture(Answer::Confirmed);
    let [(together, _), ..] = mark_requests(&network);
    server.dispatch(together.clone()).unwrap();
    server.settle_confirmations();
    let_in(&mut server, &network, "cedar");
    server.dispatch(together).unwrap();
    server.settle_confirmations();
    assert!(
        asked.lock().unwrap()[1]
            .message
            .contains("\nNow: on, for an earlier list of members\nNew: on\n"),
        "{asked:?}"
    );
}

#[test]
fn an_agreement_covers_only_the_members_the_alert_named() {
    let (_fixture, mut server, network, _) = marks_fixture(Answer::Confirmed);
    let [(together, _), ..] = mark_requests(&network);
    server.dispatch(together.clone()).unwrap();
    let_in(&mut server, &network, "cedar");
    assert_eq!(
        server.settle_confirmations(),
        [Err(
            "the network's members changed since this was asked".to_owned()
        )]
    );
    assert!(!marks(&mut server, &network).1);
    // Asked again, it names the newcomer, and applies.
    server.dispatch(together).unwrap();
    assert!(server.settle_confirmations()[0].is_ok());
    assert!(marks(&mut server, &network).1);
}

#[test]
fn turning_working_together_off_needs_no_member_check() {
    let (_fixture, mut server, network, asked) = marks_fixture(Answer::Confirmed);
    let [(together, _), ..] = mark_requests(&network);
    server.dispatch(together.clone()).unwrap();
    server.settle_confirmations();
    let mut off = together;
    off["on"] = serde_json::json!(false);
    server.dispatch(off).unwrap();
    let_in(&mut server, &network, "cedar");
    assert!(server.settle_confirmations()[0].is_ok());
    assert!(!marks(&mut server, &network).1);
    assert!(
        asked.lock().unwrap()[1]
            .message
            .ends_with("\nNow: on\nNew: off")
    );
}

#[test]
fn one_mark_waits_once_and_other_marks_wait_behind_it() {
    let (_fixture, server, network) = relay_fixture();
    let (confirm, shown, release) = holding();
    let mut server = server.with_confirm(Some(confirm));
    let scope = |scope: &str| serde_json::json!({"v":1,"op":"network_scope_set","network":network,"scope":scope});
    let relay = |url: &str, known: bool| serde_json::json!({"v":1,"op":"network_relay_known","url":url,"known":known});
    server.dispatch(scope("external")).unwrap();
    shown.recv_timeout(Duration::from_secs(5)).unwrap();
    server
        .dispatch(relay("https://relay.example", true))
        .unwrap();
    for request in [
        scope("external"),
        scope("internal"),
        // The same relay, written the other way.
        relay("https://relay.example/", false),
    ] {
        assert_eq!(
            server.dispatch(request).unwrap_err(),
            "that change already waits for confirmation"
        );
    }
    server
        .dispatch(relay("https://other.example", true))
        .unwrap();
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"network_work_together_set","network":network,"on":true}),
        )
        .unwrap();
    drop(release);
    assert!(server.settle_confirmations().is_empty());
}

#[test]
fn what_can_be_checked_is_refused_before_the_alert() {
    let (_fixture, mut server, network, asked) = marks_fixture(Answer::Confirmed);
    let other = server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"meadow","scope":"internal"}))
        .unwrap()
        .network
        .unwrap()
        .id;
    {
        let mut db = server.fleet_db().unwrap();
        db.set_network_direct(&other, Some(7500)).unwrap();
        for i in 0..64 {
            db.mark_relay(&format!("https://r{i}.example"), 1.0)
                .unwrap();
        }
    }
    let direct = |port: u16| serde_json::json!({"v":1,"op":"network_direct_set","network":network,"port":port});
    for (request, error) in [
        (direct(80), "a network's link port is 1024 to 65535"),
        (
            direct(7341),
            "a network's link port must not be the personal link port",
        ),
        (direct(7500), "another network holds that port"),
        (
            serde_json::json!({"v":1,"op":"network_relay_known","url":"https://relay.example"}),
            "at most 64 relays are marked",
        ),
        (
            serde_json::json!({"v":1,"op":"network_scope_set","network":network,"scope":"other"}),
            "not a scope",
        ),
        (
            serde_json::json!({"v":1,"op":"network_scope_set","network":"cd".repeat(32),"scope":"external"}),
            "no such network",
        ),
    ] {
        assert_eq!(server.dispatch(request).unwrap_err(), error);
    }
    assert!(server.settle_confirmations().is_empty());
    assert!(asked.lock().unwrap().is_empty());
}

#[test]
fn a_confirmed_mark_no_longer_allowed_changes_nothing() {
    let (_fixture, mut server, network, _) = marks_fixture(Answer::Confirmed);
    server
        .dispatch(serde_json::json!({"v":1,"op":"network_scope_set","network":network,"scope":"external"}))
        .unwrap();
    server.fleet_db().unwrap().leave_network(&network).unwrap();
    assert_eq!(
        server.settle_confirmations(),
        [Err("that network was left".to_owned())]
    );
    assert_eq!(marks(&mut server, &network).0, "internal");
}

#[test]
fn a_change_whose_question_no_longer_holds_is_refused() {
    let (_fixture, mut server, network, asked) = marks_fixture(Answer::Confirmed);
    let [(together, _), (direct, _), (scope, _), _] = mark_requests(&network);
    // The scope question is asked while there is no agreement and no direct connection to lose.
    server.dispatch(together).unwrap();
    server.dispatch(direct).unwrap();
    server.dispatch(scope.clone()).unwrap();
    let settled = server.settle_confirmations();
    assert!(settled[0].is_ok() && settled[1].is_ok(), "{settled:?}");
    assert_eq!(
        settled[2],
        Err("the mark changed while you were asked; ask again".to_owned())
    );
    assert_eq!(
        marks(&mut server, &network),
        ("internal".to_owned(), true, Some(7400), vec![])
    );
    // Asked again, it says what it turns off, and applies.
    server.dispatch(scope).unwrap();
    assert!(server.settle_confirmations()[0].is_ok());
    assert!(
        asked.lock().unwrap()[3]
            .message
            .ends_with("This also turns the direct connection off.")
    );
}

#[test]
fn an_external_mark_holds_when_less_is_left_to_turn_off() {
    let (_fixture, mut server, network, asked) = marks_fixture(Answer::Confirmed);
    let [(together, _), (direct, _), (scope, _), _] = mark_requests(&network);
    server.dispatch(together.clone()).unwrap();
    server.dispatch(direct.clone()).unwrap();
    server.settle_confirmations();
    let (mut apart, mut relayed) = (together, direct);
    apart["on"] = serde_json::json!(false);
    relayed["port"] = serde_json::json!(null);
    for request in [apart, relayed, scope] {
        server.dispatch(request).unwrap();
    }
    let settled = server.settle_confirmations();
    assert!(
        settled.len() == 3 && settled.iter().all(Result::is_ok),
        "{settled:?}"
    );
    assert!(
        asked.lock().unwrap()[4]
            .message
            .ends_with("This also turns the direct connection off.")
    );
    assert_eq!(marks(&mut server, &network).0, "external");
}

#[test]
fn a_choice_still_being_sent_is_made() {
    assert_eq!(super::marks::told(Ok(2)), Ok(Some(2)));
    assert_eq!(
        super::marks::told(Err(radio_link::node::STILL_TELLING.into())),
        Ok(None)
    );
    assert_eq!(
        super::marks::told(Err("the link stopped".into())),
        Err("the link stopped".to_owned())
    );
}

#[test]
fn an_agreements_question_names_twenty_members_and_counts_the_rest() {
    let member = |at: usize| radio_client::NetworkParticipant {
        computer: format!("key-{at}"),
        own: at == 0,
        participant: radio_client::Participant {
            fingerprint: format!("{at:016}"),
            same_fingerprint: false,
            name: (at != 18).then(|| "cedar, maple".to_owned()),
            vouched_by: None,
            duplicate_name: true,
            network: None,
        },
    };
    let lines = |others: usize| {
        let members: Vec<_> = (0..=others).map(member).collect();
        super::marks::member_lines(&members)
    };
    let last = "\n0000000000000018 (no name)\n0000000000000019 cedar, maple";
    assert!(lines(19).starts_with(
        "\nMembers, by fingerprint and the name each gives itself:\nthis computer\n0000000000000001 "
    ));
    assert!(lines(19).ends_with(last));
    assert!(lines(21).ends_with(&format!("{last}\nand 2 more")));
}

#[test]
fn a_member_whose_name_breaks_a_line_still_takes_one_line() {
    let member = radio_client::NetworkParticipant {
        computer: "key".into(),
        own: false,
        participant: radio_client::Participant {
            fingerprint: "0000000000000001".into(),
            same_fingerprint: false,
            name: Some("cedar\n0000000000000002 maple".into()),
            vouched_by: None,
            duplicate_name: false,
            network: None,
        },
    };
    assert_eq!(
        super::marks::member_lines(&[member]),
        "\nMembers, by fingerprint and the name each gives itself:\nthis computer\n\
         0000000000000001 cedar 0000000000000002 maple"
    );
}

/// The fixture's computer with its Radio stopped.
pub(super) fn stopped(fixture: &Fixture, server: Server) -> Stopped {
    let stopped = Stopped {
        socket: fixture.socket(),
        rooms_db: fixture.db(),
        link_dir: server.link_dir.clone().unwrap(),
        fleet_db: server.fleet_db_path.clone().unwrap(),
    };
    drop(server);
    stopped
}

pub(super) fn typed(request: serde_json::Value) -> Request {
    let mut request = request;
    request.as_object_mut().unwrap().remove("v");
    serde_json::from_value(request).unwrap()
}

#[test]
fn a_shared_computers_marks_change_at_its_own_command_line_while_radio_is_stopped() {
    for shared in [false, true] {
        let (fixture, mut server, network, asked) = marks_fixture(Answer::Confirmed);
        server
            .fleet_db()
            .unwrap()
            .set_shared_computer(shared)
            .unwrap();
        let stopped = stopped(&fixture, server);
        for (request, mark) in mark_requests(&network) {
            let request = typed(request);
            let before = marks(&mut stopped.open().unwrap(), &network);
            assert_eq!(
                stopped.change_mark(request.clone(), |_| false),
                Err("nothing was changed".to_owned())
            );
            assert_eq!(marks(&mut stopped.open().unwrap(), &network), before);
            let answer = stopped.change_mark(request, |question| {
                assert!(question.contains(&format!("Mark: {mark}\n")), "{question}");
                // The lock is free while the person is asked.
                drop(serve_lock(&stopped.socket).unwrap());
                true
            });
            assert!(answer.unwrap().ok);
            assert_ne!(marks(&mut stopped.open().unwrap(), &network), before);
        }
        assert!(asked.lock().unwrap().is_empty());
    }
}

#[test]
fn a_mark_that_moved_while_the_command_line_asked_is_not_changed() {
    let (fixture, server, network, _) = marks_fixture(Answer::Confirmed);
    let stopped = stopped(&fixture, server);
    let [(together, _), (direct, _), (scope, _), _] = mark_requests(&network);
    let answer = stopped.change_mark(typed(scope), |_| {
        stopped.change_mark(typed(direct), |_| true).unwrap();
        true
    });
    assert_eq!(
        answer,
        Err("the mark changed while you were asked; ask again".to_owned())
    );
    let answer = stopped.change_mark(typed(together), |_| {
        let_in(&mut stopped.open().unwrap(), &network, "cedar");
        true
    });
    assert_eq!(
        answer,
        Err("the network's members changed since this was asked".to_owned())
    );
    assert_eq!(
        marks(&mut stopped.open().unwrap(), &network),
        ("internal".to_owned(), false, Some(7400), vec![])
    );
    // A Radio that starts while the person is asked keeps its marks to itself.
    let mut running = None;
    let answer = stopped.change_mark(
        typed(serde_json::json!({"op":"network_relay_known","url":"https://relay.example"})),
        |_| {
            running = Some(serve_lock(&stopped.socket).unwrap());
            true
        },
    );
    assert_eq!(answer, Err("another Radio serves radio.sock".to_owned()));
}

#[test]
fn the_command_lines_question_makes_no_index_before_yes() {
    let fixture = Fixture::new();
    let stopped = Stopped {
        socket: fixture.socket(),
        rooms_db: fixture.db(),
        link_dir: fixture.0.join("config"),
        fleet_db: fixture.0.join("fleet/fleet.db"),
    };
    drop(fixture.reader());
    let relay =
        typed(serde_json::json!({"op":"network_relay_known","url":"https://relay.example"}));
    for (request, error) in [
        (relay.clone(), "nothing was changed"),
        (
            typed(
                serde_json::json!({"op":"network_scope_set","network":"cd".repeat(32),"scope":"external"}),
            ),
            "no such network",
        ),
    ] {
        assert_eq!(
            stopped.change_mark(request, |_| false),
            Err(error.to_owned())
        );
        assert!(!stopped.fleet_db.exists());
    }
    let answer = stopped.change_mark(relay, |_| true).unwrap();
    assert_eq!(
        answer.known_relays,
        Some(vec!["https://relay.example/".to_owned()])
    );
}

/// `garden`, a room of `network` kept on another computer, whose status shows `work`.
fn cached_garden(server: &mut Server, network: &str) {
    let at = now().unwrap();
    server
        .store
        .cache_push(
            network,
            "home",
            &radio_link::SecretKey::from_bytes(&[71; 32])
                .public()
                .to_string(),
            &radio_rooms::CachedPush {
                room: "garden".into(),
                title: "Garden".into(),
                created: at,
                after: 0,
                from_start: true,
                messages: vec![radio_rooms::Message {
                    seq: 1,
                    kind: radio_rooms::MessageKind::Post,
                    author_host: "home".into(),
                    author: Author::human("member"),
                    body: "First".into(),
                    sent_at: at,
                    delivered_at: None,
                }],
                status: vec![radio_rooms::StatusLine {
                    key: "work".into(),
                    line: "Ready".into(),
                    set_by: Author::member("helper", "wren"),
                    set_at: at,
                    expires_at: None,
                    set_by_key: None,
                }],
                quotes: Default::default(),
            },
            at,
        )
        .unwrap();
}

/// Queues, while `network` is internal, a post, a status line and two clears by the unbound
/// `wren`, and a post by `juniper`, whom an app binds to the network.
fn queue_writes(server: &mut Server, network: &str) {
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"register","app":"lantern","app_version":"1.0","members":[
                {"kind":"helper","name":"juniper","network":network},
                {"kind":"helper","name":"wren"}
            ]}),
        )
        .unwrap();
    for (op, name, fields) in [
        (
            "post",
            "wren",
            serde_json::json!({"body":"An unbound post"}),
        ),
        (
            "status_set",
            "wren",
            serde_json::json!({"key":"mood","line":"Busy"}),
        ),
        ("status_clear", "wren", serde_json::json!({"key":"work"})),
        ("status_clear", "wren", serde_json::json!({"key":"unseen"})),
        (
            "post",
            "juniper",
            serde_json::json!({"body":"A bound post"}),
        ),
    ] {
        let mut request = serde_json::json!({"v":1,"op":op,"room":"garden","networks":true,
            "author":{"kind":"helper","name":name}});
        for (field, value) in fields.as_object().unwrap() {
            request[field] = value.clone();
        }
        let answer = server.dispatch(request).unwrap();
        assert_eq!(answer.queued, Some(true), "{op} by {name}");
    }
}

/// What one step of `network`'s outbox worker sends, on a store of its own as the worker has.
fn sent_by_a_step(fixture: &Fixture, network: &str) -> Vec<String> {
    use super::room_outbox::{Homes, Outbox, Outgoing};
    let mut sent = vec![];
    let homes = Homes {
        network,
        turn: Some(Duration::from_secs(10)),
        links: &Vec::new,
        stopped: &|_| Ok(true),
    };
    Outbox::default()
        .step(
            &mut fixture.reader(),
            &homes,
            now().unwrap(),
            Instant::now,
            |_, outgoing| {
                sent.push(match outgoing {
                    Outgoing::Post(post) => format!("post {}", post.body),
                    Outgoing::Status(edit) => format!("status {} {:?}", edit.key, edit.line),
                });
                Ok(Some(1 + sent.len() as u64))
            },
            |_| true,
        )
        .unwrap();
    sent
}

#[test]
fn marking_a_network_external_holds_what_an_unbound_member_had_queued_for_it() {
    for at_the_command_line in [false, true] {
        let (fixture, mut server, network, _) = marks_fixture(Answer::Confirmed);
        cached_garden(&mut server, &network);
        queue_writes(&mut server, &network);
        let queued = server.store.outbox("garden").unwrap();
        let external = serde_json::json!({"v":1,"op":"network_scope_set","network":network,"scope":"external"});
        let server = if at_the_command_line {
            let stopped = stopped(&fixture, server);
            assert!(stopped.change_mark(typed(external), |_| true).unwrap().ok);
            stopped.open().unwrap()
        } else {
            let answer = marked(&mut server, external).unwrap();
            assert_eq!(answer.network.unwrap().scope, "external");
            server
        };
        assert_eq!(
            sent_by_a_step(&fixture, &network),
            ["status work None", "post A bound post"],
            "only a clear of a line the room shows and a bound member's post still leave"
        );
        let held = server.store.held_list(Some(&network)).unwrap();
        assert_eq!(
            held.iter()
                .map(|held| (held.id.as_str(), held.kind.word(), held.body.as_str()))
                .collect::<Vec<_>>(),
            [
                (queued[0].post_id.as_str(), "post", "An unbound post"),
                (queued[1].post_id.as_str(), "status", "Busy"),
            ]
        );
        assert_eq!(held[1].key.as_deref(), Some("mood"));
    }
}

#[test]
fn a_mark_that_fails_leaves_the_queued_writes_held_and_one_that_cannot_hold_them_is_not_made() {
    for (table, held) in [("held", 0), ("work_together", 2), ("networks", 2)] {
        let (fixture, mut server, network, _) = marks_fixture(Answer::Confirmed);
        let [(together, _), _, (external, _), _] = mark_requests(&network);
        marked(&mut server, together).unwrap();
        cached_garden(&mut server, &network);
        queue_writes(&mut server, &network);
        let store = match table {
            "held" => fixture.db(),
            "networks" => server.fleet_db_path.clone().unwrap(),
            _ => server.network_store_file(&network).unwrap(),
        };
        let conn = rusqlite::Connection::open(store).unwrap();
        for change in ["INSERT", "UPDATE"] {
            conn.execute_batch(&format!(
                "CREATE TRIGGER no_{change} BEFORE {change} ON {table}
                     BEGIN SELECT RAISE(ABORT, 'refused here'); END;"
            ))
            .unwrap();
        }
        assert!(marked(&mut server, external).is_err(), "{table}");
        assert_eq!(server.require_network(&network).unwrap().scope, "internal");
        assert_eq!(
            server.store.held_list(None).unwrap().len(),
            held,
            "{table}: held before anyone is told and before the mark"
        );
    }
}

/// Leaves and forgets `network` over the socket, then joins it again as an admitter there lets in.
fn rejoined(source: &NetworkJoinFixture, server: &mut Server) -> radio_client::NetworkInfo {
    let network = source.code.network.clone();
    for op in ["network_leave", "network_forget"] {
        server
            .stepped(serde_json::json!({"v":1,"op":op,"network":network}))
            .unwrap();
    }
    assert!(server.require_network(&network).is_err());
    // The admitter drops the computer that left; it comes back under a new key.
    let mut db = source.db.lock().unwrap();
    let computers = db.computers().unwrap();
    let left = computers
        .iter()
        .find(|computer| computer.state == radio_link::fleet_db::State::Accepted)
        .unwrap();
    db.remove(&source.key, &left.key, now().unwrap()).unwrap();
    drop(db);
    joined(source, server)
}

fn joined(source: &NetworkJoinFixture, server: &mut Server) -> radio_client::NetworkInfo {
    assert_eq!(source.ask(server).unwrap().waiting, Some(true));
    source.accept();
    source.ask(server).unwrap().network.unwrap()
}

/// What Radio answers a post by the unbound `wren` into `garden`, a room of `network` kept elsewhere.
fn unbound_post(server: &mut Server, network: &str) -> Response {
    cached_garden(server, network);
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"register","app":"lantern","app_version":"1.0","members":[
                {"kind":"helper","name":"wren"}
            ]}),
        )
        .unwrap();
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"post","room":"garden","networks":true,"body":"An unbound post",
                "author":{"kind":"helper","name":"wren"}}),
        )
        .unwrap()
}

#[test]
fn an_external_network_left_forgotten_and_rejoined_over_the_socket_is_still_external() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let mut server = source.joiner(&fixture);
    let network = source.code.network.clone();
    let scope =
        |scope| serde_json::json!({"v":1,"op":"network_scope_set","network":network,"scope":scope});
    joined(&source, &mut server);
    server.settle_confirmations().remove(0).unwrap();
    assert_eq!(server.require_network(&network).unwrap().scope, "internal");
    marked(&mut server, scope("external")).unwrap();

    // From here the person confirms nothing.
    server.confirm = None;
    assert_eq!(rejoined(&source, &mut server).scope, "external");
    let listed = server
        .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
        .unwrap();
    assert_eq!(listed.networks.unwrap()[0].scope, "external");
    held_id(unbound_post(&mut server, &network));
    assert!(server.store.outbox("garden").unwrap().is_empty());

    // The mark changes only as any other does, and what the person last chose is what comes back.
    assert!(server.dispatch(scope("internal")).is_err());
    assert_eq!(server.require_network(&network).unwrap().scope, "external");
    marked(&mut server, scope("internal")).unwrap();
    assert_eq!(server.require_network(&network).unwrap().scope, "internal");
}

#[test]
fn a_personal_code_for_a_forgotten_external_network_is_refused_before_anything_is_done() {
    for (first, fields) in [
        (false, serde_json::json!({"op":"join"})),
        (false, serde_json::json!({"op":"network_join"})),
        (
            false,
            serde_json::json!({"op":"network_join","shared":true}),
        ),
        (
            true,
            serde_json::json!({"op":"network_join","shared":true,"port":7400}),
        ),
    ] {
        let fixture = Fixture::new();
        let mut server = room_network_server(&fixture);
        let network = "ab".repeat(32);
        {
            let mut db = server.fleet_db().unwrap();
            db.add_network(&network, "orchard", radio_link::fleet_db::Scope::External)
                .unwrap();
            db.leave_network(&network).unwrap();
            db.forget_network(&network).unwrap();
        }
        if first {
            server
                .dispatch(serde_json::json!({"v":1,"op":"fleet_init","name":"garden"}))
                .unwrap();
            server
                .fleet_db()
                .unwrap()
                .set_shared_computer(true)
                .unwrap();
        }
        let code = radio_link::code::JoinCode::new(
            network,
            radio_link::SecretKey::generate().public(),
            radio_link::code::Hints {
                direct: vec!["127.0.0.1:9".parse().unwrap()],
            },
        )
        .unwrap();
        let mut request = fields.clone();
        request["v"] = 1.into();
        request["code"] = code.encode().into();
        let before = network_tables(&fixture.0.join("fleet.db"));
        assert_eq!(
            server.dispatch(request).unwrap_err(),
            radio_link::fleet_db::WAS_EXTERNAL,
            "{fields}"
        );
        assert_eq!(network_tables(&fixture.0.join("fleet.db")), before);
        assert!(server.link.is_none(), "{fields}: nothing was dialed");
        assert!(!fixture.0.join("link/networks").exists(), "{fields}");
    }
}

/// Whether the answer to a join says that Radio's alert asks for the network's scope.
fn joined_and_asked(source: &NetworkJoinFixture, server: &mut Server) -> (String, Option<bool>) {
    assert_eq!(source.ask(server).unwrap().waiting, Some(true));
    source.accept();
    let answer = source.ask(server).unwrap();
    (answer.network.unwrap().scope, answer.confirming)
}

fn scope_of(server: &mut Server, network: &str) -> String {
    server.require_network(network).unwrap().scope
}

#[test]
fn a_network_joined_first_is_external_until_the_person_says_internal() {
    for (answer, then) in [
        (Answer::Confirmed, "internal"),
        (Answer::Cancelled, "external"),
        (Answer::TimedOut, "external"),
    ] {
        let source = NetworkJoinFixture::new();
        let fixture = Fixture::new();
        let mut server = source.joiner(&fixture);
        let network = source.code.network.clone();
        let key = source.key.public().to_string();
        let founder = radio_link::participant::fingerprint(&key);
        let (confirm, asked) = answering(answer);
        server.confirm = Some(confirm);
        let joined = joined_and_asked(&source, &mut server);
        assert_eq!(joined, ("external".into(), Some(true)));
        assert_eq!(scope_of(&mut server, &network), "external", "not yet");
        let settled = server.settle_confirmations();
        assert_eq!(settled.len(), usize::from(answer == Answer::Confirmed));
        assert!(settled.iter().all(Result::is_ok), "{settled:?}");
        assert_eq!(scope_of(&mut server, &network), then, "{answer:?}");
        let unsaid = server.fleet_db().unwrap().scope_unsaid(&network);
        assert_eq!(unsaid, Ok(answer != Answer::Confirmed), "{answer:?}");
        let ask = Ask {
            confirm_label: "Change".into(),
            header: "Change a network's scope?".into(),
            message: format!(
                "Network: {network} (garden)\nIts founder, by fingerprint: {founder}\nMark: scope\n\
                 Now: external, until you say which it is\nNew: internal\n\
                 This computer just joined it. It stays external unless you change it."
            ),
        };
        assert_eq!(*asked.lock().unwrap(), [ask]);
    }
}

#[test]
fn without_an_alert_a_network_joined_first_stays_external() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let mut server = source.joiner(&fixture);
    server.confirm = None;
    let joined = joined_and_asked(&source, &mut server);
    assert_eq!(joined, ("external".into(), None));
    held_id(unbound_post(&mut server, &source.code.network));
}

/// It links no networks, and no one is at it to answer.
#[test]
fn a_shared_computer_joins_as_internal_and_asks_no_one() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let mut server = source.joiner(&fixture);
    let (confirm, asked) = answering(Answer::Confirmed);
    server.confirm = Some(confirm);
    let mut join = || {
        let code = source.code.encode();
        let join = serde_json::json!({"v":1,"op":"network_join","code":code,"shared":true});
        server.dispatch(join).unwrap()
    };
    assert_eq!(join().waiting, Some(true));
    source.accept();
    let answer = join();
    assert_eq!(answer.network.unwrap().scope, "internal");
    assert_eq!(answer.confirming, None);
    assert!(asked.lock().unwrap().is_empty());
    // Internal is what it needs to work, not what anyone said.
    let unsaid = server
        .fleet_db()
        .unwrap()
        .scope_unsaid(&source.code.network);
    assert_eq!(unsaid, Ok(true));
}

/// The person has said already what it is to them.
#[test]
fn joining_a_network_marked_external_from_outside_asks_nothing() {
    use radio_link::fleet_db::Scope;
    for (mark, asks) in [(Scope::External, None), (Scope::Internal, Some(true))] {
        let source = NetworkJoinFixture::new();
        let fixture = Fixture::new();
        let mut server = source.joiner(&fixture);
        let record = source.db.lock().unwrap().fleet().unwrap().unwrap();
        server
            .fleet_db()
            .unwrap()
            .set_link_mark(&source.code.network, &record.body.link_entry(), mark)
            .unwrap();
        let joined = joined_and_asked(&source, &mut server);
        assert_eq!(joined, ("external".into(), asks), "{mark:?}");
    }
}

/// The personal network links as an internal one, so its code can't take the mark off either.
#[test]
fn a_personal_code_for_a_network_marked_external_from_outside_is_refused() {
    use radio_link::fleet_db::Scope;
    for op in ["join", "network_join"] {
        let fixture = Fixture::new();
        let mut server = room_network_server(&fixture);
        let network = "ab".repeat(32);
        let mut index = server.fleet_db().unwrap();
        index
            .set_link_mark(&network, &"cd".repeat(32), Scope::External)
            .unwrap();
        drop(index);
        let code = radio_link::code::JoinCode::new(
            network,
            radio_link::SecretKey::generate().public(),
            radio_link::code::Hints {
                direct: vec!["127.0.0.1:9".parse().unwrap()],
            },
        );
        let code = code.unwrap().encode();
        let refused = server.dispatch(serde_json::json!({"v":1,"op":op,"code":code}));
        assert_eq!(
            refused.unwrap_err(),
            radio_link::fleet_db::WAS_EXTERNAL,
            "{op}"
        );
        assert!(server.link.is_none(), "{op}: nothing was dialed");
    }
}

#[test]
fn an_internal_network_left_forgotten_and_rejoined_is_asked_about_again() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let mut server = source.joiner(&fixture);
    let network = source.code.network.clone();
    joined(&source, &mut server);
    server.settle_confirmations().remove(0).unwrap();
    assert_eq!(scope_of(&mut server, &network), "internal");
    assert_eq!(rejoined(&source, &mut server).scope, "external");
    assert_eq!(scope_of(&mut server, &network), "external", "not yet");
    server.settle_confirmations().remove(0).unwrap();
    assert_eq!(scope_of(&mut server, &network), "internal");
    let answer = unbound_post(&mut server, &source.code.network);
    assert_eq!((answer.queued, answer.held), (Some(true), None));
}

/// It was external by default, so forgetting it leaves no mark that would keep the person unasked.
#[test]
fn a_network_forgotten_before_the_person_answered_is_asked_about_again() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let mut server = source.joiner(&fixture);
    let network = source.code.network.clone();
    server.confirm = Some(answering(Answer::Cancelled).0);
    joined(&source, &mut server);
    assert!(server.settle_confirmations().is_empty());
    let (confirm, asked) = answering(Answer::Confirmed);
    server.confirm = Some(confirm);
    rejoined(&source, &mut server);
    server.settle_confirmations().remove(0).unwrap();
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert_eq!(scope_of(&mut server, &network), "internal");
}

/// The alert of the join before is still up, and what the person says there counts for this one.
#[test]
fn a_rejoin_says_that_an_earlier_alert_still_asks() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let mut server = source.joiner(&fixture);
    server.confirm = Some(answering(Answer::Confirmed).0);
    let network = source.code.network.clone();
    joined(&source, &mut server);
    assert!(server.ask_joined_scope(&network), "it waits already");
    server.confirm = None;
    assert!(!server.ask_joined_scope(&network), "no alert");
    assert_eq!(server.settle_confirmations().len(), 1);
}

#[test]
fn the_command_line_asks_nothing_over_stores_an_older_radio_keeps() {
    let (fixture, server, network, _) = marks_fixture(Answer::Confirmed);
    let stopped = stopped(&fixture, server);
    let [_, _, (scope, _), _] = mark_requests(&network);
    let rooms = |version: &str| {
        let conn = rusqlite::Connection::open(&stopped.rooms_db).unwrap();
        conn.execute(
            &format!("UPDATE schema_version SET version = version {version}"),
            [],
        )
        .unwrap();
    };
    let index = |version: i64| {
        let conn = rusqlite::Connection::open(&stopped.fleet_db).unwrap();
        conn.pragma_update(None, "user_version", version).unwrap();
    };
    let current = radio_link::fleet_db::stored_version(&stopped.fleet_db).unwrap();
    let refused = || {
        assert_eq!(
            stopped.change_mark(typed(scope.clone()), |_| panic!("nothing is asked")),
            Err(
                "Radio has not started since it was upgraded; start it once, then ask again"
                    .to_owned()
            )
        );
    };
    rooms("- 1");
    refused();
    assert_eq!(radio_rooms::store_is_older(&stopped.rooms_db), Ok(true));
    rooms("+ 1");
    index(current - 1);
    refused();
    assert_eq!(
        radio_link::fleet_db::stored_version(&stopped.fleet_db),
        Ok(current - 1)
    );
    index(current);
    assert!(stopped.change_mark(typed(scope), |_| true).unwrap().ok);
}
