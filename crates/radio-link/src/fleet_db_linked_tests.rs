use super::*;
use crate::fleet_db::linked::LinkedNetwork;
use crate::link_ask::LinkedCopy;

const FOUNDER_ONLY: &str = "only the founder changes the network's record";
const NOT_LINKED: &str = "the network isn't linked with that one";
const OTHER_FOUNDER: &str = "that network is linked here under another founder; unlink it first";
const NOT_FOUNDER_SIGNED: &str = "that record isn't signed by its network's founder";

/// A network of its own in a store of its own, with its founder's key.
pub(super) struct Side {
    pub(super) temp: Temp,
    pub(super) db: FleetDb,
    pub(super) founder: iroh::SecretKey,
}

impl Side {
    pub(super) fn new(id: char, name: &str) -> Self {
        let temp = Temp::new();
        let mut db = temp.open();
        let founder = iroh::SecretKey::generate();
        db.found_network(
            &founder,
            &id.to_string().repeat(64),
            name,
            &temp.link().join("network-recovery.key"),
        )
        .unwrap();
        Self { temp, db, founder }
    }

    pub(super) fn record(&self) -> FleetRecord {
        self.db.fleet().unwrap().unwrap()
    }

    pub(super) fn link(&mut self, other: &FleetRecord) -> Result<FleetRecord, &'static str> {
        self.db.link_network(&self.founder, other)
    }

    /// A record of this network with only its version, or its founder's choices, moved on.
    pub(super) fn next(&self, change: impl FnOnce(&mut fleet::FleetBody)) -> FleetRecord {
        let mut body = self.record().body;
        body.version += 1;
        change(&mut body);
        fleet::sign(body, fleet::Signer::Founder, &self.founder)
    }

    fn recovery(&self) -> iroh::SecretKey {
        let text = fs::read_to_string(self.temp.link().join("network-recovery.key")).unwrap();
        let bytes: [u8; 32] = data_encoding::HEXLOWER
            .decode(text.trim().as_bytes())
            .unwrap()
            .try_into()
            .unwrap();
        iroh::SecretKey::from_bytes(&bytes)
    }

    /// Hands the network to `founder` with the recovery key, and stores that.
    pub(super) fn recover(&mut self, founder: &iroh::SecretKey) -> FleetRecord {
        let mut body = self.record().body;
        body.epoch += 1;
        body.founder = founder.public().to_string();
        let record = fleet::sign(body, fleet::Signer::Recovery, &self.recovery());
        self.db.store_record(&record).unwrap();
        self.founder = founder.clone();
        record
    }

    pub(super) fn only(&self) -> LinkedNetwork {
        let mut linked = self.db.linked_networks().unwrap();
        assert_eq!(linked.len(), 1);
        linked.remove(0)
    }

    fn kept(&self) -> i64 {
        self.db
            .conn
            .query_row("SELECT count(*) FROM linked_networks", [], |row| row.get(0))
            .unwrap()
    }
}

fn garden_and_library() -> (Side, Side) {
    (Side::new('a', "garden"), Side::new('b', "library"))
}

#[test]
fn a_link_stands_only_once_both_founders_have_signed_it() {
    let (mut garden, mut library) = garden_and_library();
    assert!(garden.db.linked_networks().unwrap().is_empty());

    let garden_signed = garden.link(&library.record()).unwrap();
    assert_eq!(garden_signed, garden.record());
    assert_eq!(garden_signed.body.version, 2);
    let one = garden.only();
    assert_eq!(one.record, Some(library.record()));
    assert_eq!(one.entry, library.record().body.link_entry());
    assert!(!one.agreed);

    library.link(&garden_signed).unwrap();
    assert!(library.only().agreed);
    assert!(!garden.only().agreed);
    assert_eq!(garden.db.apply_linked_record(&library.record()), Ok(true));
    assert!(garden.only().agreed);
    assert_eq!(garden.only().record, Some(library.record()));
}

#[test]
fn only_the_founder_links_or_unlinks_and_a_refusal_writes_nothing() {
    let (mut garden, library) = garden_and_library();
    let other = library.record();
    for key in [iroh::SecretKey::generate(), library.founder.clone()] {
        let before = garden.record();
        assert_eq!(garden.db.link_network(&key, &other), Err(FOUNDER_ONLY));
        assert_eq!((garden.record(), garden.kept()), (before, 0));
    }
    garden.link(&other).unwrap();
    let before = garden.record();
    let stranger = iroh::SecretKey::generate();
    // The same link again changes nothing, and still only the founder may ask for it.
    assert_eq!(garden.db.link_network(&stranger, &other), Err(FOUNDER_ONLY));
    assert_eq!(
        garden
            .db
            .unlink_network(&stranger, &other.body.link_entry()),
        Err(FOUNDER_ONLY)
    );
    assert_eq!((garden.record(), garden.kept()), (before, 1));
}

#[test]
fn a_network_links_with_no_record_that_does_not_verify_and_never_with_itself() {
    let (mut garden, library) = garden_and_library();
    let mut forged = library.record();
    forged.body.name = "orchard".into();
    assert_eq!(
        garden.link(&forged),
        Err("the fleet record's signature does not verify")
    );
    let own = garden.record();
    assert_eq!(
        garden.link(&own),
        Err("a network can't be linked with itself")
    );
    // A stranger's record under the network's own id is that network too, whoever signed it.
    let stranger = iroh::SecretKey::generate();
    let (same_id, _) = fleet::found_network(&stranger, &own.body.id, "garden").unwrap();
    assert_eq!(
        garden.link(&same_id),
        Err("a network can't be linked with itself")
    );
    assert_eq!((garden.record(), garden.kept()), (own, 0));
}

/// `home`, a personal network, and the key that founded it.
fn home() -> (Temp, FleetDb, iroh::SecretKey) {
    let temp = Temp::new();
    let mut db = temp.open();
    let node = iroh::SecretKey::generate();
    db.found(&node, "home", &temp.link()).unwrap();
    (temp, db, node)
}

#[test]
fn the_personal_network_links_with_another_and_each_shows_the_other_its_record() {
    let temp = Temp::new();
    let mut library = Side::new('b', "library");
    let nowhere = temp
        .open()
        .link_network(&iroh::SecretKey::generate(), &library.record());
    assert_eq!(nowhere, Err("not in a fleet"));

    let (_temp, mut db, node) = home();
    let before = db.fleet().unwrap().unwrap();
    let linked = db.link_network(&node, &library.record()).unwrap();
    assert_eq!(linked.body.version, before.body.version + 1);
    assert_eq!(linked.body.links, [library.record().body.link_entry()]);
    assert_eq!(linked.signer, fleet::Signer::Founder);
    assert_eq!(db.fleet().unwrap(), Some(linked.clone()));
    assert!(!db.linked_networks().unwrap()[0].agreed);

    let theirs = library.link(&linked).unwrap();
    let side = db.other_side().unwrap();
    let shown = library.db.copy_for(&side).unwrap().unwrap();
    assert_eq!(shown.record, theirs);
    assert_eq!(db.apply_linked(&shown), Ok(true));
    assert!(db.linked_networks().unwrap()[0].agreed);

    // Ended here, the other network hears of it from this store's own chain of records.
    let ended = db
        .unlink_network(&node, &theirs.body.link_entry())
        .unwrap();
    let side = library.db.other_side().unwrap();
    let shown = db.copy_for(&side).unwrap().unwrap();
    assert_eq!(shown.record, ended);
    assert_eq!(library.db.apply_linked(&shown), Ok(true));
    assert!(!library.db.linked_networks().unwrap()[0].agreed);
}

#[test]
fn only_the_founder_of_the_personal_network_links_it() {
    let (_temp, mut db, _) = home();
    let library = Side::new('b', "library");
    let refused = db.link_network(&iroh::SecretKey::generate(), &library.record());
    assert_eq!(refused, Err(NOT_THE_FOUNDER));
    assert_eq!(db.linked_networks(), Ok(vec![]));
}

#[test]
fn a_ninth_link_is_refused_and_the_same_one_again_is_not() {
    let mut garden = Side::new('a', "garden");
    let others: Vec<FleetRecord> = "bcdef0123"
        .chars()
        .map(|id| Side::new(id, "library").record())
        .collect();
    for other in &others[..8] {
        garden.link(other).unwrap();
    }
    let full = garden.record();
    assert_eq!(
        garden.link(&others[8]),
        Err("too many linked networks; at most 8")
    );
    assert_eq!(garden.link(&others[0]), Ok(full.clone()));
    assert_eq!((garden.record(), garden.kept()), (full, 8));
    let entries: Vec<_> = others[..8].iter().map(|o| o.body.link_entry()).collect();
    let linked = garden.db.linked_networks().unwrap();
    assert_eq!(
        linked.iter().map(|l| l.entry.clone()).collect::<Vec<_>>(),
        entries
    );
}

#[test]
fn linking_again_keeps_the_newest_record_of_the_other_network() {
    let (mut garden, library) = garden_and_library();
    let first = library.record();
    let second = library.next(|body| body.admitters = vec![garden.founder.public().to_string()]);
    garden.link(&first).unwrap();
    let signed = garden.record();
    assert_eq!(garden.link(&second), Ok(signed.clone()));
    assert_eq!(garden.only().record, Some(second.clone()));
    assert_eq!(garden.link(&first), Ok(signed));
    assert_eq!(garden.only().record, Some(second));
}

#[test]
fn a_record_passed_on_counts_only_for_a_linked_network_with_the_keys_the_founder_signed_for() {
    let (mut garden, library) = garden_and_library();
    let other = library.record();
    assert_eq!(garden.db.apply_linked_record(&other), Err(NOT_LINKED));
    garden.link(&other).unwrap();

    // Someone else's record under the linked network's id, whether or not it names its real keys.
    let stranger = iroh::SecretKey::generate();
    let own_entry = garden.record().body.link_entry();
    let mut claimed = library
        .next(|body| body.links = vec![own_entry.clone()])
        .body;
    claimed.founder = stranger.public().to_string();
    let forged = fleet::sign(claimed.clone(), fleet::Signer::Founder, &stranger);
    assert!(forged.verify().is_ok());
    assert_eq!(garden.db.apply_linked_record(&forged), Err(NOT_LINKED));
    claimed.founder = other.body.founder.clone();
    let forged = fleet::sign(claimed, fleet::Signer::Founder, &stranger);
    assert_eq!(
        garden.db.apply_linked_record(&forged),
        Err("the fleet record's signature does not verify")
    );
    assert_eq!(garden.only().record, Some(other));
    assert!(!garden.only().agreed);
}

#[test]
fn an_older_record_passed_on_never_brings_back_a_link_the_other_network_ended() {
    let (mut garden, library) = garden_and_library();
    garden.link(&library.record()).unwrap();
    let own_entry = garden.record().body.link_entry();
    let agreed = library.next(|body| body.links = vec![own_entry]);
    let ended = library.next(|body| body.version += 1);
    assert_eq!(garden.db.apply_linked_record(&agreed), Ok(true));
    assert!(garden.only().agreed);
    assert_eq!(garden.db.apply_linked_record(&agreed), Ok(false));
    assert_eq!(garden.db.apply_linked_record(&ended), Ok(true));
    assert!(!garden.only().agreed);
    assert_eq!(garden.db.apply_linked_record(&agreed), Ok(false));
    assert!(!garden.only().agreed);
    assert_eq!(garden.only().record, Some(ended));
}

#[test]
fn unlinking_drops_the_entry_and_what_was_kept_of_the_other_network() {
    let (mut garden, library) = garden_and_library();
    let orchard = Side::new('c', "orchard");
    let entry = library.record().body.link_entry();
    assert_eq!(
        garden.db.unlink_network(&garden.founder, &entry),
        Err(NOT_LINKED)
    );
    garden.link(&library.record()).unwrap();
    garden.link(&orchard.record()).unwrap();
    let record = garden.db.unlink_network(&garden.founder, &entry).unwrap();
    assert_eq!(record, garden.record());
    assert_eq!(record.body.version, 4);
    assert_eq!(garden.only().entry, orchard.record().body.link_entry());
    assert_eq!(garden.kept(), 1);
    assert_eq!(
        garden.db.apply_linked_record(&library.record()),
        Err(NOT_LINKED)
    );
}

#[test]
fn a_member_follows_its_founders_links() {
    let (mut garden, library) = garden_and_library();
    let mut member = Side::new('a', "garden");
    // The same network at a member: its founder's record, in a store of the member's own.
    member
        .db
        .conn
        .execute(
            "UPDATE fleet SET record = ?1",
            [serde_json::to_string(&garden.record()).unwrap()],
        )
        .unwrap();
    let linked = garden.link(&library.record()).unwrap();
    member.db.store_record(&linked).unwrap();
    assert_eq!(member.only().record, None);
    assert!(!member.only().agreed);
    assert_eq!(member.db.apply_linked_record(&library.record()), Ok(true));
    assert_eq!(member.only().record, Some(library.record()));

    let unlinked = garden
        .db
        .unlink_network(&garden.founder, &library.record().body.link_entry())
        .unwrap();
    member.db.store_record(&unlinked).unwrap();
    assert!(member.db.linked_networks().unwrap().is_empty());
    assert_eq!(member.kept(), 0);
}

/// Two linked networks, each holding the other's newest record.
pub(super) fn linked() -> (Side, Side) {
    let (mut garden, mut library) = garden_and_library();
    garden.link(&library.record()).unwrap();
    library.link(&garden.record()).unwrap();
    garden.db.apply_linked_record(&library.record()).unwrap();
    assert!(garden.only().agreed && library.only().agreed);
    (garden, library)
}

#[test]
fn a_new_founder_ends_the_link_on_both_sides_until_it_is_signed_again() {
    let (mut garden, mut library) = linked();
    let stolen = library.founder.clone();
    let lost = library.record();
    let old_entry = garden.only().entry;

    let recovered = library.recover(&iroh::SecretKey::generate());
    assert!(!library.only().agreed);
    let before = garden.record();
    assert_eq!(garden.db.apply_linked_record(&recovered), Ok(true));
    assert_eq!(garden.db.apply_linked_record(&recovered), Ok(false));
    assert_eq!(garden.record(), before);
    let ended = garden.only();
    assert_eq!((ended.entry, ended.agreed), (old_entry.clone(), false));
    assert_eq!(ended.record, Some(recovered.clone()));

    // Whoever took the old founder's key can't bring the link back, passed on or asked for.
    let mut body = lost.body;
    body.version += 100;
    let taken = fleet::sign(body, fleet::Signer::Founder, &stolen);
    assert_eq!(garden.db.apply_linked_record(&taken), Ok(false));
    assert!(!garden.only().agreed);
    assert_eq!(
        garden.link(&taken),
        Err("that network has a newer founder than the one who signed this")
    );

    // The new founder's own record can be linked, and takes the old one's place.
    assert_eq!(garden.link(&recovered), Err(NOT_FOUNDER_SIGNED));
    let signed = library.next(|_| ());
    library.db.store_record(&signed).unwrap();
    assert_eq!(garden.db.apply_linked_record(&signed), Err(NOT_LINKED));
    garden.link(&signed).unwrap();
    assert_eq!(garden.record().body.version, before.body.version + 1);
    assert_eq!(garden.only().record, Some(signed.clone()));
    assert_ne!(garden.only().entry, old_entry);
    assert_eq!(garden.kept(), 1);
    // The library's own entry for the garden, which kept its founder, still stands.
    assert!(garden.only().agreed);
    assert_eq!(library.db.apply_linked_record(&garden.record()), Ok(true));
    assert!(library.only().agreed);
}

#[test]
fn only_the_recovery_key_the_link_was_signed_for_ends_it() {
    let (mut garden, library) = linked();
    let held = garden.only();
    let stranger = iroh::SecretKey::generate();
    let mut body = library.record().body;
    body.epoch += 1;
    body.founder = stranger.public().to_string();
    // Anyone can write the real recovery key into a record and sign it as its founder.
    let claimed = fleet::sign(body.clone(), fleet::Signer::Founder, &stranger);
    assert!(claimed.verify().is_ok());
    assert_eq!(garden.db.apply_linked_record(&claimed), Err(NOT_LINKED));
    assert_eq!(garden.link(&claimed), Err(OTHER_FOUNDER));
    let unsigned = fleet::sign(body.clone(), fleet::Signer::Recovery, &stranger);
    assert_eq!(
        garden.db.apply_linked_record(&unsigned),
        Err("the fleet record's signature does not verify")
    );
    let recovery = iroh::SecretKey::generate();
    body.recovery = recovery.public().to_string();
    let other_key = fleet::sign(body, fleet::Signer::Recovery, &recovery);
    assert!(other_key.verify().is_ok());
    assert_eq!(garden.db.apply_linked_record(&other_key), Err(NOT_LINKED));
    // The same recovery key may be another network's too.
    let mut body = library.record().body;
    body.id = "c".repeat(64);
    body.epoch += 1;
    let other_id = fleet::sign(body, fleet::Signer::Recovery, &library.recovery());
    assert!(other_id.verify().is_ok());
    assert_eq!(garden.db.apply_linked_record(&other_id), Err(NOT_LINKED));
    assert_eq!(garden.only(), held);
}

#[test]
fn a_recovery_without_a_new_epoch_changes_nothing() {
    let (mut garden, library) = linked();
    let held = garden.only();
    let mut body = library.record().body;
    body.version = u64::MAX;
    body.founder = iroh::SecretKey::generate().public().to_string();
    let same_epoch = fleet::sign(body, fleet::Signer::Recovery, &library.recovery());
    assert!(same_epoch.verify().is_ok());
    assert_eq!(garden.db.apply_linked_record(&same_epoch), Ok(false));
    assert_eq!(garden.only(), held);
    assert_eq!(
        garden.db.apply_linked_record(&library.next(|_| ())),
        Ok(true)
    );
}

#[test]
fn a_network_with_every_link_taken_can_follow_one_to_its_new_founder() {
    let (mut garden, mut library) = linked();
    for id in "cdef012".chars() {
        garden.link(&Side::new(id, "orchard").record()).unwrap();
    }
    assert_eq!(garden.record().body.links.len(), 8);
    let recovered = library.recover(&iroh::SecretKey::generate());
    garden.db.apply_linked_record(&recovered).unwrap();
    let signed = library.next(|_| ());
    garden.link(&signed).unwrap();
    let links = garden.record().body.links;
    assert_eq!(links.len(), 8);
    assert_eq!(links.last(), Some(&signed.body.link_entry()));
}

#[test]
fn a_recovery_signed_record_never_makes_a_link() {
    let (mut garden, mut library) = garden_and_library();
    library.recover(&iroh::SecretKey::generate());
    let signed = library.next(|_| ());
    library.db.store_record(&signed).unwrap();
    garden.link(&signed).unwrap();
    // A member that has the garden's record and nothing yet of the library's.
    garden
        .db
        .conn
        .execute("DELETE FROM linked_networks", [])
        .unwrap();
    let mut body = signed.body.clone();
    body.version = u64::MAX;
    body.links = vec![garden.record().body.link_entry()];
    let by_recovery = fleet::sign(body, fleet::Signer::Recovery, &library.recovery());
    assert!(by_recovery.verify().is_ok());
    assert_eq!(
        garden.db.apply_linked_record(&by_recovery),
        Err(NOT_FOUNDER_SIGNED)
    );
    assert_eq!(garden.only().record, None);
    assert_eq!(garden.db.apply_linked_record(&signed), Ok(true));
}

#[test]
fn no_network_is_linked_while_an_entry_is_for_one_not_known_here() {
    let (mut garden, library) = garden_and_library();
    let orchard = Side::new('c', "orchard");
    let entry = library.record().body.link_entry();
    garden.link(&library.record()).unwrap();
    garden
        .db
        .conn
        .execute("DELETE FROM linked_networks", [])
        .unwrap();
    let before = garden.record();
    assert_eq!(
        garden.link(&orchard.record()),
        Err("a network linked before isn't known on this computer; unlink it first")
    );
    assert_eq!((garden.record(), garden.kept()), (before.clone(), 0));
    // The same network again makes it known, and unlinking it is the other way out.
    assert_eq!(garden.link(&library.record()), Ok(before));
    assert_eq!(garden.only().record, Some(library.record()));
    garden.db.unlink_network(&garden.founder, &entry).unwrap();
    garden.link(&orchard.record()).unwrap();
}

#[test]
fn a_copy_that_brings_the_recovery_ends_the_link_with_no_earlier_record_here() {
    let (garden, mut library) = linked();
    let links = garden.record().body.links;
    let agreed = library.record();
    let other = garden.db.other_side().unwrap();
    let copy = library.db.copy_for(&other).unwrap().unwrap();
    assert_eq!((&copy.record, &copy.ended), (&agreed, &None));

    // Whoever took the founder's key goes on signing; the recovery key names another founder.
    let stolen = library.founder.clone();
    let mut body = agreed.body.clone();
    body.version += 100;
    let taken = LinkedCopy {
        record: fleet::sign(body, fleet::Signer::Founder, &stolen),
        ended: None,
    };
    let recovered = library.recover(&iroh::SecretKey::generate());
    let signed = library.next(|_| ());
    library.db.store_record(&signed).unwrap();
    // The new founder's own record says nothing to a network linked under the one before.
    let copy = library.db.copy_for(&other).unwrap().unwrap();
    assert_eq!((&copy.record, &copy.ended), (&agreed, &Some(recovered.clone())));
    // Nor does a second recovery hide the first; the newest is what it shows.
    let again = library.recover(&iroh::SecretKey::generate());
    let newest = library.db.copy_for(&other).unwrap().unwrap();
    assert_eq!((&newest.record, &newest.ended), (&agreed, &Some(again)));

    for before in [None, Some(&taken)] {
        // A member with the garden's record and, at first, nothing yet of the library's.
        let mut member = Side::new('a', "garden");
        member
            .db
            .conn
            .execute(
                "UPDATE fleet SET record = ?1",
                [serde_json::to_string(&garden.record()).unwrap()],
            )
            .unwrap();
        if let Some(taken) = before {
            assert_eq!(member.db.apply_linked(taken), Ok(true));
            assert!(member.only().agreed, "it can't tell");
        }
        // Not on the word of whoever brings it: the recovery key has to have signed.
        let mut forged = copy.clone();
        let body = recovered.body.clone();
        forged.ended = Some(fleet::sign(body, fleet::Signer::Recovery, &stolen));
        assert_eq!(
            member.db.apply_linked(&forged),
            Err("not a copy of a network's record")
        );
        assert_eq!(member.db.apply_linked(&copy), Ok(true));
        assert_eq!(member.only().record, Some(recovered.clone()));
        assert!(!member.only().agreed);
        assert_eq!(member.db.apply_linked(&copy), Ok(false));
        assert_eq!(member.db.apply_linked(&taken), Ok(false));
        assert!(!member.only().agreed);
        // What it holds is what it shows the next one.
        assert_eq!(member.db.linked_copy(&links[0]), Ok(Some(copy.clone())));
    }
}

#[test]
fn a_network_shows_a_copy_only_to_one_that_links_with_it() {
    let (garden, library) = linked();
    let own = garden.db.other_side().unwrap();
    assert_eq!(own.links, garden.record().body.links);
    assert_eq!(own.own, [garden.record().body.link_entry()]);
    assert_eq!(garden.db.copy_for(&own), Ok(None));
    assert_eq!(library.db.copy_for(&OtherSide::default()), Ok(None));
    let other = library.db.other_side().unwrap();
    let copy = garden.db.copy_for(&other).unwrap().unwrap();
    assert_eq!(copy.record, garden.record());
    let mut orchard = Side::new('c', "orchard");
    assert_eq!(orchard.db.apply_linked(&copy), Err(NOT_LINKED));
    let temp = Temp::new();
    let (mut personal, _) = temp.found();
    assert_eq!(personal.apply_linked(&copy), Err(NOT_LINKED));
    assert_eq!(personal.copy_for(&own), Ok(None));
}

#[test]
fn a_network_shows_only_what_its_founder_agreed_to_show() {
    let (mut garden, mut library) = garden_and_library();
    // The garden alone has signed: the library's members show it nothing.
    garden.link(&library.record()).unwrap();
    let other = garden.db.other_side().unwrap();
    assert_eq!(library.db.copy_for(&other), Ok(None));
    let agreed = library.link(&garden.record()).unwrap();
    let shown = |library: &Side, other: &OtherSide| {
        let copy = library.db.copy_for(other).unwrap().unwrap();
        assert_eq!(copy.ended, None);
        copy.record
    };
    assert_eq!(shown(&library, &other), agreed);
    let changed = library.next(|_| ());
    library.db.store_record(&changed).unwrap();
    assert_eq!(shown(&library, &other), changed);

    // The first record without the garden ends the link, and nothing later is shown.
    let entry = garden.record().body.link_entry();
    let founder = library.founder.clone();
    let ended = library.db.unlink_network(&founder, &entry).unwrap();
    library.db.store_record(&library.next(|_| ())).unwrap();
    assert_eq!(shown(&library, &other), ended);
    let again = library.link(&garden.record()).unwrap();
    assert_eq!(shown(&library, &other), again);

    // The garden's founder is replaced: the library named the one before, so it still shows it.
    garden.recover(&iroh::SecretKey::generate());
    let other = garden.db.other_side().unwrap();
    assert_eq!(other.own.len(), 2);
    assert_eq!(shown(&library, &other), again);
}

#[test]
fn a_recovery_ends_a_link_that_only_the_stolen_key_signed() {
    let (mut garden, mut library) = garden_and_library();
    let first = library.record();
    garden.link(&first).unwrap();
    // It names the garden to the garden alone: no member of the library ever sees that record.
    let named = library.next(|body| {
        body.version += 100;
        body.links = vec![garden.record().body.link_entry()];
    });
    let shown = |library: &Side, garden: &Side| {
        let other = garden.db.other_side().unwrap();
        library.db.copy_for(&other).unwrap()
    };
    let signed_later = library.next(|_| ());
    library.db.store_record(&signed_later).unwrap();
    for held in [first, named] {
        garden.db.apply_linked_record(&held).unwrap();
        assert_eq!(shown(&library, &garden), None);
    }
    assert!(garden.only().agreed);

    let recovered = library.recover(&iroh::SecretKey::generate());
    let copy = shown(&library, &garden).unwrap();
    assert_eq!(copy.ended, Some(recovered.clone()));
    assert_eq!(garden.db.apply_linked(&copy), Ok(true));
    assert!(!garden.only().agreed);
    assert_eq!(garden.only().record, Some(recovered));
}

#[test]
fn a_recovery_is_not_shown_under_an_entry_of_a_later_epoch() {
    let (mut garden, mut library) = garden_and_library();
    // Whoever took the founder's key made up an epoch no recovery reaches.
    let made_up = library.next(|body| body.epoch += 1_000);
    garden.link(&made_up).unwrap();
    library.recover(&iroh::SecretKey::generate());
    // No computer would take such a copy, so none is made.
    let garden = garden.db.other_side().unwrap();
    assert_eq!(library.db.copy_for(&garden), Ok(None));
}

#[test]
fn a_recovery_is_shown_to_a_network_whose_answer_the_founder_never_signed() {
    let (mut garden, mut library) = garden_and_library();
    let asked = library.record();
    garden.link(&asked).unwrap();
    let recovered = library.recover(&iroh::SecretKey::generate());
    let other = garden.db.other_side().unwrap();
    let copy = library.db.copy_for(&other).unwrap().unwrap();
    assert_eq!((copy.record, copy.ended), (asked, Some(recovered)));
    // Without a record from the founder before, there is nobody it was shown to.
    let held = OtherSide {
        held: vec![],
        ..other
    };
    assert_eq!(library.db.copy_for(&held), Ok(None));
}

#[test]
fn a_member_that_joined_after_the_link_ended_shows_that_it_did() {
    let (garden, mut library) = linked();
    let entry = garden.record().body.link_entry();
    let founder = library.founder.clone();
    let ended = library.db.unlink_network(&founder, &entry).unwrap();
    library.db.store_record(&library.next(|_| ())).unwrap();
    let forgotten = "DELETE FROM fleet_records WHERE json_extract(record, '$.body.links[0]') = ?1";
    library.db.conn.execute(forgotten, [&entry]).unwrap();
    let other = garden.db.other_side().unwrap();
    let copy = library.db.copy_for(&other).unwrap().unwrap();
    assert_eq!((copy.record, copy.ended), (ended, None));
}

#[test]
fn a_new_founder_takes_over_none_of_the_links_the_one_before_signed() {
    let (mut garden, library) = linked();
    let inherited = garden.recover(&iroh::SecretKey::generate());
    assert!(!inherited.body.links.is_empty());
    // The library signs the new founder's entry; the garden's has agreed to nothing yet.
    let mut body = library.record().body;
    body.version += 1;
    body.links = vec![inherited.body.link_entry()];
    let signed = fleet::sign(body, fleet::Signer::Founder, &library.founder);
    assert_eq!(garden.db.apply_linked_record(&signed), Ok(true));
    assert!(!garden.only().agreed);
    // Another choice of the founder's isn't a yes to them.
    // Nor may it follow the linked id to a stranger, whatever else it needs to unlink first.
    let stranger = Side::new('b', "library");
    assert_eq!(garden.link(&stranger.record()), Err(OTHER_FOUNDER));
    garden
        .db
        .conn
        .execute("DELETE FROM linked_networks", [])
        .unwrap();
    let mut orchard = Side::new('c', "orchard");
    let record = garden.link(&orchard.record()).unwrap();
    assert_eq!(record.body.links, [orchard.record().body.link_entry()]);

    let entry = orchard.link(&garden.record()).unwrap().body.links[0].clone();
    orchard.recover(&iroh::SecretKey::generate());
    let founder = orchard.founder.clone();
    let record = orchard.db.unlink_network(&founder, &entry).unwrap();
    assert!(record.body.links.is_empty());
    assert_eq!(
        orchard.db.unlink_network(&founder, &entry),
        Err(NOT_LINKED)
    );
}

#[test]
fn a_founder_named_by_recovery_signs_its_record_again_before_a_link_counts() {
    let (garden, mut library) = linked();
    let recovered = library.recover(&iroh::SecretKey::generate());
    assert!(!recovered.body.links.is_empty());
    let signed = library.link(&garden.record()).unwrap();
    assert_eq!(signed.signer, fleet::Signer::Founder);
    assert_eq!(signed.body.version, recovered.body.version + 1);
    assert_eq!(signed.body.links, recovered.body.links);
    assert_eq!(library.link(&garden.record()), Ok(signed));
}

#[test]
fn a_kept_record_that_was_changed_on_disk_is_not_read() {
    let (garden, library) = linked();
    let mut changed = library.record();
    changed.body.name = "orchard".into();
    garden
        .db
        .conn
        .execute(
            "UPDATE linked_networks SET record = ?1",
            [serde_json::to_string(&changed).unwrap()],
        )
        .unwrap();
    assert_eq!(garden.db.linked_networks(), Err(READ));
}

#[test]
fn a_store_from_before_links_opens_with_none() {
    let (garden, _) = garden_and_library();
    let path = garden.temp.path();
    let record = garden.record();
    garden
        .db
        .conn
        .execute_batch("DROP TABLE linked_networks; PRAGMA user_version = 29;")
        .unwrap();
    drop(garden.db);
    let db = FleetDb::open(&path).unwrap();
    assert_eq!(stored_version(&path).unwrap(), SCHEMA_VERSION);
    assert_eq!(db.fleet().unwrap(), Some(record));
    assert!(db.linked_networks().unwrap().is_empty());
}

#[test]
fn forgetting_the_network_drops_what_was_kept_of_the_linked_ones() {
    let (mut garden, library) = garden_and_library();
    garden.link(&library.record()).unwrap();
    garden.db.forget().unwrap();
    assert_eq!(garden.kept(), 0);
    assert!(garden.db.linked_networks().unwrap().is_empty());
}
