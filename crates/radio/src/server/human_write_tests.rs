use super::human_post_tests::{cached_garden, cached_room, refusals, waits};
use super::*;

const WRITE_WAITS: &str = "that write already waits for confirmation";
/// A turn that proposes a draft.
const TURN: &str = "Mine\n```deliberation\nposition: propose\ndraft: \"Plant oaks\"\n```";

fn person(name: &str) -> serde_json::Value {
    serde_json::json!({"kind":"human","name":name})
}

fn status_set(room: &str, key: &str, line: &str) -> serde_json::Value {
    serde_json::json!({
        "v":1,"op":"status_set","room":room,"networks":true,"key":key,"line":line,
        "author":person("ash")
    })
}

fn status_clear(room: &str, key: &str) -> serde_json::Value {
    serde_json::json!({
        "v":1,"op":"status_clear","room":room,"networks":true,"key":key,"author":person("ash")
    })
}

fn turn(room: &str, name: &str, body: &str) -> serde_json::Value {
    serde_json::json!({
        "v":1,"op":"deliberation_turn","room":room,"networks":true,"body":body,
        "author":person(name)
    })
}

fn create(room: &str, network: &str) -> serde_json::Value {
    room_network_open("create_room", room, network)
}

/// A deliberation between two people, `wren` and `finch`.
fn convene(room: &str, network: &str) -> serde_json::Value {
    room_network_open("deliberation_convene", room, network)
}

/// Puts the person's line `old` in `room`, kept here.
fn show_line(server: &mut Server, room: &str) {
    let (host, at) = (server.host.clone(), now().unwrap());
    server
        .store
        .set_status_visible(
            room,
            "old",
            "Resting",
            &host,
            &Author::human("ash"),
            None,
            at,
            true,
        )
        .unwrap();
}

fn keys(server: &Server, room: &str) -> Vec<String> {
    let lines = server.store.status(room, now().unwrap()).unwrap();
    lines.into_iter().map(|line| line.key).collect()
}

fn deliberation(server: &mut Server, room: &str) -> radio_client::Deliberation {
    server
        .dispatch(serde_json::json!({
            "v":1,"op":"deliberation_state","room":room,"networks":true
        }))
        .unwrap()
        .deliberation
        .unwrap()
}

/// Waits until the alert was answered, before the step it confirmed is applied.
fn answered(server: &Server) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while confirm::lock(&server.confirmations).showing {
        assert!(Instant::now() < deadline, "the alert is still showing");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_persons_other_writes_over_the_socket_alone_write_nothing_in_another_network() {
    let (_fixture, mut server, outside, inside) = held_fixture();
    written(&mut server, convene("panel", &outside)).unwrap();
    cached_garden(&mut server, &outside);
    for room in ["cedar", "birch"] {
        show_line(&mut server, room);
    }
    let before = messages(&server, "cedar").len();
    let mut asked = Vec::new();
    for room in ["cedar", "birch", "garden"] {
        asked.push(status_set(room, "work", "Digging"));
        asked.push(status_clear(room, "old"));
    }
    asked.push(turn("panel", "wren", TURN));
    let mut named = create("maple", &inside);
    named["author"] = person("ash");
    asked.extend([
        create("lime", &outside),
        named,
        convene("jury", &outside),
        convene("bench", &inside),
    ]);
    let unchanged = |server: &mut Server| {
        for room in ["cedar", "birch"] {
            assert_eq!(messages(server, room).len(), before, "{room}");
            assert_eq!(keys(server, room), ["old"], "{room}");
        }
        assert!(server.store.outbox("garden").unwrap().is_empty());
        assert!(messages(server, "panel").is_empty());
        assert!(deliberation(server, "panel").posted.is_empty());
        for room in ["lime", "maple", "jury", "bench"] {
            assert!(server.store.room(room).unwrap().is_none(), "{room}");
        }
    };
    // No more at a time than their places hold.
    for some in asked.chunks(OWN_WRITES_WAITING_MAX) {
        let (confirm, shown, release) = holding();
        server = server.with_confirm(Some(confirm));
        for request in some {
            let answer = server.dispatch(request.clone()).unwrap();
            waits(&answer);
            assert_eq!(
                (&answer.removed, &answer.deliberation),
                (&None, &None),
                "{request}"
            );
        }
        shown.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(server.apply_confirmed().is_empty());
        unchanged(&mut server);
        drop(release);
        assert!(
            server.settle_confirmations().is_empty(),
            "each is cancelled"
        );
        unchanged(&mut server);
    }
    assert!(held_list(&mut server).is_empty());
}

#[test]
fn a_confirmed_status_line_is_set_and_cleared_once() {
    let (_fixture, mut server, outside, _) = held_fixture();
    cached_garden(&mut server, &outside);
    let set = confirmed(&mut server, status_set("cedar", "work", "Digging"));
    assert!(set.unwrap().seq.is_some());
    assert_eq!(keys(&server, "cedar"), ["work"]);
    let line = &server.store.status("cedar", 0.0).unwrap()[0];
    assert_eq!(
        (line.line.as_str(), &line.set_by),
        ("Digging", &Author::human("ash"))
    );
    let cleared = confirmed(&mut server, status_clear("cedar", "work")).unwrap();
    assert_eq!(cleared.removed, Some(true));
    assert!(keys(&server, "cedar").is_empty());
    assert_eq!(messages(&server, "cedar").len(), 2);
    for request in [
        status_set("garden", "work", "Digging"),
        status_clear("garden", "work"),
    ] {
        let queued = confirmed(&mut server, request).unwrap();
        assert_eq!(queued.queued, Some(true));
        assert!(queued.post_id.is_some());
    }
    assert_eq!(server.store.outbox("garden").unwrap().len(), 2);
    assert!(server.settle_confirmations().is_empty());
    assert_eq!(messages(&server, "cedar").len(), 2);
}

#[test]
fn a_confirmed_room_or_deliberation_is_opened_once() {
    let (_fixture, mut server, outside, inside) = held_fixture();
    let mut named = create("maple", &inside);
    named["author"] = person("ash");
    for (room, request, network) in [
        ("lime", create("lime", &outside), &outside),
        ("maple", named, &inside),
        ("jury", convene("jury", &outside), &outside),
    ] {
        confirmed(&mut server, request).unwrap();
        let row = server.store.room(room).unwrap().unwrap();
        assert_eq!((&row.network, row.title.as_str()), (network, "Orchard"));
        assert_eq!(row.home, server.host);
    }
    assert_eq!(deliberation(&mut server, "jury").seats.len(), 2);
    assert!(server.store.deliberation("lime").unwrap().is_none());
    assert!(server.settle_confirmations().is_empty());
}

#[test]
fn the_persons_other_writes_into_a_local_or_personal_room_ask_nothing() {
    let (_fixture, server, _, _) = held_fixture();
    let (confirm, asked) = answering(Answer::Cancelled);
    let mut server = server.with_confirm(Some(confirm));
    let personal = room_post_network(&mut server);
    for (network, room, panel) in [
        (personal.as_str(), "maple", "jury"),
        ("local", "lime", "bench"),
    ] {
        for request in [
            create(room, network),
            status_set(room, "work", "Digging"),
            status_clear(room, "work"),
            convene(panel, network),
            turn(panel, "wren", TURN),
        ] {
            let answer = server.dispatch(request.clone()).unwrap();
            assert_eq!(answer.confirming, None, "{request}");
        }
        assert_eq!(messages(&server, room).len(), 2, "{room}");
        assert_eq!(deliberation(&mut server, panel).posted.len(), 1);
    }
    let mut unnamed = create("plum", "local");
    unnamed.as_object_mut().unwrap().remove("network");
    assert_eq!(server.dispatch(unnamed).unwrap().confirming, None);
    assert!(server.settle_confirmations().is_empty());
    assert!(asked.lock().unwrap().is_empty());
}

#[test]
fn the_alert_for_a_write_of_the_persons_shows_what_leaves() {
    let (_fixture, mut server, outside, _) = held_fixture();
    written(&mut server, convene("panel", &outside)).unwrap();
    show_line(&mut server, "cedar");
    let (confirm, asked) = answering(Answer::Cancelled);
    let mut server = server.with_confirm(Some(confirm));
    cached_garden(&mut server, &outside);
    let mut set = status_set("garden", "work", "Digging\nthe\u{202e}bed");
    set["expires_at"] = serde_json::json!(4_102_444_800.0_f64);
    let mut jury = convene("jury", &outside);
    jury["title"] = serde_json::json!("Which tree?\u{34f}");
    jury["kind"] = serde_json::json!("list");
    jury["n"] = serde_json::json!(3);
    jury["time_box"] = serde_json::json!("15m");
    let body = radio_rooms::clean_body(TURN);
    for request in [
        set,
        status_clear("cedar", "old"),
        turn("panel", "wren", TURN),
        create("lime", &outside),
        jury,
    ] {
        waits(&server.dispatch(request).unwrap());
    }
    server.settle_confirmations();
    let ask = |confirm_label: &str, header: &str, rest: &str| Ask {
        confirm_label: confirm_label.into(),
        header: header.into(),
        message: format!("Network: {outside} (orchard)\nRoom: {rest}"),
    };
    let title = radio_rooms::clean_title("Which tree?\u{34f}");
    assert_eq!(
        *asked.lock().unwrap(),
        [
            ask(
                "Set",
                "Set this status line as you?",
                "garden\nKept by: another computer, which chooses who gets it, now and later\n\
                 Kind: status line\nSent as: human ash\nKey: work\n\
                 Expires: 2100-01-01T00:00:00Z\nText: 1 line, 15 bytes\n\nDigging the bed",
            ),
            ask(
                "Clear",
                "Clear this status line as you?",
                "cedar\nKind: status line, cleared\nSent as: human ash\nKey: old",
            ),
            ask(
                "Post",
                "Post this turn as you?",
                &format!(
                    "panel\nKind: turn\nSent as: human wren\nRound: 1\nText: 5 lines, {} bytes\n\n{body}",
                    body.len()
                ),
            ),
            ask(
                "Open",
                "Open this room as you?",
                "lime\nKind: room\nOpened by: this computer\nText: 1 line, 7 bytes\n\nOrchard",
            ),
            ask(
                "Open",
                "Open this deliberation as you?",
                &format!(
                    "jury\nKind: deliberation\nOpened by: this computer\nDeliberation: list\n\
                     Seats: human wren, human finch\nResults needed: 3\nTime box: 15m\n\
                     Text: 1 line, {} bytes\n\n{title}",
                    title.len()
                ),
            ),
        ]
    );
}

#[test]
fn the_same_write_of_the_persons_is_asked_for_once_at_a_time() {
    let (_fixture, mut server, outside, inside) = held_fixture();
    written(&mut server, convene("panel", &outside)).unwrap();
    show_line(&mut server, "cedar");
    let (confirm, shown, release) = holding();
    let mut server = server.with_confirm(Some(confirm));
    waits(
        &server
            .dispatch(status_set("cedar", "work", "Digging"))
            .unwrap(),
    );
    shown.recv_timeout(Duration::from_secs(5)).unwrap();
    for request in [
        // Another line, another key, another room, and a clear are other writes.
        status_set("cedar", "work", "Resting"),
        status_set("cedar", "rest", "Digging"),
        status_set("birch", "work", "Digging"),
        status_clear("cedar", "old"),
        turn("panel", "wren", TURN),
        turn("panel", "finch", TURN),
        create("lime", &outside),
        convene("jury", &outside),
    ] {
        waits(&server.dispatch(request).unwrap());
    }
    for request in [
        status_set("cedar", "work", "Digging"),
        status_clear("cedar", "old"),
        // A seat has one turn a round, so its next one is no other write.
        turn("panel", "wren", &TURN.replace("oaks", "elms")),
        // One room of a name can be opened, whatever else is asked of it.
        convene("lime", &inside),
        create("jury", &inside),
    ] {
        assert_eq!(
            server.dispatch(request.clone()).unwrap_err(),
            WRITE_WAITS,
            "{request}"
        );
    }
    drop(release);
    assert!(server.settle_confirmations().is_empty());
}

#[test]
fn a_turn_that_waits_holds_no_round_open() {
    let (_fixture, mut server, outside, _) = held_fixture();
    written(&mut server, convene("panel", &outside)).unwrap();
    // The last seat's confirmed turn ends the round, as any turn does.
    confirmed(&mut server, turn("panel", "wren", TURN)).unwrap();
    assert_eq!(deliberation(&mut server, "panel").posted.len(), 1);
    let ended = confirmed(&mut server, turn("panel", "finch", TURN)).unwrap();
    assert_eq!(ended.deliberation.unwrap().round, 1);
    let turns = messages(&server, "panel").len();

    // Round 2 ends without the turn that waits, which then counts in no later round.
    confirmed(&mut server, turn("panel", "wren", TURN)).unwrap();
    waits(&server.dispatch(turn("panel", "finch", TURN)).unwrap());
    server
        .dispatch(serde_json::json!({
            "v":1,"op":"deliberation_step","room":"panel","networks":true,"author":person("wren")
        }))
        .unwrap();
    assert_eq!(refusals(&mut server), ["that round has ended"]);
    assert_eq!(messages(&server, "panel").len(), turns + 1);
    let now = deliberation(&mut server, "panel");
    assert_eq!((now.round, now.posted.len()), (2, 0));
}

#[test]
fn a_deliberations_time_box_counts_from_the_persons_confirmation() {
    let (_fixture, mut server, outside, _) = held_fixture();
    let mut jury = convene("jury", &outside);
    jury["time_box"] = serde_json::json!("15m");
    waits(&server.dispatch(jury).unwrap());
    answered(&server);
    thread::sleep(Duration::from_millis(50));
    let confirmed_at = now().unwrap();
    assert_eq!(server.settle_confirmations().len(), 1);
    let ends = deliberation(&mut server, "jury").time_box_ends.unwrap();
    assert!(ends >= confirmed_at + 900.0, "{ends} {confirmed_at}");
}

#[test]
fn a_confirmed_write_of_the_persons_no_longer_allowed_is_not_made() {
    let (_fixture, mut server, outside, inside) = held_fixture();
    // Another room of the same name is open by the time the person confirms.
    for request in [create("lime", &outside), convene("jury", &outside)] {
        let room = request["room"].as_str().unwrap().to_owned();
        waits(&server.dispatch(request).unwrap());
        cached_room(&mut server, &inside, &room, now().unwrap());
        assert_eq!(refusals(&mut server), ["the room already exists"]);
        assert_eq!(server.store.room(&room).unwrap().unwrap().network, inside);
    }
    // The room is another one of the same name.
    for request in [
        status_set("cedar", "work", "Digging"),
        status_clear("cedar", "old"),
    ] {
        show_line(&mut server, "cedar");
        waits(&server.dispatch(request).unwrap());
        server.store.delete_network_rooms(&outside).unwrap();
        store_room(&mut server, "cedar", &outside);
        show_line(&mut server, "cedar");
        assert_eq!(refusals(&mut server), ["no such room"]);
        assert_eq!(keys(&server, "cedar"), ["old"]);
    }
    // The network is left, or the computer is shared, while the alert is up.
    waits(&server.dispatch(create("plum", &outside)).unwrap());
    waits(&server.dispatch(convene("pear", &inside)).unwrap());
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    assert_eq!(refusals(&mut server), [SHARED_NO_ROOMS, SHARED_NO_ROOMS]);
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(false)
        .unwrap();
    for room in ["plum", "pear"] {
        assert!(server.store.room(room).unwrap().is_none(), "{room}");
    }
}

#[test]
fn a_seat_gone_or_an_expiry_passed_while_the_alert_is_up_refuses_the_write() {
    let (_fixture, mut server, outside, _) = held_fixture();
    let mut open = convene("panel", &outside);
    open["seats"] = serde_json::json!([person("finch"), {"kind":"helper","name":"juniper"}]);
    waits(&server.dispatch(open).unwrap());
    let mut line = status_set("cedar", "work", "Digging");
    line["expires_at"] = (now().unwrap() + 0.5).into();
    waits(&server.dispatch(line).unwrap());
    server
        .dispatch(serde_json::json!({
            "v":1,"op":"register","app":"lantern","app_version":"1.0","members":[]
        }))
        .unwrap();
    thread::sleep(Duration::from_millis(600));
    assert_eq!(
        refusals(&mut server),
        ["not a member", "the expiry is not in the future"]
    );
    assert!(server.store.room("panel").unwrap().is_none());
    assert!(keys(&server, "cedar").is_empty());
}

#[test]
fn a_write_of_the_persons_that_cannot_be_asked_for_is_refused() {
    let (_fixture, mut server, outside, _) = held_fixture();
    written(&mut server, convene("panel", &outside)).unwrap();
    show_line(&mut server, "cedar");
    let mut server = server.with_confirm(None);
    for request in [
        status_set("cedar", "work", "Digging"),
        status_clear("cedar", "old"),
        turn("panel", "wren", TURN),
        create("lime", &outside),
        convene("jury", &outside),
    ] {
        assert_eq!(
            server.dispatch(request.clone()).unwrap_err(),
            NO_CONFIRM,
            "{request}"
        );
    }
    // What can be checked with no change is still checked first, as before.
    let mut untitled = create("lime", &outside);
    untitled["title"] = serde_json::json!("\u{200b}");
    let mut stranger = convene("jury", &outside);
    stranger["seats"][0] = serde_json::json!({"kind":"helper","name":"nobody"});
    for (request, phrase) in [
        (status_set("missing", "work", "Digging"), "no such room"),
        (
            status_set("cedar", "not a key", "Digging"),
            "not a status key",
        ),
        (turn("panel", "ash", TURN), NOT_SEAT),
        (
            turn("panel", "wren", "No block"),
            "the turn holds no valid deliberation block",
        ),
        (create("cedar", &outside), ROOM_EXISTS),
        (convene("cedar", &outside), ROOM_EXISTS),
        (create("no room", &outside), "not a room id"),
        (untitled, "the room needs a title"),
        (stranger, NOT_MEMBER),
        (create("lime", &"12".repeat(32)), "no such network"),
    ] {
        assert_eq!(
            server.dispatch(request.clone()).unwrap_err(),
            phrase,
            "{request}"
        );
    }
}

#[test]
fn clearing_a_line_the_room_does_not_show_asks_only_where_the_key_would_leave() {
    let (_fixture, server, outside, _) = held_fixture();
    let (confirm, asked) = answering(Answer::Cancelled);
    let mut server = server.with_confirm(Some(confirm));
    cached_garden(&mut server, &outside);
    // Kept here, there is nothing to clear and nothing to send.
    let nothing = server.dispatch(status_clear("cedar", "work")).unwrap();
    assert_eq!((nothing.removed, nothing.confirming), (Some(false), None));
    // Kept elsewhere, the clear goes to the room's home with the key in it.
    waits(&server.dispatch(status_clear("garden", "work")).unwrap());
    server.settle_confirmations();
    assert_eq!(asked.lock().unwrap().len(), 1);
}

#[test]
fn nobody_joins_a_room_while_a_write_of_the_persons_into_it_waits() {
    let (_fixture, mut server, network, opener, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    let refused = Err(radio_rooms::ROOM_AWAITS_APPROVAL.to_owned());
    written(&mut server, convene("panel", &network)).unwrap();
    show_line(&mut server, "garden");
    for (room, request) in [
        ("garden", status_set("garden", "work", "Digging")),
        ("garden", status_clear("garden", "old")),
        ("panel", turn("panel", "wren", TURN)),
    ] {
        let (confirm, shown, release) = holding();
        server = server.with_confirm(Some(confirm));
        waits(&server.dispatch(request.clone()).unwrap());
        shown.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            room_invite(&mut server, room, &cedar, true),
            refused,
            "{request}"
        );
        drop(release);
        assert!(server.settle_confirmations().is_empty());
    }
    assert_eq!(
        room_invite(&mut server, "garden", &cedar, true),
        Ok(vec![opener, cedar])
    );
}

#[test]
fn every_write_of_the_persons_takes_one_of_their_own_places() {
    let (_fixture, mut server, outside, inside) = held_fixture();
    written(&mut server, convene("panel", &outside)).unwrap();
    show_line(&mut server, "cedar");
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let ids: Vec<_> = (0..=WAITING_MAX - OWN_WRITES_WAITING_MAX)
        .map(|_| held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap()))
        .collect();
    let (confirm, shown, release) = holding();
    let mut server = server.with_confirm(Some(confirm));
    waits(&server.dispatch(create("on-screen", &outside)).unwrap());
    shown.recv_timeout(Duration::from_secs(5)).unwrap();
    // A room or deliberation that waits is in no room yet, and takes a place all the same.
    for at in 1..OWN_WRITES_WAITING_MAX {
        waits(
            &server
                .dispatch(create(&format!("room-{at}"), &outside))
                .unwrap(),
        );
    }
    waits(&server.dispatch(convene("jury", &inside)).unwrap());
    for request in [
        create("lime", &outside),
        convene("bench", &outside),
        status_set("cedar", "work", "Digging"),
        status_clear("cedar", "old"),
        turn("panel", "wren", TURN),
        serde_json::json!({
            "v":1,"op":"post","room":"cedar","networks":true,"body":"hello","author":person("ash")
        }),
    ] {
        assert_eq!(
            server.dispatch(request.clone()).unwrap_err(),
            TOO_MANY_ASKS,
            "{request}"
        );
    }
    // The places kept for steps on held posts are still free, to the last.
    let (last, kept) = ids.split_last().unwrap();
    for id in kept {
        server.dispatch(approve_request(id)).unwrap();
    }
    assert_eq!(
        server.dispatch(approve_request(last)).unwrap_err(),
        TOO_MANY_ASKS
    );
    drop(release);
    assert!(server.settle_confirmations().is_empty());
}
