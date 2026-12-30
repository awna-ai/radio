use super::linked_member_tests::{DAY, Linked, NOW};
use super::moderation_tests::public;
use super::*;
use crate::moderation::Act;
use crate::participant::{
    NAMES_MAX, NameBody, Participant, Record, VouchBody, sign_name, sign_vouch,
};

impl Linked {
    fn network(&self) -> String {
        self.garden.db.fleet().unwrap().unwrap().body.id
    }

    fn name(&self, key: &iroh::SecretKey, version: u64, name: &str) -> Record {
        let body = NameBody {
            network: self.network(),
            key: public(key),
            version,
            name: name.to_owned(),
        };
        Record::Name(sign_name(body, key))
    }

    fn vouch(
        &self,
        signer: &iroh::SecretKey,
        subject: &iroh::SecretKey,
        version: u64,
        name: Option<&str>,
    ) -> Record {
        let body = VouchBody {
            network: self.network(),
            signer: public(signer),
            subject: public(subject),
            version,
            name: name.map(str::to_owned),
        };
        Record::Vouch(sign_vouch(body, signer))
    }

    fn learns(&mut self, records: &[Record]) -> bool {
        self.library.db.apply_linked_names(records, NOW).unwrap()
    }

    /// The garden's founder holds these.
    fn holds(&mut self, records: &[Record]) {
        let founder = self.garden.founder.public();
        for record in records {
            let kept = self.garden.db.apply_participant(record, &founder);
            assert_eq!(kept, Ok(true));
        }
    }

    fn shown_at(&self, keys: &[&iroh::SecretKey], now: f64) -> Vec<Participant> {
        let keys: Vec<_> = keys.iter().map(|key| public(key)).collect();
        let library = &self.library.db;
        library
            .linked_participants(&self.entry(), &keys, now)
            .unwrap()
    }

    /// The name shown for a member, and whose vouch for it.
    fn shown(&self, key: &iroh::SecretKey) -> (Option<String>, Option<String>) {
        let one = self.shown_at(&[key], NOW).remove(0);
        (one.name, one.vouched_by)
    }

    fn names_kept(&self) -> i64 {
        let conn = &self.library.db.conn;
        conn.query_row("SELECT count(*) FROM linked_names", [], |row| row.get(0))
            .unwrap()
    }
}

/// The two networks, with a card for cedar and one for maple in the library.
fn linked() -> (Linked, [iroh::SecretKey; 3]) {
    let mut linked = Linked::new();
    let garden = &linked.garden;
    let keys = [&garden.founder, &garden.cedar, &garden.maple].map(Clone::clone);
    for key in &keys[1..] {
        let card = linked.card(&keys[0], key, NOW);
        assert!(linked.takes(&card, NOW));
    }
    (linked, keys)
}

fn some(name: &str) -> Option<String> {
    Some(name.to_owned())
}

#[test]
fn the_other_network_shows_a_member_by_its_signed_name_and_who_vouches_for_it() {
    let (mut linked, [founder, cedar, maple]) = linked();
    let own = linked.name(&founder, 1, "Fern");
    let name = linked.name(&cedar, 1, "Cedar");
    let vouch = linked.vouch(&founder, &cedar, 1, Some("Cedar"));
    linked.holds(&[own.clone(), name.clone(), vouch.clone()]);
    let stranger = iroh::SecretKey::generate();
    let keys = [&stranger, &cedar, &maple, &founder].map(public);
    let handed = linked.garden.db.names_to_show(&keys).unwrap();
    assert_eq!(handed, [name, vouch, own]);

    assert!(linked.learns(&handed));
    assert!(linked.learns(&handed), "it holds those");
    assert_eq!(linked.names_kept(), 3);
    let shown = linked.shown_at(&[&cedar, &stranger, &founder, &cedar, &maple], NOW);
    let shown: Vec<_> = shown
        .into_iter()
        .map(|one| (one.key, one.name, one.vouched_by))
        .collect();
    let expected = [
        (public(&cedar), some("Cedar"), Some(public(&founder))),
        (public(&founder), some("Fern"), None),
        (public(&maple), None, None),
    ];
    assert_eq!(shown, expected);
    // Cedar's card ended; the founder needs none.
    let later = linked.shown_at(&[&cedar, &founder], NOW + 14.0 * DAY);
    assert_eq!(later.len(), 1);
    assert_eq!(later[0].key, public(&founder));
    let elsewhere =
        linked
            .library
            .db
            .linked_participants(&"c".repeat(64), &[public(&founder)], NOW);
    assert_eq!(elsewhere, Ok(vec![]));
}

#[test]
fn names_that_read_the_same_are_marked_among_the_members_asked_about() {
    let (mut linked, [_, cedar, maple]) = linked();
    let names = [
        linked.name(&cedar, 1, "Cedar"),
        linked.name(&maple, 1, "ce dar"),
    ];
    assert!(linked.learns(&names));
    let duplicate = |keys: &[&iroh::SecretKey]| {
        let shown = linked.shown_at(keys, NOW);
        shown.iter().all(|one| one.duplicate_name)
    };
    assert!(duplicate(&[&cedar, &maple]));
    assert!(!duplicate(&[&cedar]));
}

#[test]
fn a_name_of_one_no_card_shows_is_not_kept_and_not_told_apart() {
    let mut linked = Linked::new();
    let (founder, cedar) = (linked.garden.founder.clone(), linked.garden.cedar.clone());
    let records = [
        linked.name(&cedar, 1, "Cedar"),
        linked.vouch(&founder, &cedar, 1, Some("Cedar")),
    ];
    assert!(linked.learns(&records));
    assert_eq!(linked.names_kept(), 0);
    let mut made_up = records[0].clone();
    if let Record::Name(record) = &mut made_up {
        record.body.name = "Someone".to_owned();
    }
    assert!(!linked.learns(&[made_up.clone()]));

    let card = linked.card(&founder, &cedar, NOW);
    assert!(linked.takes(&card, NOW));
    assert!(!linked.learns(&[made_up, records[0].clone()]));
    assert_eq!(linked.shown(&cedar), (some("Cedar"), None));
}

#[test]
fn a_vouch_counts_only_from_the_founder_or_an_admitter_and_ends_with_the_role() {
    let (mut linked, [founder, cedar, maple]) = linked();
    let name = linked.name(&cedar, 1, "Cedar");
    let by_maple = linked.vouch(&maple, &cedar, 1, Some("Cedar"));
    assert!(!linked.learns(&[by_maple.clone(), name]));
    assert_eq!(linked.names_kept(), 1);
    linked.admitter(&maple, true);
    assert!(linked.learns(std::slice::from_ref(&by_maple)));
    assert_eq!(linked.shown(&cedar), (some("Cedar"), Some(public(&maple))));
    let by_founder = linked.vouch(&founder, &cedar, 1, Some("Cedar"));
    assert!(linked.learns(&[by_founder]));
    let first = Some(public(&founder));
    assert_eq!(linked.shown(&cedar), (some("Cedar"), first));

    let taken_back = linked.vouch(&founder, &cedar, 2, None);
    assert!(linked.learns(&[taken_back]));
    assert_eq!(linked.shown(&cedar), (some("Cedar"), Some(public(&maple))));
    linked.admitter(&maple, false);
    assert_eq!(linked.shown(&cedar), (some("Cedar"), None));
}

#[test]
fn only_a_newer_record_takes_the_place_of_one_and_a_vouch_is_for_one_name() {
    let (mut linked, [founder, cedar, _]) = linked();
    let first = linked.name(&cedar, 1, "Cedar");
    let vouch = linked.vouch(&founder, &cedar, 1, Some("Cedar"));
    let second = linked.name(&cedar, 2, "Reader");
    assert!(linked.learns(&[first.clone(), vouch]));
    assert!(linked.learns(&[second]));
    assert_eq!(linked.shown(&cedar), (some("Reader"), None));
    assert!(linked.learns(&[first]), "it holds a newer one");
    assert_eq!(linked.shown(&cedar), (some("Reader"), None));
    assert_eq!(linked.names_kept(), 2);

    // Of one version: the higher signature, whichever came first.
    let mut both = [
        linked.name(&cedar, 3, "Ash"),
        linked.name(&cedar, 3, "Elm"),
    ];
    both.sort_by(|a, b| a.rank().cmp(&b.rank()));
    let expected = if both[1] == linked.name(&cedar, 3, "Ash") {
        "Ash"
    } else {
        "Elm"
    };
    let [lower, higher] = both;
    assert!(linked.learns(&[higher]) && linked.learns(&[lower]));
    assert_eq!(linked.shown(&cedar), (some(expected), None));
}

#[test]
fn the_other_network_is_told_no_former_name_and_who_took_a_vouch_back() {
    let (mut linked, [founder, cedar, maple]) = linked();
    linked.admitter(&maple, true);
    let keys = [public(&cedar)];
    let handed = |linked: &Linked| linked.garden.db.names_to_show(&keys).unwrap();
    let by_founder = linked.vouch(&founder, &cedar, 1, Some("Cedar"));
    linked.holds(std::slice::from_ref(&by_founder));
    assert_eq!(handed(&linked), [], "a vouch would name one with no name");
    let first = linked.name(&cedar, 1, "Cedar");
    let by_maple = linked.vouch(&maple, &cedar, 1, Some("Cedar"));
    linked.holds(&[first.clone(), by_maple.clone()]);
    assert_eq!(handed(&linked), [first.clone(), by_founder]);

    let taken_back = linked.vouch(&founder, &cedar, 2, None);
    linked.holds(std::slice::from_ref(&taken_back));
    let expected = [first, taken_back.clone(), by_maple];
    assert_eq!(handed(&linked), expected);

    let second = linked.name(&cedar, 2, "Reader");
    linked.holds(std::slice::from_ref(&second));
    assert_eq!(handed(&linked), [second, taken_back]);

    let removal = Act::Remove {
        subject: public(&cedar),
    };
    linked.garden.db.moderate(&founder, removal).unwrap();
    assert_eq!(handed(&linked), []);
}

#[test]
fn a_vouch_of_one_who_was_removed_is_not_handed_on() {
    let (mut linked, [founder, cedar, maple]) = linked();
    linked.admitter(&maple, true);
    let name = linked.name(&cedar, 1, "Cedar");
    let by_maple = linked.vouch(&maple, &cedar, 1, Some("Cedar"));
    linked.holds(&[name.clone(), by_maple.clone()]);
    let keys = [public(&cedar)];
    let handed = linked.garden.db.names_to_show(&keys);
    assert_eq!(handed, Ok(vec![name.clone(), by_maple]));
    let removal = Act::Remove {
        subject: public(&maple),
    };
    linked.garden.db.moderate(&founder, removal).unwrap();
    assert_eq!(linked.garden.db.names_to_show(&keys), Ok(vec![name]));
}

#[test]
fn a_full_list_of_names_drops_what_counts_for_nothing_and_takes_no_other() {
    let (mut linked, [founder, cedar, maple]) = linked();
    let first = linked.name(&cedar, 1, "Cedar");
    assert!(linked.learns(&[first]));
    let fill = |linked: &Linked, signer: &str, subject: &str| {
        let conn = &linked.library.db.conn;
        conn.execute(
            &format!(
                "INSERT OR REPLACE INTO linked_names
                 WITH RECURSIVE n(i) AS (SELECT 2 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
                 SELECT entry, {signer}, {subject}, 1, 'Someone', '' FROM linked_names, n
                 WHERE signer = ?2 AND subject = ?2"
            ),
            params![LINKED_NAMES_MAX as i64, public(&cedar)],
        )
        .unwrap();
    };
    // Names of those no card is kept of.
    let made_up = "printf('%064d', i)";
    fill(&linked, made_up, made_up);
    assert_eq!(linked.names_kept(), LINKED_NAMES_MAX as i64);
    let renamed = linked.name(&cedar, 2, "Reader");
    assert!(linked.learns(&[renamed]));
    assert_eq!(linked.names_kept(), LINKED_NAMES_MAX as i64, "in its place");
    let new = linked.name(&maple, 1, "Maple");
    assert!(linked.learns(&[new]));
    assert_eq!(linked.names_kept(), 2);
    assert_eq!(linked.shown(&cedar).0, some("Reader"));

    // Vouches of those who give none.
    fill(&linked, made_up, "signer");
    let of_founder = linked.name(&founder, 1, "Fern");
    assert!(linked.learns(&[of_founder]));
    assert_eq!(linked.names_kept(), 3);

    // Names of members, shown by cards like cedar's.
    fill(&linked, made_up, made_up);
    let conn = &linked.library.db.conn;
    conn.execute(
        "INSERT OR IGNORE INTO linked_members SELECT entry, names.subject, card.signer, at, card
         FROM linked_names AS names JOIN linked_members AS card USING (entry)
         WHERE card.subject = ?1",
        [public(&cedar)],
    )
    .unwrap();
    let by_founder = linked.vouch(&founder, &cedar, 1, Some("Reader"));
    assert!(!linked.learns(std::slice::from_ref(&by_founder)));
    assert_eq!(linked.shown(&cedar), (some("Reader"), None));

    // Once those cards ended, the names go with them.
    let conn = &linked.library.db.conn;
    conn.execute(
        "UPDATE linked_members SET at = 1 WHERE subject LIKE '000%'",
        [],
    )
    .unwrap();
    assert!(linked.learns(&[by_founder]));
    assert_eq!(linked.names_kept(), 4);
    let shown = linked.shown(&cedar);
    assert_eq!(shown, (some("Reader"), Some(public(&founder))));
}

#[test]
fn names_end_with_the_link_and_go_with_its_entry() {
    let taken = || {
        let (mut linked, [_, cedar, _]) = linked();
        let name = linked.name(&cedar, 1, "Cedar");
        assert!(linked.learns(std::slice::from_ref(&name)));
        (linked, name, cedar)
    };
    // The garden takes its side back.
    let (mut linked, name, cedar) = taken();
    let entry = linked.library.record().body.link_entry();
    let garden = &mut linked.garden;
    garden.db.unlink_network(&garden.founder, &entry).unwrap();
    linked.show();
    assert_eq!(linked.shown_at(&[&cedar], NOW), []);
    assert!(!linked.learns(&[name]));

    // The library does.
    let (mut linked, _, _) = taken();
    let entry = linked.entry();
    let library = &mut linked.library;
    library.db.unlink_network(&library.founder, &entry).unwrap();
    assert_eq!(linked.names_kept(), 0);

    // This computer leaves the library.
    let (mut linked, _, _) = taken();
    linked.library.db.forget().unwrap();
    assert_eq!(linked.names_kept(), 0);
}

#[test]
fn a_network_that_is_not_linked_or_too_many_records_change_nothing() {
    let (mut linked, [_, cedar, _]) = linked();
    let body = NameBody {
        network: "c".repeat(64),
        key: public(&cedar),
        version: 1,
        name: "Cedar".to_owned(),
    };
    let elsewhere = Record::Name(sign_name(body, &cedar));
    assert!(!linked.learns(&[elsewhere]));
    let name = linked.name(&cedar, 1, "Cedar");
    let many = vec![name; NAMES_MAX + 1];
    let library = &mut linked.library.db;
    assert!(library.apply_linked_names(&many, NOW).is_err());
    assert_eq!(library.apply_linked_names(&many[1..], NOW), Ok(true));
    assert_eq!(linked.names_kept(), 1);
}

#[test]
fn a_store_from_before_linked_names_opens_with_none() {
    let (linked, [_, cedar, _]) = linked();
    let path = linked.library.temp.path();
    let conn = &linked.library.db.conn;
    conn.execute_batch("DROP TABLE linked_names; PRAGMA user_version = 42;")
        .unwrap();
    let entry = linked.entry();
    drop(linked.library.db);
    let db = FleetDb::open(&path).unwrap();
    assert_eq!(stored_version(&path).unwrap(), SCHEMA_VERSION);
    let shown = db.linked_participants(&entry, &[public(&cedar)], NOW);
    assert_eq!(shown.unwrap()[0].name, None);
}
