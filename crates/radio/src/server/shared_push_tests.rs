//! What a home in two linked networks sends of a room the two share: over each network's link, to its
//! own members, with the cards that show who else is in it first.
use super::*;
use crate::server::shared_links::tests::{Linked, Side, now};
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
        let people = push.participants.as_ref().unwrap();
        Ok(Cached {
            through: push.after + push.messages.len() as u64,
            participants: Some(people.after + people.keys.len() as u64),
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
    let line = Noted::default();
    let pusher = Pusher {
        store: RoomStore::open(&linked.folder.join("rooms.db")).unwrap(),
        audience: Audience::Participants {
            network: side.id.clone(),
            members: Arc::new(Mutex::new(linked.store(side))),
            links: linked.links(),
        },
        host: "maple".into(),
        own: side.own(),
        link: Box::new(line.clone()),
        stop: Arc::default(),
        receiver: std::sync::mpsc::sync_channel(1).1,
        failures: HashMap::new(),
        outbox: super::super::room_outbox::Outbox::default(),
        refused: HashMap::new(),
        secrets_refused: HashMap::new(),
        lifted_refused: HashMap::new(),
        lifted_after: None,
        forgot_secrets: false,
        went_back: HashMap::new(),
        told: HashMap::new(),
        carded: HashMap::new(),
        linked: Vec::new(),
        pruned: Instant::now(),
        turn: Some(TURN),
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
