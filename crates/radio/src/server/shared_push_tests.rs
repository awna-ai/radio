//! What a home in two linked networks sends of a room the two share: over each network's link, to its
//! own members, with the cards that show who else is in it first.
use super::*;
use crate::server::room_cache::NetworkCache;
use crate::server::shared_links::tests::{Alone, Linked, Side, now};
use crate::server::tests::shared_personal_tests::{Homes, hides, moderates};
use radio_link::{
    SecretKey,
    fleet_db::{FleetDb, Role, Scope},
    moderation::{Act, ModerationRecord},
};
use radio_rooms::{Author, Belongs};

#[derive(Clone, Debug, PartialEq)]
enum Sent {
    /// Whom the cards show.
    Cards(Vec<String>),
    /// The names in the records, none for a vouch taken back.
    Names(Vec<Option<String>>),
    Push(Box<RoomPush>),
    Secret(RoomSecret),
    Moderation(SharedModeration),
    Lifted(LiftedMessage),
}

/// A line that notes what is sent, to whom, and answers as a computer that takes it all, or as told.
#[derive(Clone, Default)]
struct Noted {
    sent: Arc<Mutex<Vec<(EndpointId, Sent)>>>,
    /// Whether cards are kept.
    keeps_none: Arc<AtomicBool>,
    /// Whether names are kept.
    keeps_no_names: Arc<AtomicBool>,
    /// Whether the connection ends when names are handed over.
    ends_at_names: Arc<AtomicBool>,
    /// Whether rooms are refused.
    refuses: Arc<AtomicBool>,
    /// What a room shared with a linked network is refused with.
    refuses_shared: Arc<Mutex<Option<&'static str>>>,
    /// What a room's secret is refused with.
    refuses_secrets: Arc<Mutex<Option<&'static str>>>,
    /// How moderation records are answered; taken for none.
    keeps_no_record: Arc<Mutex<Option<&'static str>>>,
    /// Whether moderation records are answered late.
    slow: Arc<AtomicBool>,
    /// Whether a lifted message of `porch` is answered as of a room that isn't there.
    no_porch: Arc<AtomicBool>,
    /// Who isn't connected.
    off: Arc<Mutex<HashSet<EndpointId>>>,
    /// Whose connections end when the next lifted message is sent, which fails then.
    ends_at_lifted: Arc<Mutex<Vec<EndpointId>>>,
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
    fn connected(&self, key: &EndpointId) -> bool {
        !self.ends_at_names.load(Ordering::Relaxed) && !self.off.lock().unwrap().contains(key)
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
    fn names(&self, key: EndpointId, names: &[Record]) -> Result<bool, &'static str> {
        let said = names.iter().map(|record| match record {
            Record::Name(record) => Some(record.body.name.clone()),
            Record::Vouch(record) => record.body.name.clone(),
        });
        self.note(key, Sent::Names(said.collect()));
        if self.ends_at_names.load(Ordering::Relaxed) {
            return Err(BAD_REPLY);
        }
        Ok(!self.keeps_no_names.load(Ordering::Relaxed))
    }
    fn secret(&self, key: EndpointId, secret: &RoomSecret) -> Result<(), &'static str> {
        self.note(key, Sent::Secret(secret.clone()));
        self.refuses_secrets.lock().unwrap().map_or(Ok(()), Err)
    }
    fn moderation(
        &self,
        key: EndpointId,
        moderation: &SharedModeration,
    ) -> Result<(), &'static str> {
        self.note(key, Sent::Moderation(moderation.clone()));
        if self.slow.load(Ordering::Relaxed) {
            std::thread::sleep(SLOW + Duration::from_millis(50));
        }
        self.keeps_no_record.lock().unwrap().map_or(Ok(()), Err)
    }
    fn lifted(&self, key: EndpointId, message: &LiftedMessage) -> Result<(), &'static str> {
        self.note(key, Sent::Lifted(message.clone()));
        let ends = std::mem::take(&mut *self.ends_at_lifted.lock().unwrap());
        if !ends.is_empty() {
            self.off.lock().unwrap().extend(ends);
            return Err(BAD_REPLY);
        }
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
        handed: HashMap::new(),
        handed_refused: HashMap::new(),
        forgot_secrets: false,
        went_back: HashMap::new(),
        told: HashMap::new(),
        carded: HashMap::new(),
        named: HashMap::new(),
        names_refused: HashMap::new(),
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

/// The porch with a named birch, whose key this is.
fn named_porch() -> (Linked, EndpointId, radio_link::SecretKey) {
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let cedar = linked.member(garden, "cedar");
    let key = radio_link::SecretKey::generate();
    let birch = linked.admit(library, "birch", &key);
    linked.porch(&[&cedar, &birch]);
    linked.show(library, garden, &birch);
    linked.call(library, &key, (1, "Birch"), true);
    (linked, cedar, key)
}

fn names(said: &[&str]) -> Sent {
    Sent::Names(said.iter().map(|name| Some((*name).to_owned())).collect())
}

/// What birch writes in the porch.
fn birch_says(linked: &Linked, birch: &radio_link::SecretKey, nth: u32) {
    let mut rooms = RoomStore::open(&linked.folder.join("rooms.db")).unwrap();
    let rate = radio_rooms::Rate {
        minute: 20,
        day: 600,
    };
    let (birch, own) = (birch.public().to_string(), linked.garden.own().to_string());
    let wren = Author::member("helper", "wren");
    let id = format!("{nth:032x}");
    let at = now();
    rooms
        .post_from_participant(
            "porch",
            &linked.library.id,
            "maple",
            &birch,
            &id,
            "elsewhere",
            &wren,
            "hi",
            at,
            at,
            &own,
            rate,
            false,
        )
        .unwrap();
}

#[test]
fn the_names_go_after_the_cards_and_before_the_room_and_once() {
    let (linked, cedar, birch) = named_porch();
    let garden = &linked.garden;
    let (mut worker, line) = worker(&linked, garden);
    worker.participant_cycle(&garden.id);
    let sent = line.take();
    let card = Sent::Cards(vec![birch.public().to_string()]);
    assert_eq!(sent[0], (cedar, card.clone()));
    assert_eq!(sent[1], (cedar, names(&["Birch", "Birch"])));
    assert_eq!(pushed(&sent[2]).messages.len(), 1);
    assert_eq!(sent.len(), 3);
    birch_says(&linked, &birch, 1);
    worker.participant_cycle(&garden.id);
    assert_eq!(line.take().len(), 1, "it holds those");

    // A new name, and the vouch taken back, go with the next push that names whom they are of.
    linked.call(&linked.library, &birch, (2, "Reader"), false);
    let mut store = linked.store(&linked.library);
    let key = &linked.library.key;
    store
        .vouch(key, &birch.public().to_string(), None, now())
        .unwrap();
    worker.participant_cycle(&garden.id);
    assert_eq!(line.take(), []);
    birch_says(&linked, &birch, 2);
    worker.participant_cycle(&garden.id);
    let sent = line.take();
    let changed = Sent::Names(vec![Some("Reader".into()), None]);
    assert_eq!(sent[0], (cedar, changed));
    assert_eq!((sent.len(), pushed(&sent[1]).messages.len()), (2, 1));

    // One that lost its store is handed both again.
    line.refuses.store(true, Ordering::Relaxed);
    birch_says(&linked, &birch, 3);
    worker.participant_cycle(&garden.id);
    line.take();
    line.refuses.store(false, Ordering::Relaxed);
    worker.refused.clear();
    worker.participant_cycle(&garden.id);
    let sent = line.take();
    assert_eq!((sent.len(), &sent[0].1), (3, &card));
}

#[test]
fn the_other_networks_members_get_the_names_of_the_rooms_own() {
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let key = radio_link::SecretKey::generate();
    let cedar = linked.admit(garden, "cedar", &key);
    let birch = linked.member(library, "birch");
    linked.porch(&[&cedar, &birch]);
    linked.show(garden, library, &cedar);
    linked.call(garden, &key, (1, "Cedar"), true);
    // The home's own name in the garden is not told: birch knows it by its other key.
    linked.call(garden, &garden.key, (1, "Fern"), false);
    let (mut worker, line) = worker(&linked, library);
    worker.participant_cycle(&library.id);
    let sent = line.take();
    assert_eq!(sent[0], (birch, Sent::Cards(vec![cedar.to_string()])));
    assert_eq!(sent[1], (birch, names(&["Cedar", "Cedar"])));
    assert_eq!((sent.len(), pushed(&sent[2]).messages.len()), (3, 1));
}

/// A participant drops them with the link, also where a name is all that shows it is made again.
#[test]
fn names_go_again_once_the_networks_are_linked_again() {
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let cedar = linked.member(garden, "cedar");
    let mut rooms = linked.porch(&[&cedar, &library.own()]);
    linked.call(library, &library.key, (1, "Fern"), false);
    let (mut worker, line) = worker(&linked, garden);
    worker.participant_cycle(&garden.id);
    let sent = line.take();
    assert_eq!(sent[0], (cedar, names(&["Fern"])), "a founder has no card");
    assert_eq!(sent.len(), 2);

    let other = linked.store(library).fleet().unwrap().unwrap();
    let entry = other.body.link_entry();
    let mut store = linked.store(garden);
    store.unlink_network(&garden.key, &entry).unwrap();
    let again = store.link_network(&garden.key, &other).unwrap();
    assert_eq!(linked.store(library).apply_linked_record(&again), Ok(true));
    let nothing = Positions {
        through: 0,
        participants: 0,
    };
    let member = cedar.to_string();
    rooms.participant_pushed(&member, "porch", nothing).unwrap();
    worker.participant_cycle(&garden.id);
    let sent = line.take();
    assert_eq!(sent[0], (cedar, names(&["Fern"])));
    assert_eq!(sent.len(), 2);
}

#[test]
fn a_room_goes_without_names_that_are_not_kept_and_they_are_tried_again_later() {
    let (linked, cedar, birch) = named_porch();
    let garden = &linked.garden;
    let (mut worker, line) = worker(&linked, garden);
    line.keeps_no_names.store(true, Ordering::Relaxed);
    worker.participant_cycle(&garden.id);
    let sent = line.take();
    assert_eq!(sent[1], (cedar, names(&["Birch", "Birch"])));
    assert_eq!((sent.len(), pushed(&sent[2]).messages.len()), (3, 1));
    assert!(worker.refused.is_empty() && worker.failures.is_empty());

    birch_says(&linked, &birch, 1);
    worker.participant_cycle(&garden.id);
    assert_eq!(line.take().len(), 1, "the names wait their time");
    worker.names_refused.get_mut(&cedar).unwrap().next = Instant::now();
    line.keeps_no_names.store(false, Ordering::Relaxed);
    birch_says(&linked, &birch, 2);
    worker.participant_cycle(&garden.id);
    let sent = line.take();
    assert_eq!((sent.len(), &sent[0].1), (2, &names(&["Birch", "Birch"])));
    assert!(worker.names_refused.is_empty());
}

/// Whoever can't be reached would lose the names if they counted as refused.
#[test]
fn names_and_the_room_both_wait_for_one_whose_connection_ends() {
    let (linked, cedar, _) = named_porch();
    let garden = &linked.garden;
    let (mut worker, line) = worker(&linked, garden);
    line.ends_at_names.store(true, Ordering::Relaxed);
    worker.participant_cycle(&garden.id);
    assert_eq!(line.take().len(), 2, "no room");
    assert!(worker.names_refused.is_empty() && worker.failures.contains_key(&cedar));
    line.ends_at_names.store(false, Ordering::Relaxed);
    worker.failures.clear();
    worker.participant_cycle(&garden.id);
    let sent = line.take();
    assert_eq!((sent.len(), &sent[0].1), (2, &names(&["Birch", "Birch"])));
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
    let act = hides_the_first(linked);
    let garden = &linked.garden;
    let record = linked.store(garden).moderate(&garden.key, act);
    record.unwrap().id()
}

/// What moderation records of the garden call `porch`.
fn porch_name(linked: &Linked) -> String {
    let garden = &linked.garden;
    let rooms = RoomStore::open(&linked.folder.join("rooms.db")).unwrap();
    let secret = rooms.room_secret(&garden.id, "porch").unwrap().unwrap();
    radio_link::moderation::room_name(&secret, &garden.id, &garden.own().to_string(), "porch")
}

fn hides_the_first(linked: &Linked) -> Act {
    use radio_link::moderation::{SharedMessage, linked_secret};
    let garden = &linked.garden;
    let own = garden.own().to_string();
    let rooms = RoomStore::open(&linked.folder.join("rooms.db")).unwrap();
    let secret = rooms.room_secret(&garden.id, "porch").unwrap().unwrap();
    let held = rooms.numbered(&garden.id, &own, "porch", 1);
    let held = held.unwrap().unwrap();
    let room = porch_name(linked);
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
    Act::Hide {
        room,
        seq: 1,
        message,
    }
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
    let undo = Act::Lift { record };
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
        let mut sent = line.take();
        sent.retain(|(_, sent)| !matches!(sent, Sent::Secret(_)));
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

/// A computer of the person's isn't in the garden either, so it is told what they are called there.
#[test]
fn the_personal_link_carries_the_names_of_a_shared_rooms_people() {
    for taken in [true, false] {
        let mut homes = Homes::porch();
        let home = homes.home.clone();
        homes.open("create_room", "yard", &home, None);
        let birch = homes.computer("birch");
        let larch = homes.gardener_called("larch", "Larch Elm");
        for inside in [&birch, &larch] {
            homes.invite("porch", inside).unwrap();
        }
        for room in ["attic", "porch", "yard"] {
            homes.says(room, "helper", None).unwrap();
        }
        let (mut worker, line) = personal(&homes);
        line.keeps_no_names.store(!taken, Ordering::Relaxed);
        worker.cycle();
        let sent = line.take();
        let card = (birch, Sent::Cards(vec![larch.to_string()]));
        assert_eq!(sent.len(), 6);
        assert_eq!(pushed(&sent[0]).room, "attic");
        assert_eq!(sent[1..3], [card, (birch, names(&["Larch Elm"]))]);
        assert_eq!(pushed(&sent[3]).room, "porch", "with its names or without");
        assert_eq!(pushed(&sent[4]).room, "yard");
        assert!(matches!(&sent[5].1, Sent::Secret(secret) if secret.room == "porch"));
        assert_eq!(worker.names_refused.is_empty(), taken);
        assert!(worker.refused.is_empty() && worker.failures.is_empty());

        // The person's own computers sign no name, and their store has none to hand the garden's people.
        let index = homes.server.fleet_db_path.clone().unwrap();
        let own = FleetDb::open_existing(&index).unwrap();
        let computers = [homes.own.clone(), birch.to_string()];
        assert_eq!(own.names_to_show(&computers), Err("not a network store"));
    }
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

/// The person's own rooms have none of it, and a computer that isn't in a shared one hears nothing.
#[test]
fn the_personal_link_carries_what_a_hide_and_its_undo_need_for_shared_rooms_alone() {
    let mut homes = Homes::porch();
    let (home, garden) = (homes.home.clone(), homes.garden.clone());
    homes.open("create_room", "shed", &garden, Some(&home));
    let [birch, cedar] = ["birch", "cedar"].map(|name| homes.computer(name));
    let larch = homes.admitted("larch");
    homes.invite("porch", &birch).unwrap();
    for inside in [&birch, &cedar, &larch.public()] {
        homes.invite("shed", inside).unwrap();
    }
    for room in ["attic", "porch", "shed"] {
        homes.says(room, "helper", None).unwrap();
    }
    let hide = hides(&homes.server, &garden, "shed", &home, 1);
    let hide = moderates(&mut homes.server, &garden, &larch, hide);
    homes.round();
    let secret = |network: &str, room: &str| {
        let secret = homes.server.store.room_secret(network, room);
        secret.unwrap().unwrap()
    };
    let porch = secret(&home, "porch");
    let shed = radio_link::moderation::linked_secret(&secret(&garden, "shed"), &home);

    let (mut worker, line) = personal(&homes);
    // What goes besides the rooms, their cards and names, in order for each computer.
    let mut besides = || {
        worker.cycle();
        let mut sent = line.take();
        sent.retain(|(_, sent)| !matches!(sent, Sent::Push(_) | Sent::Cards(_) | Sent::Names(_)));
        sent.sort_by_key(|(to, _)| *to != birch);
        sent
    };
    let given = |room: &str, secret: &str, removed: Vec<u64>| {
        Sent::Secret(RoomSecret {
            room: room.into(),
            secret: secret.into(),
            removed,
        })
    };
    let records = |records: &[&ModerationRecord], undone: &[&ModerationRecord]| {
        Sent::Moderation(SharedModeration {
            room: "shed".into(),
            records: records.iter().copied().cloned().collect(),
            undone: undone.iter().map(|record| record.id()).collect(),
        })
    };
    let hidden = records(&[&hide], &[]);
    let expected = [
        (birch, given("porch", &porch, vec![])),
        (birch, given("shed", &shed, vec![])),
        (birch, hidden.clone()),
        (cedar, given("shed", &shed, vec![])),
        (cedar, hidden),
    ];
    assert_eq!(besides(), expected);
    assert_eq!(besides(), []);

    // Undone, the message goes in place of its stand-in to whoever was sent that.
    let lift = lifts(&hide);
    moderates(&mut homes.server, &garden, &larch, lift);
    let sent = besides();
    let [birchs, cedars] = [&sent[..2], &sent[2..]];
    for (to, sent) in [(birch, birchs), (cedar, cedars)] {
        let [(first, Sent::Lifted(message)), second] = sent else {
            panic!("not a message and an undo: {sent:?}")
        };
        assert_eq!(
            (*first, message.room.as_str(), message.seq),
            (to, "shed", 1)
        );
        assert_eq!(message.body, "In the shed");
        assert_eq!(*second, (to, records(&[], &[&hide])));
    }

    // Who is left in a room is told that somebody is out of it, and what is undone goes with that again.
    homes.removes("shed", &cedar);
    let expected = [
        (birch, given("shed", &shed, vec![2])),
        (birch, records(&[], &[&hide])),
    ];
    assert_eq!(besides(), expected);

    // None of it goes once the link doesn't count.
    let hide = hides(&homes.server, &garden, "shed", &home, 1);
    moderates(&mut homes.server, &garden, &larch, hide);
    homes.unlink();
    let (mut worker, line) = personal(&homes);
    worker.cycle();
    assert_eq!(line.take(), []);
}

/// Such a room is a small part of what goes over that link.
#[test]
fn a_computer_that_takes_no_secret_gets_the_persons_rooms_all_the_same() {
    let mut homes = Homes::porch();
    let birch = homes.computer("birch");
    homes.invite("porch", &birch).unwrap();
    homes.says("porch", "helper", None).unwrap();
    let (mut worker, line) = personal(&homes);
    *line.refuses_secrets.lock().unwrap() = Some(BAD_REPLY);
    worker.cycle();
    assert_eq!(line.take().len(), 2, "the room and its secret");
    homes.says("attic", "helper", None).unwrap();
    worker.cycle();
    let sent = line.take();
    assert_eq!(sent.len(), 1, "the secret waits its time");
    assert_eq!(pushed(&sent[0]).room, "attic");
    assert!(worker.failures.is_empty());
}

#[test]
fn a_lifted_message_waits_until_the_persons_computer_is_connected() {
    let mut homes = Homes::porch();
    let (home, garden) = (homes.home.clone(), homes.garden.clone());
    homes.open("create_room", "shed", &garden, Some(&home));
    let larch = homes.admitted("larch");
    let mut both = ["birch", "cedar"].map(|name| homes.computer(name));
    // As the worker takes them.
    both.sort_by_key(ToString::to_string);
    let [first, second] = both;
    for inside in &both {
        homes.invite("shed", inside).unwrap();
    }
    homes.says("shed", "helper", None).unwrap();
    let hide = hides(&homes.server, &garden, "shed", &home, 1);
    let hide = moderates(&mut homes.server, &garden, &larch, hide);
    homes.round();
    let (mut worker, line) = personal(&homes);
    worker.cycle();
    moderates(&mut homes.server, &garden, &larch, lifts(&hide));
    line.take();

    line.off.lock().unwrap().extend(both);
    assert!(!worker.cycle());
    assert_eq!(line.take(), [], "nothing is dialed for it");

    // Nor is anybody whose connection ended since the turn began.
    line.off.lock().unwrap().clear();
    line.ends_at_lifted.lock().unwrap().extend(both);
    let lifted = |line: &Noted| -> Vec<EndpointId> {
        let sent = line.take().into_iter();
        let lifted = sent.filter(|(_, sent)| matches!(sent, Sent::Lifted(_)));
        lifted.map(|(to, _)| to).collect()
    };
    assert!(!worker.cycle());
    assert_eq!(lifted(&line), [first]);
    assert_eq!(worker.lifted_refused[&first].delay, FIRST_BACKOFF);
    assert!(!worker.lifted_refused.contains_key(&second));

    // That one waits, longer each time, and neither the other nor the person's own rooms do.
    line.off.lock().unwrap().clear();
    worker.lifted_refused.get_mut(&first).unwrap().next = Instant::now();
    line.ends_at_lifted.lock().unwrap().push(first);
    worker.cycle();
    assert_eq!(lifted(&line), both);
    assert_eq!(worker.lifted_refused[&first].delay, FIRST_BACKOFF * 2);
    line.off.lock().unwrap().clear();
    homes.says("attic", "helper", None).unwrap();
    worker.cycle();
    let sent = line.take();
    let rooms = sent
        .iter()
        .filter(|(_, sent)| matches!(sent, Sent::Push(_)));
    assert_eq!(rooms.count(), 2, "attic, to both");
    assert!((sent.iter()).all(|(_, sent)| !matches!(sent, Sent::Lifted(_))));
    assert!(worker.failures.is_empty());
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

/// `porch` with larch in it too, a moderator of the garden.
struct Moderated {
    linked: Linked,
    larch: SecretKey,
    cedar: EndpointId,
    birch: EndpointId,
}

impl Moderated {
    fn new() -> Self {
        Self::with(&SecretKey::generate())
    }

    /// The same with birch's own key.
    fn with(birch: &SecretKey) -> Self {
        let linked = Linked::new();
        let (garden, library) = (&linked.garden, &linked.library);
        let larch = SecretKey::generate();
        linked.admit(garden, "larch", &larch);
        let cedar = linked.member(garden, "cedar");
        let birch = linked.admit(library, "birch", birch);
        linked.porch(&[&cedar, &birch, &larch.public()]);
        linked.show(library, garden, &birch);
        linked.show(garden, library, &cedar);
        linked.show(garden, library, &larch.public());
        let moderated = Self {
            linked,
            larch,
            cedar,
            birch,
        };
        moderated.names(&moderated.larch.public(), true);
        moderated
    }

    /// The garden's founder, the home, names a moderator or takes the role back, and the library hears.
    fn names(&self, moderator: &EndpointId, add: bool) {
        let garden = &self.linked.garden;
        let mut store = self.linked.store(garden);
        let key = moderator.to_string();
        store
            .change_role(&garden.key, &key, Role::Moderator, add)
            .unwrap();
        let mut library = self.linked.store(&self.linked.library);
        assert_eq!(library.apply_linked_record(&self.record()), Ok(true));
    }

    fn record(&self) -> FleetRecord {
        let store = self.linked.store(&self.linked.garden);
        store.fleet().unwrap().unwrap()
    }

    /// An act of the garden's as larch signs it, that its members hold.
    fn by_larch(&self, act: Act) -> ModerationRecord {
        let garden = &self.linked.garden;
        let record = sign(&self.larch, &garden.id, act);
        let mut store = self.linked.store(garden);
        let kept = store.apply_moderation(&record, &self.larch.public());
        assert_eq!(kept, Ok(true));
        record
    }

    /// The same by its founder, on the home.
    fn by_home(&self, act: Act) -> ModerationRecord {
        let garden = &self.linked.garden;
        let mut store = self.linked.store(garden);
        store.moderate(&garden.key, act).unwrap()
    }

    fn hides(&self) -> Act {
        hides_the_first(&self.linked)
    }

    fn mutes(&self, subject: &EndpointId, after: u64) -> Act {
        Act::Mute {
            room: porch_name(&self.linked),
            subject: subject.to_string(),
            after,
        }
    }

    /// A mute of `subject` as one of the linked network's.
    fn mutes_linked(&self, subject: &str, after: u64) -> Act {
        let garden = &self.linked.garden;
        let rooms = RoomStore::open(&self.linked.folder.join("rooms.db")).unwrap();
        let secret = rooms.room_secret(&garden.id, "porch").unwrap().unwrap();
        let linked = radio_link::moderation::linked_secret(&secret, &self.linked.library.id);
        let room = porch_name(&self.linked);
        Act::MuteLinked {
            subject: radio_link::moderation::linked_subject(&linked, &room, subject),
            room,
            after,
        }
    }

    /// Who is muted on the home, and after which number.
    fn muted_at_home(&self) -> Vec<(String, u64)> {
        let rooms = RoomStore::open(&self.linked.folder.join("rooms.db")).unwrap();
        muted(
            &rooms,
            &self.linked.store(&self.linked.garden),
            &self.linked.garden.id,
        )
    }

    /// The library's worker once birch holds `porch` and its secret, and its line.
    fn told(&self) -> (Pusher, Noted) {
        let library = &self.linked.library;
        let (mut worker, line) = worker(&self.linked, library);
        worker.participant_cycle(&library.id);
        worker.secret_cycle(&library.id);
        line.take();
        (worker, line)
    }
}

/// Who is muted in `porch` and after which number, by the records of `network`.
fn muted(rooms: &RoomStore, members: &FleetDb, network: &str) -> Vec<(String, u64)> {
    let mutes = super::super::mutes::room_mutes(rooms, members, network, "porch").unwrap();
    for key in rooms.everyone("porch").unwrap() {
        let muted = super::super::mutes::is_muted(rooms, members, network, "porch", &key);
        assert_eq!(muted, Ok(mutes.iter().any(|(subject, _)| *subject == key)));
    }
    mutes
}

fn sign(key: &SecretKey, network: &str, act: Act) -> ModerationRecord {
    static NONCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let body = radio_link::moderation::ModerationBody {
        network: network.into(),
        signer: key.public().to_string(),
        nonce: format!("{nonce:032x}"),
        act,
    };
    radio_link::moderation::sign(body, key)
}

fn lifts(record: &ModerationRecord) -> Act {
    Act::Lift {
        record: record.id(),
    }
}

/// What the worker hands over in one turn, as the records and the ids of those undone in each message.
#[track_caller]
fn handed(
    worker: &mut Pusher,
    line: &Noted,
    to: &EndpointId,
) -> Vec<(Vec<ModerationRecord>, Vec<String>)> {
    let Audience::Participants { network, .. } = &worker.audience else {
        unreachable!()
    };
    let network = network.clone();
    worker.moderation_cycle(&network);
    let of = |(key, sent)| match sent {
        Sent::Moderation(moderation) => {
            assert_eq!((&key, moderation.room.as_str()), (to, "porch"));
            (moderation.records, moderation.undone)
        }
        other => panic!("not records: {other:?}"),
    };
    line.take().into_iter().map(of).collect()
}

#[test]
fn the_linked_networks_members_get_what_was_moderated_once_they_have_the_rooms_secret() {
    let room = Moderated::new();
    let (garden, library) = (&room.linked.garden, &room.linked.library);
    let hide = room.by_larch(room.hides());
    let mute = room.by_larch(room.mutes(&room.cedar, 1));
    let (mut worker_, line) = worker(&room.linked, library);
    worker_.participant_cycle(&library.id);
    line.take();
    let hands = |worker_: &mut Pusher| handed(worker_, &line, &room.birch);
    assert_eq!(
        hands(&mut worker_),
        [],
        "it couldn't tell what they are about"
    );
    worker_.secret_cycle(&library.id);
    line.take();
    let both = (vec![hide.clone(), mute.clone()], vec![]);
    assert_eq!(hands(&mut worker_), [both]);
    assert_eq!(hands(&mut worker_), [], "it has those");
    room.by_larch(lifts(&hide));
    assert_eq!(hands(&mut worker_), [(vec![], vec![hide.id()])]);
    // The secret goes again to one that may have lost the room, and what stands with it.
    worker_.store.forget_sent_secrets(&library.id).unwrap();
    worker_.secret_cycle(&library.id);
    line.take();
    assert_eq!(hands(&mut worker_), [(vec![mute], vec![hide.id()])]);

    // The garden's own have their network's records.
    let (mut own, line) = worker(&room.linked, garden);
    own.participant_cycle(&garden.id);
    own.secret_cycle(&garden.id);
    line.take();
    own.moderation_cycle(&garden.id);
    assert_eq!(line.take(), []);
}

/// Only who is in the room can sign for it, so a signer who isn't among its participants is the home.
#[test]
fn nothing_handed_to_the_linked_network_has_the_homes_key_in_the_rooms_own() {
    let room = Moderated::new();
    let home = room.linked.garden.own();
    let (mut worker, line) = room.told();
    room.by_home(room.hides());
    room.by_home(room.mutes(&room.cedar, 1));
    let own = room.by_home(room.mutes(&room.larch.public(), 1));
    room.by_home(lifts(&own));
    assert_eq!(handed(&mut worker, &line, &room.birch), []);
    let hide = room.by_larch(room.hides());
    room.by_home(lifts(&hide));
    let sent = handed(&mut worker, &line, &room.birch);
    assert_eq!(sent, [(vec![], vec![hide.id()])], "undone, not by whom");

    // A home that isn't the founder can be muted by any moderator there.
    let mute = sign(&room.larch, &room.linked.garden.id, room.mutes(&home, 0));
    let index = room.linked.folder.join("fleet.db");
    let path = radio_link::fleet_db::network_store_path(&index, &room.linked.garden.id).unwrap();
    rusqlite::Connection::open(path)
        .unwrap()
        .execute(
            "INSERT INTO moderation (id, kind, room, target, signer, record, after)
            VALUES (?1, 'mute', ?2, ?3, ?4, ?5, 0)",
            [
                mute.id(),
                porch_name(&room.linked),
                home.to_string(),
                room.larch.public().to_string(),
                serde_json::to_string(&mute).unwrap(),
            ],
        )
        .unwrap();
    assert_eq!(handed(&mut worker, &line, &room.birch), []);
    room.by_home(lifts(&mute));
    assert_eq!(handed(&mut worker, &line, &room.birch), []);
}

/// It would look there like the home's own.
#[test]
fn what_somebody_who_never_was_in_the_room_signed_is_not_handed_over() {
    let room = Moderated::new();
    let garden = &room.linked.garden;
    let aspen = SecretKey::generate();
    room.linked.admit(garden, "aspen", &aspen);
    room.names(&aspen.public(), true);
    let hide = sign(&aspen, &garden.id, room.hides());
    let mut store = room.linked.store(garden);
    assert_eq!(store.apply_moderation(&hide, &aspen.public()), Ok(true));
    let (mut worker, line) = room.told();
    assert_eq!(handed(&mut worker, &line, &room.birch), []);
}

#[test]
fn only_what_the_linked_network_can_check_is_handed_over() {
    let room = Moderated::new();
    let garden = &room.linked.garden;
    let aspen = room.linked.member(garden, "aspen");
    let hide = room.by_larch(room.hides());
    let unknown = room.by_larch(room.mutes(&aspen, 1));
    let mute = room.by_larch(room.mutes(&room.cedar, 1));
    let (mut worker, line) = room.told();
    let hands = |worker: &mut Pusher| handed(worker, &line, &room.birch);
    let known = || (vec![hide.clone(), mute.clone()], vec![]);
    assert_eq!(hands(&mut worker), [known()], "aspen never was in the room");
    // What a former moderator signed can't be checked there; the role given back, it goes.
    room.names(&room.larch.public(), false);
    assert_eq!(hands(&mut worker), []);
    room.names(&room.larch.public(), true);
    assert_eq!(hands(&mut worker), [known()]);
    let mut rooms = RoomStore::open(&room.linked.folder.join("rooms.db")).unwrap();
    let (own, key) = (garden.own().to_string(), aspen.to_string());
    rooms
        .add_participant("porch", &garden.id, "maple", &own, &key)
        .unwrap();
    let library = &room.linked.library;
    worker.participant_cycle(&library.id);
    line.take();
    assert_eq!(hands(&mut worker), [], "no card shows birch who aspen is");
    room.linked.show(garden, library, &aspen);
    worker.refused.clear();
    worker.participant_cycle(&library.id);
    line.take();
    let all = (vec![hide.clone(), unknown, mute.clone()], vec![]);
    assert_eq!(hands(&mut worker), [all]);
}

#[test]
fn nothing_goes_while_somebody_came_into_the_room_whom_the_participant_was_not_shown() {
    let room = Moderated::new();
    let (garden, library) = (&room.linked.garden, &room.linked.library);
    room.by_larch(room.hides());
    let (worker, _line) = room.told();
    let to = worker.store.handed_to(worker.over(&library.id), "maple");
    let [(name, birch, shown)] = &to.unwrap()[..] else {
        panic!("not birch alone")
    };
    assert_eq!((name.as_str(), birch), ("porch", &room.birch.to_string()));
    let page = || {
        let now = worker.moderated(&library.id, name, *shown).unwrap();
        worker.handed_page(&library.id, name, 0, &now.unwrap())
    };
    assert!(page().unwrap().is_some());
    let aspen = room.linked.member(garden, "aspen").to_string();
    let mut rooms = RoomStore::open(&room.linked.folder.join("rooms.db")).unwrap();
    rooms
        .add_participant(
            "porch",
            &garden.id,
            "maple",
            &garden.own().to_string(),
            &aspen,
        )
        .unwrap();
    assert!(page().unwrap().is_none());
}

#[test]
fn an_undo_is_told_also_of_what_a_former_moderator_did() {
    let room = Moderated::new();
    let hide = room.by_larch(room.hides());
    let (mut worker, line) = room.told();
    assert_eq!(handed(&mut worker, &line, &room.birch).len(), 1);
    room.names(&room.larch.public(), false);
    room.by_home(lifts(&hide));
    let sent = handed(&mut worker, &line, &room.birch);
    assert_eq!(sent, [(vec![], vec![hide.id()])]);
}

#[test]
fn records_that_are_not_kept_wait_their_time_and_go_whole_again() {
    let room = Moderated::new();
    let library = &room.linked.library;
    room.by_larch(room.hides());
    let (mut worker, line) = room.told();
    for (answer, whole) in [
        (NOT_KEPT, false),
        (NO_ROOM, false),
        (BAD_POST, false),
        (BAD_REPLY, true),
    ] {
        *line.keeps_no_record.lock().unwrap() = Some(answer);
        assert_eq!(handed(&mut worker, &line, &room.birch).len(), 1);
        let again = handed(&mut worker, &line, &room.birch);
        assert_eq!(again, [], "{answer}: it waits");
        let rooms: Vec<_> = worker.handed_refused.keys().map(|(_, room)| room).collect();
        let expected = (!whole).then(|| "porch".to_owned());
        assert_eq!(rooms, [&expected], "{answer}");
        worker.handed_refused.clear();
    }
    *line.keeps_no_record.lock().unwrap() = None;
    room.linked.mark(library, Scope::External);
    let sent = handed(&mut worker, &line, &room.birch);
    assert_eq!(sent, [], "the link doesn't count now");
    room.linked.mark(library, Scope::Internal);
    assert_eq!(handed(&mut worker, &line, &room.birch).len(), 1);
    assert!(worker.handed_refused.is_empty());
}

#[test]
fn many_records_go_in_messages_a_link_takes() {
    let room = Moderated::new();
    for seq in 1..=SHARED_RECORDS_MAX as u64 + 3 {
        room.by_larch(Act::Hide {
            room: porch_name(&room.linked),
            seq,
            message: "7".repeat(64),
        });
    }
    let (mut worker, line) = room.told();
    let sent = handed(&mut worker, &line, &room.birch);
    let sizes: Vec<_> = sent.iter().map(|(records, _)| records.len()).collect();
    assert_eq!(sizes, [SHARED_RECORDS_MAX, 3]);
    assert_eq!(handed(&mut worker, &line, &room.birch), []);

    // A slow computer gets one message in a turn, and the next one after its wait.
    let (mut worker, line) = room.told();
    line.slow.store(true, Ordering::Relaxed);
    for part in &sent {
        let one = handed(&mut worker, &line, &room.birch);
        assert_eq!(one, std::slice::from_ref(part));
        assert_eq!(handed(&mut worker, &line, &room.birch), [], "it waits");
        worker.handed_refused.clear();
    }
    assert_eq!(handed(&mut worker, &line, &room.birch), []);

    // Slow and refused, the room waits longer than birch does, so another room gets the next turn.
    let (mut worker, line) = room.told();
    line.slow.store(true, Ordering::Relaxed);
    *line.keeps_no_record.lock().unwrap() = Some(NOT_KEPT);
    assert_eq!(handed(&mut worker, &line, &room.birch).len(), 1);
    let until = |name: Option<&str>| {
        let at = (room.birch, name.map(str::to_owned));
        worker.handed_refused[&at].next
    };
    assert!(until(Some("porch")) >= until(None) + FIRST_BACKOFF);

    // One message with a signer birch's computer doesn't know yet holds back none after it.
    let (mut worker, line) = room.told();
    *line.keeps_no_record.lock().unwrap() = Some(NOT_KEPT);
    for _ in 0..2 {
        assert_eq!(handed(&mut worker, &line, &room.birch), sent);
        assert_eq!(handed(&mut worker, &line, &room.birch), [], "it waits");
        assert_eq!(worker.handed_refused.len(), 1);
        worker.handed_refused.clear();
    }
}

/// Birch's own computer, in the library alone, with what the home's worker sent it.
struct Birch {
    alone: Alone,
    cache: NetworkCache,
    own: String,
    from: EndpointId,
}

impl Birch {
    fn new(linked: &Linked, birch: &EndpointId) -> Self {
        let alone = Alone::new(linked);
        let index = FleetDb::open(&alone.folder.join("fleet.db")).unwrap();
        let own = birch.to_string();
        let cache = NetworkCache::open(
            &alone.folder.join("rooms.db"),
            Arc::new(Mutex::new(index)),
            Arc::new(Mutex::new(alone.store())),
            linked.library.id.clone(),
            (own.clone(), "birch".into()),
            alone.links(),
        );
        Self {
            alone,
            cache,
            own,
            from: linked.library.own(),
        }
    }

    /// Takes what was sent, answering how the last of it went.
    fn takes(&self, sent: Vec<(EndpointId, Sent)>) -> Result<(), &'static str> {
        use radio_link::room::{IncomingPush, IncomingSecret, RoomCache};
        let (from, network) = (self.from, self.cache_network());
        let mut last = Ok(());
        for (_, sent) in sent {
            last = match sent {
                Sent::Cards(_) | Sent::Names(_) => Ok(()),
                Sent::Push(push) => self
                    .cache
                    .push(&IncomingPush {
                        from,
                        from_name: "maple",
                        network: &network,
                        push: &push,
                    })
                    .map(|_| ()),
                Sent::Secret(secret) => self.cache.secret(&IncomingSecret {
                    from,
                    network: &network,
                    secret: &secret,
                }),
                Sent::Moderation(moderation) => self.hands(&moderation),
                Sent::Lifted(_) => unreachable!("nothing went as a stand-in"),
            };
        }
        last
    }

    fn cache_network(&self) -> String {
        self.alone.store().fleet().unwrap().unwrap().body.id
    }

    fn hands(&self, moderation: &SharedModeration) -> Result<(), &'static str> {
        use radio_link::room::{IncomingModeration, RoomCache};
        self.cache.moderation(&IncomingModeration {
            from: self.from,
            network: &self.cache_network(),
            moderation,
        })
    }

    /// Hands these over as the home would.
    fn given(&self, records: &[&ModerationRecord]) -> Result<(), &'static str> {
        self.hands(&SharedModeration {
            room: "porch".into(),
            records: records.iter().copied().cloned().collect(),
            undone: vec![],
        })
    }

    /// Hears of a newer record of the garden, as the catch-up between linked networks brings it.
    fn learns(&self, record: &FleetRecord) {
        let mut store = self.alone.store();
        assert_eq!(store.apply_linked_record(record), Ok(true));
    }

    /// The numbers hidden here, of the first three, and who is muted after which number.
    fn shows(&self) -> (Vec<u64>, Vec<(String, u64)>) {
        let rooms = RoomStore::open(&self.alone.folder.join("rooms.db")).unwrap();
        let (members, network) = (self.alone.store(), self.cache_network());
        let hides =
            super::super::hides::classify(&rooms, &members, &network, "porch", &[1, 2, 3]).unwrap();
        let hidden = hides
            .into_iter()
            .filter(|(_, hide)| matches!(hide, super::super::hides::Hide::Hidden))
            .map(|(seq, _)| seq)
            .collect();
        (hidden, muted(&rooms, &members, &network))
    }
}

/// `porch` on the home and on birch's own computer, which has it, its secret and no record yet.
fn on_both() -> (Moderated, Birch, Pusher, Noted) {
    on_both_with(&SecretKey::generate())
}

/// The same with birch's own key.
fn on_both_with(birch: &SecretKey) -> (Moderated, Birch, Pusher, Noted) {
    let room = Moderated::with(birch);
    let computer = Birch::new(&room.linked, &room.birch);
    let library = &room.linked.library;
    let (mut worker, line) = worker(&room.linked, library);
    worker.participant_cycle(&library.id);
    worker.secret_cycle(&library.id);
    assert_eq!(computer.takes(line.take()), Ok(()));
    (room, computer, worker, line)
}

#[test]
fn a_hide_a_mute_and_their_undos_reach_what_the_linked_networks_member_was_already_sent() {
    let (room, birch, mut worker, line) = on_both();
    let library = &room.linked.library;
    let muted = |after| vec![(room.cedar.to_string(), after)];
    assert_eq!(birch.shows(), (vec![], vec![]));
    let hide = room.by_larch(room.hides());
    let mute = room.by_larch(room.mutes(&room.cedar, 1));
    let mut hands_over = || {
        worker.moderation_cycle(&library.id);
        let sent = line.take();
        assert_eq!(sent.len(), 1);
        assert_eq!(birch.takes(sent), Ok(()));
        birch.shows()
    };
    assert_eq!(hands_over(), (vec![1], muted(1)));
    room.by_home(lifts(&hide));
    assert_eq!(hands_over(), (vec![], muted(1)));
    room.by_larch(lifts(&mute));
    assert_eq!(hands_over(), (vec![], vec![]));
    // What was undone comes again, and doesn't stand again.
    assert_eq!(birch.given(&[&hide, &mute]), Ok(()));
    assert_eq!(birch.shows(), (vec![], vec![]));
}

#[test]
fn a_mute_of_a_linked_networks_member_counts_on_both_sides_until_it_is_undone() {
    let (room, birch, mut worker, line) = on_both();
    let (library, garden) = (&room.linked.library, &room.linked.garden);
    let key = room.birch.to_string();
    let mut hands_over = || {
        worker.moderation_cycle(&library.id);
        let sent = line.take();
        assert_eq!(sent.len(), 1);
        assert_eq!(birch.takes(sent), Ok(()));
        birch.shows().1
    };
    let first = room.by_larch(room.mutes_linked(&key, 2));
    assert!(!serde_json::to_string(&first).unwrap().contains(&key));
    assert_eq!(room.muted_at_home(), [(key.clone(), 2)]);
    assert_eq!(hands_over(), [(key.clone(), 2)], "on birch's own computer");
    // The first number of all that stand counts.
    let second = room.by_larch(room.mutes_linked(&key, 1));
    assert_eq!(room.muted_at_home(), [(key.clone(), 1)]);
    assert_eq!(hands_over(), [(key.clone(), 1)]);
    room.by_larch(lifts(&second));
    assert_eq!(room.muted_at_home(), [(key.clone(), 2)]);
    assert_eq!(hands_over(), [(key, 2)]);
    room.by_home(lifts(&first));
    assert_eq!(room.muted_at_home(), []);
    assert_eq!(hands_over(), []);
    assert_eq!(
        room.linked.store(garden).mutes(&porch_name(&room.linked)),
        Ok(vec![])
    );
}

#[test]
fn a_mute_of_a_linked_networks_member_stands_once_their_key_is_removed_here() {
    let (room, birch, mut worker, line) = on_both();
    let key = room.birch.to_string();
    let mute = room.by_larch(room.mutes_linked(&key, 1));
    room.by_larch(Act::Remove {
        subject: key.clone(),
    });
    assert_eq!(room.muted_at_home(), [(key.clone(), 1)]);
    assert_eq!(
        handed(&mut worker, &line, &room.birch),
        [(vec![mute.clone()], vec![])]
    );
    assert_eq!(birch.given(&[&mute]), Ok(()));
    room.by_larch(lifts(&mute));
    assert_eq!(room.muted_at_home(), []);
}

/// Anybody who may let a computer into the garden would else lift a moderator's mute with it.
#[test]
fn a_mute_of_a_linked_networks_member_stands_once_they_join_the_rooms_own_too() {
    let birch_key = SecretKey::generate();
    let (room, birch, mut worker, line) = on_both_with(&birch_key);
    let key = room.birch.to_string();
    let mute = room.by_larch(room.mutes_linked(&key, 1));
    room.linked.admit(&room.linked.garden, "birch", &birch_key);
    assert_eq!(room.muted_at_home(), [(key.clone(), 1)]);
    let sent = handed(&mut worker, &line, &room.birch);
    assert_eq!(sent, [(vec![mute.clone()], vec![])]);
    assert_eq!(birch.given(&[&mute]), Ok(()));
    assert_eq!(birch.shows().1, [(key, 1)]);
    room.by_larch(lifts(&mute));
    assert_eq!(room.muted_at_home(), []);
    let sent = handed(&mut worker, &line, &room.birch);
    assert_eq!(sent, [(vec![], vec![mute.id()])]);
}

/// As by key. The store can't tell whom a hash is of.
#[test]
fn nobody_undoes_their_own_mute_by_hash() {
    let room = Moderated::new();
    let larch = room.larch.public().to_string();
    let act = room.mutes_linked(&larch, 1);
    let targets = [room.mutes(&room.larch.public(), 1).target(), act.target()];
    room.by_home(act);
    let undoes = |key: &SecretKey| {
        let mut store = room.linked.store(&room.linked.garden);
        let muted = radio_client::ModerationAct::Mute {
            room: "porch".into(),
            computer: larch.clone(),
        };
        let undone = super::super::moderation_ops::undo_all(&mut store, key, &targets, &muted);
        undone.map(|undos| undos.len())
    };
    let own = undoes(&room.larch);
    assert_eq!(own, Err("nobody undoes their own mute".into()));
    assert_eq!(room.muted_at_home(), [(larch.clone(), 1)]);
    assert_eq!(undoes(&room.linked.garden.key), Ok(1));
    assert_eq!(room.muted_at_home(), []);
}

/// Else a moderator could mute the founder, or another moderator, whom only the founder mutes.
#[test]
fn a_mute_by_hash_counts_against_whom_one_by_key_does() {
    let (room, birch, mut worker, line) = on_both();
    let (home, larch) = (room.linked.garden.own(), room.larch.public());
    let of_home = room.by_larch(room.mutes_linked(&home.to_string(), 1));
    let of_larch = room.by_larch(room.mutes_linked(&larch.to_string(), 2));
    assert_eq!(room.muted_at_home(), []);
    // Its hash would let the linked side find out which of the garden's keys is the home's.
    let sent = handed(&mut worker, &line, &room.birch);
    assert_eq!(sent, [(vec![of_larch.clone()], vec![])]);
    assert_eq!(birch.given(&[&of_home]), Err(NOT_KEPT));
    assert_eq!(birch.given(&[&of_larch]), Ok(()));
    assert_eq!(birch.shows(), (vec![], vec![]));

    let by_founder = room.by_home(room.mutes_linked(&larch.to_string(), 3));
    let of_cedar = room.by_larch(room.mutes_linked(&room.cedar.to_string(), 1));
    let mut muted = vec![(larch.to_string(), 3), (room.cedar.to_string(), 1)];
    muted.sort();
    assert_eq!(room.muted_at_home(), muted);
    // One that fits nobody there holds back none of the others.
    let given = birch.given(&[&of_home, &by_founder, &of_cedar]);
    assert_eq!(given, Err(NOT_KEPT));
    assert_eq!(birch.shows().1, muted);
}

/// A hash that fits nobody in the room says nothing to whom it is handed, and a key in its place is one.
#[test]
fn a_mute_by_a_hash_that_fits_nobody_in_the_room_has_no_effect() {
    let (room, birch, mut worker, line) = on_both();
    let aspen = room
        .linked
        .member(&room.linked.library, "aspen")
        .to_string();
    let Act::MuteLinked { room: name, .. } = room.mutes_linked(&aspen, 1) else {
        unreachable!()
    };
    let by_key = Act::MuteLinked {
        room: name,
        subject: room.birch.to_string(),
        after: 1,
    };
    for act in [room.mutes_linked(&aspen, 1), by_key] {
        let record = room.by_larch(act);
        assert_eq!(room.muted_at_home(), []);
        assert_eq!(handed(&mut worker, &line, &room.birch), []);
        assert_eq!(birch.given(&[&record]), Err(NOT_KEPT));
        assert_eq!(birch.shows(), (vec![], vec![]));
    }
}

/// The home is trusted with the room, not with who moderates the garden.
#[test]
fn a_member_of_the_linked_network_keeps_only_what_a_moderator_of_the_rooms_own_signed() {
    let (room, birch, ..) = on_both();
    let (garden, library) = (&room.linked.garden, &room.linked.library);
    let aspen = SecretKey::generate();
    room.linked.admit(garden, "aspen", &aspen);
    let nothing = (vec![], vec![]);
    let mute = || room.mutes(&room.cedar, 1);

    let mut forged = sign(&room.larch, &garden.id, room.hides());
    forged.signature = sign(&aspen, &garden.id, room.hides()).signature;
    assert_eq!(
        birch.given(&[&forged]),
        Err(BAD_POST),
        "another's signature"
    );
    let theirs = sign(&library.key, &library.id, room.hides());
    assert_eq!(birch.given(&[&theirs]), Err(BAD_POST), "another network's");
    let good = sign(&room.larch, &garden.id, room.hides());
    let removes = Act::Remove {
        subject: room.cedar.to_string(),
    };
    for act in [removes, lifts(&good)] {
        let record = sign(&room.larch, &garden.id, act);
        assert_eq!(birch.given(&[&record]), Err(BAD_POST), "not of a room");
    }
    let elsewhere = Act::Mute {
        room: "7".repeat(64),
        subject: room.cedar.to_string(),
        after: 0,
    };
    let other = sign(&room.larch, &garden.id, elsewhere);
    assert_eq!(birch.given(&[&good, &other]), Err(BAD_POST), "two rooms");
    assert_eq!(birch.shows(), nothing, "all or nothing of it");
    let unknown = sign(&aspen, &garden.id, mute());
    for record in [&unknown, &sign(&library.key, &garden.id, mute())] {
        assert_eq!(birch.given(&[record]), Err(NOT_KEPT));
        assert_eq!(birch.shows(), nothing);
    }

    // One it can't check holds back none of the others, and counts once the garden's record names them.
    assert_eq!(birch.given(&[&unknown, &good]), Err(NOT_KEPT));
    assert_eq!(birch.shows(), (vec![1], vec![]));
    assert_eq!(birch.given(&[&other]), Err(BAD_POST), "the name stays");
    room.names(&aspen.public(), true);
    birch.learns(&room.record());
    assert_eq!(birch.given(&[&unknown]), Ok(()));
    let both = (vec![1], vec![(room.cedar.to_string(), 1)]);
    assert_eq!(birch.shows(), both);

    // What counted goes on counting, and nothing new of a former moderator's does.
    room.names(&aspen.public(), false);
    birch.learns(&room.record());
    assert_eq!(birch.given(&[&unknown]), Ok(()), "it has that");
    let late = sign(&aspen, &garden.id, room.mutes(&room.larch.public(), 0));
    assert_eq!(birch.given(&[&late]), Err(NOT_KEPT));
    assert_eq!(birch.shows(), both);
}

#[test]
fn a_mute_counts_as_in_the_rooms_own_network_for_its_founder_and_its_moderators() {
    let (room, birch, ..) = on_both();
    let garden = &room.linked.garden;
    let by = |key: &SecretKey, subject: &EndpointId, after| {
        let record = sign(key, &garden.id, room.mutes(subject, after));
        assert_eq!(birch.given(&[&record]), Ok(()));
    };
    let muted = |after| (vec![], vec![(room.cedar.to_string(), after)]);
    by(&room.larch, &room.cedar, 3);
    assert_eq!(birch.shows(), muted(3));
    // The same one named a moderator: only the founder's counts against them.
    room.names(&room.cedar, true);
    birch.learns(&room.record());
    assert_eq!(birch.shows(), (vec![], vec![]));
    by(&garden.key, &room.cedar, 5);
    assert_eq!(birch.shows(), muted(5));
    room.names(&room.cedar, false);
    birch.learns(&room.record());
    assert_eq!(birch.shows(), muted(3), "the first number of the two");
}

#[test]
fn records_are_taken_only_from_the_home_of_a_room_here_and_while_the_link_counts() {
    let (room, mut birch, ..) = on_both();
    let record = room.by_larch(room.hides());
    let hands = |birch: &Birch, name: &str| {
        birch.hands(&SharedModeration {
            room: name.into(),
            records: vec![record.clone()],
            undone: vec![],
        })
    };
    assert_eq!(hands(&birch, "attic"), Err(NO_ROOM));
    birch.alone.mark(&room.linked, Scope::External);
    assert_eq!(hands(&birch, "porch"), Err(NO_ROOM));
    birch.alone.mark(&room.linked, Scope::Internal);
    let home = birch.from;
    birch.from = birch.own.parse().unwrap();
    assert_eq!(hands(&birch, "porch"), Err(NO_ROOM), "not its home");
    birch.from = home;
    assert_eq!(birch.shows().0, [0; 0]);
    assert_eq!(hands(&birch, "porch"), Ok(()));
    assert_eq!(birch.shows().0, [1]);
    // The copy stays when the link stops counting, and so does what was hidden in it.
    birch.alone.mark(&room.linked, Scope::External);
    assert_eq!(birch.shows().0, [1]);
}
