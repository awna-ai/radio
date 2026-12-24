use super::*;
use crate::moderation::{self, Act, ModerationBody, ModerationRecord};

const NOT_A_MODERATOR: &str = "only a moderator does that";

fn public(key: &iroh::SecretKey) -> String {
    key.public().to_string()
}

/// A founder's store with two accepted members, birch the founder, cedar and maple.
struct Garden {
    _temp: Temp,
    db: FleetDb,
    founder: iroh::SecretKey,
    cedar: iroh::SecretKey,
    maple: iroh::SecretKey,
}

impl Garden {
    fn new() -> Self {
        let temp = Temp::new();
        let (mut db, founder) = network_store(&temp);
        let (cedar, maple) = (iroh::SecretKey::generate(), iroh::SecretKey::generate());
        for (key, name) in [(&cedar, "cedar"), (&maple, "maple")] {
            let (code, _) = db
                .create_network_code(&founder, None, None, None, 10.0)
                .unwrap();
            network_ask(&mut db, &founder, &code, key, name).unwrap();
            db.admit_accept(&founder, name, 10.0).unwrap();
        }
        Self {
            _temp: temp,
            db,
            founder,
            cedar,
            maple,
        }
    }

    fn name(&mut self, moderator: &iroh::SecretKey, add: bool) {
        self.db
            .change_role(&self.founder, &public(moderator), Role::Moderator, add)
            .unwrap();
    }

    fn signed(&self, act: Act, key: &iroh::SecretKey) -> ModerationRecord {
        let body = ModerationBody {
            network: self.db.fleet().unwrap().unwrap().body.id,
            signer: public(key),
            act,
        };
        moderation::sign(body, key)
    }

    /// Hands over an act `signer` signed, as `from` would.
    fn hand(
        &mut self,
        act: Act,
        signer: &iroh::SecretKey,
        from: &iroh::SecretKey,
    ) -> Result<bool, &'static str> {
        let record = self.signed(act, signer);
        self.db.apply_moderation(&record, &from.public())
    }

    /// Refuses with `expected` and keeps what it had.
    fn refuses(
        &mut self,
        act: Act,
        signer: &iroh::SecretKey,
        from: &iroh::SecretKey,
        expected: &str,
    ) {
        let before = self.db.moderation().unwrap();
        assert_eq!(self.hand(act, signer, from), Err(expected));
        assert_eq!(self.db.moderation().unwrap(), before);
    }

    /// Refuses with `expected` and changes no row. For a table filled by hand.
    fn refuses_signed(&mut self, act: Act, signer: &iroh::SecretKey, expected: &str) {
        let rows = |db: &FleetDb| -> (i64, i64) {
            db.conn
                .query_row(
                    "SELECT COUNT(*), SUM(signer = ?1) FROM moderation",
                    [public(signer)],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap()
        };
        let before = rows(&self.db);
        assert_eq!(self.hand(act, signer, signer), Err(expected));
        assert_eq!(rows(&self.db), before);
    }

    fn set_state(&self, key: &iroh::SecretKey, state: &str) {
        self.db
            .conn
            .execute(
                "UPDATE computers SET state = ?2 WHERE key = ?1",
                params![public(key), state],
            )
            .unwrap();
    }

    /// Fills the table with one kind of act, without signing anything.
    fn fill(&self, signer: &str, kind: &str, rows: i64) {
        self.db
            .conn
            .execute(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?3)
                 INSERT INTO moderation SELECT ?2, iif(?2 = 'remove', '', 'home'), iif(?2 = 'remove', '', ?1), i, ?1, '{}' FROM n",
                params![signer, kind, rows],
            )
            .unwrap();
    }
}

#[test]
fn a_replaced_record_is_only_the_one_for_its_own_room() {
    let mut garden = Garden::new();
    let (cedar, maple) = (garden.cedar.clone(), garden.maple.clone());
    garden.name(&cedar, true);
    garden.name(&maple, true);
    let subject = public(&iroh::SecretKey::from_bytes(&[5; 32]));
    let acts = [
        (public(&cedar), "garden-1"),
        (home(), "garden-1"),
        (home(), "garden-2"),
    ]
    .map(|(home, room)| Act::Mute {
        home,
        room: room.into(),
        subject: subject.clone(),
    });
    for act in &acts {
        assert_eq!(garden.hand(act.clone(), &cedar, &cedar), Ok(true));
    }
    garden.name(&cedar, false);
    assert_eq!(garden.hand(acts[1].clone(), &maple, &maple), Ok(true));
    let kept = garden.db.moderation().unwrap();
    assert_eq!(kept.len(), 3);
    for (act, signer) in acts.into_iter().zip([&cedar, &maple, &cedar]) {
        assert!(kept.contains(&garden.signed(act, signer)));
    }
}

/// The room's home, any computer.
fn home() -> String {
    public(&iroh::SecretKey::from_bytes(&[6; 32]))
}

fn hide(n: u8) -> Act {
    Act::Hide {
        home: home(),
        room: "garden-1".into(),
        message: format!("{n:032x}"),
    }
}

fn mute(subject: &iroh::SecretKey) -> Act {
    Act::Mute {
        home: home(),
        room: "garden-1".into(),
        subject: public(subject),
    }
}

fn remove(subject: &iroh::SecretKey) -> Act {
    Act::Remove {
        subject: public(subject),
    }
}

#[test]
fn only_the_founder_and_a_named_moderator_moderate() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    for act in [hide(1), mute(&maple), remove(&maple)] {
        garden.refuses(act, &cedar, &cedar, NOT_A_MODERATOR);
    }
    garden.name(&cedar, true);
    // An admitter is not a moderator.
    garden
        .db
        .change_role(&founder, &public(&maple), Role::Admitter, true)
        .unwrap();
    garden.refuses(hide(1), &maple, &maple, NOT_A_MODERATOR);
    for act in [hide(1), mute(&maple), remove(&maple)] {
        assert_eq!(garden.hand(act, &cedar, &maple), Ok(true));
    }
    assert_eq!(garden.hand(hide(2), &founder, &cedar), Ok(true));
    let expected = [
        garden.signed(hide(1), &cedar),
        garden.signed(hide(2), &founder),
        garden.signed(mute(&maple), &cedar),
        garden.signed(remove(&maple), &cedar),
    ];
    assert_eq!(garden.db.moderation().unwrap(), expected);
}

#[test]
fn nobody_moderates_the_founder() {
    let mut garden = Garden::new();
    let (founder, cedar) = (garden.founder.clone(), garden.cedar.clone());
    garden.name(&cedar, true);
    for signer in [&cedar, &founder] {
        for act in [remove(&founder), mute(&founder)] {
            garden.refuses(
                act.clone(),
                signer,
                &founder,
                "the founder can't be moderated",
            );
        }
    }
    assert_eq!(
        garden.db.moderate(&founder, mute(&founder)),
        Err("the founder can't be moderated")
    );
}

#[test]
fn a_former_moderators_record_stands_and_a_new_one_comes_only_from_the_founder() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&cedar, true);
    garden.name(&maple, true);
    assert_eq!(garden.hand(hide(1), &cedar, &cedar), Ok(true));
    let kept = garden.db.moderation().unwrap();
    garden.name(&cedar, false);
    assert_eq!(garden.db.moderation().unwrap(), kept);
    // From itself, and from another moderator.
    garden.refuses(hide(2), &cedar, &cedar, NOT_A_MODERATOR);
    garden.refuses(hide(2), &cedar, &maple, NOT_A_MODERATOR);
    assert_eq!(garden.hand(hide(2), &cedar, &founder), Ok(true));
    assert_eq!(garden.db.moderation().unwrap().len(), 2);
}

#[test]
fn a_moderator_that_is_not_an_accepted_member_is_refused() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    let stranger = iroh::SecretKey::generate();
    garden.name(&cedar, true);
    garden.name(&stranger, true);
    garden.refuses(hide(1), &stranger, &maple, NOT_A_MODERATOR);
    for state in ["pending", "blocked"] {
        garden.set_state(&cedar, state);
        garden.refuses(hide(1), &cedar, &maple, NOT_A_MODERATOR);
    }
    garden.set_state(&cedar, "accepted");
    assert_eq!(garden.hand(hide(1), &cedar, &maple), Ok(true));
    garden.db.remove(&founder, "cedar", 20.0).unwrap();
    garden.refuses(hide(2), &cedar, &maple, NOT_A_MODERATOR);
}

/// A removal counts even if the computer's row were still there.
#[test]
fn a_removed_moderator_is_refused_by_its_tombstone_alone() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&maple, true);
    garden
        .db
        .conn
        .execute(
            "INSERT INTO tombstones VALUES (?1, 'maple', ?2, 20.0)",
            params![public(&maple), public(&founder)],
        )
        .unwrap();
    garden.refuses(hide(1), &maple, &cedar, NOT_A_MODERATOR);
}

/// A member's store, where the founder is another computer.
#[test]
fn a_founder_this_computer_does_not_accept_vouches_for_nobody() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    let conn = &garden.db.conn;
    conn.execute("UPDATE local SET own_key = ?1", [public(&maple)])
        .unwrap();
    conn.execute(
        "INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added) VALUES (?1, 'birch', 'blocked', NULL, 0, '[]', 0)",
        [public(&founder)],
    )
    .unwrap();
    garden.refuses(hide(1), &cedar, &founder, "not a member");
    garden.refuses(hide(1), &founder, &founder, "not a member");
    garden.refuses(hide(1), &founder, &cedar, NOT_A_MODERATOR);
    garden.set_state(&founder, "accepted");
    assert_eq!(garden.hand(hide(1), &cedar, &founder), Ok(true));
    assert_eq!(garden.hand(hide(2), &founder, &cedar), Ok(true));
}

#[test]
fn the_first_record_for_a_target_is_the_one_kept() {
    let mut garden = Garden::new();
    let (founder, cedar) = (garden.founder.clone(), garden.cedar.clone());
    garden.name(&cedar, true);
    let first = garden.db.moderate(&founder, hide(1)).unwrap();
    assert_eq!(first, garden.signed(hide(1), &founder));
    assert_eq!(garden.hand(hide(1), &cedar, &cedar), Ok(false));
    assert_eq!(garden.hand(hide(1), &founder, &cedar), Ok(false));
    assert_eq!(garden.db.moderate(&founder, hide(1)), Ok(first.clone()));
    assert_eq!(garden.db.moderation().unwrap(), [first]);
    // The same message id in another room is another target, and so is a room of another home.
    for (home, room) in [(home(), "garden-2"), (public(&cedar), "garden-1")] {
        let elsewhere = Act::Hide {
            home,
            room: room.into(),
            message: format!("{:032x}", 1),
        };
        assert_eq!(garden.hand(elsewhere, &cedar, &cedar), Ok(true));
    }
}

#[test]
fn a_record_that_is_not_this_networks_or_does_not_verify_is_refused() {
    let mut garden = Garden::new();
    let founder = garden.founder.clone();
    let mut other = garden.signed(hide(1), &founder).body;
    other.network = "b".repeat(64);
    let other = moderation::sign(other, &founder);
    assert_eq!(
        garden.db.apply_moderation(&other, &founder.public()),
        Err("not this network's record")
    );
    let mut changed = garden.signed(hide(1), &founder);
    changed.body.act = hide(2);
    assert_eq!(
        garden.db.apply_moderation(&changed, &founder.public()),
        Err("not a moderation record")
    );
    assert!(garden.db.moderation().unwrap().is_empty());
}

#[test]
fn a_moderators_record_takes_the_place_of_a_former_ones() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&cedar, true);
    garden.name(&maple, true);
    for act in [hide(1), hide(2)] {
        assert_eq!(garden.hand(act, &cedar, &cedar), Ok(true));
    }
    garden.name(&cedar, false);
    assert_eq!(garden.hand(hide(1), &maple, &maple), Ok(true));
    assert_eq!(
        garden.db.moderate(&founder, hide(2)),
        Ok(garden.signed(hide(2), &founder))
    );
    let expected = [
        garden.signed(hide(1), &maple),
        garden.signed(hide(2), &founder),
    ];
    assert_eq!(garden.db.moderation().unwrap(), expected);
    // Not the other way round, even from the founder's computer.
    assert_eq!(garden.hand(hide(1), &cedar, &founder), Ok(false));
    // Nor one former moderator's record for another's.
    garden.name(&maple, false);
    assert_eq!(garden.hand(hide(1), &cedar, &founder), Ok(false));
    assert_eq!(garden.db.moderation().unwrap(), expected);
}

#[test]
fn a_computer_that_is_not_an_accepted_member_hands_over_nothing() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&cedar, true);
    let stranger = iroh::SecretKey::generate();
    garden.refuses(hide(1), &cedar, &stranger, "not a member");
    garden.set_state(&maple, "pending");
    garden.refuses(hide(1), &founder, &maple, "not a member");
}

#[test]
fn a_computer_signs_only_with_its_own_key() {
    let mut garden = Garden::new();
    let (founder, cedar) = (garden.founder.clone(), garden.cedar.clone());
    garden.name(&cedar, true);
    assert_eq!(
        garden.db.moderate(&cedar, hide(1)),
        Err("that is not this computer's key")
    );
    // A store from before version 14 may not know its own key.
    garden
        .db
        .conn
        .execute("UPDATE local SET own_key = NULL", [])
        .unwrap();
    let record = garden.db.moderate(&founder, hide(1)).unwrap();
    assert_eq!(garden.hand(hide(2), &cedar, &cedar), Ok(true));
    assert_eq!(garden.db.moderation().unwrap()[0], record);
}

#[test]
fn each_signers_caps_leave_room_for_the_others() {
    let too_many = Err("too many moderation records from that computer");
    for (full, hides, removals) in [
        ("hide", too_many, Ok(true)),
        ("mute", Ok(true), too_many),
        ("remove", Ok(true), too_many),
    ] {
        let mut garden = Garden::new();
        let (cedar, maple) = (garden.cedar.clone(), garden.maple.clone());
        garden.name(&cedar, true);
        garden.name(&maple, true);
        garden.fill(&public(&cedar), full, MODERATION_PER_SIGNER);
        assert_eq!(garden.hand(hide(1), &cedar, &cedar), hides, "{full}");
        for act in [mute(&maple), remove(&maple)] {
            assert_eq!(garden.hand(act, &cedar, &cedar), removals, "{full}");
        }
        for act in [hide(2), mute(&cedar)] {
            assert_eq!(garden.hand(act, &maple, &maple), Ok(true), "{full}");
        }
    }
}

#[test]
fn the_last_record_under_a_signers_cap_is_kept_and_still_known_after_it() {
    let mut garden = Garden::new();
    let (founder, cedar) = (garden.founder.clone(), garden.cedar.clone());
    garden.name(&cedar, true);
    garden.fill(&public(&cedar), "hide", MODERATION_PER_SIGNER - 1);
    assert_eq!(garden.hand(hide(1), &cedar, &cedar), Ok(true));
    let too_many = Err("too many moderation records from that computer");
    assert_eq!(garden.hand(hide(2), &cedar, &cedar), too_many);
    // The founder's computer can't raise another signer's cap.
    assert_eq!(garden.hand(hide(2), &cedar, &founder), too_many);
    assert_eq!(count(&garden.db, "moderation"), MODERATION_PER_SIGNER);
    assert_eq!(garden.hand(hide(1), &cedar, &cedar), Ok(false));
}

#[test]
fn no_signer_passes_their_own_cap() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&cedar, true);
    garden.name(&maple, true);
    assert_eq!(garden.hand(hide(1), &cedar, &cedar), Ok(true));
    garden.name(&cedar, false);
    garden.fill(&public(&maple), "hide", MODERATION_PER_SIGNER);
    garden.fill(&public(&founder), "hide", MODERATION_PER_SIGNER);
    // Not even to take the place of a former moderator's record.
    let too_many = "too many moderation records from that computer";
    garden.refuses_signed(hide(1), &maple, too_many);
    garden.refuses_signed(hide(2), &founder, too_many);
}

#[test]
fn the_networks_cap_never_stops_the_founder() {
    let mut garden = Garden::new();
    let (founder, cedar) = (garden.founder.clone(), garden.cedar.clone());
    garden.name(&cedar, true);
    garden.fill("a former moderator", "hide", MODERATION_MAX - 1);
    assert_eq!(garden.hand(hide(4), &founder, &founder), Ok(true));
    assert_eq!(garden.hand(hide(1), &cedar, &cedar), Ok(true));
    let too_many = Err("too many moderation records");
    assert_eq!(garden.hand(hide(2), &cedar, &cedar), too_many);
    assert_eq!(garden.hand(hide(2), &founder, &founder), Ok(true));
    // Their own records don't count against the others, and one in another's place adds none.
    assert_eq!(garden.hand(hide(3), &cedar, &cedar), too_many);
    garden
        .db
        .conn
        .execute(
            "UPDATE moderation SET home = ?1, room = 'garden-1', target = ?2 WHERE signer = 'a former moderator' AND target = '1'",
            params![home(), format!("{:032x}", 3)],
        )
        .unwrap();
    assert_eq!(garden.hand(hide(3), &cedar, &cedar), Ok(true));
    assert_eq!(count(&garden.db, "moderation"), MODERATION_MAX + 2);
}

#[test]
fn the_personal_network_keeps_no_moderation_record() {
    let temp = Temp::new();
    let (mut db, key) = temp.found();
    assert_eq!(db.moderate(&key, hide(1)), Err("not a network store"));
    assert_eq!(count(&db, "moderation"), 0);
}

#[test]
fn leaving_forgets_the_records_and_a_store_from_before_them_opens_empty() {
    let mut garden = Garden::new();
    let founder = garden.founder.clone();
    garden.db.moderate(&founder, hide(1)).unwrap();
    garden.db.forget().unwrap();
    assert_eq!(count(&garden.db, "moderation"), 0);

    let temp = Temp::new();
    let (db, _) = network_store(&temp);
    let record = db.fleet().unwrap();
    db.conn
        .execute_batch("DROP TABLE moderation; PRAGMA user_version = 22;")
        .unwrap();
    drop(db);
    let db = temp.open();
    assert_eq!(count(&db, "moderation"), 0);
    assert_eq!(db.fleet().unwrap(), record);
}
