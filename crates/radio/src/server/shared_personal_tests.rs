//! Rooms shared between the personal network and one it links with: which of the person's computers are
//! in one, what goes over the personal link, and what such a room counts as (SECURITY N1, N4, N5, N7, N8).
use super::link_ops_tests::{
    answer, both, entry, founded, home_entry_and_key, key, link_mark, quiet, request, round,
    two_computers,
};
use super::shared_room_tests::{CARD_ASKED, accepted, admitted};
use super::*;
use crate::server::{hides::message_hash, mutes::ModeratedRoom};
use radio_link::{
    EndpointId, SecretKey,
    fleet_db::{FleetDb, Role},
    moderation::{Act, ModerationBody, ModerationRecord, linked_secret},
    participant::{Record, own_name},
    room::{Incoming, RoomHome},
    wire::{BAD_POST, NO_ROOM, ROOM_STORE, RoomPost},
};
use serde_json::json;

/// The person's own network, `home`, linked with the garden, which this computer founded too.
pub(in crate::server) struct Homes {
    _fixture: Fixture,
    pub(in crate::server) server: Server,
    pub(in crate::server) home: String,
    pub(in crate::server) garden: String,
    /// This computer's key in the personal network.
    pub(in crate::server) own: String,
}

impl Homes {
    fn new() -> Self {
        let (fixture, mut server, garden, _) = both();
        let home = founded(&mut server, "home", "personal");
        let (asks, own) = home_entry_and_key(&mut server, &home);
        request(&mut server, &home, &garden).unwrap();
        round(&mut server);
        let asker = key(&server, &garden);
        answer(&mut server, "accept", &garden, &asker, &asks).unwrap();
        round(&mut server);
        quiet(&server);
        Self {
            _fixture: fixture,
            server,
            home,
            garden,
            own,
        }
    }

    pub(in crate::server) fn open(
        &mut self,
        op: &str,
        room: &str,
        network: &str,
        other: Option<&str>,
    ) {
        let mut open = room_network_open(op, room, network);
        if let Some(other) = other {
            open["shared_with"] = other.into();
        }
        written(&mut self.server, open).unwrap();
    }

    /// `porch`, a room of the personal network shared with the garden, and `attic`, one of its own.
    pub(in crate::server) fn porch() -> Self {
        let mut homes = Self::new();
        let (home, garden) = (homes.home.clone(), homes.garden.clone());
        homes.open("create_room", "porch", &home, Some(&garden));
        homes.open("create_room", "attic", &home, None);
        homes
    }

    /// Another computer of the person's.
    pub(in crate::server) fn computer(&mut self, name: &str) -> EndpointId {
        let key = SecretKey::generate().public();
        person_adds(&self.server, &key.to_string(), name);
        key
    }

    /// A computer of the garden's.
    pub(in crate::server) fn gardener(&mut self, name: &str) -> EndpointId {
        let garden = self.garden.clone();
        accepted(&mut self.server, &garden, name).parse().unwrap()
    }

    /// The same, with the key it signs with.
    pub(in crate::server) fn admitted(&mut self, name: &str) -> SecretKey {
        let garden = self.garden.clone();
        admitted(&mut self.server, &garden, name)
    }

    /// The same, who goes by the name `called` there.
    pub(in crate::server) fn gardener_called(&mut self, name: &str, called: &str) -> EndpointId {
        let garden = self.garden.clone();
        let key = self.admitted(name);
        signs_its_name(&self.server, &garden, &key, called);
        key.public()
    }

    /// `author` writes into `room`, by way of a member no network is named for.
    pub(in crate::server) fn says(
        &mut self,
        room: &str,
        kind: &str,
        drafted_from: Option<&str>,
    ) -> Result<Response, String> {
        let register = json!({
            "v":1,"op":"register","app":"lantern","app_version":"1.0",
            "members":[{"kind":"helper","name":"wren"}]
        });
        self.server.dispatch(register).unwrap();
        let mut post = json!({
            "v":1,"op":"post","room":room,"networks":true,"body":format!("In the {room}"),
            "author":{"kind":kind,"name":"wren"}
        });
        if let Some(from) = drafted_from {
            post["drafted_from"] = from.into();
        }
        self.server.dispatch(post)
    }

    pub(in crate::server) fn invite(
        &mut self,
        room: &str,
        computer: &EndpointId,
    ) -> Result<Vec<String>, String> {
        room_invite(&mut self.server, room, &computer.to_string(), true)
    }

    /// Takes `computer` out of `room`; answers who is left in it.
    pub(in crate::server) fn removes(&mut self, room: &str, computer: &EndpointId) -> Vec<String> {
        room_remove(&mut self.server, room, &computer.to_string())
    }

    /// One round of what linked networks do between them.
    pub(in crate::server) fn round(&mut self) {
        round(&mut self.server);
    }

    pub(in crate::server) fn unlink(&mut self) {
        let garden = entry(&self.server, &self.garden);
        let unlink = json!({
            "v":1,"op":"network_link_unlink","network":self.home,"entry":garden
        });
        written(&mut self.server, unlink).unwrap();
    }

    /// `from`, a computer of the person's, writes into `room` over the personal link.
    fn write(&mut self, room: &str, from: &EndpointId, nth: u8) -> Result<u64, &'static str> {
        let home = self.server.room_home().unwrap().unwrap();
        post(&*home, &self.home, room, from, nth)
    }
}

fn room_remove(server: &mut Server, room: &str, computer: &str) -> Vec<String> {
    let remove = json!({
        "v":1,"op":"room_remove","room":room,"computer":computer,"networks":true
    });
    server.dispatch(remove).unwrap().participants.unwrap()
}

/// `room` of `network`, homed at `server` and shared with `other`, as a moderation record names it.
fn moderated(server: &Server, network: &str, room: &str, other: &str) -> ModeratedRoom {
    let secret = server.store.room_secret(network, room).unwrap().unwrap();
    ModeratedRoom::new(network, &key(server, network), room, secret, Some(other))
}

/// A hide of message `seq` there.
pub(in crate::server) fn hides(
    server: &Server,
    network: &str,
    room: &str,
    other: &str,
    seq: u64,
) -> Act {
    let held = (server.store).numbered(network, &key(server, network), room, seq);
    let moderated = moderated(server, network, room, other);
    let message = message_hash(&moderated, room, seq, &held.unwrap().unwrap());
    Act::Hide {
        room: moderated.name,
        seq,
        message,
    }
}

/// `act` as `moderator`, whom the founder of `network` names one first, signs it, kept at `server`.
pub(in crate::server) fn moderates(
    server: &mut Server,
    network: &str,
    moderator: &SecretKey,
    act: Act,
) -> ModerationRecord {
    static NONCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let (mut store, founder) = server.network_store_and_key(network).unwrap();
    let signer = moderator.public().to_string();
    if !store.moderators().unwrap().contains(&signer) {
        store
            .change_role(&founder, &signer, Role::Moderator, true)
            .unwrap();
    }
    let nonce = NONCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let body = ModerationBody {
        network: network.into(),
        signer,
        nonce: format!("{nonce:032x}"),
        act,
    };
    let record = radio_link::moderation::sign(body, moderator);
    let kept = store.apply_moderation(&record, &moderator.public());
    assert_eq!(kept, Ok(true));
    record
}

/// `key`'s owner signs their name for `network`, and `server` hears of it.
fn signs_its_name(server: &Server, network: &str, key: &SecretKey, name: &str) {
    let name = own_name(key, network, name, now().unwrap()).unwrap();
    let mut store = server.network_store(network).unwrap();
    let kept = store.apply_participant(&Record::Name(name), &key.public());
    assert_eq!(kept, Ok(true));
}

/// Waits for what goes between two Radios: longer than the 30 seconds after which one try that failed,
/// as on a busy computer, is made again.
#[track_caller]
fn reaches(there: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !there() {
        assert!(
            Instant::now() < deadline,
            "it did not get there in a minute"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

/// Accepts a computer into the personal network, as `server` has it.
fn person_adds(server: &Server, key: &str, name: &str) {
    let index = rusqlite::Connection::open(server.fleet_db_path.clone().unwrap()).unwrap();
    index
        .execute(
            "INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added)
            VALUES (?1, ?2, 'accepted', NULL, 0, '[]', 0)",
            [key, name],
        )
        .unwrap();
}

fn post(
    home: &dyn RoomHome,
    network: &str,
    room: &str,
    from: &EndpointId,
    nth: u8,
) -> Result<u64, &'static str> {
    post_as("helper", home, network, room, from, nth)
}

fn post_as(
    kind: &str,
    home: &dyn RoomHome,
    network: &str,
    room: &str,
    from: &EndpointId,
    nth: u8,
) -> Result<u64, &'static str> {
    let post = RoomPost {
        room: room.into(),
        id: format!("{nth:032x}"),
        author_kind: kind.into(),
        ..member_room_post()
    };
    home.post(&Incoming {
        from: *from,
        from_name: "birch",
        network,
        post: &post,
    })
}

#[test]
fn a_room_is_shared_with_the_personal_network_either_way_and_counts_as_internal() {
    let mut homes = Homes::new();
    let (home, garden) = (homes.home.clone(), homes.garden.clone());
    let opens = [
        ("create_room", "porch", &home, Some(garden.as_str())),
        ("deliberation_convene", "jury", &garden, Some(home.as_str())),
        ("create_room", "attic", &home, None),
    ];
    for (op, room, network, other) in opens {
        homes.open(op, room, network, other);
    }
    let list = json!({"v":1,"op":"list_rooms","networks":true});
    let listed = homes.server.dispatch(list).unwrap().rooms.unwrap();
    for (_, room, network, other) in opens {
        let scope = if other.is_some() {
            "internal"
        } else {
            "personal"
        };
        let row = listed.iter().find(|row| row.id == room).unwrap();
        assert_eq!(row.network.as_ref(), Some(network));
        assert_eq!(row.shared_with.as_deref(), other);
        assert_eq!(row.scope.as_deref(), Some(scope), "{room}");
        let read = json!({"v":1,"op":"read","room":room,"networks":true});
        let read = homes.server.dispatch(read).unwrap();
        assert_eq!(read.room_scope.as_deref(), Some(scope), "{room}");
        assert_eq!(read.room_shared_with.as_deref(), other);
    }
}

#[test]
fn only_a_shared_room_of_the_personal_network_takes_invitations() {
    let mut homes = Homes::porch();
    let garden = homes.garden.clone();
    let [birch, cedar] = ["birch", "cedar"].map(|name| homes.computer(name));
    let refused = homes.invite("attic", &birch).unwrap_err();
    assert_eq!(refused, NO_INVITATIONS);
    let inside = homes.invite("porch", &birch).unwrap();
    assert_eq!(inside, [homes.own.clone(), birch.to_string()]);
    let stranger = SecretKey::generate().public();
    assert!(homes.invite("porch", &stranger).is_err());

    // Nor does the garden's own room take one of the person's before it is shown to be theirs, which
    // this computer can do itself, as the personal network's founder.
    let home = homes.home.clone();
    homes.open("create_room", "shed", &garden, Some(&home));
    let inside = homes.invite("shed", &cedar).unwrap();
    assert_eq!(inside.last(), Some(&cedar.to_string()));
    assert_eq!(homes.removes("porch", &birch), [homes.own.clone()]);
}

#[test]
fn a_shared_room_takes_only_invited_computers_writes_over_the_personal_link() {
    let mut homes = Homes::porch();
    let [birch, cedar] = ["birch", "cedar"].map(|name| homes.computer(name));
    homes.invite("porch", &birch).unwrap();
    assert_eq!(homes.write("porch", &birch, 1), Ok(1));
    let there = messages(&homes.server, "porch");
    let authors = homes.server.store.author_keys("porch", &there).unwrap();
    assert_eq!(authors[&1], birch.to_string());
    assert_eq!(homes.write("porch", &cedar, 2), Err(NO_ROOM));
    // Nor can it tell that the room is there by what is refused before anybody is looked for in it.
    let home = homes.server.room_home().unwrap().unwrap();
    for room in ["porch", "nowhere"] {
        let refused = post_as("human", &*home, &homes.home, room, &cedar, 2);
        assert_eq!(refused, Err(NO_ROOM), "{room}");
        let quotes = RoomPost {
            room: room.into(),
            quote: Some("not one".into()),
            ..member_room_post()
        };
        let refused = home.post(&Incoming {
            from: cedar,
            from_name: "cedar",
            network: &homes.home,
            post: &quotes,
        });
        assert_eq!(refused, Err(BAD_POST), "{room}");
    }
    for computer in [&birch, &cedar] {
        let nth = messages(&homes.server, "attic").len() as u8;
        assert!(homes.write("attic", computer, nth + 3).is_ok());
    }
    let larch = homes.computer("larch");
    homes.invite("porch", &larch).unwrap();
    assert!(homes.write("porch", &larch, 7).is_ok());
    homes.removes("porch", &larch);
    assert_eq!(homes.write("porch", &larch, 8), Err(NO_ROOM), "taken out");
    homes.unlink();
    assert_eq!(homes.write("porch", &birch, 9), Err(NO_ROOM));
    assert!(homes.write("attic", &birch, 10).is_ok());

    // What can't be read now is asked again later, a quote too.
    let rooms = rusqlite::Connection::open(&homes.server.rooms_db_path).unwrap();
    let hide = "ALTER TABLE room_participants RENAME TO elsewhere";
    rooms.execute_batch(hide).unwrap();
    let quotes = RoomPost {
        room: "porch".into(),
        quote: Some("one".into()),
        ..member_room_post()
    };
    let refused = home.post(&Incoming {
        from: birch,
        from_name: "birch",
        network: &homes.home,
        post: &quotes,
    });
    assert_eq!(refused, Err(ROOM_STORE));
}

/// The linked network's moderators decide for a room of its, whoever writes there over which link.
#[test]
fn a_muted_computer_of_the_person_writes_nothing_over_the_personal_link() {
    let mut homes = Homes::porch();
    let (home, garden) = (homes.home.clone(), homes.garden.clone());
    homes.open("create_room", "shed", &garden, Some(&home));
    let birch = homes.computer("birch");
    for room in ["porch", "shed"] {
        homes.invite(room, &birch).unwrap();
    }
    assert_eq!(homes.write("shed", &birch, 1), Ok(1));
    let larch = homes.admitted("larch");
    let mute = Act::Mute {
        room: moderated(&homes.server, &garden, "shed", &home).name,
        subject: birch.to_string(),
        after: 1,
    };
    let mute = moderates(&mut homes.server, &garden, &larch, mute);
    assert_eq!(homes.write("shed", &birch, 2), Err(BAD_POST));
    assert_eq!(homes.write("porch", &birch, 3), Ok(1), "of that room alone");
    let lift = Act::Lift { record: mute.id() };
    moderates(&mut homes.server, &garden, &larch, lift);
    assert_eq!(homes.write("shed", &birch, 4), Ok(2));

    // Nobody can tell whether it is muted, so it asks again later.
    let index = homes.server.fleet_db_path.clone().unwrap();
    let path = radio_link::fleet_db::network_store_path(&index, &garden).unwrap();
    let store = rusqlite::Connection::open(path).unwrap();
    let hide = "ALTER TABLE moderation RENAME TO elsewhere";
    store.execute_batch(hide).unwrap();
    assert_eq!(homes.write("shed", &birch, 5), Err(ROOM_STORE));
    let own = homes.write("attic", &birch, 6);
    assert_eq!(own, Ok(1), "nothing of it concerns the person's own rooms");
}

#[test]
fn a_shared_room_of_the_personal_network_is_guarded_as_one_with_others_in_it() {
    let mut homes = Homes::porch();
    let (home, garden) = (homes.home.clone(), homes.garden.clone());
    // What was drafted in the personal network waits for the person before others see it.
    let draft = homes.says("porch", "helper", Some(&home)).unwrap();
    assert_eq!((draft.held, draft.seq), (Some(true), None));
    let draft = homes.says("attic", "helper", Some(&home)).unwrap();
    assert_eq!((draft.held, draft.seq), (None, Some(1)));
    // So does the person's own write.
    homes.server.confirm = Some(answering(Answer::Cancelled).0);
    let own = homes.says("porch", "human", None).unwrap();
    assert_eq!((own.confirming, own.seq), (Some(true), None));
    let own = homes.says("attic", "human", None).unwrap();
    assert_eq!((own.confirming, own.seq), (None, Some(2)));

    // An answer calls this computer by its key there, as in any other network's room.
    assert_eq!(homes.says("porch", "helper", None).unwrap().seq, Some(1));
    let short = radio_link::wire::short_name(&homes.own);
    let host = homes.server.host.clone();
    let list = json!({"v":1,"op":"list_rooms","networks":true});
    let listed = homes.server.dispatch(list).unwrap().rooms.unwrap();
    for (room, name) in [("porch", &short), ("attic", &host)] {
        let read = json!({"v":1,"op":"read","room":room,"networks":true});
        let read = homes.server.dispatch(read).unwrap().messages.unwrap();
        assert_eq!(&read[0].author_host, name, "{room}");
        let row = listed.iter().find(|row| row.id == room).unwrap();
        assert_eq!(&row.home, name, "{room}");
    }

    // A quote goes only up: out of it into a room of the person's own, and not the other way.
    homes.open("create_room", "shed", &garden, None);
    let mut quote = |from: &str, from_network: &str, room: &str, network: &str| {
        homes.server.dispatch(json!({
            "v":1,"op":"quote_post","from":from,"from_network":from_network,"messages":[1],
            "room":room,"network":network,"author":{"kind":"human","name":"wren"}
        }))
    };
    let below = "a quote comes only from a less trusted network's room";
    let refused = quote("attic", &home, "porch", &home).unwrap_err();
    assert_eq!(refused, below);
    let refused = quote("porch", &home, "shed", &garden).unwrap_err();
    assert_eq!(refused, below);
    assert_eq!(quote("porch", &home, "attic", &home).unwrap().seq, Some(3));
}

/// The person's own rooms have no rate, and what is written there leaves the shared ones theirs.
#[test]
fn only_what_is_written_into_shared_rooms_counts_toward_their_rate() {
    let mut homes = Homes::porch();
    let birch = homes.computer("birch");
    homes.invite("porch", &birch).unwrap();
    let home = homes.server.room_home().unwrap().unwrap();
    let network = homes.home.clone();
    let edit = |room: &str, nth: u32| {
        let now = (now().unwrap() * 1000.0) as u64;
        home.status(&radio_link::room::IncomingStatus {
            from: birch,
            from_name: "birch",
            network: &network,
            edit: &radio_link::wire::RoomStatusEdit {
                room: room.into(),
                id: format!("{nth:032x}"),
                author_kind: "helper".into(),
                author: "maple".into(),
                key: "work".into(),
                line: Some(format!("Row {nth}")),
                expires: None,
                sent: now,
                at: now,
            },
        })
    };
    let most = radio_link::fleet::Rate::DEFAULT.minute;
    for nth in 0..=most {
        assert!(homes.says("attic", "helper", None).unwrap().seq.is_some());
        assert!(edit("attic", nth).is_ok());
    }
    for nth in 0..most {
        assert!(homes.says("porch", "helper", None).unwrap().seq.is_some());
        assert!(edit("porch", most + 1 + nth).is_ok(), "{nth}");
    }
    let refused = homes.says("porch", "helper", None).unwrap_err();
    assert_eq!(refused, radio_rooms::RATE_REACHED);
    assert_eq!(edit("porch", 3 * most), Err(ROOM_STORE));
    assert!(homes.says("attic", "helper", None).is_ok());
    assert!(edit("attic", 3 * most + 1).is_ok());
}

/// The room waits for the card of who joined, so its worker is told when there is one, not left to look
/// again by itself.
#[test]
fn a_card_that_a_round_signs_wakes_the_personal_links_worker() {
    let mut homes = Homes::new();
    let (home, garden) = (homes.home.clone(), homes.garden.clone());
    homes.open("create_room", "shed", &garden, Some(&home));
    let larch = homes.gardener("larch");
    let (wake, woken) = std::sync::mpsc::sync_channel(1);
    homes.server.network_links_for_test().personal_rooms = Some(wake);
    round(&mut homes.server);
    assert!(woken.try_recv().is_err(), "nobody needs a card yet");
    homes.invite("shed", &larch).unwrap();
    round(&mut homes.server);
    assert!(woken.try_recv().is_ok());
    round(&mut homes.server);
    assert!(woken.try_recv().is_err(), "the card was there already");
}

/// Over the person's own link: `cedar` founded the garden and keeps a room of it, shared with their
/// personal network, whose founder `birch` is not in the garden.
#[test]
fn a_shared_room_goes_to_an_invited_computer_of_the_person_and_back() {
    let (home_files, _files, mut birch, mut cedar, home) = two_computers();
    let wakes = |server: &Server| server.network_links_for_test().personal_rooms.is_some();
    assert!(wakes(&cedar), "a card signed here wakes the link's worker");
    assert!(cedar.room_checks.is_some(), "and copies are compared");
    let garden = founded(&mut cedar, "garden", "internal");
    let asking = entry(&cedar, &garden);
    let index = || FleetDb::open_existing(&home_files.0.join("fleet.db")).unwrap();
    request(&mut cedar, &garden, &home).unwrap();
    reaches(|| !index().link_asks().unwrap().is_empty());
    marked(&mut birch, link_mark(&home, &asking, "internal")).unwrap();
    let asker = home_entry_and_key(&mut cedar, &home).1;
    answer(&mut birch, "accept", &home, &asker, &asking).unwrap();
    let agreed = |db: FleetDb| db.linked_networks().unwrap().iter().any(|link| link.agreed);
    reaches(|| agreed(cedar.network_store(&garden).unwrap()) && agreed(index()));

    let mut open = room_network_open("create_room", "porch", &garden);
    open["shared_with"] = home.clone().into();
    written(&mut cedar, open).unwrap();
    let own = home_entry_and_key(&mut birch, &home).1;
    // One of the garden's, whom only a card shows to the person's other computers.
    let key = admitted(&mut cedar, &garden, "larch");
    let larch = key.public().to_string();
    signs_its_name(&cedar, &garden, &key, "Larch Elm");
    for computer in [&own, &larch] {
        room_invite(&mut cedar, "porch", computer, true).unwrap();
    }
    let register = |network: &str| {
        json!({"v":1,"op":"register","app":"lantern","app_version":"1.0","members":[
            {"kind":"helper","name":"maple","network":network}
        ]})
    };
    let says = json!({
        "v":1,"op":"post","room":"porch","networks":true,"body":"Hello",
        "author":{"kind":"helper","name":"maple"}
    });
    cedar.dispatch(register(&garden)).unwrap();
    cedar.dispatch(says.clone()).unwrap();
    let copy = |server: &Server| server.store.tail("porch", 10).unwrap();
    reaches(|| copy(&birch).len() == 1);
    let row = birch.store.room("porch").unwrap().unwrap();
    assert_eq!(
        (row.network, row.shared_with),
        (home.clone(), Some(garden.clone()))
    );
    let everyone = birch.store.everyone("porch").unwrap();
    assert_eq!(everyone, [asker, own.clone(), larch.clone()]);
    assert!(
        index()
            .linked_member(&asking, &larch, now().unwrap())
            .unwrap()
    );

    // They go by the name they signed there, which came ahead of the message.
    let shown = birch.room_participants("porch", std::slice::from_ref(&larch));
    let shown = shown.unwrap().remove(0);
    assert_eq!(shown.participant.name.as_deref(), Some("Larch Elm"));
    assert_eq!(shown.participant.network.as_ref(), Some(&garden));

    birch.dispatch(register(&home)).unwrap();
    let answer = birch.dispatch(says.clone()).unwrap();
    assert_eq!((answer.queued, answer.held), (Some(true), None));
    reaches(|| copy(&birch).len() == 2);
    let there = copy(&cedar);
    let authors = cedar.store.author_keys("porch", &there).unwrap();
    assert_eq!(authors[&2], own);

    // The person who gave no name goes by their computer's here, and by no name of it there.
    let named = birch.host.clone();
    let own_words = json!({
        "v":1,"op":"post","room":"porch","networks":true,"body":"Hello from me",
        "author":{"kind":"human","name":named}
    });
    written(&mut birch, own_words).unwrap();
    reaches(|| copy(&cedar).len() == 3);
    let theirs = copy(&cedar).pop().unwrap().author;
    assert_eq!(theirs, Author::member("person", "person"));

    // What a moderator of the garden does counts there too, in what was sent already, and is undone.
    let secret = cedar.store.room_secret(&garden, "porch").unwrap().unwrap();
    let theirs = Some(linked_secret(&secret, &home));
    reaches(|| birch.store.held_secret(&home, "porch").unwrap() == theirs);
    let hide = hides(&cedar, &garden, "porch", &home, 1);
    let hide = moderates(&mut cedar, &garden, &key, hide);
    let record = cedar.network_store(&garden).unwrap().fleet().unwrap();
    // It hears who moderates there when a round compares the linked networks' records.
    assert_eq!(index().apply_linked_record(&record.unwrap()), Ok(true));
    cedar.wake_rooms();
    let first = |server: &mut Server| {
        let read = json!({"v":1,"op":"read","room":"porch","networks":true});
        let first = server.dispatch(read).unwrap().messages.unwrap().remove(0);
        (first.body, first.hidden)
    };
    let hidden = ("A moderator hid this message.".to_owned(), Some(true));
    let mut waits = |is: (String, Option<bool>)| {
        let deadline = Instant::now() + Duration::from_secs(60);
        while first(&mut birch) != is {
            assert!(Instant::now() < deadline, "it still isn't {is:?}");
            thread::sleep(Duration::from_millis(20));
        }
    };
    waits(hidden);
    let lift = Act::Lift { record: hide.id() };
    let (mut store, founder) = cedar.network_store_and_key(&garden).unwrap();
    store.moderate(&founder, lift).unwrap();
    cedar.wake_rooms();
    waits(("Hello".into(), None));

    // So does their mute of the person's computer, which names it by a hash. A Radio that reads no such
    // mute can't get this far: over this link a room's records go to none older than link minor 30, and
    // those mutes came with 29.
    let named = moderated(&cedar, &garden, "porch", &home);
    let mute = Act::MuteLinked {
        subject: named.linked_subject(&own).unwrap(),
        room: named.name,
        after: 1,
    };
    let mute = moderates(&mut cedar, &garden, &key, mute);
    cedar.wake_rooms();
    let waits = |server: &mut Server, numbers: &[u64]| {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let read = json!({"v":1,"op":"read","room":"porch","networks":true});
            let read = server.dispatch(read).unwrap().messages.unwrap();
            let there: Vec<_> = read.iter().map(|message| message.seq).collect();
            if there == numbers {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "{there:?} are there, not {numbers:?}"
            );
            thread::sleep(Duration::from_millis(20));
        }
    };
    waits(&mut birch, &[1]);
    let refused = birch.dispatch(says.clone()).unwrap_err();
    assert_eq!(refused, radio_rooms::MUTED);
    let lift = Act::Lift { record: mute.id() };
    moderates(&mut cedar, &garden, &key, lift);
    cedar.wake_rooms();
    waits(&mut birch, &[1, 2, 3]);
    birch.dispatch(says).unwrap();
    reaches(|| copy(&cedar).len() == 4);

    // Only the personal network's founder can show one of its computers, so it is asked over the link.
    let hazel = SecretKey::generate().public().to_string();
    for server in [&birch, &cedar] {
        person_adds(server, &hazel, "hazel");
    }
    let asked = room_invite(&mut cedar, "porch", &hazel, true).unwrap_err();
    assert_eq!(asked, CARD_ASKED);
    let shown = || {
        let store = cedar.network_store(&garden).unwrap();
        let home = index().fleet().unwrap().unwrap().body.link_entry();
        store.linked_member(&home, &hazel, now().unwrap()).unwrap()
    };
    reaches(shown);
    room_invite(&mut cedar, "porch", &hazel, true).unwrap();
    reaches(|| birch.store.everyone("porch").unwrap().contains(&hazel));
    room_remove(&mut cedar, "porch", &hazel);
    reaches(|| !birch.store.is_participant("porch", &hazel).unwrap());
    cedar.stop_link();
    assert!(!wakes(&cedar) && cedar.room_checks.is_none());
}
