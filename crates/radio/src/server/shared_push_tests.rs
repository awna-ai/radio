//! What a home in two linked networks sends of a room the two share: over each network's link, to its
//! own members, with the cards that show who else is in it first.
use super::*;
use crate::server::shared_links::tests::{Linked, Side, now};
use crate::server::tests::shared_personal_tests::Homes;
use radio_link::fleet_db::Scope;
use radio_rooms::{Author, Belongs};

#[derive(Clone, Debug, PartialEq)]
enum Sent {
    /// Whom the cards show.
    Cards(Vec<String>),
    Push(Box<RoomPush>),
    Secret(RoomSecret),
    Lifted(LiftedMessage),
}

/// A line that notes what is sent, to whom, and answers as a computer that takes it all, or as told.
#[derive(Clone, Default)]
struct Noted {
    sent: Arc<Mutex<Vec<(EndpointId, Sent)>>>,
    /// Whether cards are kept.
    keeps_none: Arc<AtomicBool>,
    /// Whether rooms are refused.
    refuses: Arc<AtomicBool>,
    /// What a room shared with a linked network is refused with.
    refuses_shared: Arc<Mutex<Option<&'static str>>>,
    /// Whether a lifted message of `porch` is answered as of a room that isn't there.
    no_porch: Arc<AtomicBool>,
}

impl Noted {
    fn note(&self, key: EndpointId, sent: Sent) {
        self.sent.lock().unwrap().push((key, sent));
    }

    fn take(&self) -> Vec<(EndpointId, Sent)> {
        std::mem::take(&mut self.sent.lock().unwrap())
    }
}

impl Line for Noted {
    fn running(&self) -> bool {
        true
    }
    fn connected(&self, _: &EndpointId) -> bool {
        true
    }
    fn record(&self, _: EndpointId, _: &FleetRecord) -> Result<(), &'static str> {
        unreachable!("no founder set a rate")
    }
    fn push(&self, key: EndpointId, push: &RoomPush) -> Result<Cached, &'static str> {
        self.note(key, Sent::Push(Box::new(push.clone())));
        if self.refuses.load(Ordering::Relaxed) {
            return Err(BAD_POST);
        }
        if let Some(reason) = *self.refuses_shared.lock().unwrap()
            && push.shared.is_some()
        {
            return Err(reason);
        }
        let people = push.participants.as_ref();
        Ok(Cached {
            through: push.after + push.messages.len() as u64,
            participants: people.map(|people| people.after + people.keys.len() as u64),
        })
    }
    fn cards(&self, key: EndpointId, cards: &[MemberCard]) -> Result<bool, &'static str> {
        let shown = cards.iter().map(|card| card.body.subject.clone());
        self.note(key, Sent::Cards(shown.collect()));
        Ok(!self.keeps_none.load(Ordering::Relaxed))
    }
    fn secret(&self, key: EndpointId, secret: &RoomSecret) -> Result<(), &'static str> {
        self.note(key, Sent::Secret(secret.clone()));
        Ok(())
    }
    fn lifted(&self, key: EndpointId, message: &LiftedMessage) -> Result<(), &'static str> {
        self.note(key, Sent::Lifted(message.clone()));
        if message.room == "porch" && self.no_porch.load(Ordering::Relaxed) {
            return Err(NO_ROOM);
        }
        Ok(())
    }
    fn post(&self, _: EndpointId, _: &RoomPost) -> Result<u64, &'static str> {
        unreachable!("nothing waits for another home")
    }
    fn status(&self, _: EndpointId, _: &RoomStatusEdit) -> Result<Option<u64>, &'static str> {
        unreachable!("nothing waits for another home")
    }
}

/// The home's worker for `side`'s network.
fn worker(linked: &Linked, side: &Side) -> (Pusher, Noted) {
    let audience = Audience::Participants {
        network: side.id.clone(),
        members: Arc::new(Mutex::new(linked.store(side))),
        links: linked.links(),
    };
    let rooms = linked.folder.join("rooms.db");
    pushes(&rooms, audience, "maple", side.own(), Some(TURN))
}

/// The worker of the personal link of `homes`' computer.
fn personal(homes: &Homes) -> (Pusher, Noted) {
    let index = homes.server.fleet_db_path.clone().unwrap();
    let audience = Audience::Personal {
        fleet: Arc::new(Mutex::new(FleetDb::open_existing(&index).unwrap())),
        links: SharedLinks::new(index),
    };
    let (rooms, own) = (&homes.server.rooms_db_path, homes.own.parse().unwrap());
    pushes(rooms, audience, &homes.server.host, own, None)
}

fn pushes(
    rooms: &Path,
    audience: Audience,
    host: &str,
    own: EndpointId,
    turn: Option<Duration>,
) -> (Pusher, Noted) {
    let line = Noted::default();
    let pusher = Pusher {
        store: RoomStore::open(rooms).unwrap(),
        audience,
        host: host.into(),
        own,
        link: Box::new(line.clone()),
        stop: Arc::default(),
        receiver: std::sync::mpsc::sync_channel(1).1,
        failures: HashMap::new(),
        outbox: super::super::room_outbox::Outbox::default(),
        refused: HashMap::new(),
        secrets_refused: HashMap::new(),
        lifted_refused: HashMap::new(),
        lifted_rooms_refused: HashMap::new(),
        lifted_after: None,
        forgot_secrets: false,
        went_back: HashMap::new(),
        told: HashMap::new(),
        carded: HashMap::new(),
        linked: Vec::new(),
        pruned: Instant::now(),
        turn,
    };
    (pusher, line)
}

fn says(linked: &Linked, body: &str) {
    let mut rooms = RoomStore::open(&linked.folder.join("rooms.db")).unwrap();
    let wren = Author::member("helper", "wren");
    rooms.post("porch", "maple", &wren, body, now()).unwrap();
}

/// The garden's cedar and the library's birch in `porch`, each shown to the other's network.
fn porch() -> (Linked, [EndpointId; 2]) {
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let cedar = linked.member(garden, "cedar");
    let birch = linked.member(library, "birch");
    linked.porch(&[&cedar, &birch]);
    linked.show(library, garden, &birch);
    linked.show(garden, library, &cedar);
    (linked, [cedar, birch])
}

#[track_caller]
fn pushed(sent: &(EndpointId, Sent)) -> &RoomPush {
    match &sent.1 {
        Sent::Push(push) => push,
        other => panic!("not a push: {other:?}"),
    }
}

#[test]
fn each_network_gets_the_room_after_the_others_cards_and_sees_its_own_home() {
    let (linked, [cedar, birch]) = porch();
    let (garden, library) = (&linked.garden, &linked.library);
    for (side, other, theirs, to, else_) in [
        (garden, library, false, cedar, birch),
        (library, garden, true, birch, cedar),
    ] {
        let (mut worker, line) = worker(&linked, side);
        worker.participant_cycle(&side.id);
        let sent = line.take();
        assert_eq!(sent.len(), 2, "nothing for the other network's: {sent:?}");
        assert_eq!(sent[0], (to, Sent::Cards(vec![else_.to_string()])));
        assert_eq!(sent[1].0, to);
        let push = pushed(&sent[1]);
        let share = PushedShare {
            network: other.id.clone(),
            theirs,
            ended: vec![],
        };
        assert_eq!(push.shared.as_ref(), Some(&share));
        let home = side.own().to_string();
        let inside = [home.clone(), cedar.to_string(), birch.to_string()];
        assert_eq!(push.participants.as_ref().unwrap().keys, inside);
        assert_eq!(push.messages[0].author_host, home);
        let away = other.own().to_string();
        let wire = serde_json::to_string(push).unwrap();
        assert!(!wire.contains(&away), "its key in the other is not told");

        worker.participant_cycle(&side.id);
        assert_eq!(line.take(), [], "it holds that now");
        worker.secret_cycle(&side.id);
        let sent = line.take();
        assert_eq!(sent.len(), 1);
        let (key, Sent::Secret(secret)) = &sent[0] else {
            panic!("not a secret: {sent:?}")
        };
        assert_eq!((*key, secret.room.as_str()), (to, "porch"));
        // The linked network's members get one made from it, which doesn't let them name the room.
        let own = worker.store.room_secret(&garden.id, "porch").unwrap();
        let own = own.unwrap();
        let expected = match theirs {
            true => radio_link::moderation::linked_secret(&own, &side.id),
            false => own,
        };
        assert_eq!(secret.secret, expected);
        // Undone for the other side's turn, as each holds its own.
        worker.store.forget_sent_secrets(&side.id).unwrap();
    }
}

#[test]
fn a_card_goes_again_only_when_it_is_a_new_one_or_the_room_was_refused() {
    let (linked, [cedar, birch]) = porch();
    let garden = &linked.garden;
    let (mut worker, line) = worker(&linked, garden);
    worker.participant_cycle(&garden.id);
    assert_eq!(line.take().len(), 2);
    says(&linked, "again");
    worker.participant_cycle(&garden.id);
    let sent = line.take();
    assert_eq!(sent.len(), 1, "it names nobody it has no card for");
    assert_eq!(pushed(&sent[0]).messages[0].body, "again");

    // Refused, it may have lost the card: that goes first the next time.
    line.refuses.store(true, Ordering::Relaxed);
    says(&linked, "more");
    worker.participant_cycle(&garden.id);
    assert_eq!(line.take().len(), 1);
    assert!(worker.carded.is_empty());
    line.refuses.store(false, Ordering::Relaxed);
    worker.participant_cycle(&garden.id);
    assert_eq!(line.take(), [], "the room waits its time");
    worker.refused.clear();
    let mut rooms = RoomStore::open(&linked.folder.join("rooms.db")).unwrap();
    let nothing = Positions {
        through: 0,
        participants: 0,
    };
    rooms
        .participant_pushed(&cedar.to_string(), "porch", nothing)
        .unwrap();
    worker.participant_cycle(&garden.id);
    let sent = line.take();
    assert_eq!(sent[0], (cedar, Sent::Cards(vec![birch.to_string()])));
    assert_eq!(pushed(&sent[1]).messages.len(), 3);
}

#[test]
fn a_room_waits_while_its_cards_are_not_kept() {
    let (linked, [cedar, birch]) = porch();
    let garden = &linked.garden;
    let mut rooms = RoomStore::open(&linked.folder.join("rooms.db")).unwrap();
    rooms
        .create_room("shed", "maple", "Shed", now(), &garden.id)
        .unwrap();
    let own = garden.own().to_string();
    rooms
        .add_participant("shed", &garden.id, "maple", &own, &cedar.to_string())
        .unwrap();
    let (mut worker, line) = worker(&linked, garden);
    line.keeps_none.store(true, Ordering::Relaxed);
    worker.participant_cycle(&garden.id);
    let sent = line.take();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0], (cedar, Sent::Cards(vec![birch.to_string()])));
    let shed = pushed(&sent[1]);
    assert_eq!((shed.room.as_str(), &shed.shared), ("shed", &None));
    line.keeps_none.store(false, Ordering::Relaxed);
    worker.participant_cycle(&garden.id);
    assert_eq!(line.take(), [], "the room waits its time");
    worker.refused.clear();
    worker.participant_cycle(&garden.id);
    assert_eq!(line.take().len(), 2);
}

#[test]
fn nothing_of_a_shared_room_goes_out_while_the_link_does_not_count() {
    let (linked, [_, birch]) = porch();
    let library = &linked.library;
    let (mut worker, line) = worker(&linked, library);
    linked.mark(library, Scope::External);
    worker.participant_cycle(&library.id);
    assert_eq!(line.take(), []);
    linked.mark(library, Scope::Internal);
    worker.participant_cycle(&library.id);
    assert_eq!(line.take().len(), 2);

    let member = birch.to_string();
    let store = &mut worker.store;
    store.stand_ins_sending(&member, "porch", &[1]).unwrap();
    linked.mark(library, Scope::External);
    worker.secret_cycle(&library.id);
    worker.lifted_cycle(&library.id);
    assert_eq!(line.take(), []);
    linked.mark(library, Scope::Internal);
    worker.secret_cycle(&library.id);
    worker.lifted_cycle(&library.id);
    let sent = line.take();
    let kinds: Vec<_> = sent
        .iter()
        .map(|(to, sent)| match sent {
            Sent::Secret(_) => ("secret", *to),
            Sent::Lifted(message) => (message.body.as_str(), *to),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(kinds, [("secret", birch), ("hello", birch)]);
}

/// Its home is elsewhere, so this computer need not be in both networks to write there.
#[test]
fn what_waits_for_a_copy_is_not_held_for_a_network_this_computer_is_not_in() {
    let (linked, _) = porch();
    let (garden, library) = (&linked.garden, &linked.library);
    linked.leave(library);
    let (pusher, _) = worker(&linked, garden);
    let stopped = pusher.audience.stopped(&garden.id, &library.id);
    assert_eq!(stopped, Ok(false));
}

#[test]
fn someone_removed_from_the_other_network_is_named_as_ended() {
    let (linked, [cedar, birch]) = porch();
    let (garden, library) = (&linked.garden, &linked.library);
    let mut store = linked.store(library);
    store
        .remove(&library.key, &birch.to_string(), now())
        .unwrap();
    let (mut worker, line) = worker(&linked, garden);
    worker.participant_cycle(&garden.id);
    let sent = line.take();
    assert_eq!(sent.len(), 1, "no card for them");
    let push = pushed(&sent[0]);
    assert_eq!(sent[0].0, cedar);
    assert_eq!(push.shared.as_ref().unwrap().ended, [birch.to_string()]);
}

/// Whoever its founder has no card for yet keeps only that room waiting.
#[test]
fn a_shared_room_that_waits_for_a_card_holds_up_no_other() {
    let (linked, [cedar, birch]) = porch();
    let (garden, library) = (&linked.garden, &linked.library);
    let larch = linked.member(library, "larch");
    let mut rooms = RoomStore::open(&linked.folder.join("rooms.db")).unwrap();
    let belongs = Belongs {
        network: &garden.id,
        shared_with: Some(&library.id),
    };
    rooms
        .create_room("attic", "maple", "Attic", now(), belongs)
        .unwrap();
    let own = garden.own().to_string();
    for inside in [&cedar, &larch] {
        rooms
            .add_participant("attic", &garden.id, "maple", &own, &inside.to_string())
            .unwrap();
    }
    let (mut worker, line) = worker(&linked, garden);
    worker.participant_cycle(&garden.id);
    let sent = line.take();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0], (cedar, Sent::Cards(vec![birch.to_string()])));
    assert_eq!(pushed(&sent[1]).room, "porch");

    linked.show(library, garden, &larch);
    worker.participant_cycle(&garden.id);
    let sent = line.take();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0], (cedar, Sent::Cards(vec![larch.to_string()])));
    assert_eq!(pushed(&sent[1]).room, "attic");
}

/// Signs, as the founder of the garden, whose room it is, a hide of what the home said first there.
fn hide(linked: &Linked) -> String {
    use radio_link::moderation::{Act, SharedMessage, linked_secret, room_name};
    let garden = &linked.garden;
    let own = garden.own().to_string();
    let rooms = RoomStore::open(&linked.folder.join("rooms.db")).unwrap();
    let secret = rooms.room_secret(&garden.id, "porch").unwrap().unwrap();
    let held = rooms.numbered(&garden.id, &own, "porch", 1);
    let held = held.unwrap().unwrap();
    let room = room_name(&secret, &garden.id, &own, "porch");
    let message = SharedMessage {
        secret: &linked_secret(&secret, &linked.library.id),
        home: &room,
        room: "porch",
        seq: 1,
        author: &room,
        kind: held.kind,
        sent_at: held.sent_at,
        body: &held.body,
    }
    .hash();
    let act = Act::Hide {
        room,
        seq: 1,
        message,
    };
    let record = linked.store(garden).moderate(&garden.key, act);
    record.unwrap().id()
}

#[test]
fn a_hide_counts_for_both_networks_and_its_undo_sends_both_the_message() {
    let (linked, [cedar, birch]) = porch();
    let (garden, library) = (&linked.garden, &linked.library);
    let record = hide(&linked);
    let mut workers = vec![];
    for (side, to) in [(garden, cedar), (library, birch)] {
        let (mut worker, line) = worker(&linked, side);
        worker.participant_cycle(&side.id);
        worker.lifted_cycle(&side.id);
        let sent = line.take();
        assert_eq!(sent.len(), 2, "the cards and the room: {sent:?}");
        let message = &pushed(&sent[1]).messages[0];
        assert_eq!(message.body, "A moderator hid this message.");
        assert_eq!(message.author, "Hidden");
        workers.push((side, to, worker, line));
    }
    let undo = radio_link::moderation::Act::Lift { record };
    let mut store = linked.store(garden);
    store.moderate(&garden.key, undo).unwrap();
    for (side, to, worker, line) in &mut workers {
        worker.lifted_cycle(&side.id);
        let sent = line.take();
        let [(key, Sent::Lifted(message))] = &sent[..] else {
            panic!("not one lifted message: {sent:?}")
        };
        assert_eq!((key, message.body.as_str()), (&*to, "hello"));
    }
}

/// The library's members get nothing the garden's records may hide, and what they are owed later.
#[test]
fn a_shared_room_waits_while_the_records_of_its_own_network_can_not_be_read() {
    let (linked, [_, birch]) = porch();
    let library = &linked.library;
    let mut rooms = RoomStore::open(&linked.folder.join("rooms.db")).unwrap();
    rooms
        .create_room("shed", "maple", "Shed", now(), &library.id)
        .unwrap();
    let own = library.own().to_string();
    rooms
        .add_participant("shed", &library.id, "maple", &own, &birch.to_string())
        .unwrap();
    let (mut worker, line) = worker(&linked, library);
    let garden = linked.folder.join("networks");
    let garden = garden.join(format!("{}.db", linked.garden.id));
    let garden = rusqlite::Connection::open(garden).unwrap();
    let rename = |from: &str, to: &str| {
        let rename = format!("ALTER TABLE {from} RENAME TO {to}");
        garden.execute_batch(&rename).unwrap();
    };
    rename("moderation", "away");
    worker.participant_cycle(&library.id);
    let sent = line.take();
    assert_eq!(sent.len(), 1, "only the library's own room: {sent:?}");
    assert_eq!(pushed(&sent[0]).room, "shed");
    rename("away", "moderation");
    worker.participant_cycle(&library.id);
    assert_eq!(line.take().len(), 2);

    let member = birch.to_string();
    let store = &mut worker.store;
    store.stand_ins_sending(&member, "porch", &[1]).unwrap();
    rename("moderation", "away");
    worker.lifted_cycle(&library.id);
    assert_eq!(line.take(), []);
    rename("away", "moderation");
    worker.lifted_cycle(&library.id);
    assert_eq!(line.take().len(), 1);
}

/// A computer whose marks don't count the link answers as if the room were not there.
#[test]
fn a_lifted_message_of_a_refused_room_holds_back_no_other_rooms() {
    let (linked, [cedar, _]) = porch();
    let garden = &linked.garden;
    let mut rooms = RoomStore::open(&linked.folder.join("rooms.db")).unwrap();
    rooms
        .create_room("shed", "maple", "Shed", now(), &garden.id)
        .unwrap();
    let own = garden.own().to_string();
    let member = cedar.to_string();
    rooms
        .add_participant("shed", &garden.id, "maple", &own, &member)
        .unwrap();
    let wren = Author::member("helper", "wren");
    for (room, body) in [("porch", "again"), ("shed", "spade")] {
        rooms.post(room, "maple", &wren, body, now()).unwrap();
    }
    let (mut worker, line) = worker(&linked, garden);
    worker.participant_cycle(&garden.id);
    let store = &mut worker.store;
    store.stand_ins_sending(&member, "porch", &[1, 2]).unwrap();
    store.stand_ins_sending(&member, "shed", &[1]).unwrap();
    line.take();
    line.no_porch.store(true, Ordering::Relaxed);
    let bodies = || -> Vec<String> {
        let lifted = line.take().into_iter().map(|(_, sent)| match sent {
            Sent::Lifted(message) => message.body,
            other => panic!("{other:?}"),
        });
        lifted.collect()
    };
    worker.lifted_cycle(&garden.id);
    assert_eq!(bodies(), ["hello", "spade"]);
    worker.lifted_cycle(&garden.id);
    assert_eq!(bodies(), [""; 0], "the room waits its time");
    assert!(worker.lifted_refused.is_empty());

    let refused = (cedar, "porch".to_owned());
    let waiting = worker.lifted_rooms_refused.get_mut(&refused);
    waiting.unwrap().next = Instant::now();
    worker.lifted_cycle(&garden.id);
    assert_eq!(bodies(), ["hello"]);
    let waiting = worker.lifted_rooms_refused.get_mut(&refused).unwrap();
    assert_eq!(waiting.delay, FIRST_BACKOFF * 2);
    waiting.next = Instant::now();
    line.no_porch.store(false, Ordering::Relaxed);
    worker.lifted_cycle(&garden.id);
    assert_eq!(bodies(), ["hello", "again"]);
    assert!(worker.lifted_rooms_refused.is_empty());
}

/// Each of the person's computers gets their own rooms, and a shared one only who is in it.
#[test]
fn the_personal_link_carries_a_shared_room_to_its_participants_alone() {
    let mut homes = Homes::porch();
    let home = homes.home.clone();
    homes.open("create_room", "yard", &home, None);
    let [birch, cedar] = ["birch", "cedar"].map(|name| homes.computer(name));
    let larch = homes.gardener("larch");
    for inside in [&birch, &larch] {
        homes.invite("porch", inside).unwrap();
    }
    let everywhere = |homes: &mut Homes| {
        for room in ["attic", "porch", "yard"] {
            let said = homes.says(room, "helper", None).unwrap();
            assert!(said.seq.is_some(), "{room}");
        }
    };
    everywhere(&mut homes);
    let (mut worker, line) = personal(&homes);
    let mut rooms = || {
        worker.cycle();
        let sent = line.take();
        assert!(sent.iter().all(|(to, _)| [birch, cedar].contains(to)));
        let to = |computer| {
            let mine = sent.iter().filter(move |(to, _)| *to == computer);
            mine.map(|(_, sent)| match sent {
                Sent::Cards(shown) => shown.join(" "),
                Sent::Push(push) => push.room.clone(),
                other => panic!("over the personal link: {other:?}"),
            })
            .collect::<Vec<_>>()
        };
        ([to(birch), to(cedar)], sent.clone())
    };
    let ([to_birch, to_cedar], sent) = rooms();
    assert_eq!(to_birch, ["attic", &larch.to_string(), "porch", "yard"]);
    assert_eq!(to_cedar, ["attic", "yard"]);
    let porch = sent.iter().find_map(|(_, sent)| match sent {
        Sent::Push(push) if push.room == "porch" => Some(push),
        _ => None,
    });
    let porch = porch.unwrap();
    let share = PushedShare {
        network: homes.garden.clone(),
        theirs: false,
        ended: vec![],
    };
    assert_eq!(porch.shared.as_ref(), Some(&share));
    let inside = [homes.own.clone(), birch.to_string(), larch.to_string()];
    assert_eq!(porch.participants.as_ref().unwrap().keys, inside);
    assert_eq!(rooms().1, []);

    // Refused, as by a shared computer, it holds up no other room.
    line.refuses.store(true, Ordering::Relaxed);
    everywhere(&mut homes);
    assert_eq!(
        rooms().0,
        [vec!["attic", "porch", "yard"], vec!["attic", "yard"]]
    );
    line.refuses.store(false, Ordering::Relaxed);

    // Nor does one there is no space for, or whose network's store can't be read there.
    for reason in [ROOM_STORE, NO_ROOM] {
        let (mut worker, line) = personal(&homes);
        *line.refuses_shared.lock().unwrap() = Some(reason);
        everywhere(&mut homes);
        worker.cycle();
        let sent = line.take();
        let went = |computer| {
            let mine = sent.iter().filter(move |(to, _)| *to == computer);
            mine.filter_map(|(_, sent)| match sent {
                Sent::Push(push) => Some(push.room.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
        };
        assert_eq!(went(birch), ["attic", "porch", "yard"], "{reason}");
        assert_eq!(went(cedar), ["attic", "yard"], "{reason}");
    }

    homes.removes("porch", &birch);
    everywhere(&mut homes);
    let (mut worker, line) = personal(&homes);
    worker.cycle();
    let sent = line.take();
    let rooms = sent.iter().map(|sent| pushed(sent).room.as_str());
    assert!(rooms.clone().count() == 4 && rooms.clone().all(|room| room != "porch"));

    homes.unlink();
    for room in ["attic", "yard"] {
        homes.says(room, "helper", None).unwrap();
    }
    let (mut worker, line) = personal(&homes);
    worker.cycle();
    let sent = line.take();
    assert_eq!(sent.len(), 4);
    assert!(sent.iter().all(|sent| pushed(sent).shared.is_none()));
}

/// The garden's moderators decide for its room, whichever link it goes over; the person's own network
/// has none.
#[test]
fn a_hide_in_a_linked_networks_room_holds_over_the_personal_link() {
    let mut homes = Homes::porch();
    let (home, garden) = (homes.home.clone(), homes.garden.clone());
    homes.open("create_room", "shed", &garden, Some(&home));
    let birch = homes.computer("birch");
    for room in ["porch", "shed"] {
        homes.invite(room, &birch).unwrap();
        homes.says(room, "helper", None).unwrap();
    }
    let mut hide = |network: &str, room: &str| {
        homes.server.dispatch(serde_json::json!({
            "v":1,"op":"network_moderate","network":network,
            "act":{"kind":"hide","room":room,"seq":1}
        }))
    };
    let refused = hide(&home, "porch").unwrap_err();
    assert_eq!(refused, "the personal network has no moderators");
    assert_eq!(hide(&home, "shed").unwrap_err(), refused);
    hide(&garden, "shed").unwrap();
    let (mut worker, line) = personal(&homes);
    worker.cycle();
    let bodies: Vec<_> = (line.take().iter())
        .filter_map(|(_, sent)| match sent {
            Sent::Push(push) => Some((push.room.clone(), push.messages[0].body.clone())),
            _ => None,
        })
        .collect();
    let expected = [
        ("porch", "In the porch"),
        ("shed", "A moderator hid this message."),
    ];
    assert_eq!(
        bodies,
        expected.map(|(room, body)| (room.into(), body.into()))
    );
}

/// A rate or a full store there is for all of a network's rooms.
#[test]
fn another_persons_computer_that_takes_nothing_now_waits_with_all_its_rooms() {
    let (linked, [cedar, _]) = porch();
    let (mut worker, line) = worker(&linked, &linked.garden);
    *line.refuses_shared.lock().unwrap() = Some(ROOM_STORE);
    worker.participant_cycle(&linked.garden.id);
    assert!(worker.refused.is_empty());
    assert!(worker.failures.contains_key(&cedar));
}
