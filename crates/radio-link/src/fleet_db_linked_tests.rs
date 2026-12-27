use super::*;
use crate::fleet_db::linked::LinkedNetwork;

const FOUNDER_ONLY: &str = "only the founder changes the network's record";
const NOT_LINKED: &str = "the network isn't linked with that one";

/// A network of its own in a store of its own, with its founder's key.
struct Side {
    temp: Temp,
    db: FleetDb,
    founder: iroh::SecretKey,
}

impl Side {
    fn new(id: char, name: &str) -> Self {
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

    fn record(&self) -> FleetRecord {
        self.db.fleet().unwrap().unwrap()
    }

    fn link(&mut self, other: &FleetRecord) -> Result<FleetRecord, &'static str> {
        self.db.link_network(&self.founder, other)
    }

    /// A record of this network with only its version, or its founder's choices, moved on.
    fn next(&self, change: impl FnOnce(&mut fleet::FleetBody)) -> FleetRecord {
        let mut body = self.record().body;
        body.version += 1;
        change(&mut body);
        fleet::sign(body, fleet::Signer::Founder, &self.founder)
    }

    /// Hands the network to `founder` with the recovery key, and stores that.
    fn recover(&mut self, founder: &iroh::SecretKey) -> FleetRecord {
        let text = fs::read_to_string(self.temp.link().join("network-recovery.key")).unwrap();
        let bytes: [u8; 32] = data_encoding::HEXLOWER
            .decode(text.trim().as_bytes())
            .unwrap()
            .try_into()
            .unwrap();
        let mut body = self.record().body;
        body.epoch += 1;
        body.founder = founder.public().to_string();
        let record = fleet::sign(
            body,
            fleet::Signer::Recovery,
            &iroh::SecretKey::from_bytes(&bytes),
        );
        self.db.store_record(&record).unwrap();
        self.founder = founder.clone();
        record
    }

    fn only(&self) -> LinkedNetwork {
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

#[test]
fn a_personal_network_is_not_linked_yet() {
    let temp = Temp::new();
    let mut db = temp.open();
    let node = iroh::SecretKey::generate();
    let library = Side::new('b', "library");
    assert_eq!(
        db.link_network(&node, &library.record()),
        Err("not in a fleet")
    );
    db.found(&node, "home", &temp.link()).unwrap();
    let before = db.fleet().unwrap();
    assert_eq!(
        db.link_network(&node, &library.record()),
        Err("the personal network can't be linked yet")
    );
    assert_eq!(db.apply_linked_record(&library.record()), Err(NOT_LINKED));
    assert_eq!(db.fleet().unwrap(), before);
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
    let mut claimed = library.next(|body| body.links = vec![own_entry.clone()]).body;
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

#[test]
fn a_new_founder_on_either_side_ends_the_link_until_it_is_signed_again() {
    let (mut garden, mut library) = garden_and_library();
    garden.link(&library.record()).unwrap();
    library.link(&garden.record()).unwrap();
    garden.db.apply_linked_record(&library.record()).unwrap();
    assert!(garden.only().agreed && library.only().agreed);

    // The founder whose key was lost can't speak for the network under its new founder, and the
    // new one was never linked with.
    let recovered = library.recover(&iroh::SecretKey::generate());
    assert_eq!(garden.db.apply_linked_record(&recovered), Err(NOT_LINKED));
    assert!(!library.only().agreed);

    let before = garden.record();
    garden.link(&recovered).unwrap();
    assert_eq!(garden.record().body.version, before.body.version + 1);
    assert_eq!(garden.only().record, Some(recovered.clone()));
    assert_eq!(garden.only().entry, recovered.body.link_entry());
    assert_eq!(garden.kept(), 1);
    // The library's own entry for the garden, which kept its founder, still stands.
    assert!(garden.only().agreed);
    assert_eq!(library.db.apply_linked_record(&garden.record()), Ok(true));
    assert!(library.only().agreed);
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
