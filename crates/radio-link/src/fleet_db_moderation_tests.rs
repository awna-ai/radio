use super::*;
use crate::moderation::{
    self, Act, ModerationBody, ModerationRecord, PAGE_MAX, Page, Target, room_name,
};

const NOT_A_MODERATOR: &str = "only a moderator does that";
const ONLY_THE_FOUNDER: &str = "only the founder does that to a moderator";
const NOT_UNDONE: &str = "only a hidden message or a mute can be undone";
const NOTHING_TO_UNDO: &str = "nothing to undo";

pub(super) fn public(key: &iroh::SecretKey) -> String {
    key.public().to_string()
}

/// A founder's store with two accepted members, birch the founder, cedar and maple.
pub(super) struct Garden {
    _temp: Temp,
    pub(super) db: FleetDb,
    pub(super) founder: iroh::SecretKey,
    pub(super) cedar: iroh::SecretKey,
    pub(super) maple: iroh::SecretKey,
}

impl Garden {
    pub(super) fn member_store(&self) -> (Temp, FleetDb) {
        let (temp, db) = self.second();
        db.conn
            .execute("UPDATE local SET own_key = ?1", [public(&self.maple)])
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added)
                VALUES (?1, 'birch', 'accepted', NULL, 0, '[]', 0)",
                [public(&self.founder)],
            )
            .unwrap();
        (temp, db)
    }

    pub(super) fn new() -> Self {
        let temp = Temp::new();
        let (mut db, founder) = network_store(&temp);
        let (cedar, maple) = (iroh::SecretKey::generate(), iroh::SecretKey::generate());
        for (key, name) in [(&cedar, "cedar"), (&maple, "maple")] {
            let (code, _) = db
                .create_network_code(&founder, None, None, None, 10.0)
                .unwrap();
            network_ask(&mut db, &founder, &code, key, name).unwrap();
            db.admit_accept(&founder, &waiter(&db, name), 10.0).unwrap();
        }
        Self {
            _temp: temp,
            db,
            founder,
            cedar,
            maple,
        }
    }

    pub(super) fn second(&self) -> (Temp, FleetDb) {
        let temp = Temp::new();
        fs::create_dir_all(&temp.0).unwrap();
        self.db
            .conn
            .execute(
                "VACUUM INTO ?1",
                [temp
                    .0
                    .canonicalize()
                    .unwrap()
                    .join(DB_FILE)
                    .to_str()
                    .unwrap()],
            )
            .unwrap();
        let db = temp.open();
        (temp, db)
    }

    fn introduction(
        &self,
        signer: &iroh::SecretKey,
        newcomer: &iroh::SecretKey,
        name: &str,
    ) -> SignedRecord {
        let network = self.db.fleet().unwrap().unwrap().body.id;
        membership::sign(
            RecordBody::Introduction {
                fleet: network.clone(),
                inviter: public(signer),
                counter: 100,
                newcomer: public(newcomer),
                name: name.into(),
                addrs: vec![],
                consent: membership::consent(newcomer, &network, &public(signer), name, &[]),
            },
            signer,
        )
    }

    pub(super) fn recovered(&self, founder: &iroh::SecretKey) -> FleetRecord {
        let recovery = fs::read_to_string(self._temp.link().join("network-recovery.key")).unwrap();
        let bytes: [u8; 32] = data_encoding::HEXLOWER
            .decode(recovery.trim().as_bytes())
            .unwrap()
            .try_into()
            .unwrap();
        let mut record = self.db.fleet().unwrap().unwrap();
        record.body.epoch += 1;
        record.body.founder = public(founder);
        fleet::sign(
            record.body,
            fleet::Signer::Recovery,
            &iroh::SecretKey::from_bytes(&bytes),
        )
    }

    fn mutes(&self, room: &str) -> Result<Vec<(String, u64)>, &'static str> {
        let mutes = self.db.mutes(room)?;
        for key in [&self.founder, &self.cedar, &self.maple] {
            let key = public(key);
            assert_eq!(
                self.db.muted(room, &key)?,
                mutes.iter().any(|(subject, _)| subject == &key)
            );
            assert!(!self.db.muted(&"f".repeat(64), &key)?);
        }
        Ok(mutes)
    }

    fn name(&mut self, moderator: &iroh::SecretKey, add: bool) {
        self.db
            .change_role(&self.founder, &public(moderator), Role::Moderator, add)
            .unwrap();
    }

    /// The same act by the same signer is the same record here.
    fn signed(&self, act: Act, key: &iroh::SecretKey) -> ModerationRecord {
        self.signed_again(act, key, 0)
    }

    /// Another record of the act for each `nonce`.
    fn signed_again(&self, act: Act, key: &iroh::SecretKey, nonce: u8) -> ModerationRecord {
        let body = ModerationBody {
            network: self.db.fleet().unwrap().unwrap().body.id,
            signer: public(key),
            nonce: format!("{nonce:032x}"),
            act,
        };
        moderation::sign(body, key)
    }

    fn apply(&mut self, record: &ModerationRecord, from: &iroh::SecretKey) -> bool {
        self.db.apply_moderation(record, &from.public()).unwrap()
    }

    /// What stands of `act`.
    fn stands(&self, act: &Act) -> Vec<ModerationRecord> {
        crate::fleet_db::moderation::standing(&self.db.conn, &act.target()).unwrap()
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
                 INSERT INTO moderation (id, kind, room, target, signer, record, after)
                 SELECT ?1 || ?2 || i, ?2, iif(?2 IN ('remove', 'lift'), '', 'room'), i, ?1, '{}', iif(?2 = 'mute', 0, NULL) FROM n",
                params![signer, kind, rows],
            )
            .unwrap();
    }
}

#[test]
fn removal_notice_prefers_the_founder_then_the_oldest_effective_removal() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&cedar, true);
    assert_eq!(garden.db.removal_notice(&public(&maple)), Ok(None));
    garden.db.moderate(&founder, mute(&maple)).unwrap();
    assert_eq!(garden.db.removal_notice(&public(&maple)), Ok(None));
    let first = garden.signed_again(remove(&maple), &cedar, 1);
    let second = garden.signed_again(remove(&maple), &cedar, 2);
    for record in [&first, &second] {
        garden
            .db
            .apply_moderation(record, &founder.public())
            .unwrap();
    }
    assert_eq!(garden.db.removal_notice(&public(&maple)), Ok(Some(first)));
    let by_founder = garden.db.moderate(&founder, remove(&maple)).unwrap();
    assert_eq!(
        garden.db.removal_notice(&public(&maple)),
        Ok(Some(by_founder))
    );
    assert_eq!(garden.db.removal_notice(&public(&founder)), Ok(None));
    let (_temp, mut other) = garden.second();
    other
        .conn
        .execute(
            "DELETE FROM moderation WHERE signer = ?1",
            [public(&founder)],
        )
        .unwrap();
    other
        .change_role(&founder, &public(&maple), Role::Moderator, true)
        .unwrap();
    assert_eq!(other.removal_notice(&public(&maple)), Ok(None));
    let personal = Temp::new();
    let (personal, _) = personal.found();
    assert_eq!(personal.removal_notice(&public(&maple)), Ok(None));
}

#[test]
fn take_notice_keeps_only_a_valid_removal_of_this_computer_once() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&cedar, true);
    let record = garden.signed(remove(&maple), &cedar);
    let (_temp, mut member) = garden.member_store();
    assert_eq!(member.take_notice(&record, &cedar.public()), Ok(true));
    assert_eq!(member.take_notice(&record, &cedar.public()), Ok(false));
    assert_eq!(member.moderation().unwrap(), vec![record.clone()]);

    let mut bad_signature = record.clone();
    bad_signature.signature = "0".repeat(128);
    let mut other_network = record.clone();
    other_network.body.network = "b".repeat(64);
    let not_moderator = garden.signed(remove(&maple), &maple);
    let stranger = iroh::SecretKey::generate();
    for (record, from) in [
        (garden.signed(hide(1), &founder), founder.public()),
        (garden.signed(remove(&cedar), &founder), founder.public()),
        (bad_signature, cedar.public()),
        (other_network, cedar.public()),
        (not_moderator.clone(), cedar.public()),
        (record, stranger.public()),
    ] {
        let (_temp, mut member) = garden.member_store();
        let before = member.moderation().unwrap();
        assert!(member.take_notice(&record, &from).is_err(), "{record:?}");
        assert_eq!(member.moderation().unwrap(), before);
        assert!(!member.removed_here().unwrap());
    }
    let (_temp, mut member) = garden.member_store();
    assert_eq!(
        member.take_notice(&not_moderator, &founder.public()),
        Ok(true)
    );
}

#[test]
fn a_removed_computer_never_works_together() {
    let garden = Garden::new();
    let (_temp, mut member) = garden.member_store();
    let others = vec![public(&garden.founder), public(&garden.cedar)];
    let hash = crate::work_together::members_hash(&others);
    for key in [&garden.founder, &garden.cedar] {
        let record = crate::work_together::sign(
            crate::work_together::WorkTogetherBody {
                network: member.fleet().unwrap().unwrap().body.id,
                key: public(key),
                version: 1,
                on: true,
                members: hash.clone(),
            },
            key,
        );
        assert_eq!(member.apply_work_together(&record, &key.public()), Ok(true));
    }
    assert!(member.network_members().unwrap().contains(&public(&garden.maple)));
    assert_eq!(member.works_together(), Ok(false));
    let removal = garden.signed(remove(&garden.maple), &garden.founder);
    member.take_notice(&removal, &garden.founder.public()).unwrap();
    assert_eq!(member.removed_here(), Ok(true));
    assert_eq!(member.works_together(), Ok(false));
}

#[test]
fn removed_here_follows_its_own_removal_and_the_network_record() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&cedar, true);
    let (_temp, mut member) = garden.member_store();
    assert!(!member.removed_here().unwrap());
    let removed = garden.signed(remove(&maple), &cedar);
    member.take_notice(&removed, &founder.public()).unwrap();
    assert!(member.removed_here().unwrap());
    for (named, expected) in [(true, false), (false, true)] {
        garden.name(&maple, named);
        member
            .store_record(&garden.db.fleet().unwrap().unwrap())
            .unwrap();
        assert_eq!(member.removed_here(), Ok(expected));
    }
    let (removal, _) = garden.db.remove(&founder, &public(&maple), 11.0).unwrap();
    assert_eq!(
        member.apply(&maple.public(), "", &removal, 11.0),
        Ok(Applied::LeftFleet)
    );
    assert!(member.removed_here().unwrap());
    let personal = Temp::new();
    let (personal, _) = personal.found();
    assert!(!personal.removed_here().unwrap());
}

#[test]
fn the_longest_removal_notice_fits_the_close_reason() {
    let garden = Garden::new();
    let record = garden.signed(remove(&garden.maple), &garden.founder);
    let bytes = serde_json::to_vec(&record).unwrap();
    assert!(bytes.len() < 1_000);
    assert!(bytes.len() < crate::admit::REFUSAL_MAX);
}

/// The name of a room this store has no other word of.
fn room() -> String {
    let home = public(&iroh::SecretKey::from_bytes(&[6; 32]));
    room_name("", &"a".repeat(64), &home, "garden-1")
}

fn hide(n: u8) -> Act {
    hide_as(n, "c")
}

/// Hides message `n` for as long as it is the one `message` stands for.
fn hide_as(n: u8, message: &str) -> Act {
    Act::Hide {
        room: room(),
        seq: n.into(),
        message: message.repeat(64),
    }
}

fn mute(subject: &iroh::SecretKey) -> Act {
    Act::Mute {
        room: room(),
        subject: public(subject),
        after: 0,
    }
}

fn lift(record: &ModerationRecord) -> Act {
    Act::Lift {
        record: record.id(),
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
        garden.signed(mute(&maple), &cedar),
        garden.signed(remove(&maple), &cedar),
        garden.signed(hide(2), &founder),
    ];
    assert_eq!(garden.db.moderation().unwrap(), expected);
}

#[test]
fn only_the_founder_acts_against_a_moderator() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&cedar, true);
    garden.name(&maple, true);
    for act in [mute(&maple), remove(&maple)] {
        garden.refuses(act.clone(), &cedar, &cedar, ONLY_THE_FOUNDER);
        // Nor does one act against themselves.
        garden.refuses(act.clone(), &maple, &maple, ONLY_THE_FOUNDER);
        assert_eq!(garden.hand(act, &founder, &cedar), Ok(true));
    }
    // Someone who is no longer one is as everyone else.
    garden.name(&maple, false);
    assert_eq!(garden.hand(remove(&maple), &cedar, &cedar), Ok(true));
}

/// The founder's computer took it before its subject was named, so every computer keeps it.
#[test]
fn an_act_from_before_its_subject_moderated_comes_from_the_founders_computer_only() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&cedar, true);
    garden.name(&maple, true);
    garden.refuses(mute(&maple), &cedar, &cedar, ONLY_THE_FOUNDER);
    assert_eq!(garden.hand(mute(&maple), &cedar, &founder), Ok(true));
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
    garden.db.remove(&founder, &waiter(&garden.db, "cedar"), 20.0).unwrap();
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
fn a_record_is_kept_once_and_every_record_of_a_target_is_kept() {
    let mut garden = Garden::new();
    let (founder, cedar) = (garden.founder.clone(), garden.cedar.clone());
    garden.name(&cedar, true);
    let first = garden.signed(hide(1), &cedar);
    let again = garden.signed_again(hide(1), &cedar, 1);
    let founders = garden.signed(hide(1), &founder);
    for record in [&first, &again, &founders] {
        assert!(garden.apply(record, &cedar));
        assert!(!garden.apply(record, &founder));
    }
    let kept = [first, again, founders];
    assert_eq!(garden.db.moderation().unwrap(), kept);
    assert_eq!(garden.stands(&hide(1)), kept);
    // The same number in another room is another message.
    let elsewhere = Act::Hide {
        room: "d".repeat(64),
        seq: 1,
        message: "c".repeat(64),
    };
    assert_eq!(garden.stands(&elsewhere), []);
    assert_eq!(garden.hand(elsewhere, &cedar, &cedar), Ok(true));
    assert_eq!(garden.stands(&hide(1)), kept);
}

/// The one held is checked, and the one handed over again is not.
#[test]
fn a_held_record_with_another_signature_is_not_kept_in_its_place() {
    let mut garden = Garden::new();
    let founder = garden.founder.clone();
    let record = garden.signed(hide(1), &founder);
    assert!(garden.apply(&record, &founder));
    let forged = ModerationRecord {
        signature: "0".repeat(128),
        ..record.clone()
    };
    assert!(!garden.apply(&forged, &founder));
    assert_eq!(garden.db.moderation().unwrap(), [record]);
}

#[test]
fn signing_again_answers_this_computers_own_record_that_stands() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&cedar, true);
    // Theirs may be refused elsewhere, past a cap of theirs, so it is no answer.
    let theirs = garden.signed(mute(&maple), &cedar);
    assert!(garden.apply(&theirs, &cedar));
    let own = garden.db.moderate(&founder, mute(&maple)).unwrap();
    assert_eq!((own.verify(), &own.body.act), (Ok(()), &mute(&maple)));
    assert_eq!(own.body.signer, public(&founder));
    assert_eq!(garden.db.moderate(&founder, mute(&maple)), Ok(own.clone()));
    assert_eq!(garden.db.moderation().unwrap(), [theirs, own.clone()]);
    // Once undone it stands no more, so the next one is new.
    garden
        .db
        .undo_moderation(&founder, &mute(&maple).target())
        .unwrap();
    assert_ne!(garden.db.moderate(&founder, mute(&maple)).unwrap(), own);
}

#[test]
fn a_computer_that_may_not_sign_signs_nothing_and_undoes_nothing() {
    let mut garden = Garden::new();
    let (cedar, maple) = (garden.cedar.clone(), garden.maple.clone());
    garden.name(&cedar, true);
    let someone = iroh::SecretKey::from_bytes(&[5; 32]);
    let theirs = garden.signed(mute(&someone), &cedar);
    assert!(garden.apply(&theirs, &cedar));
    let sql = "UPDATE local SET own_key = ?1";
    garden.db.conn.execute(sql, [public(&maple)]).unwrap();
    let answer = garden.db.moderate(&maple, mute(&someone));
    assert_eq!(answer, Err(NOT_A_MODERATOR));
    let undone = garden.db.undo_moderation(&maple, &mute(&someone).target());
    assert_eq!(undone, Err(NOT_A_MODERATOR));
    // Named a moderator since, so only the founder mutes them, even over this computer's own record.
    garden.name(&maple, true);
    assert!(garden.db.moderate(&maple, mute(&someone)).is_ok());
    garden.name(&someone, true);
    let answer = garden.db.moderate(&maple, mute(&someone));
    assert_eq!(answer, Err(ONLY_THE_FOUNDER));
}

#[test]
fn an_undo_lifts_the_record_it_names_whichever_comes_first() {
    for act in [hide(1), mute(&iroh::SecretKey::from_bytes(&[5; 32]))] {
        for undo_first in [false, true] {
            let mut garden = Garden::new();
            let (cedar, maple) = (garden.cedar.clone(), garden.maple.clone());
            garden.name(&cedar, true);
            garden.name(&maple, true);
            let record = garden.signed(act.clone(), &cedar);
            let undo = garden.signed(lift(&record), &maple);
            let mut arriving = [&record, &undo];
            if undo_first {
                arriving.reverse();
            }
            for record in arriving {
                assert!(garden.apply(record, &cedar));
            }
            assert_eq!(garden.stands(&act), [], "{undo_first}");
            // A later one still counts, and so does another moderator's that was not undone.
            let later = garden.signed_again(act.clone(), &cedar, 1);
            let theirs = garden.signed(act.clone(), &maple);
            assert!(garden.apply(&later, &cedar));
            assert!(garden.apply(&theirs, &maple));
            assert_eq!(garden.stands(&act), [later, theirs], "{undo_first}");
        }
    }
}

#[test]
fn a_moderator_undoes_every_record_of_an_act_and_can_do_it_again() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&cedar, true);
    let undone = garden.db.undo_moderation(&founder, &mute(&maple).target());
    assert_eq!(undone, Err(NOTHING_TO_UNDO));
    let first = garden.signed(mute(&maple), &cedar);
    let again = garden.signed_again(mute(&maple), &cedar, 1);
    let other = garden.signed(hide(1), &cedar);
    for record in [&first, &again, &other] {
        assert!(garden.apply(record, &cedar));
    }
    // Theirs stand after they stop moderating, so they are undone like any other.
    garden.name(&cedar, false);
    assert!(!garden.apply(&first, &maple));
    let undos = garden
        .db
        .undo_moderation(&founder, &mute(&maple).target())
        .unwrap();
    let acts: Vec<_> = undos.iter().map(|undo| undo.body.act.clone()).collect();
    assert_eq!(acts, [lift(&first), lift(&again)]);
    for undo in &undos {
        assert_eq!(undo.verify(), Ok(()));
    }
    assert_eq!(garden.stands(&mute(&maple)), []);
    assert_eq!(garden.stands(&hide(1)), [other]);
    let undone = garden.db.undo_moderation(&founder, &mute(&maple).target());
    assert_eq!(undone, Err(NOTHING_TO_UNDO));
    // Muted again: a new record, which the undo of the first says nothing about.
    let later = garden.db.moderate(&founder, mute(&maple)).unwrap();
    assert_eq!(garden.stands(&mute(&maple)), [later]);
}

/// Both orders keep both records, so what is held and counted never depends on the order.
#[test]
fn a_removal_is_never_undone() {
    for undo_first in [false, true] {
        let mut garden = Garden::new();
        let (cedar, maple) = (garden.cedar.clone(), garden.maple.clone());
        garden.name(&cedar, true);
        let removal = garden.signed(remove(&maple), &cedar);
        let undo = garden.signed(lift(&removal), &cedar);
        let mut arriving = [&removal, &undo];
        if undo_first {
            arriving.reverse();
        }
        for record in arriving {
            assert!(garden.apply(record, &cedar), "{undo_first}");
            assert!(!garden.apply(record, &cedar), "{undo_first}");
        }
        assert_eq!(garden.stands(&remove(&maple)), [removal], "{undo_first}");
    }
    let mut garden = Garden::new();
    let (founder, maple) = (garden.founder.clone(), garden.maple.clone());
    let removal = garden.db.moderate(&founder, remove(&maple)).unwrap();
    let undone = garden
        .db
        .undo_moderation(&founder, &remove(&maple).target());
    assert_eq!(undone, Err(NOT_UNDONE));
    assert_eq!(garden.db.moderation().unwrap(), [removal]);
}

/// A removed participant's key looks like a record's id, and a removal has no room either.
#[test]
fn only_an_undo_lifts() {
    let mut garden = Garden::new();
    let founder = garden.founder.clone();
    let hidden = garden.signed(hide(1), &founder);
    assert!(garden.apply(&hidden, &founder));
    garden
        .db
        .conn
        .execute(
            "INSERT INTO moderation (id, kind, room, target, signer, record) VALUES ('other', 'remove', '', ?1, 'birch', '{}')",
            [hidden.id()],
        )
        .unwrap();
    assert_eq!(garden.stands(&hide(1)), [hidden]);
}

/// It is kept and does nothing, whichever comes first.
#[test]
fn an_undo_of_an_undo_changes_nothing() {
    let mut garden = Garden::new();
    let founder = garden.founder.clone();
    let hidden = garden.signed(hide(1), &founder);
    let undo = garden.signed(lift(&hidden), &founder);
    let undo_of_undo = garden.signed(lift(&undo), &founder);
    let later = garden.signed_again(lift(&undo), &founder, 1);
    for record in [&undo_of_undo, &undo, &hidden, &later] {
        assert!(garden.apply(record, &founder));
    }
    assert_eq!(garden.stands(&hide(1)), []);
}

#[test]
fn only_a_moderator_undoes() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    let muted = garden.signed(mute(&maple), &founder);
    assert!(garden.apply(&muted, &founder));
    garden.refuses(lift(&muted), &maple, &maple, NOT_A_MODERATOR);
    garden.name(&cedar, true);
    assert_eq!(garden.hand(lift(&muted), &cedar, &cedar), Ok(true));
    garden.name(&cedar, false);
    // It stands after its signer stops moderating, and a new one of theirs does not come in.
    assert_eq!(garden.stands(&mute(&maple)), []);
    let hidden = garden.signed(hide(1), &founder);
    garden.refuses(lift(&hidden), &cedar, &maple, NOT_A_MODERATOR);
    assert_eq!(garden.hand(lift(&hidden), &cedar, &founder), Ok(true));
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
    assert_eq!(
        garden.db.undo_moderation(&cedar, &hide(1).target()),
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
        ("lift", too_many, Ok(true)),
        ("mute", Ok(true), too_many),
        ("remove", Ok(true), too_many),
    ] {
        let mut garden = Garden::new();
        let (cedar, maple) = (garden.cedar.clone(), garden.maple.clone());
        garden.name(&cedar, true);
        garden.name(&maple, true);
        garden.fill(&public(&cedar), full, MODERATION_PER_SIGNER);
        let someone = iroh::SecretKey::from_bytes(&[5; 32]);
        let undo = lift(&garden.signed(hide(9), &maple));
        for act in [hide(1), undo] {
            assert_eq!(garden.hand(act, &cedar, &cedar), hides, "{full}");
        }
        for act in [mute(&someone), remove(&someone)] {
            assert_eq!(garden.hand(act, &cedar, &cedar), removals, "{full}");
        }
        for act in [hide(2), mute(&someone)] {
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
fn an_undo_past_its_signers_cap_leaves_the_rest_standing() {
    let mut garden = Garden::new();
    let founder = garden.founder.clone();
    let hidden = [0, 1, 2].map(|nonce| garden.signed_again(hide(1), &founder, nonce));
    for record in &hidden {
        assert!(garden.apply(record, &founder));
    }
    garden.fill(&public(&founder), "lift", MODERATION_PER_SIGNER - 5);
    let undos = garden
        .db
        .undo_moderation(&founder, &hide(1).target())
        .unwrap();
    assert_eq!(undos.len(), 2);
    assert_eq!(garden.stands(&hide(1)), hidden[2..]);
    assert_eq!(
        garden.db.undo_moderation(&founder, &hide(1).target()),
        Err("too many moderation records from that computer")
    );
}

#[test]
fn an_undo_past_the_networks_cap_leaves_the_rest_standing() {
    let mut garden = Garden::new();
    let (founder, cedar) = (garden.founder.clone(), garden.cedar.clone());
    garden.name(&cedar, true);
    let hidden = [0, 1, 2].map(|nonce| garden.signed_again(hide(1), &founder, nonce));
    for record in &hidden {
        assert!(garden.apply(record, &founder));
    }
    garden.fill("a former moderator", "hide", MODERATION_MAX - 2);
    let sql = "UPDATE local SET own_key = ?1";
    garden.db.conn.execute(sql, [public(&cedar)]).unwrap();
    let undos = garden
        .db
        .undo_moderation(&cedar, &hide(1).target())
        .unwrap();
    assert_eq!(undos.len(), 2);
    assert_eq!(garden.stands(&hide(1)), hidden[2..]);
    assert_eq!(
        garden.db.undo_moderation(&cedar, &hide(1).target()),
        Err("too many moderation records")
    );
}

/// A signature costs less to check than the counts, so a forgery is refused before them.
#[test]
fn a_forged_record_is_refused_before_the_caps_are_counted() {
    let mut garden = Garden::new();
    let founder = garden.founder.clone();
    garden.fill(&public(&founder), "hide", MODERATION_PER_SIGNER);
    let mut forged = garden.signed(hide(1), &founder);
    forged.signature = "0".repeat(128);
    assert_eq!(
        garden.db.apply_moderation(&forged, &founder.public()),
        Err("not a moderation record")
    );
}

#[test]
fn no_signer_passes_their_own_cap() {
    let mut garden = Garden::new();
    let (founder, maple) = (garden.founder.clone(), garden.maple.clone());
    garden.name(&maple, true);
    garden.fill(&public(&maple), "hide", MODERATION_PER_SIGNER);
    garden.fill(&public(&founder), "hide", MODERATION_PER_SIGNER);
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
    // Their own records don't count against the others.
    assert_eq!(garden.hand(hide(3), &cedar, &cedar), too_many);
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
fn leaving_forgets_the_records_and_an_older_store_opens_empty() {
    let mut garden = Garden::new();
    let founder = garden.founder.clone();
    garden.db.moderate(&founder, hide(1)).unwrap();
    garden.db.forget().unwrap();
    assert_eq!(count(&garden.db, "moderation"), 0);
    // A number is never used again.
    garden.fill("birch", "hide", 1);
    let seq = "SELECT seq FROM moderation";
    let seq: i64 = garden.db.conn.query_row(seq, [], |row| row.get(0)).unwrap();
    assert_eq!(seq, 2);

    // Older versions kept records of another form, in tables of another shape.
    let kept = format!(
        "{SCHEMA_23} INSERT INTO moderation VALUES ('hide', 'home', 'room', '1', 'birch', '{{}}');"
    );
    let every = format!(
        "{SCHEMA_23} {SCHEMA_24} INSERT INTO moderation VALUES (1, 'one', 'hide', 'home', 'room', '1', 'birch', '{{}}');"
    );
    let hashed = format!(
        "{SCHEMA_23} {SCHEMA_25} INSERT INTO moderation VALUES (1, 'one', 'mute', 'room', 'maple', 'birch', '{{}}');"
    );
    for (version, older) in [
        (22, ""),
        (23, kept.as_str()),
        (24, every.as_str()),
        (25, hashed.as_str()),
    ] {
        let temp = Temp::new();
        let (db, founder) = network_store(&temp);
        let record = db.fleet().unwrap();
        db.conn
            .execute_batch(&format!(
                "DROP TABLE linked_networks; DROP TABLE blocked_participants; DROP TABLE out_notice; DROP TABLE relay_out; ALTER TABLE relay_outbox DROP COLUMN answered; DROP TABLE moderation; {older} PRAGMA user_version = {version};"
            ))
            .unwrap();
        drop(db);
        let mut db = temp.open();
        assert_eq!(count(&db, "moderation"), 0);
        assert_eq!(db.fleet().unwrap(), record);
        db.moderate(&founder, hide(1)).unwrap();
    }
}

#[test]
fn a_page_reads_on_from_a_place_and_says_when_there_is_more() {
    let mut garden = Garden::new();
    assert_eq!(
        garden.db.moderation_page(0).unwrap(),
        Page::default(),
        "nothing kept"
    );
    let founder = garden.founder.clone();
    garden.db.moderate(&founder, hide(1)).unwrap();
    let first = garden.db.moderation_page(0).unwrap();
    assert_eq!(first.records, garden.db.moderation().unwrap());
    assert_eq!((first.through, first.more), (1, false));
    // The same record many times over, each in a place of its own, up to one past a page.
    garden
        .db
        .conn
        .execute(
            "WITH RECURSIVE n(i) AS (SELECT 2 UNION ALL SELECT i + 1 FROM n WHERE i <= ?1)
             INSERT INTO moderation (id, kind, room, target, signer, record)
             SELECT 'copy ' || i, kind, room, target, signer, record FROM moderation, n",
            [PAGE_MAX as i64],
        )
        .unwrap();
    let page = garden.db.moderation_page(0).unwrap();
    assert_eq!(page.records.len(), PAGE_MAX);
    assert_eq!((page.through, page.more), (PAGE_MAX as u64, true));
    let last = garden.db.moderation_page(page.through).unwrap();
    assert_eq!(last.records.len(), 1);
    assert_eq!((last.through, last.more), (PAGE_MAX as u64 + 1, false));
    let none = garden.db.moderation_page(last.through).unwrap();
    assert_eq!(
        (none.records.len(), none.through, none.more),
        (0, last.through, false)
    );
    let full = garden.db.moderation_page(1).unwrap();
    assert_eq!((full.records.len(), full.more), (PAGE_MAX, false));
}

#[test]
fn what_was_moderated_in_a_room_is_what_stands_and_what_was_undone_from_a_place_on() {
    let mut garden = Garden::new();
    let (founder, cedar) = (garden.founder.clone(), garden.cedar.clone());
    let of = |db: &FleetDb, after, most| db.room_moderation(&room(), after, most).unwrap();
    assert_eq!(of(&garden.db, 0, 9), Default::default());
    let mut keep = |act: Act| garden.db.moderate(&founder, act).unwrap();
    let first = keep(hide(1));
    let elsewhere = keep(Act::Hide {
        room: "b".repeat(64),
        seq: 1,
        message: "c".repeat(64),
    });
    let muted = keep(mute(&cedar));
    let lifted = keep(lift(&first));
    keep(lift(&elsewhere));
    let removed = keep(remove(&cedar));
    let page = of(&garden.db, 0, 9);
    assert_eq!((&page.records, &page.undone), (&vec![muted.clone()], &vec![first.clone()]));
    let all = garden.db.moderation().unwrap();
    assert!(all.contains(&lifted) && all.contains(&removed));
    let all = all.len() as u64;
    assert_eq!((page.through, page.more), (all, false), "past other rooms'");
    let one = of(&garden.db, 0, 1);
    assert_eq!((&one.records, &one.undone, one.more), (&vec![muted], &vec![], true));
    let next = of(&garden.db, one.through, 1);
    assert_eq!((next.records, next.undone), (vec![], vec![first]));
    assert_eq!((next.through, next.more), (all, false));
    let none = of(&garden.db, all, 1);
    assert_eq!((none.records, none.undone, none.through), (vec![], vec![], all));
}

/// Nobody undoes a mute of their own, so its undo is no news to the room.
#[test]
fn an_undo_of_ones_own_mute_is_not_told_as_one() {
    let mut garden = Garden::new();
    let (founder, cedar) = (garden.founder.clone(), garden.cedar.clone());
    garden.name(&cedar, true);
    let muted = garden.signed(mute(&cedar), &founder);
    let own = garden.signed(lift(&muted), &cedar);
    assert!(garden.apply(&muted, &founder));
    garden.apply(&own, &cedar);
    let page = garden.db.room_moderation(&room(), 0, 9).unwrap();
    assert_eq!((page.records, page.undone), (vec![muted.clone()], vec![]));
    garden.db.moderate(&founder, lift(&muted)).unwrap();
    let page = garden.db.room_moderation(&room(), 0, 9).unwrap();
    assert!(page.records.is_empty() && page.undone.contains(&muted));
}

#[test]
fn the_moderators_are_the_founder_and_each_named_one_that_is_accepted() {
    let mut garden = Garden::new();
    let (founder, cedar) = (garden.founder.clone(), garden.cedar.clone());
    let only = vec![public(&founder)];
    assert_eq!(garden.db.moderators().unwrap(), only);
    garden.name(&cedar, true);
    let both = vec![public(&founder), public(&cedar)];
    assert_eq!(garden.db.moderators().unwrap(), both);
    garden.set_state(&cedar, "blocked");
    assert_eq!(garden.db.moderators().unwrap(), only);
}

#[test]
fn a_place_this_store_has_not_reached_reads_from_the_start() {
    let mut garden = Garden::new();
    // An empty store must not answer the place it was asked with: its first records come below it.
    assert_eq!(garden.db.moderation_page(5).unwrap(), Page::default());
    let founder = garden.founder.clone();
    garden.db.moderate(&founder, hide(1)).unwrap();
    let whole = garden.db.moderation_page(0).unwrap();
    for after in [2, i64::MAX as u64, i64::MAX as u64 + 1, u64::MAX] {
        assert_eq!(garden.db.moderation_page(after).unwrap(), whole, "{after}");
    }
}

#[test]
fn a_page_keeps_what_it_can_and_stops_only_for_a_store_that_fails() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&cedar, true);
    let mut forged = garden.signed(hide(1), &founder);
    forged.signature = garden.signed(hide(2), &founder).signature;
    let page = [
        garden.signed(hide(3), &maple),
        forged,
        garden.signed(hide(4), &cedar),
        garden.signed(
            Act::Remove {
                subject: public(&founder),
            },
            &cedar,
        ),
        garden.signed(hide(5), &founder),
    ];
    let kept = [page[2].clone(), page[4].clone()];
    for _ in 0..2 {
        let from = maple.public();
        assert_eq!(garden.db.apply_moderation_page(&page, &from), Ok(false));
        assert_eq!(garden.db.moderation().unwrap(), kept);
    }
    garden
        .db
        .conn
        .execute_batch("DROP TABLE moderation")
        .unwrap();
    assert_eq!(
        garden.db.apply_moderation_page(&page, &maple.public()),
        Err(READ)
    );
}

#[test]
fn who_may_sign_changes_with_the_moderators_and_their_standing() {
    let mut garden = Garden::new();
    let (founder, cedar) = (garden.founder.clone(), garden.cedar.clone());
    let signers = |garden: &Garden| garden.db.moderation_signers(&founder.public()).unwrap();
    assert_eq!(signers(&garden), [(public(&founder), true)]);
    garden.name(&cedar, true);
    let named = [(public(&founder), true), (public(&cedar), true)];
    assert_eq!(signers(&garden), named);
    garden.set_state(&cedar, "pending");
    assert_eq!(signers(&garden)[1], (public(&cedar), false));
}

/// Whichever of the two is heard first; the founder or another moderator can still undo it.
#[test]
fn a_muted_moderator_does_not_undo_their_own_mute() {
    for undo_first in [false, true] {
        let mut garden = Garden::new();
        let (founder, cedar, maple) = (
            garden.founder.clone(),
            garden.cedar.clone(),
            garden.maple.clone(),
        );
        garden.name(&cedar, true);
        garden.name(&maple, true);
        let muted = garden.signed(mute(&maple), &founder);
        let own = garden.signed(lift(&muted), &maple);
        let mut arriving = [&muted, &own];
        if undo_first {
            arriving.reverse();
        }
        for record in arriving {
            assert!(garden.apply(record, &maple), "{undo_first}");
        }
        assert_eq!(
            garden.stands(&mute(&maple)),
            std::slice::from_ref(&muted),
            "{undo_first}"
        );
        // A hide they signed themselves is another matter.
        let hidden = garden.signed(hide(1), &maple);
        let undo = garden.signed(lift(&hidden), &maple);
        assert!(garden.apply(&hidden, &maple) && garden.apply(&undo, &maple));
        assert_eq!(garden.stands(&hide(1)), []);
        assert_eq!(garden.hand(lift(&muted), &cedar, &cedar), Ok(true));
        assert_eq!(garden.stands(&mute(&maple)), []);
    }
    // Their own computer signs none.
    let mut garden = Garden::new();
    let (founder, maple) = (garden.founder.clone(), garden.maple.clone());
    garden.name(&maple, true);
    assert_eq!(garden.hand(mute(&maple), &founder, &founder), Ok(true));
    let sql = "UPDATE local SET own_key = ?1";
    garden.db.conn.execute(sql, [public(&maple)]).unwrap();
    let kept = garden.db.moderation().unwrap();
    let undone = garden.db.undo_moderation(&maple, &mute(&maple).target());
    assert_eq!(undone, Err("nobody undoes their own mute"));
    assert_eq!(garden.db.moderation().unwrap(), kept);
}

#[test]
fn a_hide_of_another_message_under_the_number_is_no_answer_and_is_undone_with_it() {
    let mut garden = Garden::new();
    let founder = garden.founder.clone();
    garden.db.moderate(&founder, hide_as(1, "d")).unwrap();
    let own = garden.db.moderate(&founder, hide(1)).unwrap();
    assert_eq!(own.body.act, hide(1));
    let target = hide(1).target();
    assert_eq!(garden.db.moderation_standing(&target), Ok(2));
    let undos = garden.db.undo_moderation(&founder, &target).unwrap();
    assert_eq!(undos.len(), 2);
    assert_eq!(garden.db.moderation_standing(&target), Ok(0));
}

/// It would be kept here and refused by every other computer.
#[test]
fn a_badly_formed_act_is_never_signed() {
    let mut garden = Garden::new();
    let founder = garden.founder.clone();
    for act in [
        Act::Remove {
            subject: "birch".into(),
        },
        Act::Hide {
            room: "garden-1".into(),
            seq: 1,
            message: "c".repeat(64),
        },
    ] {
        let signed = garden.db.moderate(&founder, act);
        assert_eq!(signed, Err("not a moderation record"));
    }
    assert!(garden.db.moderation().unwrap().is_empty());
}

#[test]
fn mutes_use_the_smallest_standing_number_in_key_order_and_only_their_room() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    for (subject, after) in [(&maple, 7), (&maple, 3), (&cedar, 5)] {
        let mut act = mute(subject);
        if let Act::Mute { after: number, .. } = &mut act {
            *number = after;
        }
        let record = garden.signed(act, &founder);
        assert!(garden.apply(&record, &founder));
    }
    let mut expected = vec![(public(&maple), 3), (public(&cedar), 5)];
    expected.sort();
    assert_eq!(garden.mutes(&room()).unwrap(), expected);
    garden
        .db
        .conn
        .execute("UPDATE moderation SET record = '{}'", [])
        .unwrap();
    assert_eq!(garden.mutes(&room()).unwrap(), expected);
    assert_eq!(garden.mutes(&"f".repeat(64)).unwrap(), []);
    garden.db.forget().unwrap();
    assert_eq!(garden.mutes(&room()).unwrap(), []);
}

#[test]
fn mutes_follow_undos_in_either_order_except_an_undo_by_the_subject() {
    for undo_first in [false, true] {
        for own_undo in [false, true] {
            let mut garden = Garden::new();
            let (founder, maple) = (garden.founder.clone(), garden.maple.clone());
            garden.name(&maple, true);
            let muted = garden.signed(mute(&maple), &founder);
            let undo = garden.signed(lift(&muted), if own_undo { &maple } else { &founder });
            let mut arriving = [&muted, &undo];
            if undo_first {
                arriving.reverse();
            }
            for record in arriving {
                assert!(garden.apply(record, &founder));
            }
            let expected = if own_undo {
                vec![(public(&maple), 0)]
            } else {
                vec![]
            };
            assert_eq!(
                garden.mutes(&room()).unwrap(),
                expected,
                "{undo_first} {own_undo}"
            );
        }
    }
}

/// Else removing somebody of the linked network, after muting them, would lift the mute.
#[test]
fn a_removal_makes_no_member_of_somebody_who_never_was_one() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    let birch = iroh::SecretKey::generate();
    garden.name(&cedar, true);
    let knows = |garden: &Garden| {
        [&founder, &cedar, &maple, &birch].map(|key| garden.db.knows(&public(key)).unwrap())
    };
    assert_eq!(knows(&garden), [true, true, true, false]);
    for key in [&maple, &birch] {
        assert_eq!(garden.hand(remove(key), &cedar, &cedar), Ok(true));
    }
    assert_eq!(knows(&garden), [true, true, true, false]);
    garden.db.block(&public(&cedar)).unwrap();
    assert_eq!(knows(&garden), [true, true, true, false]);
    // Asking to join makes nobody a member either.
    let (code, _) = garden
        .db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    let asker = iroh::SecretKey::generate();
    network_ask(&mut garden.db, &founder, &code, &asker, "wren").unwrap();
    assert_eq!(garden.db.knows(&public(&asker)), Ok(false));
    assert!(garden.db.knows("birch").is_err());
}

/// A signer can write any hash, so also a member's key: it counts against no key here.
#[test]
fn a_mute_of_somebody_of_the_linked_network_counts_apart_from_those_by_key() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&cedar, true);
    let linked = |subject: &str, after| Act::MuteLinked {
        room: room(),
        subject: subject.into(),
        after,
    };
    let (hash, key) = ("7".repeat(64), public(&maple));
    for (act, signer) in [
        (linked(&hash, 5), &cedar),
        (linked(&hash, 3), &founder),
        (linked(&key, 0), &cedar),
    ] {
        let record = garden.signed(act, signer);
        assert!(garden.apply(&record, signer));
    }
    assert_eq!(garden.mutes(&room()).unwrap(), []);
    // Each with its signer, as the founder's counts where a moderator's doesn't.
    let by_hash = |garden: &Garden| {
        let mut mutes = garden.db.linked_mutes(&room()).unwrap();
        mutes.sort_by_key(|(.., after)| *after);
        mutes
    };
    let (by_cedar, by_founder) = (public(&cedar), public(&founder));
    assert_eq!(
        by_hash(&garden),
        [
            (key.clone(), by_cedar.clone(), 0),
            (hash.clone(), by_founder, 3),
            (hash.clone(), by_cedar.clone(), 5),
        ]
    );
    assert_eq!(garden.db.linked_mutes(&"f".repeat(64)).unwrap(), []);

    // By key and by hash each has its own undo.
    let by_key = garden.signed(mute(&maple), &cedar);
    assert!(garden.apply(&by_key, &cedar));
    let undone = |garden: &mut Garden, target| {
        let undos = garden.db.undo_moderation(&founder, &target);
        undos.unwrap().len()
    };
    assert_eq!(undone(&mut garden, Target::linked_mute(&room(), &hash)), 2);
    assert_eq!(by_hash(&garden), [(key.clone(), by_cedar, 0)]);
    assert_eq!(undone(&mut garden, Target::linked_mute(&room(), &key)), 1);
    assert_eq!(garden.db.linked_mutes(&room()).unwrap(), []);
    assert_eq!(garden.mutes(&room()).unwrap(), [(key, 0)]);

    // The same again is the one that stands.
    let act = linked(&hash, 8);
    let first = garden.db.moderate(&founder, act.clone()).unwrap();
    assert_eq!(garden.db.moderate(&founder, linked(&hash, 9)), Ok(first));
}

#[test]
fn mutes_follow_the_current_roles_but_not_the_signers_later_removal() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&cedar, true);
    let muted = garden.signed(mute(&maple), &cedar);
    assert!(garden.apply(&muted, &cedar));
    assert_eq!(garden.mutes(&room()).unwrap(), [(public(&maple), 0)]);
    garden.name(&maple, true);
    assert_eq!(garden.mutes(&room()).unwrap(), []);
    garden.name(&maple, false);
    garden.name(&cedar, false);
    assert_eq!(garden.mutes(&room()).unwrap(), [(public(&maple), 0)]);
    garden.name(&maple, true);
    let muted = garden.signed(mute(&maple), &founder);
    assert!(garden.apply(&muted, &founder));
    assert_eq!(garden.mutes(&room()).unwrap(), [(public(&maple), 0)]);
}

#[test]
fn a_mute_of_the_current_founder_counts_for_nothing() {
    let mut garden = Garden::new();
    let (founder, maple) = (garden.founder.clone(), garden.maple.clone());
    garden.db.moderate(&founder, mute(&maple)).unwrap();
    let record = garden.recovered(&maple);
    garden.db.store_record(&record).unwrap();
    assert_eq!(garden.mutes(&room()).unwrap(), []);
}

#[test]
fn muting_again_answers_the_first_record_whatever_the_newest_number() {
    let mut garden = Garden::new();
    let (founder, maple) = (garden.founder.clone(), garden.maple.clone());
    let first = garden.db.moderate(&founder, mute(&maple)).unwrap();
    let mut later = mute(&maple);
    if let Act::Mute { after, .. } = &mut later {
        *after = 20;
    }
    assert_eq!(garden.db.moderate(&founder, later).unwrap(), first);
    assert_eq!(garden.db.moderation().unwrap(), [first]);
}

#[test]
fn hidden_numbers_find_one_hide_and_hides_checks_its_hash() {
    let mut garden = Garden::new();
    garden.db.moderate(&garden.founder, hide(1)).unwrap();
    assert_eq!(garden.db.hidden_numbers(&room(), &[1, 2]), Ok(vec![1]));
    assert_eq!(garden.db.hides(&room(), 1, &"c".repeat(64)), Ok(true));
    assert_eq!(garden.db.hides(&room(), 2, &"c".repeat(64)), Ok(false));
}

#[test]
fn hidden_numbers_include_a_hide_with_another_hash() {
    let mut garden = Garden::new();
    garden
        .db
        .moderate(&garden.founder, hide_as(1, "d"))
        .unwrap();
    assert_eq!(garden.db.hidden_numbers(&room(), &[1]), Ok(vec![1]));
    assert_eq!(garden.db.hides(&room(), 1, &"c".repeat(64)), Ok(false));
    assert_eq!(garden.db.hides(&room(), 1, &"d".repeat(64)), Ok(true));
}

#[test]
fn hidden_numbers_keep_a_second_hide_when_only_one_is_undone() {
    let mut garden = Garden::new();
    let first = garden.db.moderate(&garden.founder, hide(1)).unwrap();
    garden
        .db
        .moderate(&garden.founder, hide_as(1, "d"))
        .unwrap();
    garden.db.moderate(&garden.founder, lift(&first)).unwrap();
    assert_eq!(garden.db.hidden_numbers(&room(), &[1]), Ok(vec![1]));
    assert_eq!(garden.db.hides(&room(), 1, &"c".repeat(64)), Ok(false));
    assert_eq!(garden.db.hides(&room(), 1, &"d".repeat(64)), Ok(true));
}

#[test]
fn hidden_numbers_and_hides_apply_an_undo_that_arrived_first() {
    let mut garden = Garden::new();
    let hidden = garden.signed(hide(1), &garden.founder);
    let undo = garden.signed(lift(&hidden), &garden.founder);
    let founder = garden.founder.clone();
    garden.apply(&undo, &founder);
    garden.apply(&hidden, &founder);
    garden.db.moderate(&founder, hide(2)).unwrap();
    assert_eq!(garden.db.hidden_numbers(&room(), &[1, 2]), Ok(vec![2]));
    assert_eq!(garden.db.hides(&room(), 1, &"c".repeat(64)), Ok(false));
    assert_eq!(garden.db.hides(&room(), 2, &"c".repeat(64)), Ok(true));
}

#[test]
fn hidden_numbers_and_hides_keep_rooms_apart() {
    let mut garden = Garden::new();
    garden.db.moderate(&garden.founder, hide(1)).unwrap();
    assert_eq!(garden.db.hides(&room(), 1, &"c".repeat(64)), Ok(true));
    assert_eq!(garden.db.hidden_numbers(&"f".repeat(64), &[1]), Ok(vec![]));
    assert_eq!(
        garden.db.hides(&"f".repeat(64), 1, &"c".repeat(64)),
        Ok(false)
    );
}

#[test]
fn a_removed_member_is_refused_and_other_members_stay_accepted() {
    let mut garden = Garden::new();
    let (founder, maple, cedar) = (
        garden.founder.clone(),
        garden.maple.clone(),
        garden.cedar.clone(),
    );
    garden.db.moderate(&founder, remove(&maple)).unwrap();
    assert_eq!(garden.db.standing(&maple.public()), Ok(Standing::Refused));
    assert_eq!(garden.db.standing(&cedar.public()), Ok(Standing::Accepted));
    for state in ["accepted", "pending", "blocked"] {
        garden.set_state(&maple, state);
        assert_eq!(
            garden.db.computer(&public(&maple)).unwrap().state,
            State::Removed
        );
    }
}

#[test]
fn a_removed_member_is_left_out_of_member_reads_and_admission_views() {
    let mut garden = Garden::new();
    let (founder, maple, cedar) = (
        garden.founder.clone(),
        garden.maple.clone(),
        garden.cedar.clone(),
    );
    let record = computer_record(&garden.db, &maple, &wire::short_name(&public(&maple)), 1);
    garden
        .db
        .apply_computer(&founder.public(), &record)
        .unwrap();
    garden.db.moderate(&founder, remove(&maple)).unwrap();
    let wren = iroh::SecretKey::generate();
    let (code, _) = garden
        .db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    network_ask(&mut garden.db, &founder, &code, &wren, "wren").unwrap();
    garden.db.admit_accept(&founder, &waiter(&garden.db, "wren"), 10.0).unwrap();
    let NetworkJoinAnswer::Admitted { view } =
        network_ask(&mut garden.db, &founder, &code, &wren, "wren").unwrap()
    else {
        panic!("not admitted")
    };
    let db = &garden.db;
    let absent = [
        (
            "peers",
            !db.network_peers(&founder.public())
                .unwrap()
                .iter()
                .any(|(key, _)| *key == maple.public()),
        ),
        (
            "recipients",
            !db.network_recipients(&founder.public(), &wren.public())
                .unwrap()
                .iter()
                .any(|(key, _)| *key == maple.public()),
        ),
        (
            "members",
            !db.network_members().unwrap().contains(&public(&maple)),
        ),
        (
            "view",
            !view
                .computers
                .iter()
                .any(|computer| computer.key == public(&maple)),
        ),
        (
            "listed",
            !db.listed_records(&public(&founder), None, None)
                .unwrap()
                .contains(&record),
        ),
        (
            "served",
            db.served_record(&founder.public(), &maple.public())
                .unwrap()
                .is_none(),
        ),
        (
            "served own",
            db.served_record(&maple.public(), &maple.public())
                .unwrap()
                .is_none(),
        ),
        (
            "listed own",
            !db.listed_records(&public(&maple), None, None)
                .unwrap()
                .contains(&record),
        ),
        (
            "by key",
            db.computer(&public(&maple)).unwrap().state == State::Removed,
        ),
        (
            "by name",
            db.computer(&wire::short_name(&public(&maple))).unwrap().state == State::Removed,
        ),
        (
            "list",
            db.computers()
                .unwrap()
                .iter()
                .any(|computer| computer.key == public(&maple) && computer.state == State::Removed),
        ),
    ];
    assert_eq!(absent, absent.map(|(read, _)| (read, true)));
    assert_eq!(db.standing(&cedar.public()), Ok(Standing::Accepted));
    assert!(
        view.computers
            .iter()
            .any(|computer| computer.key == public(&cedar))
    );
    assert_eq!(db.computer_records().unwrap(), [record]);
    db.relay_history().unwrap();
}

#[test]
fn a_removed_members_records_choices_and_handovers_are_refused() {
    let mut garden = Garden::new();
    let (founder, maple) = (garden.founder.clone(), garden.maple.clone());
    let record = computer_record(&garden.db, &maple, &wire::short_name(&public(&maple)), 1);
    let announcement = topic::announce(&record, &maple);
    garden
        .db
        .apply_announcement(&founder.public(), &announcement)
        .unwrap();
    garden.db.moderate(&founder, remove(&maple)).unwrap();
    let choice = crate::work_together::sign(
        crate::work_together::WorkTogetherBody {
            network: record.body.fleet.clone(),
            key: public(&maple),
            version: 1,
            on: true,
            members: "a".repeat(64),
        },
        &maple,
    );
    let next = computer_record(&garden.db, &maple, &record.body.name, 2);
    let refused = [
        (
            "fetched",
            garden.db.apply_fetched(&founder.public(), &record).is_err(),
        ),
        (
            "record",
            garden.db.apply_computer(&founder.public(), &next).is_err(),
        ),
        (
            "announcement",
            garden
                .db
                .apply_announcement(
                    &founder.public(),
                    &topic::announce(&computer_record(&garden.db, &maple, "maple", 3), &maple),
                )
                .is_err(),
        ),
        (
            "choice",
            garden
                .db
                .apply_work_together(&choice, &maple.public())
                .is_err(),
        ),
        (
            "handover",
            garden.hand(hide(1), &founder, &maple) == Err("not a member"),
        ),
    ];
    assert_eq!(refused, refused.map(|(write, _)| (write, true)));
}

#[test]
fn a_removal_of_an_unknown_key_refuses_its_code_without_consuming_it() {
    let mut garden = Garden::new();
    let founder = garden.founder.clone();
    let wren = iroh::SecretKey::generate();
    garden.db.moderate(&founder, remove(&wren)).unwrap();
    let (code, _) = garden
        .db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    let codes = garden.db.codes(10.0).unwrap();
    let standing = garden.db.standing(&wren.public());
    let admitted = network_ask(&mut garden.db, &founder, &code, &wren, "wren");
    assert_eq!(
        (standing, admitted),
        (Ok(Standing::Refused), Err("not let in"))
    );
    assert_eq!(garden.db.codes(10.0).unwrap(), codes);
}

#[test]
fn a_later_introduction_is_kept_in_either_order_and_roles_change_its_effect() {
    let mut garden = Garden::new();
    let (founder, cedar) = (garden.founder.clone(), garden.cedar.clone());
    let wren = iroh::SecretKey::generate();
    garden
        .db
        .change_role(&founder, &public(&cedar), Role::Admitter, true)
        .unwrap();
    garden.name(&cedar, true);
    let (_temp, mut second) = garden.second();
    let introduced = garden.introduction(&cedar, &wren, "wren");
    let removed = garden.signed(remove(&wren), &cedar);
    assert!(garden.apply(&removed, &founder));
    garden
        .db
        .apply(&founder.public(), "birch", &introduced, 20.0)
        .unwrap();
    second
        .apply(&founder.public(), "birch", &introduced, 20.0)
        .unwrap();
    second
        .apply_moderation(&removed, &founder.public())
        .unwrap();
    for (named, standing) in [
        (None, Standing::Refused),
        (Some(true), Standing::Accepted),
        (Some(false), Standing::Refused),
    ] {
        if let Some(named) = named {
            garden.name(&wren, named);
            second
                .store_record(&garden.db.fleet().unwrap().unwrap())
                .unwrap();
        }
        assert_eq!(garden.db.standing(&wren.public()), Ok(standing));
        assert_eq!(second.standing(&wren.public()), Ok(standing));
        assert_eq!(garden.db.computers().unwrap(), second.computers().unwrap());
    }
}

#[test]
fn a_waiting_member_removed_before_accept_cannot_be_accepted() {
    let mut garden = Garden::new();
    let founder = garden.founder.clone();
    let wren = iroh::SecretKey::generate();
    let (code, _) = garden
        .db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    network_ask(&mut garden.db, &founder, &code, &wren, "wren").unwrap();
    garden.db.moderate(&founder, remove(&wren)).unwrap();
    assert_eq!(
        garden.db.admit_accept(&founder, &waiter(&garden.db, "wren"), 20.0).err(),
        Some("that computer is not waiting to join here")
    );
    assert_eq!(garden.db.standing(&wren.public()), Ok(Standing::Refused));
}

#[test]
fn an_introduction_still_accepts_a_waiting_row_when_a_removal_counts() {
    let mut garden = Garden::new();
    let (founder, cedar) = (garden.founder.clone(), garden.cedar.clone());
    let wren = iroh::SecretKey::generate();
    garden
        .db
        .change_role(&founder, &public(&cedar), Role::Admitter, true)
        .unwrap();
    let (code, _) = garden
        .db
        .create_network_code(&cedar, None, None, None, 10.0)
        .unwrap();
    let consent = membership::consent(&wren, &code.network, &public(&cedar), "wren", &[]);
    garden
        .db
        .admit_network(
            &cedar,
            &code,
            &wren.public(),
            "wren",
            &[],
            &consent,
            10.0,
        )
        .unwrap();
    let introduced = garden.introduction(&cedar, &wren, "wren");
    garden.name(&cedar, true);
    assert_eq!(garden.hand(remove(&wren), &cedar, &founder), Ok(true));
    assert_eq!(
        garden
            .db
            .apply(&founder.public(), "birch", &introduced, 20.0),
        Ok(Applied::Added { pending: false })
    );
    assert_eq!(garden.db.standing(&wren.public()), Ok(Standing::Refused));
    garden.name(&wren, true);
    assert_eq!(garden.db.standing(&wren.public()), Ok(Standing::Accepted));
}

#[test]
fn naming_then_unnaming_a_moderator_changes_an_older_removal_in_either_order() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&cedar, true);
    let removed = garden.signed(remove(&maple), &cedar);
    let (_temp, mut second) = garden.second();
    garden.apply(&removed, &founder);
    garden.name(&maple, true);
    let named = garden.db.fleet().unwrap().unwrap();
    second.store_record(&named).unwrap();
    second
        .apply_moderation(&removed, &founder.public())
        .unwrap();
    assert_eq!(garden.db.standing(&maple.public()), Ok(Standing::Accepted));
    assert_eq!(second.standing(&maple.public()), Ok(Standing::Accepted));
    garden.name(&maple, false);
    second
        .store_record(&garden.db.fleet().unwrap().unwrap())
        .unwrap();
    assert_eq!(garden.db.standing(&maple.public()), Ok(Standing::Refused));
    assert_eq!(second.standing(&maple.public()), Ok(Standing::Refused));
    assert_eq!(garden.db.computers().unwrap(), second.computers().unwrap());
}

#[test]
fn the_founders_removal_holds_against_a_moderator_in_either_order_and_no_undo_lifts_it() {
    let mut garden = Garden::new();
    let (founder, maple) = (garden.founder.clone(), garden.maple.clone());
    let removed = garden.signed(remove(&maple), &founder);
    let (_temp, mut second) = garden.second();
    garden.apply(&removed, &founder);
    garden.name(&maple, true);
    second
        .store_record(&garden.db.fleet().unwrap().unwrap())
        .unwrap();
    second
        .apply_moderation(&removed, &founder.public())
        .unwrap();
    let undo = garden.signed(lift(&removed), &founder);
    garden.apply(&undo, &founder);
    second.apply_moderation(&undo, &founder.public()).unwrap();
    for db in [&garden.db, &second] {
        assert_eq!(db.standing(&maple.public()), Ok(Standing::Refused));
        assert!(
            db.moderation_signers(&founder.public())
                .unwrap()
                .contains(&(public(&maple), false))
        );
    }
    assert_eq!(garden.db.computers().unwrap(), second.computers().unwrap());
}

#[test]
fn recovery_protects_the_new_founder_and_named_moderators_but_not_everyone_else() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    let wren = iroh::SecretKey::generate();
    garden.name(&maple, true);
    let removed = [&cedar, &maple, &wren].map(|subject| garden.signed(remove(subject), &founder));
    let (_temp, mut second) = garden.second();
    for record in &removed {
        garden.apply(record, &founder);
    }
    let recovered = garden.recovered(&cedar);
    garden.db.store_record(&recovered).unwrap();
    second.store_record(&recovered).unwrap();
    assert_eq!(
        second.apply_moderation(&removed[0], &cedar.public()),
        Err("the founder can't be moderated")
    );
    for record in &removed[1..] {
        second.apply_moderation(record, &cedar.public()).unwrap();
    }
    for db in [&garden.db, &second] {
        assert_eq!(db.standing(&cedar.public()), Ok(Standing::Accepted));
        assert_eq!(db.standing(&maple.public()), Ok(Standing::Accepted));
        assert_eq!(db.standing(&wren.public()), Ok(Standing::Refused));
    }
    assert_eq!(garden.db.computers().unwrap(), second.computers().unwrap());
}

#[test]
fn a_removed_moderator_signs_nothing_and_only_the_founder_hands_over_their_records() {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&cedar, true);
    let earlier = garden.signed(mute(&maple), &cedar);
    garden.apply(&earlier, &cedar);
    garden.db.moderate(&founder, remove(&cedar)).unwrap();
    garden.refuses(hide(1), &cedar, &cedar, "not a member");
    garden.refuses(hide(1), &cedar, &maple, NOT_A_MODERATOR);
    assert_eq!(garden.hand(hide(1), &cedar, &founder), Ok(true));
    assert_eq!(garden.mutes(&room()).unwrap(), [(public(&maple), 0)]);
    garden
        .db
        .conn
        .execute("UPDATE local SET own_key = ?1", [public(&cedar)])
        .unwrap();
    assert_eq!(garden.db.moderate(&cedar, hide(2)), Err(NOT_A_MODERATOR));
    assert_eq!(
        garden.db.undo_moderation(&cedar, &mute(&maple).target()),
        Err(NOT_A_MODERATOR)
    );
}

#[test]
fn a_removed_computer_keeps_hides_and_can_join_again_before_forgetting() {
    let mut garden = Garden::new();
    let temp = Temp::new();
    let mut member = temp.open();
    let (code, _) = garden
        .db
        .create_network_code(&garden.founder, None, None, None, 10.0)
        .unwrap();
    let membership::NetworkJoinAnswer::Admitted { view: answer } = network_ask(
        &mut garden.db,
        &garden.founder,
        &code,
        &garden.maple,
        "maple",
    )
    .unwrap() else {
        panic!("an accepted member rejoins");
    };
    member
        .joined_network(&garden.maple.public(), &code, &answer, 10.0)
        .unwrap();
    let hidden = garden.db.moderate(&garden.founder, hide(1)).unwrap();
    member
        .apply_moderation(&hidden, &garden.founder.public())
        .unwrap();
    let (removal, _) = garden
        .db
        .remove(&garden.founder, &public(&garden.maple), 11.0)
        .unwrap();
    assert_eq!(
        member.apply(&garden.maple.public(), "", &removal, 11.0),
        Ok(Applied::LeftFleet)
    );
    assert_eq!(member.fleet().unwrap(), None);
    assert_eq!(member.moderation().unwrap(), vec![hidden.clone()]);
    assert_eq!(member.hidden_numbers(&room(), &[1]), Ok(vec![1]));
    assert_eq!(member.hides(&room(), 1, &"c".repeat(64)), Ok(true));
    let rejoining = iroh::SecretKey::generate();
    let (code, _) = garden
        .db
        .create_network_code(&garden.founder, None, None, None, 12.0)
        .unwrap();
    network_ask(&mut garden.db, &garden.founder, &code, &rejoining, "wren").unwrap();
    garden
        .db
        .admit_accept(&garden.founder, &public(&rejoining), 12.0)
        .unwrap();
    let membership::NetworkJoinAnswer::Admitted { view: answer } =
        network_ask(&mut garden.db, &garden.founder, &code, &rejoining, "wren").unwrap()
    else {
        panic!("an accepted member rejoins");
    };
    member
        .joined_network(&rejoining.public(), &code, &answer, 12.0)
        .unwrap();
    assert_eq!(member.own_network_key(), Ok(Some(public(&rejoining))));
    assert_eq!(member.moderation().unwrap(), vec![hidden]);
    assert_eq!(member.hidden_numbers(&room(), &[1]), Ok(vec![1]));
    member.forget().unwrap();
    assert_eq!(member.hidden_numbers(&room(), &[1]), Ok(vec![]));
    assert_eq!(member.hides(&room(), 1, &"c".repeat(64)), Ok(false));
}

#[test]
fn a_removed_admitter_introduces_nobody() {
    let mut garden = Garden::new();
    let (founder, cedar) = (garden.founder.clone(), garden.cedar.clone());
    let wren = iroh::SecretKey::generate();
    garden
        .db
        .change_role(&founder, &public(&cedar), Role::Admitter, true)
        .unwrap();
    let introduced = garden.introduction(&cedar, &wren, "wren");
    garden.db.moderate(&founder, remove(&cedar)).unwrap();
    assert_eq!(
        garden
            .db
            .apply(&founder.public(), "birch", &introduced, 20.0),
        Err("the inviter is not accepted here")
    );
    assert_eq!(garden.db.standing(&wren.public()), Ok(Standing::Unknown));
}

fn new_computer_may_ask_under_a_removed_ones_name(by_code: bool) {
    let mut garden = Garden::new();
    let (founder, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden
        .db
        .change_role(&founder, &public(&cedar), Role::Admitter, true)
        .unwrap();
    garden.db.moderate(&founder, remove(&maple)).unwrap();
    let wren = iroh::SecretKey::generate();
    if by_code {
        let (code, _) = garden
            .db
            .create_network_code(&founder, None, None, None, 10.0)
            .unwrap();
        assert_eq!(
            network_ask(&mut garden.db, &founder, &code, &wren, "maple"),
            Ok(NetworkJoinAnswer::Waiting)
        );
        garden.db.admit_accept(&founder, &public(&wren), 20.0).unwrap();
    } else {
        let introduced = garden.introduction(&cedar, &wren, "maple");
        assert_eq!(
            garden
                .db
                .apply(&founder.public(), "birch", &introduced, 20.0),
            Ok(Applied::Added { pending: false })
        );
    }
    for (key, state) in [(&wren, State::Accepted), (&maple, State::Removed)] {
        let row = garden.db.computer(&public(key)).unwrap();
        assert_eq!(row.state, state);
        assert_eq!(row.name, Some(wire::short_name(&public(key))));
    }
    let history = garden.db.relay_history().unwrap();
    assert!(history.history.iter().any(|entry| matches!(&entry.record.body, RecordBody::Introduction { newcomer, .. } if newcomer == &public(&maple))));
}

#[test]
fn a_new_computer_may_ask_under_a_removed_ones_name_by_code() {
    new_computer_may_ask_under_a_removed_ones_name(true);
}

#[test]
fn a_new_computer_may_ask_under_a_removed_ones_name_by_introduction() {
    new_computer_may_ask_under_a_removed_ones_name(false);
}

#[test]
fn a_removed_members_own_key_is_not_in_network_members() {
    let mut garden = Garden::new();
    let (founder, maple) = (garden.founder.clone(), garden.maple.clone());
    garden.db.moderate(&founder, remove(&maple)).unwrap();
    garden
        .db
        .conn
        .execute("UPDATE local SET own_key = ?1", [public(&maple)])
        .unwrap();
    assert!(
        !garden
            .db
            .network_members()
            .unwrap()
            .contains(&public(&maple))
    );
}

fn removal_with_unreadable_record(missing: bool) {
    let mut garden = Garden::new();
    let (founder, subject) = (garden.founder.clone(), garden.maple.clone());
    garden.db.moderate(&founder, remove(&subject)).unwrap();
    garden
        .db
        .conn
        .execute_batch(if missing {
            "DELETE FROM fleet"
        } else {
            "UPDATE fleet SET record = '{}'"
        })
        .unwrap();
    assert_eq!(garden.db.standing(&subject.public()), Ok(Standing::Refused));
}

#[test]
fn moderation_removal_stays_effective_without_a_network_record() {
    removal_with_unreadable_record(true);
}

#[test]
fn moderation_removal_stays_effective_with_an_empty_network_record() {
    removal_with_unreadable_record(false);
}

fn mutes_with_damaged_record(empty: bool) {
    let mut garden = Garden::new();
    let (founder, subject) = (garden.founder.clone(), garden.maple.clone());
    garden.db.moderate(&founder, mute(&subject)).unwrap();
    garden
        .db
        .conn
        .execute_batch(if empty {
            "UPDATE fleet SET record = '{}'"
        } else {
            "UPDATE fleet SET record = json_set(record, '$.body.epoch', 12345)"
        })
        .unwrap();
    assert_eq!(
        (
            garden.db.mutes(&room()),
            garden.db.muted(&room(), &public(&subject))
        ),
        (
            Err("fleet.db holds a damaged fleet record"),
            Err("fleet.db holds a damaged fleet record")
        )
    );
}

#[test]
fn moderation_mutes_refuse_an_empty_network_record() {
    mutes_with_damaged_record(true);
}

#[test]
fn moderation_mutes_refuse_a_network_record_that_no_longer_verifies() {
    mutes_with_damaged_record(false);
}

#[test]
fn moderation_mutes_are_empty_without_a_network_record() {
    let mut garden = Garden::new();
    let (founder, subject) = (garden.founder.clone(), garden.maple.clone());
    garden.db.moderate(&founder, mute(&subject)).unwrap();
    garden.db.conn.execute_batch("DELETE FROM fleet").unwrap();
    assert_eq!(garden.db.mutes(&room()), Ok(vec![]));
    assert_eq!(garden.db.muted(&room(), &public(&subject)), Ok(false));
}

#[test]
fn moderation_ignores_a_thousand_removals_protected_by_current_roles() {
    let mut garden = Garden::new();
    let (founder, signer, subject) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.clone(),
    );
    garden.name(&signer, true);
    let mut record = garden.signed(remove(&subject), &signer).body;
    for nonce in 0..1_000 {
        record.nonce = format!("{nonce:032x}");
        assert!(garden.apply(&moderation::sign(record.clone(), &signer), &founder));
    }
    garden.name(&subject, true);
    assert_eq!(
        garden.db.standing(&subject.public()),
        Ok(Standing::Accepted)
    );
    assert_eq!(
        garden.db.computer(&public(&subject)).unwrap().state,
        State::Accepted
    );
}

#[test]
fn moderation_removed_admitter_cannot_accept_a_waiting_computer() {
    let mut garden = Garden::new();
    let (founder, admitter) = (garden.founder.clone(), garden.cedar.clone());
    garden
        .db
        .change_role(&founder, &public(&admitter), Role::Admitter, true)
        .unwrap();
    let newcomer = iroh::SecretKey::generate();
    let (code, _) = garden
        .db
        .create_network_code(&admitter, None, None, None, 10.0)
        .unwrap();
    let consent = membership::consent(
        &newcomer,
        &code.network,
        &public(&admitter),
        "newcomer",
        &[],
    );
    garden
        .db
        .admit_network(
            &admitter,
            &code,
            &newcomer.public(),
            "newcomer",
            &[],
            &consent,
            10.0,
        )
        .unwrap();
    garden.db.moderate(&founder, remove(&admitter)).unwrap();
    assert_eq!(
        garden.db.admit_accept(&admitter, &waiter(&garden.db, "newcomer"), 20.0).err(),
        Some("only the founder or an admitter lets a computer into a network")
    );
}

#[test]
fn moderation_does_not_hold_an_inviters_membership_removal_of_this_computer() {
    let mut garden = Garden::new();
    let (founder, subject) = (garden.founder.clone(), garden.maple.clone());
    let inviter = garden.cedar.clone();
    garden
        .db
        .change_role(&founder, &public(&inviter), Role::Admitter, true)
        .unwrap();
    garden.db.moderate(&founder, remove(&subject)).unwrap();
    garden
        .db
        .conn
        .execute(
            "UPDATE local SET own_key = ?1, invited_by = ?2",
            params![public(&subject), public(&inviter)],
        )
        .unwrap();
    let record = membership::sign(
        RecordBody::Removal {
            fleet: garden.db.fleet().unwrap().unwrap().body.id,
            signer: public(&inviter),
            counter: 200,
            subject: public(&subject),
        },
        &inviter,
    );
    assert_eq!(
        garden.db.apply(&subject.public(), "maple", &record, 20.0),
        Ok(Applied::LeftFleet)
    );
}

#[test]
fn moderation_removed_computers_open_codes_admit_nothing() {
    let mut garden = Garden::new();
    let founder = garden.founder.clone();
    let member_key = garden.maple.clone();
    let (_temp, mut member) = garden.member_store();
    let (code, _) = member.create_network_code(&member_key, None, None, None, 10.0).unwrap();
    let removal = garden.db.moderate(&founder, remove(&member_key)).unwrap();
    member.take_notice(&removal, &founder.public()).unwrap();
    let before = member.codes_read_only(10.0).unwrap();
    let computers = member.computers().unwrap();
    let newcomer = iroh::SecretKey::generate();
    assert_eq!(network_ask(&mut member, &member_key, &code, &newcomer, "newcomer"), Err(NOT_LIVE));
    assert_eq!(member.codes_read_only(10.0).unwrap(), before);
    assert_eq!(member.computers().unwrap(), computers);
    assert!(!member.waiting(&newcomer.public()).unwrap());
}

fn relay_notice(garden: &Garden, subject: &iroh::SecretKey, signer: &iroh::SecretKey) -> crate::relay_out::Notice {
    let record = garden.db.fleet().unwrap().unwrap();
    let list = crate::relay_out::sign(&record.body.id, "https://relay.example", 1,
        vec![public(subject)], record.body.epoch, record.body.version, signer);
    crate::relay_out::Notice { network: record.body.id, epoch: record.body.epoch,
        record: record.body.version, signature: list.body.notices[0].clone() }
}

#[test]
fn relay_notice_keeps_only_the_founders_word_for_this_computer_once() {
    let mut garden = Garden::new();
    let (founder, maple, cedar) = (garden.founder.clone(), garden.maple.clone(), garden.cedar.clone());
    garden.name(&cedar, true);
    let notice = relay_notice(&garden, &maple, &founder);
    let (_temp, mut member) = garden.member_store();
    assert_eq!(member.take_relay_notice(&notice), Ok(true));
    assert!(member.removed_here().unwrap());
    assert_eq!(member.take_relay_notice(&notice), Ok(false));
    assert!(member.moderation().unwrap().is_empty());
    assert_eq!(member.removal_notice(&public(&maple)), Ok(None));
    let writes = member.conn.total_changes();
    assert_eq!(member.take_relay_notice(&notice), Ok(false));
    assert_eq!(member.conn.total_changes(), writes);
    let mut wrong_network = notice.clone();
    wrong_network.network = "b".repeat(64);
    let other_network = fleet::new_network_id().unwrap();
    let other_list = crate::relay_out::sign(
        &other_network, "https://relay.example", 1, vec![public(&maple)],
        notice.epoch, notice.record, &founder,
    );
    let signed_wrong_network = crate::relay_out::Notice {
        network: other_network, epoch: notice.epoch, record: notice.record,
        signature: other_list.body.notices[0].clone(),
    };
    assert_eq!(signed_wrong_network.verify(&public(&maple), &public(&founder)), Ok(()));
    let mut rubbish = notice.clone();
    rubbish.signature = "rubbish".into();
    for bad in [wrong_network, signed_wrong_network, rubbish, relay_notice(&garden, &cedar, &founder),
        relay_notice(&garden, &maple, &cedar),
        relay_notice(&garden, &maple, &iroh::SecretKey::generate())] {
        let (_temp, mut member) = garden.member_store();
        assert!(member.take_relay_notice(&bad).is_err());
        assert!(!member.removed_here().unwrap());
        assert_eq!(member.conn.query_row("SELECT COUNT(*) FROM out_notice", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }
    let own_notice = relay_notice(&garden, &founder, &founder);
    assert!(garden.db.take_relay_notice(&own_notice).is_err());
    let temp = Temp::new();
    let (mut personal, _) = temp.found();
    assert!(personal.take_relay_notice(&notice).is_err());
}

#[test]
fn relay_notice_counts_against_each_record_in_either_order() {
    for notice_first in [true, false] {
        let mut garden = Garden::new();
        let (founder, maple) = (garden.founder.clone(), garden.maple.clone());
        let old = relay_notice(&garden, &maple, &founder);
        let (_temp, mut member) = garden.member_store();
        if notice_first { assert_eq!(member.take_relay_notice(&old), Ok(true)); }
        garden.name(&maple, true);
        member.store_record(&garden.db.fleet().unwrap().unwrap()).unwrap();
        if !notice_first {
            assert_eq!(member.take_relay_notice(&old), Ok(false));
            assert_eq!(member.conn.query_row("SELECT COUNT(*) FROM out_notice", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        }
        assert!(!member.removed_here().unwrap());
        garden.name(&maple, false);
        member.store_record(&garden.db.fleet().unwrap().unwrap()).unwrap();
        if !notice_first { assert_eq!(member.take_relay_notice(&old), Ok(true)); }
        assert!(member.removed_here().unwrap());
        let newer = relay_notice(&garden, &maple, &founder);
        assert_eq!(member.take_relay_notice(&newer), Ok(false));
        let changes = member.conn.total_changes();
        assert_eq!(member.take_relay_notice(&old), Ok(false));
        assert_eq!(member.conn.total_changes(), changes);
        let held: (i64, i64) = member.conn.query_row("SELECT epoch, record FROM out_notice", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(held, (newer.epoch as i64, newer.record as i64));
        let recovered = garden.recovered(&garden.cedar);
        member.store_record(&recovered).unwrap();
        assert!(!member.removed_here().unwrap());
    }
}

#[test]
fn a_notice_at_or_after_naming_still_removes_a_moderator_in_either_order() {
    for notice_first in [true, false] {
        for later in [true, false] {
            let mut garden = Garden::new();
            let (founder, maple) = (garden.founder.clone(), garden.maple.clone());
            let (_temp, mut member) = garden.member_store();
            garden.name(&maple, true);
            let named = garden.db.fleet().unwrap().unwrap();
            if later { garden.name(&garden.cedar.clone(), true); }
            let notice = relay_notice(&garden, &maple, &founder);
            if notice_first { assert_eq!(member.take_relay_notice(&notice), Ok(true)); }
            member.store_record(&named).unwrap();
            if !notice_first { assert_eq!(member.take_relay_notice(&notice), Ok(true)); }
            assert!(member.removed_here().unwrap());
        }
    }
}

#[test]
fn a_recovery_with_the_same_founder_orders_notices_by_epoch_before_version() {
    for notice_first in [true, false] {
        let mut garden = Garden::new();
        let (founder, maple) = (garden.founder.clone(), garden.maple.clone());
        garden.name(&maple, true);
        let (_temp, mut member) = garden.member_store();
        let old = relay_notice(&garden, &maple, &founder);
        if notice_first { assert_eq!(member.take_relay_notice(&old), Ok(true)); }
        let mut recovered = garden.recovered(&founder);
        recovered.body.version = 1;
        let recovery = fs::read_to_string(garden._temp.link().join("network-recovery.key")).unwrap();
        let bytes: [u8; 32] = data_encoding::HEXLOWER.decode(recovery.trim().as_bytes()).unwrap().try_into().unwrap();
        let recovered = fleet::sign(recovered.body, fleet::Signer::Recovery, &iroh::SecretKey::from_bytes(&bytes));
        member.store_record(&recovered).unwrap();
        garden.db.store_record(&recovered).unwrap();
        assert_eq!(member.take_relay_notice(&old), Ok(false));
        assert!(!member.removed_here().unwrap());
        let new = relay_notice(&garden, &maple, &founder);
        assert_eq!(member.take_relay_notice(&new), Ok(true));
        assert!(member.removed_here().unwrap());
        assert_eq!(member.take_relay_notice(&old), Ok(false));
        garden.name(&maple, false);
        member.store_record(&garden.db.fleet().unwrap().unwrap()).unwrap();
        assert!(member.removed_here().unwrap());
    }
}

#[test]
fn version_27_adds_an_empty_notice_table() {
    let garden = Garden::new();
    garden.db.conn.execute_batch("DROP TABLE linked_networks; DROP TABLE IF EXISTS blocked_participants; DROP TABLE IF EXISTS out_notice; PRAGMA user_version = 27;").unwrap();
    let path = garden._temp.path();
    drop(garden.db);
    let db = FleetDb::open(&path).unwrap();
    assert_eq!(stored_version(&path).unwrap(), SCHEMA_VERSION);
    assert_eq!(db.conn.query_row("SELECT COUNT(*) FROM out_notice", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
}

#[test]
fn a_new_founders_notice_replaces_the_old_one_only_after_its_record_arrives() {
    for notice_first in [true, false] {
        let mut garden = Garden::new();
        let (founder, maple, cedar) = (garden.founder.clone(), garden.maple.clone(), garden.cedar.clone());
        let (_temp, mut member) = garden.member_store();
        let old = relay_notice(&garden, &maple, &founder);
        assert_eq!(member.take_relay_notice(&old), Ok(true));
        let recovered = garden.recovered(&cedar);
        garden.db.store_record(&recovered).unwrap();
        let new = relay_notice(&garden, &maple, &cedar);
        if notice_first { assert!(member.take_relay_notice(&new).is_err()); }
        member.store_record(&recovered).unwrap();
        assert!(!member.removed_here().unwrap());
        assert_eq!(member.take_relay_notice(&new), Ok(true));
        assert!(member.removed_here().unwrap());
        assert!(member.take_relay_notice(&old).is_err());
        let held: String = member.conn.query_row("SELECT founder FROM out_notice", [], |r| r.get(0)).unwrap();
        assert_eq!(held, public(&cedar));
    }
}

#[test]
fn refused_or_known_relay_notices_do_not_wait_for_a_writer() {
    let mut garden = Garden::new();
    let (founder, maple) = (garden.founder.clone(), garden.maple.clone());
    let (temp, mut member) = garden.member_store();
    let old = relay_notice(&garden, &maple, &founder);
    assert!(member.take_relay_notice(&old).unwrap());
    garden.name(&maple, true);
    member.store_record(&garden.db.fleet().unwrap().unwrap()).unwrap();
    member.conn.busy_timeout(Duration::ZERO).unwrap();
    let mut other = Connection::open(temp.path()).unwrap();
    let _writer = other.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
    assert_eq!(member.take_relay_notice(&old), Ok(false));
    let mut invalid = old;
    invalid.signature = "f".repeat(128);
    assert!(member.take_relay_notice(&invalid).is_err());
}

#[test]
fn all_hidden_numbers_are_unique_ordered_and_only_standing_in_the_room() {
    let mut garden = Garden::new();
    for act in [hide(12), hide(2), hide_as(2, "d")] {
        garden.db.moderate(&garden.founder, act).unwrap();
    }
    let undone = garden.db.moderate(&garden.founder, hide(3)).unwrap();
    garden.db.moderate(&garden.founder, lift(&undone)).unwrap();
    let mut elsewhere = hide(1);
    if let Act::Hide { room, .. } = &mut elsewhere {
        *room = "f".repeat(64);
    }
    garden.db.moderate(&garden.founder, elsewhere).unwrap();
    assert_eq!(garden.db.all_hidden_numbers(&room()), Ok(vec![2, 12]));
}
