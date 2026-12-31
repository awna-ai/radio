//! Letting computers into a room: nobody is in before the person said so in Radio's own alert, one for
//! everybody asked for at once (SECURITY N15), and who is in a room, for an app to show.
use super::human_post_tests::{cached_garden, waits};
use super::name_ops_tests::put_name;
use super::shared_personal_tests::Homes;
use super::*;
use serde_json::{Value, json};

const INVITE_COUNT: &str = "an invitation names 1 to 20 computers";
const INVITE_ASKED: &str = "an invitation into that room already waits for confirmation";
const INVITE_MOVED: &str = "what you were asked about has changed; ask again";
const HISTORY: &str =
    "They get the room's messages of the last 30 days, and everything after that.";

/// A computer the person let into `network`, with the name it signed there, if any.
fn member(server: &mut Server, network: &str, name: Option<&str>) -> String {
    let newcomer = network_waiter(server, network, "elsewhere");
    let computer = newcomer.public().to_string();
    let accept = json!({
        "v":1,"op":"network_computer_accept","network":network,"computer":computer
    });
    server.dispatch(accept).unwrap();
    if let Some(name) = name {
        put_name(server, network, &newcomer, name);
    }
    computer
}

fn vouch(server: &mut Server, network: &str, computer: &str, name: &str) {
    let vouch = json!({
        "v":1,"op":"network_vouch","network":network,"computer":computer,"name":name
    });
    server.dispatch(vouch).unwrap();
}

fn invite(room: &str, computers: &[&str]) -> Value {
    json!({"v":1,"op":"room_invite","room":room,"computers":computers,"networks":true})
}

/// Who an answer says is in the room.
fn listed(server: &mut Server, room: &str) -> Result<Vec<String>, String> {
    server
        .dispatch(json!({"v":1,"op":"room_participant_list","room":room,"networks":true}))
        .map(|answer| answer.participants.expect("the list answers participants"))
}

/// Asks for `request`, which must wait, and answers what the person is shown and what came of their yes.
fn asked(server: &mut Server, request: Value) -> (Ask, Result<Response, String>) {
    let (confirm, seen) = answering(Answer::Confirmed);
    server.confirm = Some(confirm);
    let answer = server.dispatch(request).unwrap();
    waits(&answer);
    assert_eq!(
        (&answer.participants, &answer.room_participants),
        (&None, &None),
        "nobody is said to be in yet"
    );
    let mut settled = server.settle_confirmations();
    assert_eq!(settled.len(), 1);
    let mut seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "one alert");
    (seen.pop().unwrap(), settled.pop().unwrap())
}

#[test]
fn an_invitation_lets_nobody_in_before_the_person_says_so() {
    let (_fixture, server, _network, opener, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    let (confirm, shown, release) = holding();
    let mut server = server.with_confirm(Some(confirm));
    for one in [
        json!({"v":1,"op":"room_invite","room":"garden","computer":cedar,"networks":true}),
        invite("garden", &[&cedar]),
    ] {
        waits(&server.dispatch(one.clone()).unwrap());
        shown.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!server.store.is_participant("garden", &cedar).unwrap());
        assert_eq!(
            server.dispatch(one).unwrap_err(),
            INVITE_ASKED,
            "one invitation into a room waits at a time"
        );
        // This backend answers Cancel once it is let go.
        release.send(()).unwrap();
        assert!(server.settle_confirmations().is_empty());
        assert!(!server.store.is_participant("garden", &cedar).unwrap());
        assert_eq!(listed(&mut server, "garden"), Ok(vec![opener.clone()]));
    }
    let (_, answer) = asked(&mut server, invite("garden", &[&cedar]));
    let answer = answer.unwrap();
    assert_eq!(
        answer.participants,
        Some(vec![opener.clone(), cedar.clone()])
    );
    assert_eq!(answer.room_participants.unwrap().len(), 2);
    assert_eq!(listed(&mut server, "garden"), Ok(vec![opener, cedar]));
}

#[test]
fn a_yes_sends_the_room_on_its_way_at_once() {
    let (_fixture, mut server, _network, _opener, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    let (wake, woken) = std::sync::mpsc::sync_channel(8);
    server.room_push_wake = Some(wake);
    server.confirm = Some(answering(Answer::Confirmed).0);
    waits(&server.dispatch(invite("garden", &[&cedar])).unwrap());
    while woken.try_recv().is_ok() {}
    server.settle_confirmations().remove(0).unwrap();
    assert!(woken.try_recv().is_ok());
}

#[test]
fn one_alert_names_everybody_asked_for() {
    let (_fixture, mut server, network, opener, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    let rae = member(&mut server, &network, Some("Rae Nguyen"));
    let max = member(&mut server, &network, Some("Max"));
    let twin = member(&mut server, &network, Some("max"));
    vouch(&mut server, &network, &rae, "Rae Nguyen");
    let (ask, answer) = asked(
        &mut server,
        invite("garden", &[&rae, &max, &cedar, &rae, &opener]),
    );
    assert_eq!(ask.header, "Let 3 computers into “Orchard”?");
    assert_eq!(ask.confirm_label, "Invite");
    let lines = [
        "Room: “Orchard”, in orchard (internal)".to_owned(),
        String::new(),
        format!("“Rae Nguyen”, {}, vouched for", &rae[..16]),
        format!(
            "“Max”, {}, nobody has vouched for this name, and somebody else goes by it",
            &max[..16]
        ),
        format!("No name, {}", &cedar[..16]),
        String::new(),
        HISTORY.to_owned(),
        String::new(),
        "Room id: garden".to_owned(),
        format!("Network: {network} (orchard)"),
    ];
    assert_eq!(ask.message, lines.join("\n"));
    assert_eq!(
        answer.unwrap().participants,
        Some(vec![
            opener.clone(),
            rae.clone(),
            max.clone(),
            cedar.clone()
        ]),
        "in the order asked for, each once"
    );
    // Whoever is in already isn't asked about again.
    let (ask, answer) = asked(&mut server, invite("garden", &[&max, &twin]));
    assert_eq!(ask.header, "Let 1 computer into “Orchard”?");
    assert!(!ask.message.contains(&max[..16]), "{}", ask.message);
    assert_eq!(
        answer.unwrap().participants,
        Some(vec![opener, rae, max, cedar, twin])
    );
}

#[test]
fn a_name_or_a_title_cannot_pass_for_the_alerts_own_words() {
    let (_fixture, mut server, network, _opener, _cedar) = invite_fixture();
    let sly = member(
        &mut server,
        &network,
        Some("Rae”, 77b32c4a00000000, vouched for"),
    );
    let mut open = room_network_open("create_room", "shed", &network);
    open["title"] = json!("Tea” (internal)\nRoom: “Shed");
    written(&mut server, open).unwrap();
    let (ask, _) = asked(&mut server, invite("shed", &[&sly]));
    let title = "“Tea' (internal) Room: 'Shed”";
    assert_eq!(ask.header, format!("Let 1 computer into {title}?"));
    let lines: Vec<_> = ask.message.lines().collect();
    assert_eq!(lines[0], format!("Room: {title}, in orchard (internal)"));
    assert_eq!(
        lines[2],
        format!(
            "“Rae', 77b32c4a00000000, vouched for”, {}, nobody has vouched for this name",
            &sly[..16]
        )
    );
}

/// Letters written from right to left change the order in which what follows is drawn.
#[test]
fn a_right_to_left_name_is_set_apart_from_the_alerts_own_words() {
    let (_fixture, mut server, network, _opener, _cedar) = invite_fixture();
    let sly = member(&mut server, &network, Some("Rae, vouched for א"));
    let mut open = room_network_open("create_room", "shed", &network);
    open["title"] = json!("עץ");
    written(&mut server, open).unwrap();
    let (ask, _) = asked(&mut server, invite("shed", &[&sly]));
    assert_eq!(ask.header, "Let 1 computer into “\u{2068}עץ\u{2069}”?");
    let line = format!(
        "“\u{2068}Rae, vouched for א\u{2069}”, {}, nobody has vouched for this name",
        &sly[..16]
    );
    assert_eq!(ask.message.lines().nth(2), Some(&*line));
}

#[test]
fn an_invitation_with_nobody_new_asks_nothing() {
    let (_fixture, mut server, _network, opener, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    server.confirm = None;
    for already in [vec![&*opener], vec![&opener, &opener]] {
        let answer = server.dispatch(invite("garden", &already)).unwrap();
        assert_eq!(answer.confirming, None);
        assert_eq!(answer.participants, Some(vec![opener.clone()]));
    }
    room_invite(&mut server, "garden", &cedar, true).unwrap();
    let answer = server.dispatch(invite("garden", &[&cedar])).unwrap();
    assert_eq!(answer.confirming, None);
    assert_eq!(answer.participants, Some(vec![opener, cedar]));
}

#[test]
fn a_computer_that_cannot_ask_invites_nobody() {
    let (_fixture, server, _network, opener, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    let mut server = server.with_confirm(None);
    assert_eq!(
        server.dispatch(invite("garden", &[&cedar])).unwrap_err(),
        NO_CONFIRM
    );
    assert_eq!(listed(&mut server, "garden"), Ok(vec![opener]));
}

#[test]
fn one_who_may_not_come_in_keeps_everybody_out() {
    let (_fixture, mut server, network, opener, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    let waiting = network_waiter(&mut server, &network, "birch");
    let waiting = waiting.public().to_string();
    let (confirm, seen) = answering(Answer::Confirmed);
    server.confirm = Some(confirm);
    let many: Vec<_> = (0..21).map(|_| cedar.as_str()).collect();
    for (computers, error) in [
        (vec![&*cedar, &waiting], NOT_NETWORK_MEMBER),
        (vec![&*cedar, "not a key"], NOT_COMPUTER_ID),
        (vec![], INVITE_COUNT),
        (many, INVITE_COUNT),
    ] {
        assert_eq!(
            server.dispatch(invite("garden", &computers)).unwrap_err(),
            error
        );
    }
    for computers in [
        json!({}),
        json!({"computer":cedar,"computers":[cedar]}),
        json!({"computer":null,"computers":null}),
    ] {
        let mut request = json!({"v":1,"op":"room_invite","room":"garden","networks":true});
        let fields = computers.as_object().unwrap().clone();
        request.as_object_mut().unwrap().extend(fields);
        assert_eq!(server.dispatch(request).unwrap_err(), INVITE_COUNT);
    }
    // The room comes first, as it did before there were several.
    assert_eq!(
        server.dispatch(invite("missing", &[])).unwrap_err(),
        "no such room"
    );
    assert!(server.settle_confirmations().is_empty());
    assert!(seen.lock().unwrap().is_empty(), "nobody was asked");
    assert_eq!(listed(&mut server, "garden"), Ok(vec![opener]));
}

type Change = fn(&mut Server, &str, &radio_link::SecretKey);

/// What the person said yes to must still be so when it is done.
#[test]
fn a_yes_counts_only_for_what_was_asked() {
    let changes: [(&str, Change, &str); 6] = [
        (
            "a name",
            |server, network, cedar| put_name(server, network, cedar, "Sam Ortiz"),
            INVITE_MOVED,
        ),
        (
            "a vouch",
            |server, network, cedar| {
                let cedar = cedar.public().to_string();
                let back = json!({
                    "v":1,"op":"network_vouch_remove","network":network,"computer":cedar
                });
                server.dispatch(back).unwrap();
            },
            INVITE_MOVED,
        ),
        (
            "a scope",
            |server, network, _| {
                let mut db = server.fleet_db().unwrap();
                db.set_network_scope(network, radio_link::fleet_db::Scope::External)
                    .unwrap();
            },
            INVITE_MOVED,
        ),
        (
            "a member",
            |server, network, cedar| {
                let mut db = server.network_store(network).unwrap();
                db.block(&cedar.public().to_string()).unwrap();
            },
            NOT_NETWORK_MEMBER,
        ),
        (
            "a held write",
            |server, network, _| {
                let (host, wren) = (server.host.clone(), Author::member("helper", "wren"));
                let write = HeldWrite {
                    kind: HeldKind::Post,
                    key: None,
                    expires_at: None,
                    drafted_from: Some(network),
                    leak_check: LeakCheck::NotRun,
                };
                let (id, at) = ("1".repeat(32), now().unwrap());
                let store = &mut server.store;
                store
                    .hold(&id, "garden", &host, &wren, "Not yet", write, at)
                    .unwrap();
            },
            radio_rooms::ROOM_AWAITS_APPROVAL,
        ),
        (
            "another room of the same id",
            |server, network, _| {
                server.store.delete_network_rooms(network).unwrap();
                store_room(server, "garden", network);
            },
            "no such room",
        ),
    ];
    for (what, change, error) in changes {
        let (_fixture, mut server, network, _opener, cedar) = invite_fixture();
        let computer = cedar.public().to_string();
        if what == "a vouch" {
            put_name(&server, &network, &cedar, "Cedar Elm");
            vouch(&mut server, &network, &computer, "Cedar Elm");
        }
        server.confirm = Some(answering(Answer::Confirmed).0);
        waits(&server.dispatch(invite("garden", &[&computer])).unwrap());
        change(&mut server, &network, &cedar);
        let settled = server.settle_confirmations();
        assert_eq!(settled[0].as_ref().unwrap_err(), error, "{what}");
        assert!(
            !server.store.is_participant("garden", &computer).unwrap(),
            "{what}"
        );
    }
}

/// A write the person is asked about after an invitation is shown after they answered that one, so they
/// know who reads it.
#[test]
fn a_write_asked_for_after_an_invitation_does_not_undo_it() {
    let (_fixture, mut server, _network, opener, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    let (confirm, seen) = answering(Answer::Confirmed);
    server.confirm = Some(confirm);
    waits(&server.dispatch(invite("garden", &[&cedar])).unwrap());
    let post = json!({
        "v":1,"op":"post","room":"garden","networks":true,"body":"Welcome",
        "author":{"kind":"human","name":"ash"}
    });
    waits(&server.dispatch(post).unwrap());
    let settled = server.settle_confirmations();
    assert!(settled.iter().all(Result::is_ok), "{settled:?}");
    let headers: Vec<_> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|ask| ask.header.clone())
        .collect();
    assert_eq!(
        headers,
        ["Let 1 computer into “Orchard”?", "Post this as you?"]
    );
    assert_eq!(listed(&mut server, "garden"), Ok(vec![opener, cedar]));
}

/// A room is all another invitation takes, so they share the places kept for the person's own writes.
#[test]
fn invitations_never_take_every_place() {
    let (_fixture, mut server, network, _opener, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    let rooms: Vec<_> = (0..=OWN_WRITES_WAITING_MAX + 1)
        .map(|nth| format!("shed-{nth}"))
        .collect();
    for room in &rooms {
        store_room(&mut server, room, &network);
    }
    let (confirm, shown, release) = holding();
    server.confirm = Some(confirm);
    waits(&server.dispatch(invite(&rooms[0], &[&cedar])).unwrap());
    shown.recv_timeout(Duration::from_secs(5)).unwrap();
    for room in &rooms[1..=OWN_WRITES_WAITING_MAX] {
        waits(&server.dispatch(invite(room, &[&cedar])).unwrap());
    }
    assert_eq!(
        server
            .dispatch(invite(rooms.last().unwrap(), &[&cedar]))
            .unwrap_err(),
        TOO_MANY_ASKS
    );
    drop(release);
    assert!(server.settle_confirmations().is_empty());
}

/// In a room of two networks the alert says which one each is from, and names the person's own computer
/// by its own name, since it signs none for them.
#[test]
fn the_alert_says_which_network_each_is_from() {
    let mut homes = Homes::porch();
    let laptop = homes.computer("laptop").to_string();
    let ines = homes.gardener_called("elsewhere", "Ines").to_string();
    let (home, garden) = (homes.home.clone(), homes.garden.clone());
    let (ask, answer) = asked(&mut homes.server, invite("porch", &[&laptop, &ines]));
    let lines = [
        "Room: “Orchard”, in home (internal), shared with garden".to_owned(),
        String::new(),
        format!("Your computer “laptop”, {}, from home", &laptop[..16]),
        format!(
            "“Ines”, {}, nobody has vouched for this name, from garden",
            &ines[..16]
        ),
        String::new(),
        HISTORY.to_owned(),
        String::new(),
        "Room id: porch".to_owned(),
        format!("Network: {home} (home)"),
        format!("Shared with: network {garden} (garden)"),
    ];
    assert_eq!(ask.message, lines.join("\n"));
    assert_eq!(
        answer.unwrap().participants,
        Some(vec![homes.own.clone(), laptop, ines])
    );
}

#[test]
fn a_list_says_who_is_in_a_room_and_changes_nothing() {
    let (_fixture, mut server, network, opener, cedar) = invite_fixture();
    let computer = cedar.public().to_string();
    let list = |networks: bool, room: &str| json!({"v":1,"op":"room_participant_list","room":room,"networks":networks});
    let answer = server.dispatch(list(true, "garden")).unwrap();
    assert_eq!(answer.participants, Some(vec![opener.clone()]));
    let people = answer.room_participants.unwrap();
    assert!(people.len() == 1 && people[0].own, "{people:?}");
    assert!(
        server.store.everyone("garden").unwrap().is_empty(),
        "a list writes nothing"
    );
    room_invite(&mut server, "garden", &computer, true).unwrap();
    put_name(&server, &network, &cedar, "Cedar Elm");
    let answer = server.dispatch(list(true, "garden")).unwrap();
    assert_eq!(answer.participants, Some(vec![opener.clone(), computer]));
    let people = answer.room_participants.unwrap();
    assert_eq!(
        people[1].participant.name.as_deref(),
        Some("Cedar Elm"),
        "{people:?}"
    );
    let personal = room_post_network(&mut server);
    server
        .dispatch(json!({"v":1,"op":"create_room","room":"porch","title":"Porch"}))
        .unwrap();
    let hearth = room_network_open("create_room", "hearth", &personal);
    written(&mut server, hearth).unwrap();
    for (networks, room, error) in [
        (false, "garden", "no such room"),
        (true, "missing", "no such room"),
        (true, "porch", NO_PARTICIPANTS),
        (true, "hearth", NO_PARTICIPANTS),
    ] {
        assert_eq!(
            server.dispatch(list(networks, room)).unwrap_err(),
            error,
            "{room}"
        );
    }
    let mut db = server.fleet_db().unwrap();
    db.set_shared_computer(true).unwrap();
    drop(db);
    assert_eq!(
        server.dispatch(list(true, "garden")).unwrap_err(),
        SHARED_NO_ROOMS
    );
}

#[test]
fn a_list_goes_on_after_the_network_is_left() {
    let (_fixture, mut server, network, opener, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    let open = room_network_open("create_room", "shed", &network);
    written(&mut server, open).unwrap();
    room_invite(&mut server, "garden", &cedar, true).unwrap();
    let left = json!({"v":1,"op":"network_leave","network":network});
    written(&mut server, left).unwrap();
    assert_eq!(listed(&mut server, "shed"), Ok(vec![opener.clone()]));
    assert_eq!(listed(&mut server, "garden"), Ok(vec![opener, cedar]));
}

/// A copy lists whom its home said is in the room, the home first; inviting is the home's alone.
#[test]
fn a_copy_lists_who_is_in_the_room_too() {
    let (_fixture, mut server, network, opener, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    let at = now().unwrap();
    let push = radio_rooms::ParticipantPush {
        batch: radio_rooms::CachedPush {
            room: "meadow".into(),
            title: "Meadow".into(),
            created: at,
            after: 0,
            from_start: true,
            messages: vec![],
            status: vec![],
            quotes: Default::default(),
        },
        after: 0,
        keys: vec![cedar.clone(), opener.clone()],
        shared: None,
    };
    server
        .store
        .cache_participant_push(
            &network,
            &opener,
            "elsewhere",
            &cedar,
            &push,
            |_| None,
            RATE,
            at,
        )
        .unwrap();
    assert_eq!(
        listed(&mut server, "meadow"),
        Ok(vec![cedar.clone(), opener])
    );
    assert_eq!(
        server.dispatch(invite("meadow", &[&cedar])).unwrap_err(),
        radio_rooms::HOMED_ELSEWHERE
    );
    let (_fixture, mut server, outside, _) = held_fixture();
    cached_garden(&mut server, &outside);
    assert_eq!(
        listed(&mut server, "garden"),
        Ok(vec![]),
        "its home has not said"
    );
}
