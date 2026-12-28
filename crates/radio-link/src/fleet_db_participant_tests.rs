use super::moderation_tests::{Garden, public};
use super::*;
use crate::moderation::Act;
use crate::participant::{
    self, NameBody, NameRecord, PAGE_MAX, Page, Participant, Record, VouchBody, VouchRecord,
};

const NOT_AN_ADMITTER: &str = "only the founder or an admitter does that";

impl Garden {
    fn network(&self) -> String {
        self.db.fleet().unwrap().unwrap().body.id
    }

    fn named(&self, key: &iroh::SecretKey, name: &str, version: u64) -> NameRecord {
        let body = NameBody {
            network: self.network(),
            key: public(key),
            version,
            name: name.into(),
        };
        participant::sign_name(body, key)
    }

    fn vouched(
        &self,
        signer: &iroh::SecretKey,
        subject: &iroh::SecretKey,
        name: Option<&str>,
        version: u64,
    ) -> VouchRecord {
        let body = VouchBody {
            network: self.network(),
            signer: public(signer),
            subject: public(subject),
            version,
            name: name.map(str::to_owned),
        };
        participant::sign_vouch(body, signer)
    }

    fn admitter(&mut self, key: &iroh::SecretKey, add: bool) {
        self.db
            .change_role(&self.founder, &public(key), Role::Admitter, add)
            .unwrap();
    }

    fn take_name(&mut self, key: &iroh::SecretKey, name: &str, version: u64) {
        let record = self.named(key, name, version);
        assert_eq!(
            self.db.apply_participant(&Record::Name(record.clone()), &key.public()),
            Ok(true)
        );
    }

    fn seen(&self, key: &iroh::SecretKey) -> Participant {
        participant(&self.db, &public(key)).unwrap()
    }

    fn vouched_by(&self, key: &iroh::SecretKey) -> Option<String> {
        self.seen(key).vouched_by
    }
}

fn participant(db: &FleetDb, key: &str) -> Option<Participant> {
    let find = |all: Vec<Participant>| all.into_iter().find(|participant| participant.key == key);
    let found = find(db.participants().unwrap());
    let asked = find(db.participants_for(&[key.to_owned()]).unwrap());
    assert_eq!(asked, found, "asked about one or listed with all");
    found
}

const NAMES: &str = "signer = subject";
const VOUCHES: &str = "signer <> subject";

fn rows(db: &FleetDb, which: &str) -> i64 {
    let sql = format!("SELECT COUNT(*) FROM participant_records WHERE {which}");
    db.conn.query_row(&sql, [], |row| row.get(0)).unwrap()
}

#[test]
fn a_computer_signs_its_own_name_and_the_newest_wins() {
    let mut garden = Garden::new();
    let founder = garden.founder.clone();
    let (first, changed) = garden
        .db
        .set_participant_name(&founder, "  Jose\u{301}  Lima ", 10.0)
        .unwrap();
    assert!(changed);
    assert_eq!(first.verify(), Ok(()));
    assert_eq!(first.body.name, "Jos\u{e9} Lima");
    assert_eq!(first.body.version, 10_000);
    assert_eq!(first.body.key, public(&founder));
    // The same name again signs nothing new.
    assert_eq!(
        garden
            .db
            .set_participant_name(&founder, "Jos\u{e9} Lima", 20.0),
        Ok((first, false))
    );
    // A clock set back still gives a newer version.
    let (next, changed) = garden
        .db
        .set_participant_name(&founder, "Lee Park", 1.0)
        .unwrap();
    assert!(changed);
    assert_eq!(next.body.version, 10_001);
    assert_eq!(garden.seen(&founder).name.as_deref(), Some("Lee Park"));

    let cedar = garden.cedar.clone();
    assert_eq!(
        garden.db.set_participant_name(&cedar, "Lee Park", 20.0),
        Err("that is not this computer's key")
    );
    assert_eq!(
        garden.db.set_participant_name(&founder, "Lee\u{200b}", 20.0),
        Err("not a display name")
    );
}

#[test]
fn a_personal_network_keeps_no_names() {
    let temp = Temp::new();
    let (mut db, key) = temp.found();
    let refused = Err("not a network store");
    assert_eq!(
        db.set_participant_name(&key, "Lee Park", 10.0).map(drop),
        refused
    );
    assert_eq!(db.participants().map(drop), refused);
}

#[test]
fn a_members_name_is_kept_by_its_signature_whoever_hands_it_over() {
    let mut garden = Garden::new();
    let (cedar, maple) = (garden.cedar.clone(), garden.maple.clone());
    let first = garden.named(&cedar, "Lee Park", 5);
    // Maple passes cedar's name on.
    assert_eq!(
        garden.db.apply_participant(&Record::Name(first.clone()), &maple.public()),
        Ok(true)
    );
    assert_eq!(garden.seen(&cedar).name.as_deref(), Some("Lee Park"));
    for (name, version, kept) in [
        ("Lee Park", 5, false),
        ("Old Name", 4, false),
        ("Lee P", 6, true),
    ] {
        let record = garden.named(&cedar, name, version);
        assert_eq!(
            garden.db.apply_participant(&Record::Name(record.clone()), &cedar.public()),
            Ok(kept),
            "{name} {version}"
        );
    }
    assert_eq!(garden.seen(&cedar).name.as_deref(), Some("Lee P"));

    let stranger = iroh::SecretKey::generate();
    let by_stranger = garden.named(&stranger, "Lee Park", 9);
    let good = garden.named(&cedar, "Lee Q", 9);
    let mut forged = good.clone();
    forged.body.name = "Lee Z".into();
    let mut elsewhere = good.clone();
    elsewhere.body.network = "b".repeat(64);
    let elsewhere = participant::sign_name(elsewhere.body, &cedar);
    for (record, from, why) in [
        (&by_stranger, &cedar, "not a member"),
        (&good, &stranger, "not a member"),
        (&forged, &cedar, "not a name record"),
        (&elsewhere, &cedar, "not this network's record"),
    ] {
        assert_eq!(
            garden.db.apply_participant(&Record::Name(record.clone()), &from.public()),
            Err(why)
        );
    }
    assert_eq!(garden.seen(&cedar).name.as_deref(), Some("Lee P"));
}

#[test]
fn a_vouch_counts_only_for_the_name_shown_now() {
    let mut garden = Garden::new();
    let (founder, cedar) = (garden.founder.clone(), garden.cedar.clone());
    let subject = public(&cedar);
    garden.take_name(&cedar, "Lee Park", 5);
    assert_eq!(garden.vouched_by(&cedar), None);
    let (vouch, changed) = garden
        .db
        .vouch(&founder, &subject, Some("Lee Park"), 10.0)
        .unwrap();
    assert!(changed);
    assert_eq!(vouch.verify(), Ok(()));
    assert_eq!(garden.vouched_by(&cedar), Some(public(&founder)));
    assert_eq!(
        garden
            .db
            .vouch(&founder, &subject, Some("Lee Park"), 20.0)
            .unwrap(),
        (vouch, false)
    );

    // Renamed, nobody vouches for it any more; the old name again, and the vouch still stands.
    garden.take_name(&cedar, "Lee Q", 6);
    assert_eq!(garden.vouched_by(&cedar), None);
    garden.take_name(&cedar, "lee park", 7);
    assert_eq!(garden.vouched_by(&cedar), None);
    garden.take_name(&cedar, "Lee Park", 8);
    assert_eq!(garden.vouched_by(&cedar), Some(public(&founder)));

    // Taken back, it stays so when the older vouch is handed over again.
    let older = garden.vouched(&founder, &cedar, Some("Lee Park"), 10_000);
    let (back, changed) = garden.db.vouch(&founder, &subject, None, 20.0).unwrap();
    assert!(changed);
    assert_eq!(back.body.name, None);
    assert_eq!(garden.vouched_by(&cedar), None);
    assert_eq!(garden.db.apply_participant(&Record::Vouch(older.clone()), &cedar.public()), Ok(false));
    assert_eq!(garden.vouched_by(&cedar), None);
}

#[test]
fn only_the_founder_and_admitters_vouch() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.take_name(&maple, "Lee Park", 5);
    let by_cedar = garden.vouched(&cedar, &maple, Some("Lee Park"), 5);
    assert_eq!(
        garden.db.apply_participant(&Record::Vouch(by_cedar.clone()), &cedar.public()),
        Err(NOT_AN_ADMITTER)
    );
    garden.admitter(&cedar, true);
    // Maple may pass it on, for herself too: it is cedar's signature that counts.
    assert_eq!(garden.db.apply_participant(&Record::Vouch(by_cedar.clone()), &maple.public()), Ok(true));
    assert_eq!(garden.vouched_by(&maple), Some(public(&cedar)));

    // The founder's comes first.
    garden
        .db
        .vouch(&founder, &public(&maple), Some("Lee Park"), 10.0)
        .unwrap();
    assert_eq!(garden.vouched_by(&maple), Some(public(&founder)));
    garden
        .db
        .vouch(&founder, &public(&maple), None, 20.0)
        .unwrap();
    assert_eq!(garden.vouched_by(&maple), Some(public(&cedar)));

    // Cedar's taken back, as another member hands it on.
    let back = garden.vouched(&cedar, &maple, None, 6);
    assert_eq!(garden.db.apply_participant(&Record::Vouch(back.clone()), &maple.public()), Ok(true));
    assert_eq!(garden.vouched_by(&maple), None);
    let again = garden.vouched(&cedar, &maple, Some("Lee Park"), 7);
    assert_eq!(garden.db.apply_participant(&Record::Vouch(again.clone()), &cedar.public()), Ok(true));
    assert_eq!(garden.vouched_by(&maple), Some(public(&cedar)));

    // No longer an admitter, cedar's vouch counts no more.
    garden.admitter(&cedar, false);
    assert_eq!(garden.vouched_by(&maple), None);

    let stranger = iroh::SecretKey::generate();
    garden.admitter(&cedar, true);
    let good = garden.vouched(&cedar, &maple, Some("Lee Q"), 9);
    let mut forged = good.clone();
    forged.body.name = Some("Lee Z".into());
    let mut elsewhere = good.clone();
    elsewhere.body.network = "b".repeat(64);
    let elsewhere = participant::sign_vouch(elsewhere.body, &cedar);
    let of_stranger = garden.vouched(&cedar, &stranger, Some("Lee Q"), 9);
    for (record, from, why) in [
        (&good, &stranger, "not a member"),
        (&of_stranger, &cedar, "not a member"),
        (&forged, &cedar, "not a vouch"),
        (&elsewhere, &cedar, "not this network's record"),
    ] {
        assert_eq!(
            garden.db.apply_participant(&Record::Vouch(record.clone()), &from.public()),
            Err(why)
        );
    }
}

#[test]
fn a_vouch_is_refused_where_it_would_say_nothing() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    let stranger = public(&iroh::SecretKey::generate());
    garden.take_name(&cedar, "Lee Park", 5);
    garden
        .db
        .set_participant_name(&founder, "Sam", 10.0)
        .unwrap();
    for (key, subject, name, why) in [
        (&founder, public(&cedar), Some("Lee Q"), "that computer shows another name"),
        (&founder, public(&maple), Some("Lee Q"), "that computer shows another name"),
        (&founder, public(&founder), Some("Sam"), "nobody vouches for themselves"),
        (&founder, stranger, Some("Lee Park"), "not a member"),
        (&founder, public(&cedar), None, "nothing to take back"),
        (&maple, public(&cedar), Some("Lee Park"), "that is not this computer's key"),
    ] {
        assert_eq!(
            garden.db.vouch(key, &subject, name, 10.0).map(drop),
            Err(why)
        );
    }
    assert_eq!(rows(&garden.db, VOUCHES), 0);

    let (_temp, mut member) = garden.member_store();
    assert_eq!(
        member
            .vouch(&maple, &public(&cedar), Some("Lee Park"), 10.0)
            .map(drop),
        Err(NOT_AN_ADMITTER)
    );
}

#[test]
fn a_name_two_keys_show_is_flagged_on_both() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden
        .db
        .set_participant_name(&founder, "Lee Park", 10.0)
        .unwrap();
    garden.take_name(&cedar, "Sam Ortiz", 5);
    let flagged = |garden: &Garden| {
        [&founder, &cedar, &maple].map(|key| garden.seen(key).duplicate_name)
    };
    // Two without a name share none.
    assert_eq!(flagged(&garden), [false; 3]);
    garden.take_name(&maple, "LEE-PARK", 5);
    assert_eq!(flagged(&garden), [true, false, true]);
    garden.take_name(&maple, "Rae", 6);
    assert_eq!(flagged(&garden), [false; 3]);
}

#[test]
fn a_shared_fingerprint_is_shown_whole_and_flagged() {
    let garden = Garden::new();
    let cedar = public(&garden.cedar);
    let seen = garden.seen(&garden.cedar);
    assert_eq!(seen.fingerprint, cedar[..16]);
    assert!(!seen.same_fingerprint);
    let twin = format!("{}{}", &cedar[..16], "0".repeat(48));
    garden
        .db
        .conn
        .execute(
            "INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added)
            VALUES (?1, 'twin', 'accepted', NULL, 0, '[]', 0)",
            [&twin],
        )
        .unwrap();
    for key in [&cedar, &twin] {
        let seen = participant(&garden.db, key).unwrap();
        assert_eq!(&seen.fingerprint, key);
        assert!(seen.same_fingerprint);
    }
    assert!(!garden.seen(&garden.maple).same_fingerprint);
}

#[test]
fn names_and_vouches_go_with_the_computer() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.admitter(&cedar, true);
    garden.take_name(&cedar, "Sam", 5);
    garden.take_name(&maple, "Lee Park", 5);
    let by_cedar = garden.vouched(&cedar, &maple, Some("Lee Park"), 5);
    assert_eq!(garden.db.apply_participant(&Record::Vouch(by_cedar.clone()), &cedar.public()), Ok(true));
    garden
        .db
        .vouch(&founder, &public(&cedar), Some("Sam"), 10.0)
        .unwrap();

    let (_temp, mut moderated) = garden.second();
    moderated
        .moderate(
            &founder,
            Act::Remove {
                subject: public(&cedar),
            },
        )
        .unwrap();
    assert_eq!(participant(&moderated, &public(&cedar)), None);
    assert_eq!(
        participant(&moderated, &public(&maple)).unwrap().vouched_by,
        None
    );
    let late = garden.named(&cedar, "Sam O", 9);
    assert_eq!(
        moderated.apply_participant(&Record::Name(late.clone()), &maple.public()),
        Err("not a member")
    );
    assert_eq!(rows(&moderated, NAMES), 2);

    garden
        .db
        .vouch(&founder, &public(&maple), Some("Lee Park"), 10.0)
        .unwrap();
    garden.db.remove(&founder, &public(&cedar), 20.0).unwrap();
    assert_eq!(participant(&garden.db, &public(&cedar)), None);
    assert_eq!(rows(&garden.db, NAMES), 1);
    assert_eq!(rows(&garden.db, VOUCHES), 1);
    garden.db.forget().unwrap();
    assert_eq!(rows(&garden.db, NAMES), 0);
    assert_eq!(rows(&garden.db, VOUCHES), 0);
}

#[test]
fn a_store_put_back_takes_its_own_newer_records_from_a_member() {
    let mut garden = Garden::new();
    let (founder, cedar) = (garden.founder.clone(), garden.cedar.clone());
    garden.take_name(&cedar, "Sam", 5);
    let name = garden.named(&founder, "Lee Park", 90_000);
    let vouch = garden.vouched(&founder, &cedar, Some("Sam"), 90_000);
    assert_eq!(
        garden.db.apply_participant(&Record::Name(name.clone()), &cedar.public()),
        Ok(true)
    );
    assert_eq!(garden.db.apply_participant(&Record::Vouch(vouch.clone()), &cedar.public()), Ok(true));
    assert_eq!(garden.seen(&founder).name.as_deref(), Some("Lee Park"));
    assert_eq!(garden.vouched_by(&cedar), Some(public(&founder)));

    // The next ones are above them, though the clock here is behind.
    let (name, _) = garden
        .db
        .set_participant_name(&founder, "Lee Q", 10.0)
        .unwrap();
    assert_eq!(name.body.version, 90_001);
    let (vouch, _) = garden
        .db
        .vouch(&founder, &public(&cedar), None, 10.0)
        .unwrap();
    assert_eq!(vouch.body.version, 90_001);
}

#[test]
fn an_older_store_gains_the_table() {
    for older in [
        "PRAGMA user_version = 30;",
        "CREATE TABLE participant_names (key TEXT); CREATE TABLE vouches (signer TEXT);
        PRAGMA user_version = 31;",
    ] {
        let temp = Temp::new();
        let (db, founder) = network_store(&temp);
        db.conn
            .execute_batch(&format!("DROP TABLE participant_records; ALTER TABLE linked_networks DROP COLUMN ended; {older}"))
            .unwrap();
        drop(db);
        let mut db = temp.open();
        db.set_participant_name(&founder, "Lee Park", 10.0).unwrap();
        assert_eq!(
            participant(&db, &public(&founder)).unwrap().name.as_deref(),
            Some("Lee Park")
        );
        let left: i64 = db
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_schema WHERE name IN ('participant_names', 'vouches')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
    }
}

#[test]
fn two_records_of_one_version_settle_the_same_whichever_came_first() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.take_name(&maple, "Sam", 4);
    let names = ["Lee Park", "Lee Q"].map(|name| Record::Name(garden.named(&cedar, name, 5)));
    let vouches = [Some("Sam"), None]
        .map(|name| Record::Vouch(garden.vouched(&founder, &maple, name, 5)));
    for pair in [names, vouches] {
        let later = pair.iter().max_by_key(|record| record.rank()).unwrap();
        let stores = [[0, 1], [1, 0]].map(|order| {
            let (temp, mut db) = garden.second();
            for index in order {
                db.apply_participant(&pair[index], &cedar.public()).unwrap();
            }
            // Handed over again, the other one changes nothing.
            for record in &pair {
                assert_eq!(db.apply_participant(record, &cedar.public()), Ok(false));
            }
            let kept = db.participant_page(0).unwrap().records;
            drop((db, temp));
            kept
        });
        for kept in stores {
            assert!(kept.contains(later), "{kept:?}");
            assert_eq!(pair.iter().filter(|record| kept.contains(record)).count(), 1);
        }
    }
}

#[test]
fn a_page_of_names_and_vouches_reads_on_from_a_place() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    assert_eq!(garden.db.participant_page(0), Ok(Page::default()));
    assert_eq!(garden.db.participant_page(5), Ok(Page::default()));
    let cedars = Record::Name(garden.named(&cedar, "Sam", 5));
    let maples = Record::Name(garden.named(&maple, "Lee Park", 5));
    for record in [&cedars, &maples] {
        let taken = garden.db.apply_participant(record, &cedar.public());
        assert_eq!(taken, Ok(true));
    }
    let (vouch, _) = garden
        .db
        .vouch(&founder, &public(&cedar), Some("Sam"), 10.0)
        .unwrap();
    let vouch = Record::Vouch(vouch);
    let page = |records: &[&Record], through| Page {
        records: records.iter().map(|record| (*record).clone()).collect(),
        through,
        more: false,
    };
    let read = |garden: &Garden, after| garden.db.participant_page(after).unwrap();
    assert_eq!(read(&garden, 0), page(&[&cedars, &maples, &vouch], 3));
    assert_eq!(read(&garden, 2), page(&[&vouch], 3));
    assert_eq!(read(&garden, 3), page(&[], 3));

    // A newer name is read after what was there, and the older one is gone.
    let newer = Record::Name(garden.named(&cedar, "Sam O", 6));
    assert_eq!(garden.db.apply_participant(&newer, &cedar.public()), Ok(true));
    assert_eq!(read(&garden, 3), page(&[&newer], 4));
    assert_eq!(read(&garden, 0), page(&[&maples, &vouch, &newer], 4));

    // When the last rows go, their places are not used again and nobody starts over.
    garden.db.remove(&founder, &public(&cedar), 20.0).unwrap();
    assert_eq!(read(&garden, 4), page(&[], 4));
    let (own, _) = garden
        .db
        .set_participant_name(&founder, "Kit", 10.0)
        .unwrap();
    let own = Record::Name(own);
    assert_eq!(read(&garden, 4), page(&[&own], 5));
    // A place this store has not reached was known before it was put back from a copy.
    for after in [6, i64::MAX as u64, i64::MAX as u64 + 1, u64::MAX] {
        assert_eq!(read(&garden, after), page(&[&maples, &own], 5), "{after}");
    }
}

#[test]
fn a_long_list_is_read_a_page_at_a_time() {
    let mut garden = Garden::new();
    let cedar = garden.cedar.clone();
    garden.take_name(&cedar, "Sam", 5);
    // The same record under many made-up keys, up to one past a page.
    garden
        .db
        .conn
        .execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
             INSERT INTO participant_records (signer, subject, version, name, signature, record)
             SELECT printf('%064d', i), printf('%064d', i), version, name, signature, record
             FROM participant_records, n",
            [PAGE_MAX as i64],
        )
        .unwrap();
    let first = garden.db.participant_page(0).unwrap();
    assert_eq!(first.records.len(), PAGE_MAX);
    assert_eq!((first.through, first.more), (PAGE_MAX as u64, true));
    let last = garden.db.participant_page(first.through).unwrap();
    assert_eq!((last.records.len(), last.more), (1, false));
    let full = garden.db.participant_page(1).unwrap();
    assert_eq!((full.records.len(), full.more), (PAGE_MAX, false));
}

#[test]
fn a_page_keeps_what_it_can_and_says_when_a_key_is_not_a_members_here() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    let stranger = iroh::SecretKey::generate();
    let name = |garden: &Garden, key, name| Record::Name(garden.named(key, name, 5));
    let mut forged = garden.named(&cedar, "Lee Q", 9);
    forged.body.name = "Lee Z".into();
    let kept = [name(&garden, &cedar, "Sam"), name(&garden, &maple, "Lee Park")];
    let page = [
        Record::Name(forged),
        kept[0].clone(),
        // Cedar may not vouch: only a change of the network's record can make this one count.
        Record::Vouch(garden.vouched(&cedar, &maple, Some("Lee Park"), 5)),
        kept[1].clone(),
    ];
    let from = maple.public();
    for _ in 0..2 {
        assert_eq!(garden.db.apply_participant_page(&page, &from), Ok(false));
        assert_eq!(garden.db.participant_page(0).unwrap().records, kept);
    }
    let known = name(&garden, &founder, "Kit");
    for unknown in [
        name(&garden, &stranger, "Lee Q"),
        Record::Vouch(garden.vouched(&founder, &stranger, Some("Lee Q"), 5)),
    ] {
        let page = [unknown, known.clone()];
        assert_eq!(garden.db.apply_participant_page(&page, &from), Ok(true));
    }
    assert_eq!(garden.seen(&founder).name.as_deref(), Some("Kit"));
    garden
        .db
        .conn
        .execute_batch("DROP TABLE participant_records")
        .unwrap();
    assert_eq!(
        garden.db.apply_participant_page(&page, &from),
        Err(READ)
    );
}

#[test]
fn a_computer_hands_on_its_own_records_that_another_would_take() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    let own = |garden: &Garden| garden.db.own_participant_records().unwrap();
    garden.take_name(&cedar, "Sam", 5);
    garden.take_name(&maple, "Lee Park", 5);
    assert_eq!(own(&garden), [], "none of them its own");
    let (name, _) = garden
        .db
        .set_participant_name(&founder, "Kit", 10.0)
        .unwrap();
    let vouches = [(&cedar, "Sam"), (&maple, "Lee Park")].map(|(key, name)| {
        let signed = garden.db.vouch(&founder, &public(key), Some(name), 10.0);
        Record::Vouch(signed.unwrap().0)
    });
    let name = Record::Name(name);
    assert_eq!(
        own(&garden),
        [name.clone(), vouches[0].clone(), vouches[1].clone()]
    );
    // Not one about a computer that is out, whose rows a moderator's removal leaves.
    let subject = public(&cedar);
    garden.db.moderate(&founder, Act::Remove { subject }).unwrap();
    assert_eq!(own(&garden), [name.clone(), vouches[1].clone()]);
    // Nor a vouch by a computer that may no longer vouch.
    let (_temp, member) = garden.member_store();
    let maples = garden.named(&maple, "Lee Park", 5);
    let old = garden.vouched(&maple, &founder, Some("Kit"), 5);
    store_vouch(&member, &old);
    assert_eq!(
        member.own_participant_records().unwrap(),
        [Record::Name(maples)]
    );
}

/// A scan would go over every vouch in the network each time a room is read.
#[test]
fn names_and_vouches_are_looked_up_one_key_at_a_time() {
    let garden = Garden::new();
    for (sql, first) in [
        (participants::NAMES, "[]"),
        (participants::VOUCHES, "a"),
    ] {
        let mut stmt = garden.db.conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let bound: Vec<&str> = [first, "[]"][..stmt.parameter_count()].to_vec();
        let plan: Vec<String> = stmt
            .query_map(rusqlite::params_from_iter(bound), |row| row.get(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let by_key = |step: &&String| step.contains("(signer=? AND subject=?)");
        assert_eq!(plan.iter().filter(by_key).count(), 1, "{plan:?}");
        assert_eq!(plan.len(), 2, "{plan:?}");
    }
}

fn store_vouch(db: &FleetDb, record: &VouchRecord) {
    let body = &record.body;
    db.conn
        .execute(
            "INSERT INTO participant_records (signer, subject, version, name, signature, record)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                body.signer,
                body.subject,
                body.version as i64,
                body.name,
                record.signature,
                serde_json::to_string(&Record::Vouch(record.clone())).unwrap()
            ],
        )
        .unwrap();
}
