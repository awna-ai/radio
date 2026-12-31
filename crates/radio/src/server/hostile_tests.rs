//! A member of a network whose program is not Radio. It has that member's key and that member's own
//! link, and writes on it what no Radio would; each test says what a real one at the other end makes
//! of it. The founder's computer is the one it writes to, in networks the member is not in too.
use super::super::{
    link_ops_tests::{self, entry, founded, linked_over_the_link},
    name_ops_tests,
};
use super::*;
use radio_link::{
    frame::{self, CONTROL_CAP, RECORD_CAP},
    moderation::{self, ModerationBody},
    participant, wire,
    wire::{Answer, Request},
};

/// The answer to one frame; nothing when the other computer reset the stream.
type Said = Option<Answer>;

/// What the member of `fixture` gets for each of `frames`, sent on streams of one new connection.
fn says(fixture: &RecordPushFixture, frames: &[Vec<u8>]) -> Vec<Said> {
    let links = fixture.member.network_links_for_test();
    let node = links.node_for_test(&fixture.network).unwrap();
    let founder = fixture.founder_key.public();
    node.probe(async {
        let peer = loop {
            // The founder's link may still be on its way to the relay.
            if let Ok(peer) = node.link().dial(founder, &[]).await {
                break peer;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        let mut said = Vec::new();
        for bytes in frames {
            let (mut send, mut recv) = peer.connection().open_bi().await.unwrap();
            // Cut short when the other side has seen enough of it.
            let _ = send.write_all(bytes).await;
            let _ = send.finish();
            said.push(frame::read(&mut recv, RECORD_CAP).await.ok());
        }
        peer.connection().close(0u32.into(), &[]);
        said
    })
    .unwrap()
}

/// `bytes` with their length before them, as a frame is sent.
fn framed(bytes: &[u8]) -> Vec<u8> {
    let length = u32::try_from(bytes.len()).unwrap().to_be_bytes();
    [&length, bytes].concat()
}

fn asks(fixture: &RecordPushFixture, requests: &[Request]) -> Vec<Said> {
    let frames: Vec<_> = requests
        .iter()
        .map(|request| framed(&serde_json::to_vec(request).unwrap()))
        .collect();
    says(fixture, &frames)
}

fn ask(fixture: &RecordPushFixture, request: Request) -> Said {
    asks(fixture, &[request]).remove(0)
}

fn refused(reason: &str) -> Said {
    Some(Answer::Refused {
        reason: reason.into(),
    })
}

/// Every row of what the founder's computer keeps of its rooms and of who may write in them.
fn rooms(fixture: &RecordPushFixture) -> Vec<String> {
    let conn = rusqlite::Connection::open(&fixture.founder.rooms_db_path).unwrap();
    let mut rows = Vec::new();
    for table in [
        "rooms",
        "messages",
        "room_status",
        "room_participants",
        "room_secrets",
        "room_quotes",
        "room_stand_ins",
        "deliberations",
        "room_cache",
        "room_acts",
        "held",
        "outbox",
    ] {
        let mut all = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let columns = all.column_count();
        let read = all
            .query_map([], |row| {
                (0..columns)
                    .map(|at| row.get::<_, rusqlite::types::Value>(at))
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap();
        rows.extend(read.map(|row| format!("{table}: {:?}", row.unwrap())));
    }
    rows.sort();
    rows
}

fn millis() -> u64 {
    (now().unwrap() * 1000.0) as u64
}

/// A post by the member's helper into `room`, the `nth` of its test.
fn post(room: &str, nth: u64) -> radio_link::wire::RoomPost {
    radio_link::wire::RoomPost {
        room: room.into(),
        id: format!("{nth:032x}"),
        author_kind: "helper".into(),
        ..member_room_post()
    }
}

fn line(room: &str, nth: u64) -> radio_link::wire::RoomStatusEdit {
    radio_link::wire::RoomStatusEdit {
        room: room.into(),
        id: format!("{nth:032x}"),
        author_kind: "helper".into(),
        author: "wren".into(),
        key: "task".into(),
        line: Some("watering".into()),
        expires: None,
        sent: millis(),
        at: millis(),
    }
}

/// `room` as if the member's computer were its home and had the founder in it.
fn pushed(fixture: &RecordPushFixture, room: &str) -> radio_link::wire::RoomPush {
    let mut push = participant_push(
        &fixture.member_key.public().to_string(),
        &fixture.founder_key.public().to_string(),
    );
    push.room = room.into();
    push.at = millis();
    push
}

/// `room` as the founder's computer has it from `home` over the link of `network`, with `other` in it too
/// and its one message hidden.
fn copied(
    fixture: &mut RecordPushFixture,
    network: &str,
    room: &str,
    [home, other]: [&str; 2],
    shared: Option<radio_rooms::SharedRoom>,
) {
    let own = link_ops_tests::key(&fixture.founder, network);
    let time = now().unwrap();
    let hidden = radio_rooms::Message {
        seq: 1,
        kind: radio_rooms::MessageKind::Post,
        author_host: home.into(),
        author: Author::member("hidden", "Hidden"),
        body: "A moderator hid this message.".into(),
        sent_at: time,
        delivered_at: None,
    };
    let push = radio_rooms::ParticipantPush {
        batch: radio_rooms::CachedPush {
            room: room.into(),
            title: "Orchard".into(),
            created: time,
            after: 0,
            from_start: true,
            messages: vec![hidden],
            status: vec![],
            quotes: Default::default(),
        },
        after: 0,
        keys: [home, &own, other].map(String::from).into(),
        shared,
    };
    let store = &mut fixture.founder.store;
    store
        .cache_participant_push(network, &own, "elm", home, &push, |_| None, RATE, time)
        .unwrap();
}

/// What the home of `room` says of it when nothing but an undone hide is new.
fn undone(room: &str) -> Request {
    Request::SharedModeration {
        moderation: wire::SharedModeration {
            room: room.into(),
            records: vec![],
            undone: vec!["ab".repeat(32)],
        },
    }
}

/// Each frame that names a room, whose home is `home`, and does not hand one over.
fn about(room: &str, home: &str) -> Vec<Request> {
    vec![
        Request::Room {
            post: post(room, 1),
        },
        Request::RoomStatus {
            edit: line(room, 2),
        },
        Request::RoomCheck {
            check: wire::RoomCheck {
                room: room.into(),
                home: home.into(),
                proof: wire::Proof("ab".repeat(32)),
            },
        },
        Request::RoomSecret {
            secret: wire::RoomSecret {
                room: room.into(),
                secret: "cd".repeat(32),
                removed: vec![2],
            },
        },
        Request::Lifted {
            message: wire::LiftedMessage {
                room: room.into(),
                seq: 1,
                author_kind: "helper".into(),
                author: "wren".into(),
                body: "never said".into(),
                quote: None,
            },
        },
        undone(room),
    ]
}

#[test]
fn a_member_reaches_no_room_of_another_network_and_learns_of_none() {
    let mut fixture = shared_room();
    let home = founded(&mut fixture.founder, "home", "personal");
    let vault = founded(&mut fixture.founder, "vault", "internal");
    for (room, network) in [("den", &home), ("safe", &vault)] {
        let opened = room_network_open("create_room", room, network);
        written(&mut fixture.founder, opened).unwrap();
        say(&mut fixture.founder, room, "not for you");
    }
    // Even with a place stored in it, a room is reached over its own network's link only.
    let conn = rusqlite::Connection::open(&fixture.founder.rooms_db_path).unwrap();
    let place = "INSERT INTO room_participants (room, key, position) VALUES ('safe', ?1, ?2)";
    let own = fixture.founder.network_store_and_key(&vault).unwrap().1;
    let member = fixture.member_key.public().to_string();
    for (at, key) in [&own.public().to_string(), &member].iter().enumerate() {
        conn.execute(place, (key, at as i64)).unwrap();
    }
    let desk = serde_json::json!({"v":1,"op":"create_room","room":"desk","title":"Desk"});
    fixture.founder.dispatch(desk).unwrap();
    say(&mut fixture.founder, "desk", "nor this");
    // Two that are homed elsewhere: at the member's own key, and at another with the member in it.
    let network = fixture.network.clone();
    let stranger = radio_link::SecretKey::generate().public().to_string();
    let copies = |fixture: &mut RecordPushFixture, network: &str, rooms: [&str; 2]| {
        copied(fixture, network, rooms[0], [&member, &stranger], None);
        copied(fixture, network, rooms[1], [&stranger, &member], None);
        let secret = "ef".repeat(32);
        let store = &mut fixture.founder.store;
        store
            .keep_secret(network, &stranger, rooms[1], &secret)
            .unwrap();
    };
    copies(&mut fixture, &vault, ["cellar", "loft"]);
    let before = rooms(&fixture);

    // A room there is gives nothing away that one there is not would not.
    let founder = fixture.founder_key.public().to_string();
    let nowhere = asks(&fixture, &about("nowhere", &founder));
    // What is undone is refused in each room here for a second reason: none is held as a linked network's.
    // The test with a third network tries it where only the network is wrong.
    let mut expected = vec![refused(wire::NO_ROOM); 6];
    // Taken with nothing done: where the room is held, that is what it says too.
    expected[4] = Some(Answer::Ok);
    assert_eq!(nowhere, expected);
    for (room, home) in [
        ("den", &founder),
        ("safe", &founder),
        ("desk", &founder),
        ("cellar", &member),
        ("loft", &stranger),
    ] {
        assert_eq!(asks(&fixture, &about(room, home)), nowhere, "{room}");
        let push = pushed(&fixture, room);
        let said = ask(&fixture, Request::RoomPush { push });
        assert_eq!(said, refused(wire::BAD_POST), "{room}");
    }
    // Nor does it take over a room of its own network that has its home here.
    let push = pushed(&fixture, "garden");
    let said = ask(&fixture, Request::RoomPush { push });
    assert_eq!(said, refused(wire::BAD_POST));
    assert_eq!(rooms(&fixture), before);

    let said = ask(
        &fixture,
        Request::Room {
            post: post("garden", 3),
        },
    );
    assert_eq!(said, Some(Answer::Posted { seq: 2 }), "its own room");
    // The same frames are taken for two of its own network that are homed as those were.
    copies(&mut fixture, &network, ["shed", "barn"]);
    let said = asks(&fixture, &about("shed", &member));
    assert_eq!(said[3..5], [Some(Answer::Ok), Some(Answer::Ok)]);
    let lifted = fixture.founder.store.since("shed", 0, 10).unwrap();
    assert_eq!(lifted[0].body, "never said");
    let secret = fixture.founder.store.held_secret(&network, "shed");
    assert_eq!(secret, Ok(Some("cd".repeat(32))));
    let said = asks(&fixture, &about("barn", &stranger));
    assert!(
        matches!(said[2], Some(Answer::RoomCheck { .. })),
        "{said:?}"
    );

    // A whole room under an id that is free is taken, and is there to be seen.
    let push = pushed(&fixture, "nowhere");
    let said = ask(&fixture, Request::RoomPush { push });
    assert!(matches!(said, Some(Answer::Cached { .. })), "{said:?}");
    let shown = |row: &String| row.starts_with("rooms:") && row.contains("nowhere");
    assert!(rooms(&fixture).iter().any(shown));
}

#[test]
fn a_forged_hide_hides_nothing() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let hide = serde_json::json!({"kind":"hide","room":"garden","seq":1});
    act(&mut fixture.founder, &network, hide.clone()).unwrap();
    undo(&mut fixture.founder, &network, hide).unwrap();
    let signed = kept(&fixture.founder, &network);
    let [hidden, lifted] = &signed[..] else {
        panic!("a hide and its undo")
    };
    let (founder, member) = (&fixture.founder_key, &fixture.member_key);
    let body = |signer: &radio_link::SecretKey, act: Act| ModerationBody {
        network: network.clone(),
        signer: signer.public().to_string(),
        nonce: "ab".repeat(16),
        act,
    };
    let real = hidden.body.act.clone();
    let Act::Hide { room, .. } = &real else {
        panic!("a hide")
    };
    let mute = Act::Mute {
        room: room.clone(),
        subject: founder.public().to_string(),
        after: 0,
    };
    let remove = Act::Remove {
        subject: founder.public().to_string(),
    };
    let mut forged = vec![
        // Not a moderator, under its own name and under the founder's.
        moderation::sign(body(member, real.clone()), member),
        moderation::sign(body(founder, real.clone()), member),
        moderation::sign(body(member, mute), member),
        moderation::sign(body(member, remove), member),
        // The founder's own signature, under something else.
        ModerationRecord {
            body: body(founder, real.clone()),
            signature: hidden.signature.clone(),
        },
    ];
    // Signed by a founder, of another network.
    let mut elsewhere = body(founder, real);
    elsewhere.network = "ab".repeat(32);
    forged.push(moderation::sign(elsewhere, founder));

    for record in &forged {
        let record = record.clone();
        let said = ask(&fixture, Request::Moderation { record });
        assert_eq!(said, refused(wire::NOT_KEPT));
    }
    // As if it were the room's home, telling whoever is in it what counts there.
    let moderation = wire::SharedModeration {
        room: "garden".into(),
        records: forged,
        undone: vec![lifted.id()],
    };
    let said = ask(&fixture, Request::SharedModeration { moderation });
    assert_eq!(said, refused(wire::NO_ROOM));
    // The real one again does not bring back what was undone.
    let record = hidden.clone();
    let said = ask(&fixture, Request::Moderation { record });
    assert_eq!(said, Some(Answer::Ok));
    assert_eq!(kept(&fixture.founder, &network), signed);
    assert_eq!(read_numbers(&mut fixture.founder, "garden"), Ok(vec![1]));
    assert_eq!(mutes(&mut fixture.founder, "garden"), Ok(vec![]));
}

/// How many of a member's frames the founder's computer took, `flood` of them over three connections,
/// and the most the rate allows in the minutes that took.
fn taken(fixture: &RecordPushFixture, flood: Vec<Request>) -> (usize, usize) {
    let minute = || millis() / 60_000;
    let began = minute();
    let said: Vec<_> = flood
        .chunks(flood.len().div_ceil(3))
        .flat_map(|some| asks(fixture, some))
        .collect();
    let (taken, rest): (Vec<_>, Vec<_>) = said
        .into_iter()
        .partition(|said| matches!(said, Some(Answer::Posted { .. })));
    assert!(
        rest.iter().all(|said| *said == refused(wire::ROOM_STORE)),
        "{rest:?}"
    );
    let minutes = usize::try_from(minute() - began).unwrap() + 1;
    (taken.len(), minutes * RATE.minute as usize)
}

#[test]
fn a_flood_stops_at_the_rate_on_however_many_connections() {
    let fixture = shared_room();
    let posts = (1..=45).map(|nth| Request::Room {
        post: post("garden", nth),
    });
    let lines = (101..=145).map(|nth| {
        let mut edit = line("garden", nth);
        edit.line = Some(format!("watering {nth}"));
        Request::RoomStatus { edit }
    });
    let mut kept = 1;
    for flood in [posts.collect::<Vec<_>>(), lines.collect()] {
        let (taken, most) = taken(&fixture, flood);
        assert!((20..=most).contains(&taken), "{taken}");
        kept += taken;
        let messages = fixture.founder.store.since("garden", 0, 500).unwrap();
        assert_eq!(messages.len(), kept);
    }
}

#[test]
fn a_name_that_is_not_its_own_is_not_taken() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let (founder, member) = (fixture.founder_key.clone(), fixture.member_key.clone());
    let own = founder.public().to_string();
    let named = |key: &radio_link::SecretKey, network: &str, name: &str| participant::NameBody {
        network: network.into(),
        key: key.public().to_string(),
        version: 9_000_000_000_000,
        name: name.into(),
    };
    let vouched = |signer: &radio_link::SecretKey| participant::VouchBody {
        network: network.clone(),
        signer: signer.public().to_string(),
        subject: member.public().to_string(),
        version: 9_000_000_000_000,
        name: Some("Wren".into()),
    };
    let name = |record| Request::Participant {
        record: participant::Record::Name(record),
    };
    let vouch = |record| Request::Participant {
        record: participant::Record::Vouch(record),
    };
    let ask_name =
        serde_json::json!({"v":1,"op":"network_name_set","network":network,"name":"wren"});
    fixture.founder.dispatch(ask_name).unwrap();

    let elsewhere = "ab".repeat(32);
    let mut other = vouched(&member);
    other.subject = own.clone();
    let said = asks(
        &fixture,
        &[
            name(participant::sign_name(
                named(&founder, &network, "maple"),
                &member,
            )),
            name(participant::sign_name(
                named(&member, &elsewhere, "maple"),
                &member,
            )),
            vouch(participant::sign_vouch(vouched(&founder), &member)),
            vouch(participant::sign_vouch(vouched(&member), &member)),
            vouch(participant::sign_vouch(other, &member)),
        ],
    );
    assert!(
        said.iter().all(|said| *said == refused(wire::NOT_KEPT)),
        "{said:?}"
    );
    // Its own may read like the founder's; then both are shown for what they are.
    let same = name(participant::sign_name(
        named(&member, &network, "Wren"),
        &member,
    ));
    assert_eq!(ask(&fixture, same), Some(Answer::Ok));
    let listed = name_ops_tests::list(&mut fixture.founder, &network);
    assert_eq!(listed.len(), 2);
    for one in listed {
        let shown = one.participant;
        assert!(shown.duplicate_name && shown.vouched_by.is_none());
        let expected = if one.computer == own { "wren" } else { "Wren" };
        assert_eq!(shown.name.as_deref(), Some(expected));
    }

    // Whatever it calls itself, a message is from the key that sent it, and never from the person here.
    let hello = wire::Hello {
        protocol: wire::Protocol { major: 1, minor: 0 },
        fleet: network.clone(),
        sha: "ab".repeat(32),
        arch: "aarch64".into(),
        name: wire::short_name(&own),
    };
    assert!(matches!(
        ask(&fixture, Request::Hello { hello }),
        Some(Answer::Hello { .. })
    ));
    let said = ask(
        &fixture,
        Request::Room {
            post: post("garden", 1),
        },
    );
    assert_eq!(said, Some(Answer::Posted { seq: 2 }));
    for (nth, kind) in [(2, "human"), (3, "hidden")] {
        let mut post = post("garden", nth);
        post.author_kind = kind.into();
        let said = ask(&fixture, Request::Room { post });
        assert_eq!(said, refused(wire::BAD_POST), "{kind}");
    }
    let messages = fixture.founder.store.since("garden", 0, 500).unwrap();
    assert_eq!(messages.len(), 2);
    let sender = member.public().to_string();
    assert_eq!(messages[1].author_host, wire::short_name(&sender));
}

/// No frame asks for a seat yet, so a request for one is a frame Radio does not know.
#[test]
fn nothing_a_member_sends_takes_a_seat_in_a_network_it_is_not_in() {
    let mut fixture = shared_room();
    let home = founded(&mut fixture.founder, "home", "personal");
    let convened = room_network_open("deliberation_convene", "panel", &home);
    written(&mut fixture.founder, convened).unwrap();
    let before = rooms(&fixture);
    let turn = Request::Room {
        post: post("panel", 1),
    };
    assert_eq!(ask(&fixture, turn), refused(wire::NO_ROOM));
    let made_up = [
        serde_json::json!({"type":"seat_request","room":"panel","network":home,"name":"wren"}),
        serde_json::json!({"type":"deliberation_turn","room":"panel","body":"I agree"}),
        serde_json::json!({"v":1,"op":"deliberation_step","room":"panel"}),
    ]
    .map(|frame| framed(&serde_json::to_vec(&frame).unwrap()));
    assert_eq!(says(&fixture, &made_up), [None, None, None]);
    assert_eq!(rooms(&fixture), before);
}

#[test]
fn a_quote_with_a_forged_label_is_not_posted() {
    let fixture = shared_room();
    let label = |at: &str, value: serde_json::Value| {
        let mut quote = serde_json::json!({
            "network":"ab".repeat(32),"network_name":"orchard","scope":"external","room":"cedar",
            "title":"Orchard","left_out":0,"assistants_may_read":true,"messages":[
                {"seq":1,"author_host":"elm","author":{"kind":"helper","name":"wren"},
                 "sent_at":1.5,"body":"Sorrel comes back"}
            ]
        });
        *quote.pointer_mut(at).unwrap() = value;
        quote
    };
    let quoted = |nth, kind: &str, quote: serde_json::Value| {
        let mut post = post("garden", nth);
        post.author_kind = kind.into();
        post.quote = Some(quote.to_string());
        Request::Room { post }
    };
    let before = rooms(&fixture);
    let forged = [
        // As if it came from one of the person's own networks.
        ("/scope", "personal".into()),
        ("/scope", "internal".into()),
        ("/scope", "external, vouched for".into()),
        ("/network", "this computer".into()),
        ("/network_name", "orchard), internal (".into()),
        ("/room", "cedar\nSent as: the person".into()),
        // As if the person here had said it.
        ("/messages/0/author/kind", "human".into()),
    ];
    for (nth, (at, value)) in (1..).zip(forged) {
        let said = ask(&fixture, quoted(nth, "person", label(at, value)));
        assert_eq!(said, refused(wire::BAD_POST), "{at}");
    }
    let true_label = label("/room", "cedar".into());
    let by_a_helper = quoted(20, "helper", true_label.clone());
    assert_eq!(ask(&fixture, by_a_helper), refused(wire::BAD_POST));
    assert_eq!(rooms(&fixture), before);

    let said = ask(&fixture, quoted(21, "person", true_label));
    assert_eq!(said, Some(Answer::Posted { seq: 2 }));
}

/// What the founder's computer holds of links: who the fixture's network links with, whose asks wait,
/// and its rooms.
fn links(fixture: &RecordPushFixture) -> (Vec<String>, usize, Vec<String>) {
    let store = fixture.founder.network_store(&fixture.network).unwrap();
    let linked = store.linked_networks().unwrap();
    let asks = store.link_asks().unwrap().len();
    let linked = linked.iter().map(|other| format!("{other:?}")).collect();
    (linked, asks, rooms(fixture))
}

#[test]
fn a_link_with_one_network_lets_nothing_of_a_third_through() {
    use radio_link::{
        fleet_db::FleetDb, link_ask::LinkedCopy, member_card::sign_card, participant::Record,
    };
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let orchard = linked_over_the_link(&mut fixture);
    // A third network: its founder named the fixture's, whose founder never named it.
    let folder = Fixture::new();
    let third = radio_link::SecretKey::generate();
    let id = radio_link::fleet::new_network_id().unwrap();
    let mut db = FleetDb::open(&folder.0.join("fleet.db")).unwrap();
    db.found_network(&third, &id, "library", &folder.0.join("recovery.key"))
        .unwrap();
    let store = fixture.founder.network_store(&fixture.network).unwrap();
    let to = store.fleet().unwrap().unwrap();
    let (member, time) = (fixture.member_key.clone(), now().unwrap());
    // Asked for by another member, so it is not this one's to hand over; and one for another network.
    let founder = fixture.founder_key.public();
    let stolen = db.ask_to_link(&third, &founder, &to).unwrap();
    let (theirs, theirs_key) = fixture.member.network_store_and_key(&orchard).unwrap();
    let orchards = theirs.fleet().unwrap().unwrap();
    let elsewhere = db.ask_to_link(&third, &member.public(), &orchards).unwrap();
    let own_ask = db.ask_to_link(&third, &member.public(), &to).unwrap();
    let record = db.link_network(&third, &to).unwrap();
    assert_eq!(record.body.links, [to.body.link_entry()]);
    let other = record.body.link_entry();
    let member_id = member.public().to_string();
    let card = sign_card(other.clone(), member_id.clone(), time, &third);
    let named = |network: &str| {
        let body = participant::NameBody {
            network: network.into(),
            key: member_id.clone(),
            version: 1,
            name: "Wren".into(),
        };
        let records = vec![Record::Name(participant::sign_name(body, &member))];
        Request::LinkedNames { records }
    };
    // A room of the fixture's network that its founder's computer has through the other one's link.
    let shared = radio_rooms::SharedRoom {
        network: fixture.network.clone(),
        theirs: true,
        ended: vec![],
    };
    let stranger = third.public().to_string();
    let homed = [&*member_id, &*stranger];
    copied(&mut fixture, &orchard, "well", homed, Some(shared));
    let before = links(&fixture);
    let said = asks(
        &fixture,
        &[
            Request::LinkAsk {
                ask: Box::new(stolen),
            },
            Request::LinkAsk {
                ask: Box::new(elsewhere),
            },
            Request::LinkedCopy {
                copy: Box::new(LinkedCopy {
                    record,
                    ended: None,
                }),
            },
            Request::MemberCards { cards: vec![card] },
            named(&id),
        ],
    );
    assert!(
        said.iter().all(|said| *said == refused(wire::NOT_KEPT)),
        "{said:?}"
    );
    // What it asks about is not even said to be unknown.
    let unknown = Request::Linked {
        entry: other,
        place: None,
    };
    let said = ask(&fixture, unknown);
    assert_eq!(said, Some(Answer::Ok));
    // A room of the third one, and one of this network that is said to be shared with it.
    for theirs in [true, false] {
        let mut push = pushed(&fixture, "porch");
        push.shared = Some(wire::PushedShare {
            network: id.clone(),
            theirs,
            ended: vec![],
        });
        let said = ask(&fixture, Request::RoomPush { push });
        assert_eq!(said, refused(wire::BAD_POST), "{theirs}");
    }
    // What is hidden in that one is said over the link it came by, and no other.
    assert_eq!(ask(&fixture, undone("well")), refused(wire::NO_ROOM));
    assert_eq!(links(&fixture), before);

    // An ask of the member's own is taken, whichever network it is from.
    let ask_to_link = Request::LinkAsk {
        ask: Box::new(own_ask),
    };
    assert_eq!(ask(&fixture, ask_to_link), Some(Answer::Ok));
    assert_eq!(links(&fixture).1, before.1 + 1);
    // The network it does link with is shown here as before, and so are its members, their names and
    // a room of its.
    let entry = entry(&fixture.member, &orchard);
    let theirs = fixture.member.network_store(&fixture.network).unwrap();
    let copy = Box::new(theirs.linked_copy(&entry).unwrap().unwrap());
    let card = sign_card(entry.clone(), member_id.clone(), time, &theirs_key);
    let mut push = pushed(&fixture, "porch");
    push.shared = Some(wire::PushedShare {
        network: orchard.clone(),
        theirs: true,
        ended: vec![],
    });
    let said = asks(
        &fixture,
        &[
            Request::LinkedCopy { copy },
            Request::MemberCards { cards: vec![card] },
            named(&orchard),
            Request::RoomPush { push },
            undone("porch"),
        ],
    );
    let [copy, card, name, push, undone] = &said[..] else {
        panic!("an answer to each")
    };
    for said in [copy, card, name, undone] {
        assert_eq!(*said, Some(Answer::Ok));
    }
    assert!(matches!(push, Some(Answer::Cached { .. })), "{push:?}");
    let shown = store
        .linked_participants(&entry, std::slice::from_ref(&member_id), time)
        .unwrap();
    assert_eq!(shown[0].name.as_deref(), Some("Wren"));
}

#[test]
fn a_shared_computer_asked_to_bridge_two_networks_does_not() {
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let orchard = linked_over_the_link(&mut fixture);
    let member = fixture.member_key.public().to_string();
    let bridge = |fixture: &RecordPushFixture, room: &str| {
        let mut push = pushed(fixture, room);
        push.shared = Some(wire::PushedShare {
            network: orchard.clone(),
            theirs: false,
            ended: vec![],
        });
        let said = asks(
            fixture,
            &[
                Request::RoomPush { push },
                Request::MemberCardsFor {
                    keys: vec![member.clone()],
                },
            ],
        );
        <[Said; 2]>::try_from(said).unwrap()
    };
    // Both are done by a computer that is the person's own.
    let [push, cards] = bridge(&fixture, "porch");
    assert!(matches!(push, Some(Answer::Cached { .. })), "{push:?}");
    assert!(
        matches!(cards, Some(Answer::MemberCards { .. })),
        "{cards:?}"
    );

    let mut index = fixture.founder.fleet_db().unwrap();
    index.set_shared_computer(true).unwrap();
    drop(index);
    let before = rooms(&fixture);
    let [push, cards] = bridge(&fixture, "attic");
    assert_eq!(push, refused(wire::BAD_POST));
    assert_eq!(cards, refused(wire::NOT_KEPT));
    assert_eq!(rooms(&fixture), before);
}

#[test]
fn no_app_op_is_run_for_a_member_while_the_network_does_not_work_together() {
    use radio_link::{
        computer_record::{self, ComputerBody},
        work_together::{self, WorkTogetherBody, members_hash},
    };
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let network = fixture.network.clone();
    let (founder, member) = (fixture.founder_key.clone(), fixture.member_key.clone());
    let to = founder.public().to_string();
    let message = |nth: u64| Request::App {
        to: to.clone(),
        app: "notes".into(),
        body: "open the door".into(),
        id: format!("{nth:032x}"),
        sent: millis(),
    };
    let together = refused(wire::NOT_TOGETHER);
    let ops = |fixture: &RecordPushFixture| {
        let mut body = ComputerBody {
            fleet: network.clone(),
            key: member.public().to_string(),
            version: millis(),
            name: wire::short_name(&member.public().to_string()),
            roles: vec![],
            addrs: vec![],
            apps: Default::default(),
        };
        body.apps.insert("notes".into(), "{}".into());
        let record = computer_record::sign(body, &member);
        let file = Request::File {
            to: to.clone(),
            app: "notes".into(),
            name: "letter".into(),
            size: 5,
        };
        asks(fixture, &[message(1), file, Request::Computer { record }])
    };
    let closed = [together.clone(), together.clone(), None];
    assert_eq!(ops(&fixture), closed);

    // It says so for itself, which it may, and for the founder, which it may not.
    let members = members_hash(&[to.clone(), member.public().to_string()]);
    let agreed = |key: &radio_link::SecretKey| WorkTogetherBody {
        network: network.clone(),
        key: key.public().to_string(),
        version: 9_000_000_000_000,
        on: true,
        members: members.clone(),
    };
    for body in [agreed(&member), agreed(&founder)] {
        let record = work_together::sign(body, &member);
        ask(&fixture, Request::WorkTogether { record });
    }
    assert_eq!(ops(&fixture), closed);

    // The founder's own word opens it: then it is only that nobody here takes this app's messages.
    let on =
        serde_json::json!({"v":1,"op":"network_work_together_set","network":network,"on":true});
    written(&mut fixture.founder, on).unwrap();
    fixture.wait_for(|| ask(&fixture, message(millis())) == refused(wire::NO_HANDLER));
    // And the same section is taken.
    assert_eq!(ops(&fixture)[2], Some(Answer::Ok));
}

#[test]
fn a_malformed_or_repeated_frame_changes_nothing_and_the_link_goes_on() {
    let fixture = shared_room();
    let own = Request::Room {
        post: post("garden", 1),
    };
    assert_eq!(ask(&fixture, own), Some(Answer::Posted { seq: 2 }));
    let before = rooms(&fixture);
    let sound = serde_json::to_vec(&Request::Room {
        post: post("garden", 2),
    })
    .unwrap();
    let extra = |value: serde_json::Value| {
        let mut frame: serde_json::Value = serde_json::from_slice(&sound).unwrap();
        frame["post"]["network"] = value;
        framed(&serde_json::to_vec(&frame).unwrap())
    };
    let mut cut = framed(&sound);
    cut.truncate(cut.len() - 1);
    let past_the_cap = u32::try_from(CONTROL_CAP + 1).unwrap();
    let mut long = sound.clone();
    long.resize(CONTROL_CAP + 1, b' ');
    let malformed = [
        vec![],
        0u32.to_be_bytes().to_vec(),
        u32::MAX.to_be_bytes().to_vec(),
        // A sound request but for its length.
        [&past_the_cap.to_be_bytes()[..], &long].concat(),
        framed(b"not json"),
        cut,
        // Two frames on one stream, and a field that would name another network.
        [framed(&sound), framed(&sound)].concat(),
        extra("ab".repeat(32).into()),
    ];
    let said = says(&fixture, &malformed);
    assert_eq!(said, vec![None; malformed.len()]);
    assert_eq!(rooms(&fixture), before);
    // As long as one may be, it is taken.
    long.truncate(CONTROL_CAP);
    let said = says(&fixture, &[framed(&long)]);
    assert_eq!(said, [Some(Answer::Posted { seq: 3 })]);
    let before = rooms(&fixture);

    // The same post again is the one there is; other words under its id are not kept.
    let again = Request::Room {
        post: post("garden", 1),
    };
    let mut other = post("garden", 1);
    other.body = "something else".into();
    let mut late = post("garden", 3);
    late.sent -= 25 * 60 * 60 * 1000;
    let mut early = post("garden", 4);
    early.at += 10 * 60 * 1000;
    let said = asks(
        &fixture,
        &[
            again,
            Request::Room { post: other },
            Request::Room { post: late },
            Request::Room { post: early },
        ],
    );
    assert_eq!(
        said,
        [
            Some(Answer::Posted { seq: 2 }),
            Some(Answer::Posted { seq: 2 }),
            refused(wire::TOO_OLD),
            refused(wire::CLOCK),
        ]
    );
    assert_eq!(rooms(&fixture), before);
    // Another network's name on its hello ends that connection, and no other.
    let hello = wire::Hello {
        protocol: wire::Protocol { major: 1, minor: 0 },
        fleet: "ab".repeat(32),
        sha: "ab".repeat(32),
        arch: "aarch64".into(),
        name: "juniper".into(),
    };
    assert_eq!(ask(&fixture, Request::Hello { hello }), None);
    let more = Request::Room {
        post: post("garden", 5),
    };
    assert_eq!(ask(&fixture, more), Some(Answer::Posted { seq: 4 }));
}

/// Its own Radio would stop when it hears it was taken out, so this one has a link of its own making.
#[test]
fn a_member_that_was_taken_out_and_goes_on_reaches_nobody() {
    use radio_link::{
        EndpointId,
        admit::{Admission, Limits, Standing},
        endpoint::NetworkRelays,
        handler::NoHandlers,
        link::{Link, Local, Together},
    };
    struct Goes(String);
    impl Admission for Goes {
        fn standing(&self, _: &EndpointId) -> Standing {
            Standing::Accepted
        }
        fn join_open(&self) -> bool {
            false
        }
        fn fleet(&self) -> Option<String> {
            Some(self.0.clone())
        }
    }
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    fixture
        .member
        .network_links_for_test()
        .stop_one(&network, &fixture.member.log);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let founder = fixture.founder_key.public();
    let link = runtime
        .block_on(Link::bind_network(
            fixture.member_key.clone(),
            NetworkRelays::new(&fixture.transports, &[]).unwrap(),
            None,
            Arc::new(Goes(network.clone())),
            Limits::default(),
            Local {
                rooms: None,
                room_cache: None,
                rooms_only: false,
                shared: Arc::default(),
                deliveries: None,
                name: "orchard".into(),
                sha: "ab".repeat(32),
                clients: None,
            },
            Arc::new(NoHandlers),
            Arc::new(Together::new(network.clone(), true)),
        ))
        .unwrap();
    let reached = async {
        loop {
            if let Ok(peer) = link.dial(founder, &[]).await {
                break peer;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let peer = runtime
        .block_on(async { tokio::time::timeout(Duration::from_secs(20), reached).await })
        .expect("a connection");
    let posted = runtime.block_on(peer.send_room_post(&post("garden", 1)));
    assert_eq!(posted, Ok(2));

    let member = fixture.member_key.public().to_string();
    let remove = serde_json::json!({"kind":"remove","computer":member});
    act(&mut fixture.founder, &network, remove).unwrap();
    let before = rooms(&fixture);
    runtime.block_on(async {
        // The connection it had, and any new one.
        assert!(peer.send_room_post(&post("garden", 2)).await.is_err());
        for nth in 3..6 {
            if let Ok(peer) = link.dial(founder, &[]).await {
                assert!(peer.send_room_post(&post("garden", nth)).await.is_err());
            }
        }
        link.close().await;
    });
    assert_eq!(rooms(&fixture), before);
}

#[test]
fn a_pushed_room_of_only_old_messages_stays_to_be_seen() {
    const MONTH: u64 = 30 * 86_400_000;
    let mut fixture = shared_room();
    let desk = serde_json::json!({"v":1,"op":"create_room","room":"desk","title":"Desk"});
    fixture.founder.dispatch(desk).unwrap();
    let old = |room: &str, age: u64| {
        let mut push = pushed(&fixture, room);
        push.messages[0].sent_at -= age;
        push
    };
    // Its messages come after it, to a room that has nothing yet.
    let mut opened = old("porch", 0);
    opened.messages.clear();
    let mut filled = old("porch", MONTH + 60_000);
    filled.participants = Some(wire::PushedParticipants {
        after: 2,
        keys: vec![],
    });
    let pushes = [
        old("desk", MONTH + 60_000),
        old("attic", MONTH + 60_000),
        // Young enough to be kept, and past it by the next prune.
        old("cellar", MONTH - 60_000),
        opened,
        filled,
    ];
    let frames = pushes.map(|push| Request::RoomPush { push });
    let mut said = asks(&fixture, &frames);
    assert_eq!(said.remove(0), refused(wire::BAD_POST), "an id held here");
    let cached = |said: &Said| matches!(said, Some(Answer::Cached { .. }));
    assert!(said.iter().all(cached), "ids that are free: {said:?}");

    // Whoever asked that way is seen to have, for as long as with a new message.
    let day = 86_400.0;
    for (later, seen) in [(0.1, true), (29.0, true), (31.0, false)] {
        let at = now().unwrap() + later * day;
        fixture.founder.store.prune_cache(at).unwrap();
        let list = serde_json::json!({"v":1,"op":"list_rooms","networks":true});
        let list = fixture.founder.dispatch(list).unwrap().rooms.unwrap();
        let listed = |id: &str| list.iter().any(|row| row.id == id);
        for room in ["attic", "cellar", "porch"] {
            assert_eq!(listed(room), seen, "{room} after {later} days");
        }
        assert!(listed("desk"), "a room opened here stays");
    }
}
