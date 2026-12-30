//! What is asked before a room shared with a linked network goes over a link or is taken from one, on
//! a home in both networks and on computers in one of them.
use super::*;
use radio_link::{
    SecretKey,
    fleet_db::{Scope, network_store_path},
    membership,
    moderation::Act,
};
use radio_rooms::{Author, Batch, Belongs, Message, Over, SharedRoom, StatusLine};
use std::{path::Path, slice};

/// One of the two networks, whose founder is the home itself.
pub(in crate::server) struct Side {
    pub(in crate::server) id: String,
    pub(in crate::server) key: SecretKey,
}

impl Side {
    pub(in crate::server) fn own(&self) -> EndpointId {
        self.key.public()
    }
}

/// A home that founded the garden and the library, linked them, and marks both internal.
pub(in crate::server) struct Linked {
    pub(in crate::server) folder: PathBuf,
    pub(in crate::server) garden: Side,
    pub(in crate::server) library: Side,
}

impl Drop for Linked {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

pub(in crate::server) fn now() -> f64 {
    crate::server::now().unwrap()
}

fn folder() -> PathBuf {
    let folder = std::env::temp_dir().join(format!(
        "radio-shared-links-{}",
        SecretKey::generate().public()
    ));
    std::fs::create_dir_all(folder.join("networks")).unwrap();
    folder
}

fn index(folder: &Path) -> FleetDb {
    FleetDb::open(&folder.join("fleet.db")).unwrap()
}

impl Linked {
    pub(in crate::server) fn new() -> Self {
        let folder = folder();
        let founds = |name: &str| {
            let side = Side {
                id: radio_link::fleet::new_network_id().unwrap(),
                key: SecretKey::generate(),
            };
            index(&folder)
                .add_network(&side.id, name, Scope::Internal)
                .unwrap();
            let path = network_store_path(&folder.join("fleet.db"), &side.id).unwrap();
            let recovery = folder.join(format!("{name}.key"));
            FleetDb::open(&path)
                .unwrap()
                .found_network(&side.key, &side.id, name, &recovery)
                .unwrap();
            side
        };
        let (garden, library) = (founds("garden"), founds("library"));
        let linked = Self {
            folder,
            garden,
            library,
        };
        let (garden, library) = (&linked.garden, &linked.library);
        let first = linked.store(library).fleet().unwrap().unwrap();
        let asked = linked.store(garden).link_network(&garden.key, &first);
        let agreed = linked
            .store(library)
            .link_network(&library.key, &asked.unwrap())
            .unwrap();
        let applied = linked.store(garden).apply_linked_record(&agreed);
        assert_eq!(applied, Ok(true));
        linked
    }

    pub(in crate::server) fn links(&self) -> SharedLinks {
        SharedLinks::new(self.folder.join("fleet.db"))
    }

    pub(in crate::server) fn store(&self, side: &Side) -> FleetDb {
        let path = network_store_path(&self.folder.join("fleet.db"), &side.id).unwrap();
        FleetDb::open_existing(&path).unwrap()
    }

    fn entry(&self, side: &Side) -> String {
        let record = self.store(side).fleet().unwrap();
        record.unwrap().body.link_entry()
    }

    /// A computer accepted into `side`'s network.
    pub(in crate::server) fn member(&self, side: &Side, name: &str) -> EndpointId {
        self.admit(side, name, &SecretKey::generate())
    }

    /// The same for the computer that holds `newcomer`.
    pub(in crate::server) fn admit(
        &self,
        side: &Side,
        name: &str,
        newcomer: &SecretKey,
    ) -> EndpointId {
        let mut store = self.store(side);
        let (code, _) = store
            .create_network_code(&side.key, None, None, None, now())
            .unwrap();
        let founder = side.own().to_string();
        let consent = membership::consent(newcomer, &side.id, &founder, name, &[]);
        let own = newcomer.public();
        store
            .admit_network(&side.key, &code, &own, name, &[], &consent, now())
            .unwrap();
        store
            .admit_accept(&side.key, &own.to_string(), now())
            .unwrap();
        own
    }

    /// Has the holder of `key` sign `name` in `side`'s network, as its `version`th, and, with `vouched`, the
    /// founder vouch for it.
    pub(in crate::server) fn call(
        &self,
        side: &Side,
        key: &SecretKey,
        (version, name): (u64, &str),
        vouched: bool,
    ) -> Vec<Record> {
        use radio_link::participant::{NameBody, sign_name};
        let mut store = self.store(side);
        let body = NameBody {
            network: side.id.clone(),
            key: key.public().to_string(),
            version,
            name: name.to_owned(),
        };
        let mut records = vec![Record::Name(sign_name(body, key))];
        assert_eq!(store.apply_participant(&records[0], &side.own()), Ok(true));
        if vouched {
            let subject = key.public().to_string();
            let vouch = store.vouch(&side.key, &subject, Some(name), now());
            records.push(Record::Vouch(vouch.unwrap().0));
        }
        records
    }

    /// Shows `to`'s network, in the store at `at`, that `member` is one of `from`'s.
    fn show_at(&self, at: &mut FleetDb, from: &Side, member: &EndpointId) {
        let asked = [member.to_string()];
        let cards = self
            .store(from)
            .sign_member_cards(&from.key, &asked, now())
            .unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!(at.apply_member_cards(&cards, now()), Ok(true));
    }

    pub(in crate::server) fn show(&self, from: &Side, to: &Side, member: &EndpointId) {
        self.show_at(&mut self.store(to), from, member);
    }

    /// This computer's mark of one of its networks.
    pub(in crate::server) fn mark(&self, side: &Side, scope: Scope) {
        index(&self.folder)
            .set_network_scope(&side.id, scope)
            .unwrap();
    }

    /// Leaves one of the networks, and marks it internal from outside, so the link still counts here.
    pub(in crate::server) fn leave(&self, side: &Side) {
        let entry = self.entry(side);
        let mut db = index(&self.folder);
        db.leave_network(&side.id).unwrap();
        db.set_link_mark(&side.id, &entry, Scope::Internal).unwrap();
    }

    /// `porch`, a room of the garden's shared with the library, with these computers in it besides the
    /// home, which wrote there.
    pub(in crate::server) fn porch(&self, inside: &[&EndpointId]) -> RoomStore {
        let mut rooms = RoomStore::open(&self.folder.join("rooms.db")).unwrap();
        let belongs = Belongs {
            network: &self.garden.id,
            shared_with: Some(&self.library.id),
        };
        rooms
            .create_room("porch", "maple", "Porch", now(), belongs)
            .unwrap();
        for member in inside {
            rooms
                .add_participant(
                    "porch",
                    &self.garden.id,
                    "maple",
                    &self.garden.own().to_string(),
                    &member.to_string(),
                )
                .unwrap();
        }
        let wren = Author::member("helper", "wren");
        rooms.post("porch", "maple", &wren, "hello", now()).unwrap();
        rooms
    }
}

/// A computer in the library alone, marking the garden internal: its own index and its store of the
/// library, as the library's founder has it.
pub(in crate::server) struct Alone {
    pub(in crate::server) folder: PathBuf,
    library: String,
}

impl Drop for Alone {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl Alone {
    pub(in crate::server) fn new(linked: &Linked) -> Self {
        let alone = Self {
            folder: folder(),
            library: linked.library.id.clone(),
        };
        let path = |folder: &Path| {
            network_store_path(&folder.join("fleet.db"), &linked.library.id).unwrap()
        };
        std::fs::copy(path(&linked.folder), path(&alone.folder)).unwrap();
        let mut index = index(&alone.folder);
        index
            .add_network(&linked.library.id, "library", Scope::Internal)
            .unwrap();
        alone.mark(linked, Scope::Internal);
        alone
    }

    pub(in crate::server) fn mark(&self, linked: &Linked, scope: Scope) {
        index(&self.folder)
            .set_link_mark(&linked.garden.id, &linked.entry(&linked.garden), scope)
            .unwrap();
    }

    pub(in crate::server) fn links(&self) -> SharedLinks {
        SharedLinks::new(self.folder.join("fleet.db"))
    }

    pub(in crate::server) fn store(&self) -> FleetDb {
        let path = network_store_path(&self.folder.join("fleet.db"), &self.library).unwrap();
        FleetDb::open_existing(&path).unwrap()
    }
}

/// A push of a room of `other`'s that names these computers, the first of them its home, with a message
/// and a status line of each.
pub(in crate::server) fn push(other: &str, keys: &[&EndpointId]) -> ParticipantPush {
    let keys: Vec<_> = keys.iter().map(ToString::to_string).collect();
    let said = |(seq, key): (usize, &String)| Message {
        seq: seq as u64 + 1,
        kind: radio_rooms::MessageKind::Post,
        author_host: key.clone(),
        author: Author::member("helper", "wren"),
        body: "hello".into(),
        sent_at: now(),
        delivered_at: None,
    };
    let line = |(n, key): (usize, &String)| StatusLine {
        key: format!("work-{n}"),
        line: "ready".into(),
        set_by: Author::member("helper", "wren"),
        set_at: now(),
        expires_at: None,
        set_by_key: Some(key.clone()),
    };
    ParticipantPush {
        batch: Batch {
            room: "porch".into(),
            title: "Porch".into(),
            created: now(),
            after: 0,
            from_start: true,
            messages: keys.iter().enumerate().map(said).collect(),
            status: keys.iter().enumerate().map(line).collect(),
            quotes: Default::default(),
        },
        after: 0,
        keys,
        shared: Some(SharedRoom {
            network: other.into(),
            theirs: true,
            ended: vec![],
        }),
    }
}

fn setters(push: &ParticipantPush) -> Vec<String> {
    let lines = push.batch.status.iter();
    lines.filter_map(|line| line.set_by_key.clone()).collect()
}

#[test]
fn a_computer_signs_cards_only_while_a_link_counts_by_its_own_marks() {
    let linked = Linked::new();
    let (garden, library, links) = (&linked.garden, &linked.library, linked.links());
    let signs = || [garden, library].map(|side| links.signs(&side.id));
    assert_eq!(signs(), [true, true]);
    linked.mark(library, Scope::External);
    assert_eq!(signs(), [false, false]);
    linked.mark(library, Scope::Internal);
    index(&linked.folder).set_shared_computer(true).unwrap();
    assert_eq!(signs(), [false, false], "a shared computer signs none");
    index(&linked.folder).set_shared_computer(false).unwrap();
    assert_eq!(signs(), [true, true]);

    let entry = linked.entry(library);
    let ended = linked.store(garden).unlink_network(&garden.key, &entry);
    ended.unwrap();
    assert!(!links.signs(&garden.id));
    assert!(!links.signs(&"ab".repeat(32)), "nor for one it isn't in");
    assert!(
        !SharedLinks::none().signs(&garden.id),
        "nor when it can't read"
    );
}

#[test]
fn each_computer_is_put_to_the_network_this_computer_itself_knows_it_in() {
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let cedar = linked.member(garden, "cedar");
    let birch = linked.member(library, "birch");
    let stranger = SecretKey::generate().public();
    fn of(
        links: &SharedLinks,
        store: &FleetDb,
        (one, other): (&Side, &Side),
        key: &EndpointId,
    ) -> Option<String> {
        let sides = links.sides(&one.id, &other.id, vec![]);
        let network = sides.network_of(store, &key.to_string()).unwrap();
        network.map(str::to_owned)
    }
    let (in_garden, in_library) = (Some(garden.id.clone()), Some(library.id.clone()));
    // The home is in both, so it needs no card, and its own two keys are each of their own network.
    let home = |key: &EndpointId| {
        let networks = (garden, library);
        of(&linked.links(), &linked.store(garden), networks, key)
    };
    assert_eq!(home(&cedar), in_garden);
    assert_eq!(home(&birch), in_library);
    assert_eq!(home(&garden.own()), in_garden);
    assert_eq!(home(&library.own()), in_library);
    assert_eq!(home(&stranger), None);
    linked.mark(library, Scope::External);
    assert_eq!(
        home(&birch),
        in_library,
        "its own lists say so, whatever the link does"
    );

    // One in the library alone goes by the cards, and only while the link counts there.
    let alone = Alone::new(&linked);
    let copy = |key: &EndpointId| of(&alone.links(), &alone.store(), (library, garden), key);
    assert_eq!(copy(&birch), in_library);
    assert_eq!(copy(&garden.own()), in_garden, "its founder needs no card");
    assert_eq!(copy(&cedar), None);
    linked.show_at(&mut alone.store(), garden, &cedar);
    assert_eq!(copy(&cedar), in_garden);
    alone.mark(&linked, Scope::External);
    assert_eq!((copy(&cedar), copy(&birch)), (None, in_library.clone()));
    alone.mark(&linked, Scope::Internal);
    assert_eq!(copy(&cedar), in_garden);

    // Who was removed was a member there.
    let mut store = linked.store(garden);
    store
        .remove(&garden.key, &cedar.to_string(), now())
        .unwrap();
    assert_eq!(home(&cedar), in_garden);

    // A network can remove a key that never was its member. Where it is a member now says more.
    linked.mark(library, Scope::Internal);
    linked.show(library, garden, &birch);
    let birch_key = birch.to_string();
    let act = Act::Remove {
        subject: birch_key.clone(),
    };
    store.moderate(&garden.key, act).unwrap();
    assert_eq!(home(&birch), in_library);
    let mut store = linked.store(library);
    store.remove(&library.key, &birch_key, now()).unwrap();
    assert_eq!(
        home(&birch),
        None,
        "removed from both, whatever its card says"
    );
}

#[test]
fn someone_of_a_network_this_computer_is_not_in_has_a_fingerprint_and_no_name() {
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let alone = Alone::new(&linked);
    let cedar = linked.member(garden, "cedar").to_string();
    linked.show_at(&mut alone.store(), garden, &cedar.parse().unwrap());
    let named = |links: &SharedLinks, store: &FleetDb, key: &str, people: &[&str]| {
        let people = people.iter().map(|one| (*one).to_owned()).collect();
        let sides = links.sides(&library.id, &garden.id, people);
        let named = crate::server::name_ops::named(store, &[key.to_owned()], Some(&sides));
        named.unwrap().remove(0).participant
    };
    let one = named(&alone.links(), &alone.store(), &cedar, &[&cedar]);
    assert_eq!(one.network.as_deref(), Some(garden.id.as_str()));
    assert_eq!((one.name, one.vouched_by), (None, None));
    assert_eq!((one.fingerprint.len(), one.same_fingerprint), (16, false));

    // One that starts the same is told apart, though the answer doesn't show it: another of the
    // room's people, or a member of the other network.
    let twin = format!("{}{}", &cedar[..16], "0".repeat(48));
    let one = named(&alone.links(), &alone.store(), &cedar, &[&cedar, &twin]);
    assert_eq!(
        (one.fingerprint, one.same_fingerprint),
        (cedar.clone(), true)
    );
    let both = named(&linked.links(), &linked.store(library), &twin, &[]);
    assert_eq!((both.fingerprint, both.same_fingerprint), (twin, true));

    // With no store to read there is still a fingerprint.
    let one = named(&SharedLinks::none(), &alone.store(), &cedar, &[]);
    assert_eq!(
        (one.fingerprint.as_str(), one.network),
        (&cedar[..16], None)
    );
}

/// What a computer in the library alone says of `key` in a room of these people.
fn told(alone: &Alone, garden: &Side, key: &str, people: &[&str]) -> radio_client::Participant {
    let people = people.iter().map(|one| (*one).to_owned()).collect();
    let sides = alone.links().sides(&alone.library, &garden.id, people);
    let named = crate::server::name_ops::named(&alone.store(), &[key.to_owned()], Some(&sides));
    named.unwrap().remove(0).participant
}

#[test]
fn someone_of_a_network_this_computer_is_not_in_goes_by_the_name_it_was_handed() {
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let [key, fern] = [(); 2].map(|()| SecretKey::generate());
    let member = linked.admit(library, "fern", &fern).to_string();
    let alone = Alone::new(&linked);
    let cedar = linked.admit(garden, "cedar", &key);
    let names = linked.call(garden, &key, (1, "Elm Lee"), true);
    linked.show_at(&mut alone.store(), garden, &cedar);
    assert_eq!(alone.store().apply_linked_names(&names, now()), Ok(true));
    let cedar = cedar.to_string();
    let one = told(&alone, garden, &cedar, &[&cedar]);
    assert_eq!(one.name.as_deref(), Some("Elm Lee"));
    assert_eq!(one.vouched_by, Some(garden.own().to_string()));
    assert_eq!(one.network.as_ref(), Some(&garden.id));
    assert!(!one.duplicate_name);

    // The names of the room's people are compared across both, and among the other network's.
    let own = linked.call(library, &fern, (1, "elm lee"), false);
    let from = library.own();
    assert_eq!(alone.store().apply_participant(&own[0], &from), Ok(true));
    assert!(told(&alone, garden, &cedar, &[&cedar, &member]).duplicate_name);
    assert!(told(&alone, garden, &member, &[&cedar, &member]).duplicate_name);
    assert!(!told(&alone, garden, &cedar, &[&cedar]).duplicate_name);
    let theirs = linked.call(garden, &garden.key, (1, "ELM LEE"), false);
    assert_eq!(alone.store().apply_linked_names(&theirs, now()), Ok(true));
    let home = garden.own().to_string();
    assert!(told(&alone, garden, &cedar, &[&cedar, &home]).duplicate_name);

    // Where the link doesn't count, nothing it was handed does.
    alone.mark(&linked, Scope::External);
    let one = told(&alone, garden, &cedar, &[&cedar]);
    assert_eq!((one.name, one.vouched_by, one.network), (None, None, None));
}

#[test]
fn a_computer_in_both_networks_asks_its_own_store_and_not_what_it_was_handed() {
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let key = SecretKey::generate();
    let cedar = linked.admit(garden, "cedar", &key);
    let first = linked.call(garden, &key, (1, "Elm"), false);
    linked.show(garden, library, &cedar);
    let mut members = linked.store(library);
    assert_eq!(members.apply_linked_names(&first, now()), Ok(true));
    linked.call(garden, &key, (2, "Cedar"), false);
    let people = vec![cedar.to_string()];
    let sides = linked
        .links()
        .sides(&library.id, &garden.id, people.clone());
    assert_eq!(sides.told(&members, &people), []);
    let named = crate::server::name_ops::named(&members, &people, Some(&sides));
    let name = named.unwrap().remove(0).participant.name;
    assert_eq!(name.as_deref(), Some("Cedar"));

    // Nor does it while its own can't be read.
    drop(sides);
    let index = linked.folder.join("fleet.db");
    let path = network_store_path(&index, &garden.id).unwrap();
    for ending in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ending}", path.display()));
    }
    std::fs::write(&path, "not a store").unwrap();
    let sides = linked
        .links()
        .sides(&library.id, &garden.id, people.clone());
    assert!(sides.theirs.is_none());
    assert_eq!(sides.told(&members, &people), []);
}

#[test]
fn a_home_hands_on_the_names_of_those_its_cards_show_and_of_the_other_founder() {
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let [birch, both, stranger] = [(); 3].map(|()| SecretKey::generate());
    for (key, name) in [(&birch, "birch"), (&both, "both"), (&stranger, "stranger")] {
        linked.admit(library, name, key);
        linked.call(library, key, (1, name), false);
    }
    linked.admit(garden, "both", &both);
    let named = linked.call(library, &birch, (2, "Birch"), true);
    let founder = linked.call(library, &library.key, (1, "Fern"), false);
    linked.show(library, garden, &birch.public());
    let members = Mutex::new(linked.store(garden));
    let links = linked.links();
    let handed = |keys: &[&EndpointId]| {
        let mut push = push(&library.id, keys);
        let own = garden.own();
        let cards = links.ready(&mut push, &members, &garden.id, &own);
        let cards = cards.unwrap().unwrap();
        links.names(&push, &cards, &members)
    };
    assert_eq!(handed(&[&birch.public()]), named);
    assert_eq!(handed(&[&library.own()]), founder);
    // Someone in both under one key goes by the name they have in the room's network.
    assert_eq!(handed(&[&both.public()]), []);
    assert_eq!(handed(&[&birch.public(), &both.public()]), named);
    let mut own_room = push(&library.id, &[&birch.public()]);
    own_room.shared = None;
    assert_eq!(links.names(&own_room, &[], &members), []);

    // The library's founder, once in the garden too under that key.
    linked.admit(garden, "fern", &library.key);
    assert_eq!(handed(&[&library.own()]), []);
    let gone = library.own().to_string();
    linked
        .store(garden)
        .remove(&garden.key, &gone, now())
        .unwrap();
    assert_eq!(handed(&[&library.own()]), [], "nor once removed there");
}

#[test]
fn a_shared_room_goes_only_to_members_of_the_links_network_and_while_it_counts() {
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let cedar = linked.member(garden, "cedar");
    let birch = linked.member(library, "birch");
    let mut rooms = linked.porch(&[&cedar, &birch]);
    rooms
        .create_room("shed", "maple", "Shed", now(), &garden.id)
        .unwrap();
    let carries = |side: &Side, room: &str, member: &EndpointId| {
        let members = Mutex::new(linked.store(side));
        linked
            .links()
            .carries(&rooms, &members, &side.id, room, member)
            .unwrap()
    };
    assert!(carries(garden, "porch", &cedar));
    assert!(carries(library, "porch", &birch));
    assert!(!carries(garden, "porch", &birch));
    assert!(!carries(library, "porch", &cedar));
    linked.mark(library, Scope::External);
    assert!(!carries(garden, "porch", &cedar));
    assert!(!carries(library, "porch", &birch));
    assert!(carries(garden, "shed", &cedar), "that one is not shared");
}

#[test]
fn a_push_is_ready_once_every_card_it_needs_is_here() {
    let linked = Linked::new();
    let (garden, library, links) = (&linked.garden, &linked.library, linked.links());
    let cedar = linked.member(garden, "cedar");
    let birch = linked.member(library, "birch");
    let rooms = linked.porch(&[&cedar, &birch]);
    // The cards that go with the push for `member` over `side`'s link, by whom they show, and who
    // the push says neither network shows any more.
    let ready = |side: &Side, member: &EndpointId| {
        let member = member.to_string();
        let both = [garden.id.clone(), library.id.clone()];
        let over = Over {
            network: &side.id,
            links: &both,
        };
        let mut push = rooms
            .participant_batch(&member, over, "maple", now(), 32, "")
            .unwrap()
            .unwrap();
        let own = side.own();
        push.from_home(&garden.own().to_string(), &own.to_string());
        let members = Mutex::new(linked.store(side));
        let cards = links.ready(&mut push, &members, &side.id, &own);
        let subjects = |cards: Vec<MemberCard>| -> Vec<String> {
            cards.into_iter().map(|card| card.body.subject).collect()
        };
        (cards.unwrap().map(subjects), push.shared.unwrap().ended)
    };
    let not_yet = || (None, vec![]);
    let with = |member: &EndpointId| (Some(vec![member.to_string()]), vec![]);
    assert_eq!(ready(garden, &cedar), not_yet(), "birch has no card");
    assert_eq!(ready(library, &birch), not_yet(), "cedar has no card");
    linked.show(library, garden, &birch);
    assert_eq!(ready(garden, &cedar), with(&birch));
    assert_eq!(ready(library, &birch), not_yet());
    linked.show(garden, library, &cedar);
    assert_eq!(ready(library, &birch), with(&cedar));

    linked.mark(library, Scope::External);
    assert_eq!(ready(garden, &cedar), not_yet());
    assert_eq!(ready(library, &birch), not_yet());
    linked.mark(library, Scope::Internal);

    // Its card would count for days yet; the room goes on without waiting for another.
    let mut store = linked.store(library);
    store
        .remove(&library.key, &birch.to_string(), now())
        .unwrap();
    let ended = (Some(vec![]), vec![birch.to_string()]);
    assert_eq!(ready(garden, &cedar), ended);
}

/// The home knows of no removal, so what it wrote would be lost to the others for good.
#[test]
fn someone_the_home_never_heard_of_is_waited_for_and_not_called_ended() {
    let linked = Linked::new();
    let (garden, library, links) = (&linked.garden, &linked.library, linked.links());
    let (own, stranger) = (garden.own(), SecretKey::generate().public());
    let mut push = push(&library.id, &[&own, &stranger]);
    let members = Mutex::new(linked.store(garden));
    let ready = links.ready(&mut push, &members, &garden.id, &own);
    assert_eq!(ready, Ok(None));
}

/// The mark this computer has of the other network from outside is not enough for a home to send.
#[test]
fn a_home_that_left_one_of_the_networks_sends_nothing_more() {
    let linked = Linked::new();
    let (garden, library, links) = (&linked.garden, &linked.library, linked.links());
    let birch = linked.member(library, "birch");
    let rooms = linked.porch(&[&birch]);
    let members = Mutex::new(linked.store(library));
    let sends = || {
        let own = library.own();
        let mut push = push(&garden.id, &[&own, &birch]);
        let ready = links.ready(&mut push, &members, &library.id, &own);
        let carried = links.carries(&rooms, &members, &library.id, "porch", &birch);
        (
            links.sent_with(&members, &library.id),
            carried.unwrap(),
            ready.unwrap().is_some(),
        )
    };
    assert_eq!(sends(), (vec![garden.id.clone()], true, true));
    linked.leave(garden);
    let counts = links.counting(&library.id, &garden.id).unwrap();
    assert!(counts.is_some(), "it counts by the mark from outside");
    assert_eq!(sends(), (vec![], false, false));
}

/// Whoever writes to a store may hold it for seconds, and the link waits for these reads.
#[test]
fn asking_whether_a_link_counts_waits_for_nobody_who_writes() {
    let linked = Linked::new();
    let index = linked.folder.join("fleet.db");
    let store = |side: &Side| network_store_path(&index, &side.id).unwrap();
    let stores = [store(&linked.garden), store(&linked.library), index.clone()];
    let writers = stores.map(|path| rusqlite::Connection::open(path).unwrap());
    for writer in &writers {
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    }
    let started = std::time::Instant::now();
    assert!(linked.links().signs(&linked.garden.id));
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
}

#[test]
fn a_room_that_is_not_shared_is_asked_nothing() {
    let linked = Linked::new();
    let members = Mutex::new(linked.store(&linked.garden));
    let (own, id) = (linked.garden.own(), &linked.garden.id);
    let stranger = SecretKey::generate().public();
    let mut push = push(id, &[&own, &stranger]);
    push.shared = None;
    let (links, before) = (SharedLinks::none(), push.clone());
    let ready = links.ready(&mut push, &members, id, &own);
    assert_eq!(ready, Ok(Some(vec![])));
    let key = own.to_string();
    let taken = links.require_shown(&mut push, &members, id, &key, &key);
    assert_eq!(taken, Ok(()));
    assert_eq!(push, before);
}

#[test]
fn a_computer_in_one_network_takes_a_shared_room_only_when_each_key_is_shown() {
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let home = linked.member(library, "maple");
    let birch = linked.member(library, "birch");
    let cedar = linked.member(garden, "cedar");
    let alone = Alone::new(&linked);
    let takes = |other: &str, keys: &[&EndpointId]| {
        let mut push = push(other, keys);
        let [own, from] = [&birch, &home].map(ToString::to_string);
        let members = Mutex::new(alone.store());
        let taken = alone
            .links()
            .require_shown(&mut push, &members, &library.id, &own, &from);
        taken.map(|()| push.shared.unwrap().ended)
    };
    let everyone = [&home, &birch, &cedar];
    assert_eq!(takes(&garden.id, &everyone), Err(BAD_POST), "no card yet");
    linked.show_at(&mut alone.store(), garden, &cedar);
    assert_eq!(takes(&garden.id, &everyone), Ok(vec![]));
    let founder = garden.own();
    let with_founder = [&home, &birch, &founder];
    assert_eq!(takes(&garden.id, &with_founder), Ok(vec![]));
    let stranger = SecretKey::generate().public();
    let with_stranger = [&home, &birch, &stranger];
    assert_eq!(takes(&garden.id, &with_stranger), Err(BAD_POST));

    // A third network's room, one of this network itself, and one of no network at all.
    for other in ["ab".repeat(32), library.id.clone(), "garden".into()] {
        assert_eq!(takes(&other, &everyone), Err(BAD_POST), "{other}");
    }
    alone.mark(&linked, Scope::External);
    assert_eq!(takes(&garden.id, &everyone), Err(BAD_POST));
    alone.mark(&linked, Scope::Internal);
    assert_eq!(takes(&garden.id, &everyone), Ok(vec![]));
}

#[test]
fn a_home_tells_nobody_that_it_has_a_shared_room() {
    let linked = Linked::new();
    let (garden, library, links) = (&linked.garden, &linked.library, linked.links());
    let rooms = linked.porch(&[]);
    for side in [garden, library] {
        let someone = linked.member(side, "someone").to_string();
        let own = side.own().to_string();
        let members = Mutex::new(linked.store(side));
        for scope in [Scope::Internal, Scope::External] {
            linked.mark(library, scope);
            let asked = ("porch", Some(1));
            let answer = links.require_held(&rooms, &members, &side.id, (&own, &someone), asked);
            assert_eq!(answer, Ok(()));
        }
        linked.mark(library, Scope::Internal);
    }
}

/// The home may name anyone as ended, so that is believed only of those nothing here shows.
#[test]
fn of_someone_who_ended_only_the_place_is_taken() {
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let home = linked.member(library, "maple");
    let birch = linked.member(library, "birch");
    let cedar = linked.member(garden, "cedar");
    let alone = Alone::new(&linked);
    linked.show_at(&mut alone.store(), garden, &cedar);
    let gone = SecretKey::generate().public();
    let mut push = push(&garden.id, &[&home, &birch, &cedar, &gone]);
    let mut unnamed = push.batch.status[0].clone();
    unnamed.set_by_key = None;
    push.batch.status.push(unnamed);
    let share = push.shared.as_mut().unwrap();
    share.ended = vec![gone.to_string(), cedar.to_string()];
    let [own, from] = [&birch, &home].map(ToString::to_string);
    let members = Mutex::new(alone.store());
    let taken = alone
        .links()
        .require_shown(&mut push, &members, &library.id, &own, &from);
    assert_eq!(taken, Ok(()));
    assert_eq!(push.shared.as_ref().unwrap().ended, [gone.to_string()]);
    assert_eq!(push.keys.len(), 4, "everyone keeps their place");
    let shown = [&home, &birch, &cedar].map(ToString::to_string);
    assert_eq!(setters(&push), shown);
    assert_eq!(push.batch.status.len(), 3, "nor one that names nobody");
}

#[test]
fn a_card_shows_nobody_that_this_computer_knows_was_removed() {
    let linked = Linked::new();
    let (garden, library, links) = (&linked.garden, &linked.library, linked.links());
    let home = linked.member(library, "maple");
    let cedar = linked.member(garden, "cedar");
    linked.show(garden, library, &cedar);
    // The home in both, so it has its own word of the garden too.
    let takes = || {
        let mut push = push(&garden.id, &[&home, &cedar]);
        let [own, from] = [&library.own(), &home].map(ToString::to_string);
        let members = Mutex::new(linked.store(library));
        links.require_shown(&mut push, &members, &library.id, &own, &from)
    };
    assert_eq!(takes(), Ok(()));
    linked
        .store(garden)
        .remove(&garden.key, &cedar.to_string(), now())
        .unwrap();
    assert_eq!(takes(), Err(BAD_POST));
}

#[test]
fn a_rooms_secret_and_lifted_messages_need_the_link_and_a_shown_author() {
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let home = linked.member(library, "maple");
    let birch = linked.member(library, "birch");
    let cedar = linked.member(garden, "cedar");
    let alone = Alone::new(&linked);
    let mut rooms = RoomStore::open(&alone.folder.join("rooms.db")).unwrap();
    let [from, own] = [&home, &birch].map(ToString::to_string);
    let nobody = |_: &str| None;
    let rate = radio_rooms::Rate {
        minute: 30,
        day: 1000,
    };
    let pushed = push(&garden.id, &[&home, &birch, &cedar]);
    rooms
        .cache_participant_push(
            &library.id,
            &own,
            "maple",
            &from,
            &pushed,
            nobody,
            rate,
            now(),
        )
        .unwrap();
    let held = |seq: Option<u64>| {
        let members = Mutex::new(alone.store());
        alone
            .links()
            .require_held(&rooms, &members, &library.id, (&own, &from), ("porch", seq))
    };
    // Whoever is not its home gets the answer of a room that isn't here, whatever is so of it.
    let stranger = |seq: u64| {
        let members = Mutex::new(alone.store());
        let asked = ("porch", Some(seq));
        alone
            .links()
            .require_held(&rooms, &members, &library.id, (&own, &own), asked)
    };
    assert_eq!(held(None), Ok(()));
    assert_eq!(held(Some(1)), Ok(()), "the home's own");
    assert_eq!(held(Some(2)), Ok(()), "a member of the library");
    assert_eq!(held(Some(3)), Err(BAD_POST), "no card shows cedar now");
    assert_eq!(stranger(3), Ok(()));
    linked.show_at(&mut alone.store(), garden, &cedar);
    assert_eq!(held(Some(3)), Ok(()));
    assert_eq!(held(Some(9)), Ok(()), "the store refuses that itself");
    alone.mark(&linked, Scope::External);
    for seq in [None, Some(1), Some(3)] {
        assert_eq!(held(seq), Err(NO_ROOM));
    }
    assert_eq!(stranger(1), Ok(()));
    let members = Mutex::new(alone.store());
    let links = SharedLinks::none();
    let other = links.require_held(&rooms, &members, &library.id, (&own, &from), ("shed", None));
    assert_eq!(other, Ok(()), "a room that isn't shared, or isn't here");
}

#[test]
fn a_shared_room_is_written_into_only_by_members_of_the_links_network_while_it_counts() {
    let linked = Linked::new();
    let (garden, library, links) = (&linked.garden, &linked.library, linked.links());
    let cedar = linked.member(garden, "cedar");
    let birch = linked.member(library, "birch");
    let rooms = linked.porch(&[&cedar, &birch]);
    linked.show(library, garden, &birch);
    linked.show(garden, library, &cedar);
    let larch = linked.member(library, "larch");
    let hazel = linked.member(garden, "hazel");
    // The other network's rate, which its founder set or not.
    let other = Some(radio_rooms::Rate {
        minute: 20,
        day: 600,
    });
    let takes = |side: &Side, room: &str, from: &EndpointId| {
        let members = Mutex::new(linked.store(side));
        links.require_writer(&rooms, &members, &side.id, room, from)
    };
    assert_eq!(takes(garden, "porch", &cedar), Ok(other));
    assert_eq!(takes(library, "porch", &birch), Ok(other));
    // Over the other one's link a card is not enough.
    assert_eq!(takes(garden, "porch", &birch), Err(NO_ROOM));
    assert_eq!(takes(library, "porch", &cedar), Err(NO_ROOM));
    assert_eq!(takes(library, "porch", &larch), Err(NO_ROOM), "not in it");
    let stranger = SecretKey::generate().public();
    assert_eq!(takes(library, "porch", &stranger), Err(NO_ROOM));
    assert_eq!(takes(library, "shed", &stranger), Ok(None), "not for this");

    linked.mark(library, Scope::External);
    assert_eq!(takes(garden, "porch", &cedar), Err(NO_ROOM));
    assert_eq!(takes(library, "porch", &birch), Err(NO_ROOM));
    linked.mark(library, Scope::Internal);
    assert_eq!(takes(library, "porch", &birch), Ok(other));
    linked
        .store(library)
        .remove(&library.key, &birch.to_string(), now())
        .unwrap();
    assert_eq!(takes(library, "porch", &birch), Err(NO_ROOM));

    // A store that can't be read refuses nothing for good, and only for those in the room.
    let path = network_store_path(&linked.folder.join("fleet.db"), &library.id).unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert_eq!(takes(garden, "porch", &cedar), Err(ROOM_STORE));
    assert_eq!(takes(garden, "porch", &hazel), Err(NO_ROOM));
}

/// It left the other one, or was never in it, and the link still counts here.
#[test]
fn a_home_that_is_not_in_both_networks_takes_nothing_into_a_shared_room() {
    let linked = Linked::new();
    let library = &linked.library;
    let birch = linked.member(library, "birch");
    let rooms = linked.porch(&[&birch]);
    let alone = Alone::new(&linked);
    let members = Mutex::new(alone.store());
    assert_eq!(
        alone.links().counted(&members, &library.id),
        slice::from_ref(&linked.garden.id)
    );
    let takes =
        |links: SharedLinks| links.require_writer(&rooms, &members, &library.id, "porch", &birch);
    assert!(takes(linked.links()).is_ok());
    assert_eq!(takes(alone.links()), Err(NO_ROOM));
}

/// One key in both networks, which no Radio makes for itself.
#[test]
fn a_key_the_other_network_removed_writes_into_no_shared_room() {
    let linked = Linked::new();
    let (garden, library, links) = (&linked.garden, &linked.library, linked.links());
    let twin = SecretKey::generate();
    for side in [garden, library] {
        linked.admit(side, "twin", &twin);
    }
    let twin = twin.public();
    let rooms = linked.porch(&[&twin]);
    let takes = |side: &Side| {
        let members = Mutex::new(linked.store(side));
        links.require_writer(&rooms, &members, &side.id, "porch", &twin)
    };
    assert!(takes(garden).is_ok() && takes(library).is_ok());
    linked
        .store(library)
        .remove(&library.key, &twin.to_string(), now())
        .unwrap();
    assert_eq!(
        (takes(garden), takes(library)),
        (Err(NO_ROOM), Err(NO_ROOM))
    );
}

#[test]
fn a_computer_in_one_network_counts_a_link_it_sends_no_room_of_its_own_over() {
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let alone = Alone::new(&linked);
    let members = Mutex::new(alone.store());
    let counted = || alone.links().counted(&members, &library.id);
    assert_eq!(counted(), slice::from_ref(&garden.id));
    assert!(alone.links().sent_with(&members, &library.id).is_empty());
    alone.mark(&linked, Scope::External);
    assert!(counted().is_empty());
}

#[test]
fn a_shared_room_is_read_only_only_where_its_link_is_known_not_to_count() {
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let stopped = |homed: bool| linked.links().stopped(&garden.id, &library.id, homed);
    assert_eq!((stopped(true), stopped(false)), (Ok(false), Ok(false)));
    linked.mark(library, Scope::External);
    assert_eq!((stopped(true), stopped(false)), (Ok(true), Ok(true)));
    linked.mark(library, Scope::Internal);
    assert_eq!(stopped(true), Ok(false), "asked anew each time");

    // Of a store that can't be read nobody knows whether the link ended.
    for side in [garden, library] {
        let path = network_store_path(&linked.folder.join("fleet.db"), &side.id).unwrap();
        let kept = std::fs::read(&path).unwrap();
        for ending in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ending}", path.display()));
        }
        std::fs::write(&path, "not a store").unwrap();
        assert!(stopped(true).is_err());
        assert!(stopped(false).is_err());
        std::fs::write(&path, kept).unwrap();
    }

    // Marked from outside the link counts for a copy; a home has to be in both.
    linked.leave(library);
    assert_eq!((stopped(true), stopped(false)), (Ok(true), Ok(false)));
    let conn = rusqlite::Connection::open(linked.folder.join("fleet.db")).unwrap();
    conn.execute_batch("DROP TABLE link_marks").unwrap();
    assert!(stopped(false).is_err(), "nor of a mark that can't be read");
}

/// Its own key has no row in its own store of the network.
#[test]
fn what_this_computer_wrote_itself_comes_back_to_it() {
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let home = linked.member(library, "maple");
    let alone = Alone::new(&linked);
    let own = SecretKey::generate().public();
    let mut rooms = RoomStore::open(&alone.folder.join("rooms.db")).unwrap();
    let rate = radio_rooms::Rate {
        minute: 30,
        day: 1000,
    };
    let [from, own_key] = [&home, &own].map(ToString::to_string);
    let members = Mutex::new(alone.store());
    let mut pushed = push(&garden.id, &[&home, &own]);
    alone
        .links()
        .require_shown(&mut pushed, &members, &library.id, &own_key, &from)
        .unwrap();
    rooms
        .cache_participant_push(
            &library.id,
            &own_key,
            "maple",
            &from,
            &pushed,
            |_| None,
            rate,
            now(),
        )
        .unwrap();
    let asked = ("porch", Some(2));
    let held = alone
        .links()
        .require_held(&rooms, &members, &library.id, (&own_key, &from), asked);
    assert_eq!(held, Ok(()));
}

/// The home asks the records of the network the room belongs to, whichever link a write comes over.
#[test]
fn a_mute_holds_for_a_key_that_writes_over_the_other_networks_link() {
    use crate::server::{
        mutes::ModeratedRoom,
        room_home::{LinkStore, NetworkHome},
    };
    use radio_link::{
        moderation::Act,
        room::{Incoming, RoomHome},
        wire::RoomPost,
    };
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let twin = SecretKey::generate();
    for side in [garden, library] {
        linked.admit(side, "twin", &twin);
    }
    let twin = twin.public();
    let rooms = linked.porch(&[&twin]);
    let secret = rooms.room_secret(&garden.id, "porch").unwrap().unwrap();
    let own = garden.own().to_string();
    let porch = ModeratedRoom::new(&garden.id, &own, "porch", secret, Some(&library.id));
    let (wake, _woken) = std::sync::mpsc::sync_channel(1);
    let writes = |side: &Side, id: char| {
        let home = NetworkHome::open(
            LinkStore::new(&linked.folder.join("rooms.db"), None),
            "maple".into(),
            side.id.clone(),
            side.own().to_string(),
            wake.clone(),
            std::sync::Arc::new(Mutex::new(linked.store(side))),
            linked.links(),
        );
        home.post(&Incoming {
            from: twin,
            from_name: "twin",
            network: &side.id,
            post: &RoomPost {
                room: "porch".into(),
                id: id.to_string().repeat(32),
                author_kind: "helper".into(),
                author: "finch".into(),
                body: "hello".into(),
                sent: (now() * 1000.0) as u64,
                at: (now() * 1000.0) as u64,
                quote: None,
            },
        })
    };
    assert_eq!((writes(garden, '1'), writes(library, '2')), (Ok(2), Ok(3)));
    let mute = Act::Mute {
        room: porch.name,
        subject: twin.to_string(),
        after: 3,
    };
    linked.store(garden).moderate(&garden.key, mute).unwrap();
    assert_eq!(
        (writes(garden, '3'), writes(library, '4')),
        (Err(BAD_POST), Err(BAD_POST))
    );
}

/// Each network's copy has the home's own key for what the home wrote.
#[test]
fn both_networks_hash_what_the_home_wrote_the_same() {
    use crate::server::{hides::message_hash, mutes::ModeratedRoom};
    let secret = "5".repeat(64);
    let shared = ModeratedRoom::new("garden", "crane", "porch", secret, Some("library"));
    let hash = |home: &str, author: &str| {
        let held = radio_rooms::Numbered {
            home: home.into(),
            author: author.into(),
            kind: "post",
            sent_at: 7,
            body: "hello".into(),
        };
        message_hash(&shared, "porch", 1, &held)
    };
    assert_eq!(hash("crane", "crane"), hash("heron", "heron"));
    assert_eq!(hash("crane", "birch"), hash("heron", "birch"));
    assert_ne!(hash("crane", "crane"), hash("crane", "birch"));
}

/// A founder needs no card. One taken for it because their card was signed just then would go into a push
/// that nothing shows them for, and the room, refused, would wait half a minute.
#[test]
fn a_member_whose_card_comes_just_then_is_not_taken_for_the_founder() {
    let linked = Linked::new();
    let (garden, library) = (&linked.garden, &linked.library);
    let counting = linked.links().counting(&garden.id, &library.id);
    let counting = counting.unwrap().unwrap();
    let members = linked.store(garden);
    let founder = library.own().to_string();
    let founder = counting.shown(&members, &founder).unwrap();
    assert!(matches!(founder, Shown::Member));
    for nth in 0..40 {
        let birch = linked.member(library, &format!("birch-{nth}"));
        let key = birch.to_string();
        let mut shown = counting.shown(&members, &key).unwrap();
        assert!(matches!(shown, Shown::Unproven));
        std::thread::scope(|scope| {
            let signing = scope.spawn(|| linked.show(library, garden, &birch));
            // One more look after the signing ended, so a card that never comes fails the test.
            let mut ended = false;
            while matches!(shown, Shown::Unproven) && !ended {
                ended = signing.is_finished();
                shown = counting.shown(&members, &key).unwrap();
            }
        });
        assert!(matches!(shown, Shown::Card(_)), "the card of member {nth}");
    }
}
