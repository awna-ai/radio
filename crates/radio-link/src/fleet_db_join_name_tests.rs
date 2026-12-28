use super::*;
use crate::participant::{self, NameBody, NameRecord, Participant, Record};
use membership::NetworkJoinAnswer::{Admitted, Waiting};

fn public(key: &iroh::SecretKey) -> String {
    key.public().to_string()
}

struct Door {
    _temp: Temp,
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
            _temp: temp,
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
