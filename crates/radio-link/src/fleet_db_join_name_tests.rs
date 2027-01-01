use super::*;
use crate::participant::{self, NameBody, NameRecord, Participant, Record};
use membership::NetworkJoinAnswer::{Admitted, Waiting};

fn public(key: &iroh::SecretKey) -> String {
    key.public().to_string()
}

struct Door {
    temp: Temp,
    db: FleetDb,
    founder: iroh::SecretKey,
    code: NetworkCode,
}

impl Door {
    fn new() -> Self {
        let temp = Temp::new();
        let (mut db, founder) = network_store(&temp);
        let code = db
            .create_network_code(&founder, None, None, Some(8), 10.0)
            .unwrap()
            .0;
        Self {
            temp,
            db,
            founder,
            code,
        }
    }

    fn ask(&mut self, key: &iroh::SecretKey) -> membership::NetworkJoinAnswer {
        network_ask(&mut self.db, &self.founder, &self.code, key, "cedar").unwrap()
    }

    fn asking(&mut self) -> iroh::SecretKey {
        let key = iroh::SecretKey::generate();
        assert_eq!(self.ask(&key), Waiting);
        key
    }

    fn signed(&self, key: &iroh::SecretKey, name: &str, version: u64) -> NameRecord {
        let body = NameBody {
            network: self.code.network.clone(),
            key: public(key),
            version,
            name: name.into(),
        };
        participant::sign_name(body, key)
    }

    fn send(&mut self, key: &iroh::SecretKey, name: &str) -> Result<bool, &'static str> {
        let record = self.signed(key, name, 1);
        self.db.keep_join_name(&key.public(), &record)
    }

    fn accept(&mut self, key: &iroh::SecretKey) {
        self.db
            .admit_accept(&self.founder, &public(key), 11.0)
            .unwrap();
    }

    fn waiting(&self, key: &iroh::SecretKey) -> Option<Participant> {
        self.db.waiting_participants().unwrap().remove(&public(key))
    }

    fn member(&self, key: &iroh::SecretKey) -> Option<Participant> {
        let members = self.db.participants().unwrap();
        members.into_iter().find(|one| one.key == public(key))
    }

    fn kept_names(&self) -> i64 {
        self.db
            .conn
            .query_row("SELECT COUNT(*) FROM join_names", [], |row| row.get(0))
            .unwrap()
    }
}

#[test]
fn a_waiting_computer_shows_the_name_it_signed_and_only_to_the_one_it_asked() {
    let mut door = Door::new();
    let lee = door.asking();
    assert_eq!(door.send(&lee, "Lee Park"), Ok(true));
    let shown = door.waiting(&lee).expect("waiting");
    assert_eq!(shown.name.as_deref(), Some("Lee Park"));
    assert_eq!(shown.fingerprint, public(&lee)[..16]);
    assert_eq!(shown.vouched_by, None);
    assert!(!shown.duplicate_name && !shown.same_fingerprint);
    // No member is told of it, or finds it in the network's list, before it is let in.
    assert_eq!(door.member(&lee), None);
    assert_eq!(door.db.participant_page(0).unwrap().records, []);
}

#[test]
fn without_a_name_a_waiting_computer_shows_its_fingerprint_alone() {
    let mut door = Door::new();
    let lee = door.asking();
    let shown = door.waiting(&lee).expect("waiting");
    assert_eq!(shown.name, None);
    assert_eq!(shown.fingerprint, public(&lee)[..16]);
    assert!(!shown.duplicate_name);
    // The founder, a member, does not wait.
    assert_eq!(door.db.waiting_participants().unwrap().len(), 1);
}

#[test]
fn the_first_name_a_computer_sends_is_the_one_that_stays() {
    let mut door = Door::new();
    let lee = door.asking();
    assert_eq!(door.send(&lee, "Lee Park"), Ok(true));
    let later = door.signed(&lee, "Robin Vale", 9);
    assert_eq!(door.db.keep_join_name(&lee.public(), &later), Ok(false));
    let shown = door.waiting(&lee).expect("waiting");
    assert_eq!(shown.name.as_deref(), Some("Lee Park"));
}

#[test]
fn an_ask_that_came_without_a_name_can_still_add_one() {
    let mut door = Door::new();
    let lee = door.asking();
    assert_eq!(door.waiting(&lee).unwrap().name, None);
    assert_eq!(door.ask(&lee), Waiting);
    assert_eq!(door.send(&lee, "Lee Park"), Ok(true));
    let shown = door.waiting(&lee).unwrap();
    assert_eq!(shown.name.as_deref(), Some("Lee Park"));
}

#[test]
fn a_waiting_computer_a_moderator_put_out_is_not_shown_or_compared() {
    let mut door = Door::new();
    let (out, lee) = (door.asking(), door.asking());
    door.send(&out, "Lee Park").unwrap();
    door.send(&lee, "Lee Park").unwrap();
    assert!(door.waiting(&lee).unwrap().duplicate_name);
    let (founder, record) = (public(&door.founder), door.db.fleet().unwrap().unwrap());
    door.db
        .conn
        .execute(
            "INSERT INTO out_notice VALUES (1, ?1, ?2, ?3, ?4)",
            params![
                public(&out),
                founder,
                record.body.epoch as i64,
                record.body.version as i64
            ],
        )
        .unwrap();
    assert_eq!(
        door.db.computer(&public(&out)).unwrap().state,
        State::Removed
    );
    assert_eq!(door.waiting(&out), None);
    assert!(!door.waiting(&lee).unwrap().duplicate_name);
}

#[test]
fn a_name_that_reads_as_a_members_or_another_waiting_computers_is_flagged() {
    let mut door = Door::new();
    let founder = door.founder.clone();
    door.db
        .set_participant_name(&founder, "Robin Vale", 10.0)
        .unwrap();
    let (first, second, third) = (door.asking(), door.asking(), door.asking());
    door.send(&first, "robin-vale").unwrap();
    door.send(&second, "Lee Park").unwrap();
    assert!(door.waiting(&first).unwrap().duplicate_name);
    assert!(!door.waiting(&second).unwrap().duplicate_name);
    door.send(&third, "LEE PARK").unwrap();
    assert!(door.waiting(&second).unwrap().duplicate_name);
    assert!(door.waiting(&third).unwrap().duplicate_name);
    // One that only waits puts no flag on a member.
    assert!(!door.member(&founder).unwrap().duplicate_name);
}

#[test]
fn a_name_not_signed_by_the_asker_for_this_network_is_left_out() {
    let mut door = Door::new();
    let (lee, other) = (door.asking(), iroh::SecretKey::generate());
    let good = door.signed(&lee, "Lee Park", 1);
    let mut forged = good.clone();
    forged.body.name = "Robin Vale".into();
    let mut elsewhere = good.body.clone();
    elsewhere.network = "b".repeat(64);
    let untidy = NameBody {
        name: "Lee\u{202e}Park".into(),
        ..good.body.clone()
    };
    for record in [
        forged,
        participant::sign_name(elsewhere, &lee),
        participant::sign_name(untidy, &lee),
        door.signed(&other, "Lee Park", 1),
    ] {
        assert_eq!(
            door.db.keep_join_name(&lee.public(), &record),
            Ok(false),
            "{record:?}"
        );
        assert_eq!(door.waiting(&lee).unwrap().name, None);
    }
    assert_eq!(door.db.keep_join_name(&lee.public(), &good), Ok(true));
}

#[test]
fn only_a_computer_that_waits_here_has_a_name_kept() {
    let mut door = Door::new();
    let stranger = iroh::SecretKey::generate();
    assert_eq!(door.send(&stranger, "Lee Park"), Ok(false));
    let lee = door.asking();
    door.accept(&lee);
    assert_eq!(door.send(&lee, "Lee Park"), Ok(false));
    assert_eq!(door.member(&lee).unwrap().name, None);
    assert_eq!(door.kept_names(), 0);
}

#[test]
fn letting_a_computer_in_keeps_the_name_it_asked_with_and_passes_it_on() {
    let mut door = Door::new();
    let lee = door.asking();
    door.send(&lee, "Lee Park").unwrap();
    door.accept(&lee);
    assert_eq!(door.waiting(&lee), None);
    let member = door.member(&lee).unwrap();
    assert_eq!(member.name.as_deref(), Some("Lee Park"));
    assert_eq!(member.vouched_by, None);
    let record = Record::Name(door.signed(&lee, "Lee Park", 1));
    assert_eq!(
        door.db.participant_page(0).unwrap().records,
        std::slice::from_ref(&record)
    );
    assert_eq!(
        door.db
            .participant_name(&public(&lee))
            .unwrap()
            .map(Record::Name),
        Some(record)
    );
    assert_eq!(door.kept_names(), 0);
}

#[test]
fn a_joiner_takes_the_name_it_signed_when_it_is_let_in() {
    let mut door = Door::new();
    let lee = door.asking();
    door.accept(&lee);
    let Admitted { view } = door.ask(&lee) else {
        panic!("not let in")
    };
    let temp = Temp::new();
    let mut own = temp.open();
    let name = participant::own_name(&lee, &door.code.network, " Lee  Park ", 10.0).unwrap();
    assert_eq!(name.body.name, "Lee Park");
    assert_eq!(name.body.version, 10_000);
    own.joined_network(&lee.public(), &door.code, &view, 11.0)
        .unwrap();
    assert_eq!(
        own.apply_participant(&Record::Name(name.clone()), &lee.public()),
        Ok(true)
    );
    // Its link hands this on to a member that lacks it, so an older admitter costs no name.
    assert_eq!(own.own_participant_records().unwrap(), [Record::Name(name)]);
    assert_eq!(
        participant::own_name(&lee, &door.code.network, "\u{202e}", 10.0),
        Err(participant::NOT_A_NAME)
    );
}

#[test]
fn a_waiting_computers_name_goes_with_its_ask() {
    let mut door = Door::new();
    let founder = door.founder.clone();
    let (removed, kept) = (door.asking(), door.asking());
    door.send(&removed, "Lee Park").unwrap();
    door.send(&kept, "Robin Vale").unwrap();
    assert_eq!(door.kept_names(), 2);
    door.db.remove(&founder, &public(&removed), 12.0).unwrap();
    assert_eq!(door.kept_names(), 1);
    door.db.forget().unwrap();
    assert_eq!(door.kept_names(), 0);
}

#[test]
fn an_older_store_gains_the_waiting_names() {
    let temp = Temp::new();
    let (db, _) = network_store(&temp);
    db.conn
        .execute_batch("DROP TABLE join_names; PRAGMA user_version = 36;")
        .unwrap();
    drop(db);
    let db = temp.open();
    assert!(db.waiting_participants().unwrap().is_empty());
    assert_eq!(stored_version(&temp.path()).unwrap(), SCHEMA_VERSION);
}

fn state(door: &Door, key: &iroh::SecretKey) -> State {
    door.db.computer(&public(key)).unwrap().state
}

fn refuse(door: &mut Door, key: &iroh::SecretKey) {
    let refused = door.db.refuse_join(&public(key)).unwrap();
    assert_eq!((refused.key, refused.state), (public(key), State::Blocked));
}

fn asks_again(door: &mut Door, key: &iroh::SecretKey) -> Result<membership::NetworkJoinAnswer, &'static str> {
    network_ask(&mut door.db, &door.founder, &door.code, key, "cedar")
}

#[test]
fn a_refused_computer_is_told_no_and_stays_refused() {
    let mut door = Door::new();
    let (lee, other) = (door.asking(), door.asking());
    refuse(&mut door, &lee);
    assert_eq!(state(&door, &lee), State::Blocked);
    assert_eq!(door.db.standing(&lee.public()), Ok(Standing::Refused));
    assert_eq!(door.db.waiting(&lee.public()), Ok(false));
    assert_eq!(asks_again(&mut door, &lee), Err("not let in"));
    // Another code brings it no further, and a second refusal changes nothing.
    door.code = door.db.create_network_code(&door.founder, None, None, None, 10.0).unwrap().0;
    assert_eq!(asks_again(&mut door, &lee), Err("not let in"));
    refuse(&mut door, &lee);
    assert_eq!(state(&door, &other), State::Pending);
    assert_eq!(door.ask(&other), Waiting);
    // It is no member, and no record says a word of it to the others.
    assert_eq!(door.member(&lee), None);
    assert_eq!(door.db.knows(&public(&lee)), Ok(false));
}

/// The page tells whose an ask is by this: with a new code for one, somebody who asked before shows
/// up no second time and leaves the code to be used, and only a new key is one more.
#[test]
fn a_new_code_adds_an_ask_only_for_a_key_that_never_asked_here() {
    let mut door = Door::new();
    let lee = door.asking();
    door.code = door.db.create_network_code(&door.founder, None, None, None, 10.0).unwrap().0;
    assert_eq!(asks_again(&mut door, &lee), Ok(Waiting));
    assert_eq!(door.db.waiting_participants().unwrap().len(), 1);
    let new = door.asking();
    assert!(door.waiting(&new).is_some());
    assert_eq!(door.db.waiting_participants().unwrap().len(), 2);
    let late = iroh::SecretKey::generate();
    assert!(asks_again(&mut door, &late).is_err());
}

#[test]
fn only_a_computer_that_waits_is_refused() {
    let mut door = Door::new();
    let not_waiting = Err("that computer is not waiting to join here");
    let (member, founder) = (door.asking(), public(&door.founder));
    door.accept(&member);
    assert_eq!(door.db.refuse_join(&public(&member)), not_waiting);
    assert_eq!(state(&door, &member), State::Accepted);
    assert!(door.db.refuse_join(&founder).is_err());
    let stranger = public(&iroh::SecretKey::generate());
    assert_eq!(door.db.refuse_join(&stranger), Err("no such computer"));
    // One the network's removal took out waits no more, nor does one a moderator put out.
    let out = door.asking();
    door.db.remove(&door.founder, &public(&out), 12.0).unwrap();
    let removed = door.db.refuse_join(&public(&out));
    assert_eq!(removed, Err("the computer was removed"));
    let moderated = door.asking();
    let act = crate::moderation::Act::Remove {
        subject: public(&moderated),
    };
    door.db.moderate(&door.founder, act).unwrap();
    assert_eq!(door.db.refuse_join(&public(&moderated)), not_waiting);
    // A computer that never asked, though it stands here as pending.
    let silent = door.asking();
    door.db.conn.execute("DELETE FROM join_requests", []).unwrap();
    assert_eq!(door.db.refuse_join(&public(&silent)), not_waiting);
    assert_eq!(state(&door, &silent), State::Pending);
}

/// After a recovery the record can name a founder this computer has not let in yet. Refusing that key
/// would make this computer drop the founder's removals, which the others keep.
#[test]
fn the_founder_of_the_newest_record_is_not_refused() {
    let mut door = Door::new();
    let next = door.asking();
    let mut record = door.db.fleet().unwrap().unwrap();
    record.body.epoch += 1;
    record.body.founder = public(&next);
    let recovery = std::fs::read_to_string(door.temp.link().join("network-recovery.key")).unwrap();
    let recovery = recovery.trim().parse::<iroh::SecretKey>().unwrap();
    let record = fleet::sign(record.body, fleet::Signer::Recovery, &recovery);
    door.db.store_record(&record).unwrap();
    let refused = door.db.refuse_join(&public(&next));
    assert_eq!(refused, Err("the founder can't be refused"));
    assert_eq!(state(&door, &next), State::Pending);
}

#[test]
fn a_personal_network_refuses_nobody_this_way() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let key = public(&iroh::SecretKey::generate());
    assert_eq!(db.refuse_join(&key), Err("not a network store"));
}

#[test]
fn a_refused_computer_can_still_be_let_in_under_the_name_it_asked_with() {
    let mut door = Door::new();
    let lee = door.asking();
    door.send(&lee, "Lee Park").unwrap();
    refuse(&mut door, &lee);
    door.accept(&lee);
    assert_eq!(state(&door, &lee), State::Accepted);
    assert_eq!(door.member(&lee).unwrap().name.as_deref(), Some("Lee Park"));
    assert!(matches!(door.ask(&lee), Admitted { .. }));
    // A computer blocked without having asked is still not let in.
    let silent = door.asking();
    refuse(&mut door, &silent);
    let key = public(&silent);
    door.db.conn.execute("DELETE FROM join_requests WHERE key = ?1", [&key]).unwrap();
    let let_in = door.db.admit_accept(&door.founder, &key, 11.0);
    assert_eq!(let_in.unwrap_err(), "that computer is not waiting to join here");
}

#[test]
fn a_refused_computer_takes_no_place_among_those_that_may_wait() {
    let mut door = Door::new();
    let uses = Some(WAITING_MAX as u32 + 2);
    door.code = door.db.create_network_code(&door.founder, None, None, uses, 10.0).unwrap().0;
    let first = door.asking();
    for _ in 1..WAITING_MAX {
        door.asking();
    }
    let next = iroh::SecretKey::generate();
    let ask = |door: &mut Door| {
        network_ask(&mut door.db, &door.founder, &door.code, &next, "cedar")
    };
    assert_eq!(ask(&mut door), Err("too many computers waiting to join"));
    refuse(&mut door, &first);
    assert_eq!(ask(&mut door), Ok(Waiting));
}

/// The members' lists would differ otherwise: this computer alone would not take the new member.
#[test]
fn another_admitter_can_let_in_a_computer_refused_here() {
    let mut door = Door::new();
    let (admitter, founder) = (iroh::SecretKey::generate(), door.founder.clone());
    door.db.add_admitter(&founder, &public(&admitter)).unwrap();
    insert_computer(&door.db, &public(&admitter), &[]);
    let lee = door.asking();
    door.send(&lee, "Lee Park").unwrap();
    refuse(&mut door, &lee);
    let record = door.db.fleet().unwrap().unwrap();
    let introduction = network_introduction(&record, &admitter, &lee, 1, vec![]);
    let applied = door.db.apply(&founder.public(), "birch", &introduction, 10.0);
    assert_eq!(applied, Ok(Applied::Added { pending: false }));
    assert_eq!(state(&door, &lee), State::Accepted);
    assert_eq!(door.member(&lee).unwrap().name.as_deref(), Some("Lee Park"));
}

#[test]
fn a_refused_computer_shows_its_name_and_flags_nobody_that_waits() {
    let mut door = Door::new();
    let (first, second) = (door.asking(), door.asking());
    door.send(&first, "Lee Park").unwrap();
    door.send(&second, "lee park").unwrap();
    assert!(door.waiting(&second).unwrap().duplicate_name);
    refuse(&mut door, &first);
    // Whoever refused an impostor sees the real one unmarked.
    assert!(!door.waiting(&second).unwrap().duplicate_name);
    let refused = door.waiting(&first).expect("still shown");
    assert_eq!(refused.name.as_deref(), Some("Lee Park"));
    assert_eq!(refused.fingerprint, public(&first)[..16]);
    assert!(refused.duplicate_name, "another one waits under it");
}

#[test]
fn the_founder_and_an_admitter_may_let_computers_in_and_a_member_may_not() {
    let mut door = Door::new();
    assert_eq!(door.db.admits(), Ok(true));
    let (founder, lee) = (door.founder.clone(), door.asking());
    door.accept(&lee);
    let Admitted { view } = door.ask(&lee) else {
        panic!("not let in")
    };
    let temp = Temp::new();
    let mut member = temp.open();
    assert!(member.admits().is_err(), "in no network yet");
    member.joined_network(&lee.public(), &door.code, &view, 11.0).unwrap();
    assert_eq!(member.admits(), Ok(false));
    door.db.add_admitter(&founder, &public(&lee)).unwrap();
    member.store_record(&door.db.fleet().unwrap().unwrap()).unwrap();
    assert_eq!(member.admits(), Ok(true));
    door.db.remove_admitter(&founder, &public(&lee)).unwrap();
    member.store_record(&door.db.fleet().unwrap().unwrap()).unwrap();
    assert_eq!(member.admits(), Ok(false));
}
