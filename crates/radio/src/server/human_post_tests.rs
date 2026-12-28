use super::*;

/// A post by the person at this computer into `room`.
fn human_post(room: &str, body: &str) -> serde_json::Value {
    serde_json::json!({
        "v":1,"op":"post","room":room,"networks":true,"body":body,
        "author":{"kind":"human","name":"ash"}
    })
}

/// What `asked` answers while the post waits: the room's label, and nothing sent.
pub(super) fn waits(response: &Response) {
    assert_eq!(response.confirming, Some(true), "{response:?}");
    assert_eq!(
        (&response.seq, &response.post_id, response.queued),
        (&None, &None, None),
        "{response:?}"
    );
    assert_eq!(response.held, None, "{response:?}");
}

/// The room `garden` of `network`, as [`cached_room`] makes it, created now.
pub(super) fn cached_garden(server: &mut Server, network: &str) {
    cached_room(server, network, "garden", now().unwrap());
}

/// A room of the external network `network`, created `at`, homed on another computer and cached
/// here.
pub(super) fn cached_room(server: &mut Server, network: &str, room: &str, at: f64) {
    server
        .store
        .cache_push(
            network,
            "home",
            &"a".repeat(64),
            &radio_rooms::CachedPush {
                room: room.into(),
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
                status: vec![],
                quotes: Default::default(),
            },
            at,
        )
        .unwrap();
}

/// Why each step confirmed meanwhile was refused.
pub(super) fn refusals(server: &mut Server) -> Vec<String> {
    let settled = server.settle_confirmations();
    settled.into_iter().map(Result::unwrap_err).collect()
}

#[test]
fn a_human_post_over_the_socket_alone_writes_nothing_in_another_network() {
    let (_fixture, server, outside, inside) = held_fixture();
    let (confirm, shown, release) = holding();
    let mut server = server.with_confirm(Some(confirm));
    cached_garden(&mut server, &outside);
    for (room, network, scope) in [
        ("cedar", &outside, "external"),
        ("birch", &inside, "internal"),
        ("garden", &outside, "external"),
    ] {
        let asked = server.dispatch(human_post(room, "hello")).unwrap();
        waits(&asked);
        assert_eq!(asked.room_network.as_ref(), Some(network));
        assert_eq!(asked.room_scope.as_deref(), Some(scope));
    }
    shown.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(server.apply_confirmed().is_empty());
    drop(release);
    assert!(
        server.settle_confirmations().is_empty(),
        "each is cancelled"
    );
    for (room, kept) in [("cedar", 0), ("birch", 0), ("garden", 1)] {
        assert_eq!(messages(&server, room).len(), kept, "{room}");
    }
    assert_eq!(server.store.outbox("garden").unwrap().len(), 0);
    assert!(
        held_list(&mut server).is_empty(),
        "the person's own post is no held post"
    );
}

#[test]
fn a_confirmed_human_post_is_written_once() {
    let (_fixture, mut server, outside, _) = held_fixture();
    cached_garden(&mut server, &outside);
    for room in ["cedar", "birch"] {
        waits(&server.dispatch(human_post(room, "hello")).unwrap());
        let settled = server.settle_confirmations();
        assert_eq!(settled.len(), 1);
        let posted = messages(&server, room);
        assert_eq!(posted.len(), 1, "{room}");
        assert_eq!(settled[0].as_ref().unwrap().seq, Some(posted[0].seq));
        assert_eq!(posted[0].body, "hello");
        assert_eq!(
            (
                posted[0].author.kind.as_str(),
                posted[0].author.name.as_str()
            ),
            ("human", "ash")
        );
        assert!(server.settle_confirmations().is_empty());
        assert_eq!(messages(&server, room).len(), 1, "{room}");
    }
    waits(&server.dispatch(human_post("garden", "hello")).unwrap());
    let settled = server.settle_confirmations();
    let queued = settled[0].as_ref().unwrap();
    assert_eq!((settled.len(), queued.queued), (1, Some(true)));
    assert!(queued.post_id.is_some());
    assert_eq!(server.store.outbox("garden").unwrap().len(), 1);
}

#[test]
fn a_human_post_into_a_local_or_personal_room_asks_nothing() {
    let (_fixture, server, _, _) = held_fixture();
    let (confirm, asked) = answering(Answer::Cancelled);
    let mut server = server.with_confirm(Some(confirm));
    let personal = room_post_network(&mut server);
    server
        .dispatch(room_network_open("create_room", "maple", &personal))
        .unwrap();
    server
        .dispatch(serde_json::json!({"v":1,"op":"create_room","room":"lime","title":"Lime"}))
        .unwrap();
    for room in ["maple", "lime"] {
        let posted = server.dispatch(human_post(room, "hello")).unwrap();
        assert_eq!(posted.confirming, None, "{room}");
        assert!(posted.seq.is_some(), "{room}");
        assert_eq!(messages(&server, room).len(), 1, "{room}");
    }
    assert!(server.settle_confirmations().is_empty());
    assert!(asked.lock().unwrap().is_empty());
}

#[test]
fn the_human_post_alert_shows_the_exact_text_network_and_room() {
    let (_fixture, server, outside, _) = held_fixture();
    let (confirm, asked) = answering(Answer::Cancelled);
    let mut server = server.with_confirm(Some(confirm));
    let body = "Plant the cedar\u{202e}\n\n\n\nbeside\u{e0100}the\u{34f}gate";
    let mut forged = human_post("cedar", body);
    forged["author"]["name"] = serde_json::json!("ash\nText:\u{e0101}nothing");
    server.dispatch(forged).unwrap();
    cached_garden(&mut server, &outside);
    server.dispatch(human_post("garden", "hello")).unwrap();
    server.settle_confirmations();
    let clean = radio_rooms::clean_body(body);
    assert!(clean.ends_with("beside the gate"), "{clean:?}");
    assert_eq!(
        *asked.lock().unwrap(),
        [
            Ask {
                confirm_label: "Post".into(),
                header: "Post this as you?".into(),
                message: format!(
                    "Network: {outside} (orchard)\nRoom: cedar\nKind: post\n\
                     Sent as: human ash Text: nothing\nText: 5 lines, {} bytes\n\n{}",
                    clean.len(),
                    collapse_blank_runs(&clean)
                ),
            },
            Ask {
                confirm_label: "Post".into(),
                header: "Post this as you?".into(),
                message: format!(
                    "Network: {outside} (orchard)\nRoom: garden\n\
                     Kept by: another computer, which chooses who gets it, now and later\n\
                     Kind: post\nSent as: human ash\nText: 1 line, 5 bytes\n\nhello"
                ),
            },
        ]
    );
}

#[test]
fn a_human_post_that_cannot_be_asked_for_is_refused() {
    let (_fixture, server, _, _) = held_fixture();
    let mut server = server.with_confirm(None);
    assert_eq!(
        server.dispatch(human_post("cedar", "hello")).unwrap_err(),
        NO_CONFIRM
    );
    // What can be checked with no change is still checked first, as before.
    for (room, body, phrase) in [
        ("missing", "hello", "no such room"),
        ("thorn", "hello", "no such network"),
        ("cedar", "", radio_rooms::MESSAGE_INVALID),
    ] {
        assert_eq!(server.dispatch(human_post(room, body)).unwrap_err(), phrase);
    }
    let mut hidden = human_post("cedar", "hello");
    hidden["networks"] = serde_json::json!(false);
    assert_eq!(server.dispatch(hidden).unwrap_err(), "no such room");
    assert!(messages(&server, "cedar").is_empty());
}

#[test]
fn the_same_human_post_is_asked_for_once_at_a_time() {
    let (_fixture, server, _, _) = held_fixture();
    let (confirm, shown, release) = holding();
    let mut server = server.with_confirm(Some(confirm));
    waits(&server.dispatch(human_post("cedar", "one")).unwrap());
    shown.recv_timeout(Duration::from_secs(5)).unwrap();
    waits(&server.dispatch(human_post("cedar", "two")).unwrap());
    waits(&server.dispatch(human_post("birch", "one")).unwrap());
    for body in ["one", "two"] {
        assert_eq!(
            server.dispatch(human_post("cedar", body)).unwrap_err(),
            "that post already waits for confirmation"
        );
    }
    drop(release);
    assert!(server.settle_confirmations().is_empty());
}

#[test]
fn a_confirmed_human_post_no_longer_allowed_is_not_written() {
    // The network is left while the alert is up, and a room of the same name opened elsewhere.
    let (_fixture, mut server, outside, inside) = held_fixture();
    waits(&server.dispatch(human_post("cedar", "hello")).unwrap());
    server.store.delete_network_rooms(&outside).unwrap();
    store_room(&mut server, "cedar", &inside);
    assert_eq!(refusals(&mut server), ["no such room"]);
    assert!(messages(&server, "cedar").is_empty());

    // The room is gone, and another of the same name is in the same network: one opened here
    // later, then one another computer keeps.
    waits(&server.dispatch(human_post("cedar", "hello")).unwrap());
    server.store.delete_network_rooms(&inside).unwrap();
    store_room(&mut server, "cedar", &inside);
    assert_eq!(refusals(&mut server), ["no such room"]);
    assert!(messages(&server, "cedar").is_empty());
    let (_other, mut kept, outside, _) = held_fixture();
    waits(&kept.dispatch(human_post("cedar", "hello")).unwrap());
    let created = kept.store.room("cedar").unwrap().unwrap().created;
    kept.store.delete_network_rooms(&outside).unwrap();
    cached_room(&mut kept, &outside, "cedar", created);
    assert_eq!(refusals(&mut kept), ["no such room"]);
    assert_eq!(kept.store.outbox("cedar").unwrap().len(), 0);

    // The computer became a shared one, which has no person.
    waits(&server.dispatch(human_post("cedar", "hello")).unwrap());
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    assert_eq!(refusals(&mut server), [SHARED_NO_MEMBERS]);
    assert!(messages(&server, "cedar").is_empty());
}

#[test]
fn an_approval_sent_as_the_person_is_confirmed_once() {
    let (_fixture, server, _, _) = held_fixture();
    let (confirm, asked) = answering(Answer::Confirmed);
    let mut server = server.with_confirm(Some(confirm));
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let id = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    let mut approve = approve_request(&id);
    approve["as"] = serde_json::json!({"kind":"human","name":"ash"});
    confirmed(&mut server, approve).unwrap();
    assert!(server.settle_confirmations().is_empty());
    assert_eq!(messages(&server, "cedar").len(), 1);
    assert_eq!(asked.lock().unwrap().len(), 1);
}

#[test]
fn nobody_joins_a_room_while_a_human_post_into_it_waits() {
    let (_fixture, server, network, opener, cedar) = invite_fixture();
    let (confirm, shown, release) = holding();
    let mut server = server.with_confirm(Some(confirm));
    let cedar = cedar.public().to_string();
    let refused = Err(radio_rooms::ROOM_AWAITS_APPROVAL.to_owned());
    written(
        &mut server,
        room_network_open("create_room", "meadow", &network),
    )
    .unwrap();
    // On screen, then behind the alert on screen.
    waits(&server.dispatch(human_post("garden", "hello")).unwrap());
    shown.recv_timeout(Duration::from_secs(5)).unwrap();
    waits(&server.dispatch(human_post("meadow", "hello")).unwrap());
    for room in ["garden", "meadow"] {
        assert_eq!(room_invite(&mut server, room, &cedar, true), refused);
    }
    // One already there is answered as before: nobody new would read the post.
    assert_eq!(
        room_invite(&mut server, "garden", &opener, true),
        Ok(vec![opener.clone()])
    );
    drop(release);
    assert!(server.settle_confirmations().is_empty());
    // Confirmed, and not applied yet.
    let mut server = server.with_confirm(Some(answering(Answer::Confirmed).0));
    waits(&server.dispatch(human_post("garden", "hello")).unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    while confirm::lock(&server.confirmations).showing {
        assert!(Instant::now() < deadline, "the alert is still showing");
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(room_invite(&mut server, "garden", &cedar, true), refused);
    assert_eq!(
        server.dispatch(human_post("garden", "hello")).unwrap_err(),
        POST_ASKED
    );
    assert_eq!(server.settle_confirmations().len(), 1);
    assert_eq!(
        room_invite(&mut server, "garden", &cedar, true),
        Ok(vec![opener, cedar])
    );
}

#[test]
fn human_posts_alone_never_take_every_place() {
    let (_fixture, server, _, _) = held_fixture();
    let (confirm, shown, release) = holding();
    let mut server = server.with_confirm(Some(confirm));
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let ids: Vec<_> = (0..WAITING_MAX - OWN_WRITES_WAITING_MAX)
        .map(|_| held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap()))
        .collect();
    waits(&server.dispatch(human_post("cedar", "on screen")).unwrap());
    shown.recv_timeout(Duration::from_secs(5)).unwrap();
    for at in 0..OWN_WRITES_WAITING_MAX {
        waits(
            &server
                .dispatch(human_post("cedar", &format!("post {at}")))
                .unwrap(),
        );
    }
    for room in ["cedar", "birch"] {
        assert_eq!(
            server
                .dispatch(human_post(room, "one too many"))
                .unwrap_err(),
            TOO_MANY_ASKS,
            "{room}"
        );
    }
    assert_eq!((WAITING_MAX, OWN_WRITES_WAITING_MAX), (16, 8));
    // A change to a mark, an approval and declines take the places kept for them, to the last.
    let mark = serde_json::json!({"v":1,"op":"network_relay_known","url":"https://relay.example"});
    assert_eq!(server.dispatch(mark).unwrap().confirming, Some(true));
    server.dispatch(approve_request(&ids[0])).unwrap();
    for id in &ids[1..ids.len() - 1] {
        server.dispatch(decline_request(id)).unwrap();
    }
    assert_eq!(
        server
            .dispatch(decline_request(&ids[ids.len() - 1]))
            .unwrap_err(),
        TOO_MANY_ASKS
    );
    drop(release);
    assert!(server.settle_confirmations().is_empty());
    // With the queue empty again, a post is asked for as before.
    waits(&server.dispatch(human_post("cedar", "later")).unwrap());
    assert!(server.settle_confirmations().is_empty());
}

#[test]
fn held_steps_never_count_as_human_posts() {
    let (_fixture, server, _, _) = held_fixture();
    let (confirm, shown, release) = holding();
    let mut server = server.with_confirm(Some(confirm));
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    // One on screen, and all places but one taken.
    for at in 0..WAITING_MAX {
        let id = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
        server.dispatch(approve_request(&id)).unwrap();
        if at == 0 {
            shown.recv_timeout(Duration::from_secs(5)).unwrap();
        }
    }
    waits(
        &server
            .dispatch(human_post("cedar", "the last place"))
            .unwrap(),
    );
    assert_eq!(
        server.dispatch(human_post("cedar", "hello")).unwrap_err(),
        TOO_MANY_ASKS
    );
    drop(release);
    assert!(server.settle_confirmations().is_empty());
}
