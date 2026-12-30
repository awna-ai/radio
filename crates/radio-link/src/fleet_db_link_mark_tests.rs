use super::*;

const LIBRARY: &str = "abababababababababababababababababababababababababababababababab";
const ORCHARD: &str = "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd";
const OWN: &str = "this computer has that network in its own list, and its mark there counts";

fn entry(n: usize) -> String {
    format!("{n:064x}")
}

fn index(temp: &Temp) -> FleetDb {
    FleetDb::open(&temp.path()).unwrap()
}

#[test]
fn a_mark_is_of_one_network_under_one_founder() {
    let temp = Temp::new();
    let mut db = index(&temp);
    assert_eq!(db.link_mark(LIBRARY, &entry(1)), Ok(None));
    db.set_link_mark(LIBRARY, &entry(1), Scope::Internal).unwrap();
    db.set_link_mark(ORCHARD, &entry(2), Scope::External).unwrap();
    drop(db);
    let mut db = index(&temp);
    assert_eq!(db.link_mark(LIBRARY, &entry(1)), Ok(Some(Scope::Internal)));
    assert_eq!(db.check_link_mark(ORCHARD, &entry(2), Scope::Internal), Ok(Some((entry(2), Scope::External))));
    // Whichever founder it was made for, it says what this computer takes the network for.
    assert_eq!(db.link_mark_of(LIBRARY), Ok(Some(Scope::Internal)));
    assert_eq!(db.link_mark_of(ORCHARD), Ok(Some(Scope::External)));
    // A new founder's entry, and one entry under the other's id.
    assert_eq!(db.link_mark(LIBRARY, &entry(3)), Ok(None));
    assert_eq!(db.link_mark(LIBRARY, &entry(2)), Ok(None));
    db.set_link_mark(LIBRARY, &entry(1), Scope::External).unwrap();
    assert_eq!(db.link_mark(LIBRARY, &entry(1)), Ok(Some(Scope::External)));
}

#[test]
fn a_mark_is_internal_or_external_of_a_real_id_and_entry() {
    let temp = Temp::new();
    let mut db = index(&temp);
    assert_eq!(
        db.set_link_mark(LIBRARY, &entry(1), Scope::Personal),
        Err("a network's scope is internal or external")
    );
    for (id, entry) in [("library", entry(1)), (LIBRARY, "ab".into()), (LIBRARY, "A".repeat(64))] {
        assert!(db.set_link_mark(id, &entry, Scope::Internal).is_err());
    }
    assert_eq!(db.link_mark(LIBRARY, &entry(1)), Ok(None));
}

/// One this computer is in goes by its own mark, and joining it ends the other: should it leave, the
/// person is asked again.
#[test]
fn a_network_this_computer_is_in_has_only_its_own_mark() {
    let temp = Temp::new();
    let mut db = index(&temp);
    db.set_link_mark(LIBRARY, &entry(1), Scope::Internal).unwrap();
    db.set_link_mark(ORCHARD, &entry(2), Scope::Internal).unwrap();
    db.add_network(LIBRARY, "library", Scope::External).unwrap();
    assert_eq!(db.link_mark(LIBRARY, &entry(1)), Ok(None));
    assert_eq!(db.link_mark_of(LIBRARY), Ok(None));
    assert_eq!(db.check_link_mark(LIBRARY, &entry(1), Scope::Internal), Err(OWN));
    assert_eq!(db.set_link_mark(LIBRARY, &entry(1), Scope::Internal), Err(OWN));
    db.leave_network(LIBRARY).unwrap();
    assert_eq!(db.link_mark(LIBRARY, &entry(1)), Ok(None));
    assert_eq!(db.link_mark(ORCHARD, &entry(2)), Ok(Some(Scope::Internal)));
    db.set_link_mark(LIBRARY, &entry(1), Scope::External).unwrap();
    assert_eq!(db.link_mark(LIBRARY, &entry(1)), Ok(Some(Scope::External)));
}

/// A personal network's rooms stay here under its id, which anyone can sign a record under.
#[test]
fn no_personal_network_of_this_computer_is_marked_so() {
    let temp = Temp::new();
    let mut db = index(&temp);
    db.set_link_mark(LIBRARY, &entry(1), Scope::Internal).unwrap();
    db.set_link_mark(ORCHARD, &entry(2), Scope::Internal).unwrap();
    db.add_later_personal(LIBRARY, "home", 7500).unwrap();
    let left = LeftPersonal {
        id: ORCHARD.into(),
        epoch: 0,
        founder: entry(7),
        recovery: entry(8),
    };
    db.hold_to_left(&left).unwrap();
    for (id, entry, refused) in [(LIBRARY, entry(1), OWN), (ORCHARD, entry(2), WAS_PERSONAL)] {
        assert_eq!(db.link_mark(id, &entry), Ok(None));
        assert_eq!(db.check_link_mark(id, &entry, Scope::Internal), Err(refused));
        assert_eq!(db.set_link_mark(id, &entry, Scope::Internal), Err(refused));
    }
    // Joining ended the mark: it is not back once the person deletes what is left of that network.
    db.conn.execute("DELETE FROM later_personal", []).unwrap();
    db.drop_left(LIBRARY, || Ok(())).unwrap();
    assert_eq!(db.link_mark(LIBRARY, &entry(1)), Ok(None));
}

#[test]
fn joining_as_the_first_personal_network_ends_the_mark_too() {
    let temp = Temp::new();
    let mut db = index(&temp);
    let (code, answer) = answer(&iroh::SecretKey::generate());
    db.set_link_mark(&code.fleet, &entry(1), Scope::Internal).unwrap();
    db.set_link_mark(LIBRARY, &entry(2), Scope::Internal).unwrap();
    let node = iroh::SecretKey::generate().public();
    db.joined(&node, &code, &answer, 10.0).unwrap();
    let marks: Vec<String> = db
        .conn
        .prepare("SELECT network FROM link_marks")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(marks, [LIBRARY]);
}

/// As internal beside one link and external beside another, it would join the two kinds.
#[test]
fn a_network_has_one_mark_and_the_newest_ends_the_other() {
    let temp = Temp::new();
    let mut db = index(&temp);
    db.set_link_mark(LIBRARY, &entry(1), Scope::Internal).unwrap();
    let goes = db.check_link_mark(LIBRARY, &entry(3), Scope::External);
    assert_eq!(goes, Ok(Some((entry(1), Scope::Internal))));
    db.set_link_mark(LIBRARY, &entry(3), Scope::External).unwrap();
    assert_eq!(db.link_mark(LIBRARY, &entry(3)), Ok(Some(Scope::External)));
    assert_eq!(db.link_mark(LIBRARY, &entry(1)), Ok(None));
}

#[test]
fn past_the_cap_the_oldest_mark_goes() {
    let temp = Temp::new();
    let mut db = index(&temp);
    for n in 0..LINK_MARKS_MAX {
        db.set_link_mark(&entry(n), ORCHARD, Scope::Internal).unwrap();
    }
    // Made anew, the first is the newest.
    db.set_link_mark(&entry(0), ORCHARD, Scope::Internal).unwrap();
    assert_eq!(db.link_mark(&entry(1), ORCHARD), Ok(Some(Scope::Internal)));
    db.set_link_mark(&entry(LINK_MARKS_MAX), ORCHARD, Scope::Internal).unwrap();
    assert_eq!(db.link_mark(&entry(1), ORCHARD), Ok(None));
    for n in [0, 2, LINK_MARKS_MAX] {
        assert_eq!(db.link_mark(&entry(n), ORCHARD), Ok(Some(Scope::Internal)));
    }
}

#[test]
fn version_37_adds_an_empty_table_of_marks() {
    let temp = Temp::new();
    let db = index(&temp);
    db.conn
        .execute_batch("DROP TABLE link_marks; PRAGMA user_version = 37;")
        .unwrap();
    drop(db);
    let mut db = index(&temp);
    assert_eq!(stored_version(&temp.path()).unwrap(), SCHEMA_VERSION);
    assert_eq!(db.link_mark(LIBRARY, &entry(1)), Ok(None));
    db.set_link_mark(LIBRARY, &entry(1), Scope::Internal).unwrap();
}
