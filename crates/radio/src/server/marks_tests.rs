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
fn let_in(server: &mut Server, network: &str, name: &str) {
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
        "test-host",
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
            serde_json::json!({"v":1,"op":"network_computer_accept","network":network,"computer":name}),
        )
        .unwrap();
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
    let_in(&mut server, &network, "cedar");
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
    let expected = [
        (
            "Change working together?",
            format!(
                "{named}\nMark: working together\nNow: off\nNew: on\nMembers: this computer, cedar"
            ),
        ),
        (
            "Change a network's connection?",
            format!("{named}\nMark: connection\nNow: relays only\nNew: direct on port 7400"),
        ),
        (
            "Change a network's scope?",
            format!(
                "{named}\nMark: scope\nNow: internal\nNew: external\n\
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
