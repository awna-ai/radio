use super::linked_tests::Side;
use super::moderation_tests::{Garden, public};
use super::*;
use crate::member_card::{CARDS_MAX, MemberCard, sign_card};
use crate::moderation::Act;

pub(super) const NOW: f64 = 1_900_000_000.0;
pub(super) const DAY: f64 = 86_400.0;
const NOT_AN_ADMITTER: &str = "only the founder or an admitter does that";
const NOT_SHOWN: &str = "no network is linked with this one";

/// The garden's network, where cedar and maple are members, linked with the library's. `library` is
/// the store of one of the library's members.
pub(super) struct Linked {
    pub(super) garden: Garden,
    pub(super) library: Side,
}

impl Linked {
    pub(super) fn new() -> Self {
        let mut garden = Garden::new();
        let mut library = Side::new('b', "library");
        let first = garden.db.fleet().unwrap().unwrap();
        let signed = library.link(&first).unwrap();
        garden.db.link_network(&garden.founder, &signed).unwrap();
        let mut linked = Self { garden, library };
        linked.show();
        assert!(linked.library.only().agreed);
        assert!(linked.garden.db.linked_networks().unwrap()[0].agreed);
        linked
    }

    /// Shows the library the garden's newest record.
    pub(super) fn show(&mut self) {
        let record = self.garden.db.fleet().unwrap().unwrap();
        self.library.db.apply_linked_record(&record).unwrap();
    }

    pub(super) fn entry(&self) -> String {
        self.garden.db.fleet().unwrap().unwrap().body.link_entry()
    }

    pub(super) fn admitter(&mut self, key: &iroh::SecretKey, add: bool) {
        self.garden
            .db
            .change_role(&self.garden.founder, &public(key), Role::Admitter, add)
            .unwrap();
        self.show();
    }

    /// A card for `subject`, whoever `signer` is.
    pub(super) fn card(&self, signer: &iroh::SecretKey, subject: &iroh::SecretKey, at: f64) -> MemberCard {
        sign_card(self.entry(), public(subject), at, signer)
    }

    pub(super) fn takes(&mut self, card: &MemberCard, now: f64) -> bool {
        let cards = std::slice::from_ref(card);
        self.library.db.apply_member_cards(cards, now).unwrap()
    }

    fn knows(&self, key: &iroh::SecretKey, now: f64) -> bool {
        let entry = self.entry();
        self.library
            .db
            .linked_member(&entry, &public(key), now)
            .unwrap()
    }

    /// Fills the list with copies of the one card in it, each under a made-up key.
    fn fill(&self) {
        self.library
            .db
            .conn
            .execute(
                "INSERT INTO linked_members (entry, subject, signer, at, card)
                 WITH RECURSIVE n(i) AS (SELECT 2 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
                 SELECT entry, printf('%064d', i), signer, at, card FROM linked_members, n",
                [LINKED_MEMBERS_MAX as i64],
            )
            .unwrap();
    }

    fn kept(&self) -> i64 {
        self.library
            .db
            .conn
            .query_row("SELECT count(*) FROM linked_members", [], |row| row.get(0))
            .unwrap()
    }
}

#[test]
fn the_founder_signs_a_card_for_each_member_and_the_other_network_knows_them_by_it() {
    let mut linked = Linked::new();
    let Garden {
        db,
        founder,
        cedar,
        maple,
        ..
    } = &linked.garden;
    let stranger = iroh::SecretKey::generate();
    let asked = [cedar, &stranger, founder].map(public);
    let cards = db.sign_member_cards(founder, &asked, NOW).unwrap();
    assert_eq!(cards, [linked.card(founder, cedar, NOW)]);

    let (cedar, maple, founder) = (cedar.clone(), maple.clone(), founder.clone());
    assert!(!linked.knows(&cedar, NOW));
    assert!(linked.takes(&cards[0], NOW));
    assert!(linked.takes(&cards[0], NOW), "it holds that one");
    let mut made_up = cards[0].clone();
    made_up.signature = "0".repeat(128);
    assert!(!linked.takes(&made_up, NOW), "and says so to no one else");
    assert!(linked.knows(&cedar, NOW));
    assert!(!linked.knows(&maple, NOW));
    assert!(linked.knows(&founder, NOW), "the record names it");
    let elsewhere = linked
        .library
        .db
        .linked_member(&"c".repeat(64), &public(&cedar), NOW);
    assert_eq!(elsewhere, Ok(false));
}

#[test]
fn only_the_founder_or_an_admitter_signs_and_only_for_who_is_a_member_now() {
    let mut linked = Linked::new();
    let (cedar, maple) = (linked.garden.cedar.clone(), linked.garden.maple.clone());
    let (_temp, member) = linked.garden.member_store();
    let asked = [public(&cedar)];
    assert_eq!(
        member.sign_member_cards(&maple, &asked, NOW),
        Err(NOT_AN_ADMITTER)
    );
    let founder = linked.garden.founder.clone();
    assert!(member.sign_member_cards(&founder, &asked, NOW).is_err());

    linked.admitter(&maple, true);
    let (_temp, admitter) = linked.garden.member_store();
    let cards = admitter.sign_member_cards(&maple, &asked, NOW).unwrap();
    assert_eq!(cards, [linked.card(&maple, &cedar, NOW)]);

    let garden = &mut linked.garden;
    let removal = Act::Remove {
        subject: public(&cedar),
    };
    garden.db.moderate(&founder, removal).unwrap();
    let cards = garden.db.sign_member_cards(&founder, &asked, NOW);
    assert_eq!(cards, Ok(vec![]));

    let many = vec![public(&maple); CARDS_MAX + 1];
    assert!(garden.db.sign_member_cards(&founder, &many, NOW).is_err());
}

#[test]
fn nobody_signs_a_card_while_no_link_stands() {
    let mut garden = Garden::new();
    let founder = garden.founder.clone();
    let asked = [public(&garden.cedar)];
    let signed = |garden: &Garden| garden.db.sign_member_cards(&founder, &asked, NOW);
    assert_eq!(signed(&garden), Err(NOT_SHOWN));
    // The library has not signed its side.
    let library = Side::new('b', "library");
    garden.db.link_network(&founder, &library.record()).unwrap();
    assert_eq!(signed(&garden), Err(NOT_SHOWN));
}

#[test]
fn a_card_counts_only_from_the_founder_or_an_admitter_and_ends_with_the_role() {
    let mut linked = Linked::new();
    let (founder, cedar, maple) = (
        linked.garden.founder.clone(),
        linked.garden.cedar.clone(),
        linked.garden.maple.clone(),
    );
    let by_maple = linked.card(&maple, &cedar, NOW);
    assert!(!linked.takes(&by_maple, NOW), "maple is no admitter");
    assert!(!linked.knows(&cedar, NOW));
    linked.admitter(&maple, true);
    assert!(linked.takes(&by_maple, NOW));
    assert!(linked.knows(&cedar, NOW));
    assert!(!linked.knows(&maple, NOW), "an admitter needs a card too");
    let own = linked.card(&maple, &maple, NOW);
    assert!(linked.takes(&own, NOW));
    assert!(linked.knows(&maple, NOW));

    linked.admitter(&maple, false);
    assert!(!linked.knows(&cedar, NOW));
    assert!(!linked.knows(&maple, NOW));
    // An older card of one who may sign takes the place of a newer one that no longer counts.
    let older = linked.card(&founder, &cedar, NOW - DAY);
    assert!(linked.takes(&older, NOW));
    assert!(linked.knows(&cedar, NOW));
}

#[test]
fn a_card_ends_after_fourteen_days_and_only_a_newer_one_takes_its_place() {
    let mut linked = Linked::new();
    let (founder, cedar) = (linked.garden.founder.clone(), linked.garden.cedar.clone());
    let first = linked.card(&founder, &cedar, NOW);
    assert!(!linked.takes(&first, NOW - DAY), "from a clock a day ahead");
    assert!(!linked.takes(&first, NOW + 14.0 * DAY));
    assert!(linked.takes(&first, NOW));
    assert!(linked.knows(&cedar, NOW + 14.0 * DAY - 1.0));
    assert!(!linked.knows(&cedar, NOW + 14.0 * DAY));

    let second = linked.card(&founder, &cedar, NOW + DAY);
    assert!(linked.takes(&second, NOW + DAY));
    assert!(linked.takes(&first, NOW + DAY), "it holds a newer one");
    assert!(linked.knows(&cedar, NOW + 15.0 * DAY - 1.0));
    assert_eq!(linked.kept(), 1);
}

#[test]
fn a_changed_card_is_not_kept_and_the_sound_ones_beside_it_are() {
    let mut linked = Linked::new();
    let (founder, cedar, maple) = (
        linked.garden.founder.clone(),
        linked.garden.cedar.clone(),
        linked.garden.maple.clone(),
    );
    let mut forged = linked.card(&founder, &cedar, NOW);
    forged.signature = linked.card(&cedar, &cedar, NOW).signature;
    let mut elsewhere = linked.card(&founder, &cedar, NOW);
    elsewhere.body.entry = "c".repeat(64);
    let sound = linked.card(&founder, &maple, NOW);
    let cards = [forged, elsewhere, sound];
    let taken = linked.library.db.apply_member_cards(&cards, NOW);
    assert_eq!(taken, Ok(false));
    assert!(!linked.knows(&cedar, NOW));
    assert!(linked.knows(&maple, NOW));
    assert_eq!(linked.kept(), 1);
    assert!(!linked.takes(&cards[0], NOW), "it says that it kept none");
}

#[test]
fn a_card_changed_on_disk_does_not_count() {
    let mut linked = Linked::new();
    let (founder, cedar, maple) = (
        linked.garden.founder.clone(),
        linked.garden.cedar.clone(),
        linked.garden.maple.clone(),
    );
    let card = linked.card(&founder, &cedar, NOW);
    assert!(linked.takes(&card, NOW));
    let conn = &linked.library.db.conn;
    conn.execute("UPDATE linked_members SET subject = ?1", [public(&maple)])
        .unwrap();
    assert!(!linked.knows(&maple, NOW));
    let mut forged = linked.card(&founder, &maple, NOW);
    forged.signature = card.signature;
    let elsewhere = sign_card("c".repeat(64), public(&maple), NOW, &founder);
    for card in [forged, elsewhere] {
        let text = serde_json::to_string(&card).unwrap();
        let conn = &linked.library.db.conn;
        conn.execute("UPDATE linked_members SET card = ?1", [text])
            .unwrap();
        assert!(!linked.knows(&maple, NOW));
    }
}

#[test]
fn a_full_list_drops_the_cards_that_ended_and_takes_no_other_new_member() {
    let mut linked = Linked::new();
    let (founder, cedar, maple) = (
        linked.garden.founder.clone(),
        linked.garden.cedar.clone(),
        linked.garden.maple.clone(),
    );
    let card = linked.card(&founder, &cedar, NOW);
    assert!(linked.takes(&card, NOW));
    linked.fill();
    assert_eq!(linked.kept(), LINKED_MEMBERS_MAX as i64);
    let new = linked.card(&founder, &maple, NOW);
    assert!(!linked.takes(&new, NOW));
    let renewed = linked.card(&founder, &cedar, NOW + DAY);
    assert!(linked.takes(&renewed, NOW + DAY));
    assert_eq!(linked.kept(), LINKED_MEMBERS_MAX as i64);

    let later = NOW + 14.0 * DAY;
    let new = linked.card(&founder, &maple, later);
    assert!(linked.takes(&new, later));
    assert_eq!(linked.kept(), 2);
    assert!(linked.knows(&cedar, later) && linked.knows(&maple, later));
}

#[test]
fn a_full_list_drops_the_cards_of_one_who_signs_no_more() {
    let mut linked = Linked::new();
    let (founder, cedar, maple) = (
        linked.garden.founder.clone(),
        linked.garden.cedar.clone(),
        linked.garden.maple.clone(),
    );
    linked.admitter(&maple, true);
    let card = linked.card(&maple, &maple, NOW);
    assert!(linked.takes(&card, NOW));
    linked.fill();
    linked.admitter(&maple, false);
    let new = linked.card(&founder, &cedar, NOW);
    assert!(linked.takes(&new, NOW));
    assert_eq!(linked.kept(), 1);
}

#[test]
fn many_new_members_at_once_take_only_the_places_there_are() {
    let mut linked = Linked::new();
    let (founder, cedar) = (linked.garden.founder.clone(), linked.garden.cedar.clone());
    let new = [(); 4].map(|()| iroh::SecretKey::generate());
    let mut cards: Vec<_> = new
        .iter()
        .map(|key| linked.card(&founder, key, NOW))
        .collect();
    cards.insert(3, linked.card(&founder, &cedar, NOW + 1.0));
    let first = linked.card(&founder, &cedar, NOW);
    assert!(linked.takes(&first, NOW));
    linked.fill();
    let conn = &linked.library.db.conn;
    // Two places, and a third that a card that ended still has.
    conn.execute(
        "DELETE FROM linked_members WHERE subject IN (printf('%064d', 2), printf('%064d', 3))",
        [],
    )
    .unwrap();
    conn.execute(
        "UPDATE linked_members SET at = 1 WHERE subject = printf('%064d', 4)",
        [],
    )
    .unwrap();
    let taken = linked.library.db.apply_member_cards(&cards, NOW);
    assert_eq!(taken, Ok(false));
    assert_eq!(linked.kept(), LINKED_MEMBERS_MAX as i64);
    let known = new.each_ref().map(|key| linked.knows(key, NOW));
    assert_eq!(known, [true, true, true, false]);
    let entry = linked.entry();
    let due = linked
        .library
        .db
        .member_cards_due(&entry, &[public(&cedar)], NOW + 7.0 * DAY);
    assert_eq!(due, Ok(vec![]), "one held is renewed in a full list");
}

#[test]
fn a_member_is_asked_about_again_a_week_before_its_card_ends() {
    let mut linked = Linked::new();
    let (founder, cedar, maple) = (
        linked.garden.founder.clone(),
        linked.garden.cedar.clone(),
        linked.garden.maple.clone(),
    );
    let entry = linked.entry();
    let keys = [&cedar, &founder, &maple].map(public);
    let due = |linked: &Linked, now| {
        let db = &linked.library.db;
        db.member_cards_due(&entry, &keys, now).unwrap()
    };
    assert_eq!(due(&linked, NOW), [public(&cedar), public(&maple)]);
    let card = linked.card(&founder, &cedar, NOW);
    assert!(linked.takes(&card, NOW));
    assert_eq!(due(&linked, NOW + 7.0 * DAY - 1.0), [public(&maple)]);
    let later = due(&linked, NOW + 7.0 * DAY);
    assert_eq!(later, [public(&cedar), public(&maple)]);
    let elsewhere = linked
        .library
        .db
        .member_cards_due(&"c".repeat(64), &keys, NOW);
    assert_eq!(elsewhere, Ok(vec![]), "nobody could show one");
}

#[test]
fn cards_end_with_the_link_and_go_with_its_entry() {
    let taken = || {
        let mut linked = Linked::new();
        let (founder, cedar) = (linked.garden.founder.clone(), linked.garden.cedar.clone());
        let card = linked.card(&founder, &cedar, NOW);
        assert!(linked.takes(&card, NOW));
        (linked, card, cedar)
    };
    // The garden takes its side back.
    let (mut linked, card, cedar) = taken();
    let entry = linked.library.record().body.link_entry();
    let garden = &mut linked.garden;
    garden.db.unlink_network(&garden.founder, &entry).unwrap();
    linked.show();
    assert!(!linked.knows(&cedar, NOW));
    assert!(!linked.knows(&linked.garden.founder, NOW));
    assert!(!linked.takes(&card, NOW));

    // The garden has a new founder, who signs again: the cards of the one before are no use.
    let (mut linked, _, cedar) = taken();
    let entry = linked.entry();
    let founder = iroh::SecretKey::generate();
    let recovered = linked.garden.recovered(&founder);
    linked.library.db.apply_linked_record(&recovered).unwrap();
    let known = linked
        .library
        .db
        .linked_member(&entry, &public(&cedar), NOW);
    assert_eq!(known, Ok(false));

    // The library does.
    let (mut linked, _, _) = taken();
    let entry = linked.entry();
    let library = &mut linked.library;
    library.db.unlink_network(&library.founder, &entry).unwrap();
    assert_eq!(linked.kept(), 0);

    // This computer leaves the library.
    let (mut linked, _, _) = taken();
    linked.library.db.forget().unwrap();
    assert_eq!(linked.kept(), 0);
}

#[test]
fn a_store_from_before_member_cards_opens_with_none() {
    let linked = Linked::new();
    let path = linked.library.temp.path();
    linked
        .library
        .db
        .conn
        .execute_batch("DROP TABLE linked_members; DROP TABLE linked_names; PRAGMA user_version = 38;")
        .unwrap();
    drop(linked.library.db);
    let db = FleetDb::open(&path).unwrap();
    assert_eq!(stored_version(&path).unwrap(), SCHEMA_VERSION);
    let entry = "a".repeat(64);
    assert_eq!(db.linked_member(&entry, &entry, NOW), Ok(false));
}

#[test]
fn the_card_that_shows_a_member_is_handed_on_while_it_counts() {
    let mut linked = Linked::new();
    let (founder, cedar) = (linked.garden.founder.clone(), linked.garden.cedar.clone());
    let card = linked.card(&founder, &cedar, NOW);
    assert!(linked.takes(&card, NOW));
    let entry = linked.entry();
    let shows = |entry: &str, key: &iroh::SecretKey, now: f64| {
        let library = &linked.library.db;
        library.linked_as(entry, &public(key), now).unwrap()
    };
    let kept = LinkedAs::Card(Box::new(card));
    assert_eq!(shows(&entry, &cedar, NOW), Some(kept));
    assert_eq!(shows(&entry, &founder, NOW), Some(LinkedAs::Founder));
    assert_eq!(shows(&"c".repeat(64), &cedar, NOW), None);
    assert_eq!(shows(&entry, &cedar, NOW + 15.0 * 86_400.0), None);
}
