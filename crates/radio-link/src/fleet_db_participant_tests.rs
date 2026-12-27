use super::moderation_tests::{Garden, public};
use super::*;
use crate::moderation::Act;
use crate::participant::{self, NameBody, NameRecord, Participant, VouchBody, VouchRecord};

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
            self.db.apply_participant_name(&record, &key.public()),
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
    db.participants()
        .unwrap()
        .into_iter()
        .find(|participant| participant.key == key)
}

fn rows(db: &FleetDb, table: &str) -> i64 {
    db.conn
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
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
        garden.db.apply_participant_name(&first, &maple.public()),
        Ok(true)
    );
    assert_eq!(garden.seen(&cedar).name.as_deref(), Some("Lee Park"));
    for (name, version, kept) in [
        ("Lee Park", 5, false),
        ("Old Name", 4, false),
        ("Other Name", 5, false),
        ("Lee P", 6, true),
    ] {
        let record = garden.named(&cedar, name, version);
        assert_eq!(
            garden.db.apply_participant_name(&record, &cedar.public()),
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
            garden.db.apply_participant_name(record, &from.public()),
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
    assert_eq!(garden.db.apply_vouch(&older, &cedar.public()), Ok(false));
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
        garden.db.apply_vouch(&by_cedar, &cedar.public()),
        Err(NOT_AN_ADMITTER)
    );
    garden.admitter(&cedar, true);
    // Maple may pass it on, for herself too: it is cedar's signature that counts.
    assert_eq!(garden.db.apply_vouch(&by_cedar, &maple.public()), Ok(true));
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
    assert_eq!(garden.db.apply_vouch(&back, &maple.public()), Ok(true));
    assert_eq!(garden.vouched_by(&maple), None);
    let again = garden.vouched(&cedar, &maple, Some("Lee Park"), 7);
    assert_eq!(garden.db.apply_vouch(&again, &cedar.public()), Ok(true));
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
            garden.db.apply_vouch(record, &from.public()),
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
    assert_eq!(rows(&garden.db, "vouches"), 0);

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
    assert_eq!(garden.db.apply_vouch(&by_cedar, &cedar.public()), Ok(true));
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
        moderated.apply_participant_name(&late, &maple.public()),
        Err("not a member")
    );
    assert_eq!(rows(&moderated, "participant_names"), 2);

    garden
        .db
        .vouch(&founder, &public(&maple), Some("Lee Park"), 10.0)
        .unwrap();
    garden.db.remove(&founder, &public(&cedar), 20.0).unwrap();
    assert_eq!(participant(&garden.db, &public(&cedar)), None);
    assert_eq!(rows(&garden.db, "participant_names"), 1);
    assert_eq!(rows(&garden.db, "vouches"), 1);
    garden.db.forget().unwrap();
    assert_eq!(rows(&garden.db, "participant_names"), 0);
    assert_eq!(rows(&garden.db, "vouches"), 0);
}

#[test]
fn a_store_put_back_takes_its_own_newer_records_from_a_member() {
    let mut garden = Garden::new();
    let (founder, cedar) = (garden.founder.clone(), garden.cedar.clone());
    garden.take_name(&cedar, "Sam", 5);
    let name = garden.named(&founder, "Lee Park", 90_000);
    let vouch = garden.vouched(&founder, &cedar, Some("Sam"), 90_000);
    assert_eq!(
        garden.db.apply_participant_name(&name, &cedar.public()),
        Ok(true)
    );
    assert_eq!(garden.db.apply_vouch(&vouch, &cedar.public()), Ok(true));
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
fn an_older_store_gains_the_tables() {
    let temp = Temp::new();
    let (db, founder) = network_store(&temp);
    db.conn
        .execute_batch(
            "DROP TABLE participant_names; DROP TABLE vouches; PRAGMA user_version = 30;",
        )
        .unwrap();
    drop(db);
    let mut db = temp.open();
    db.set_participant_name(&founder, "Lee Park", 10.0).unwrap();
    assert_eq!(
        participant(&db, &public(&founder)).unwrap().name.as_deref(),
        Some("Lee Park")
    );
}
