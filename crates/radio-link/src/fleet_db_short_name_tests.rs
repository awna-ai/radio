use super::*;
use crate::wire::short_name;
use membership::NetworkJoinAnswer::{Admitted, Waiting};

fn public(key: &iroh::SecretKey) -> String {
    key.public().to_string()
}

fn code(db: &mut FleetDb, founder: &iroh::SecretKey) -> NetworkCode {
    db.create_network_code(founder, None, None, Some(8), 10.0)
        .unwrap()
        .0
}

fn admitted(
    db: &mut FleetDb,
    founder: &iroh::SecretKey,
    code: &NetworkCode,
    key: &iroh::SecretKey,
    name: &str,
) -> JoinAnswer {
    match network_ask(db, founder, code, key, name) {
        Ok(Admitted { view }) => view,
        other => panic!("{other:?}"),
    }
}

/// Another member that may let computers in.
fn admitter(db: &mut FleetDb, founder: &iroh::SecretKey) -> iroh::SecretKey {
    let key = iroh::SecretKey::generate();
    db.add_admitter(founder, &public(&key)).unwrap();
    insert_computer(db, &public(&key), &[]);
    key
}

fn stored(db: &FleetDb, sql: &str, key: &str) -> Option<String> {
    db.conn.query_row(sql, [key], |row| row.get(0)).unwrap()
}

#[test]
fn a_short_name_is_the_most_of_the_key_a_name_can_hold() {
    let key = public(&iroh::SecretKey::generate());
    let name = short_name(&key);
    assert_eq!(name, format!("m-{}", &key[..30]));
    assert_eq!(name.len(), 32);
    assert!(wire::member_name(&name));
}

#[test]
fn a_network_store_names_a_computer_by_its_key_and_not_by_the_name_it_sent() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let cedar = iroh::SecretKey::generate();
    let code = code(&mut db, &founder);
    network_ask(&mut db, &founder, &code, &cedar, "cedar").unwrap();
    let name = short_name(&public(&cedar));
    let row = db.computer(&public(&cedar)).unwrap();
    assert_eq!(row.name.as_deref(), Some(name.as_str()));
    assert_eq!(db.computer("cedar").err(), Some("no such computer"));

    // The name it asked under is what its own signature covers, so the introduction carries it.
    let (row, record) = db.admit_accept(&founder, &name, 10.0).unwrap();
    assert_eq!(row.name.as_deref(), Some(name.as_str()));
    assert_eq!(record.verify(), Ok(()));
    let RecordBody::Introduction { name: signed, .. } = &record.body else {
        panic!("not an introduction")
    };
    assert_eq!(signed, "cedar");
}

#[test]
fn a_join_answer_names_every_computer_by_its_key() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let (cedar, maple) = (iroh::SecretKey::generate(), iroh::SecretKey::generate());
    let code = code(&mut db, &founder);
    for (key, name) in [(&cedar, "cedar"), (&maple, "maple")] {
        network_ask(&mut db, &founder, &code, key, name).unwrap();
        db.admit_accept(&founder, &public(key), 10.0).unwrap();
    }
    let view = admitted(&mut db, &founder, &code, &cedar, "cedar");
    let named: Vec<_> = view.computers.iter().map(|c| (&c.key, &c.name)).collect();
    let (own, other) = (public(&founder), public(&maple));
    assert_eq!(
        named,
        [(&own, &short_name(&own)), (&other, &short_name(&other))]
    );
}

#[test]
fn computers_may_ask_under_any_one_name() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let code = code(&mut db, &founder);
    let reserved = format!("removed-{}", &public(&founder)[..24]);
    // "birch" is what the founder's own computer is called; nobody is told it is taken.
    for name in ["birch", "cedar", "cedar", reserved.as_str()] {
        let key = iroh::SecretKey::generate();
        assert_eq!(
            network_ask(&mut db, &founder, &code, &key, name),
            Ok(Waiting),
            "{name}"
        );
        db.admit_accept(&founder, &public(&key), 10.0).unwrap();
        admitted(&mut db, &founder, &code, &key, name);
    }
    assert_eq!(db.computers().unwrap().len(), 4);
}

#[test]
fn a_computer_that_waits_may_ask_again_under_another_name() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let cedar = iroh::SecretKey::generate();
    let code = code(&mut db, &founder);
    let new = short_name(&public(&cedar));
    network_ask(&mut db, &founder, &code, &cedar, "cedar").unwrap();
    assert_eq!(
        network_ask(&mut db, &founder, &code, &cedar, &new),
        Ok(Waiting)
    );
    assert_eq!(count(&db, "join_requests"), 1);
    let (_, record) = db.admit_accept(&founder, &new, 10.0).unwrap();
    assert_eq!(record.verify(), Ok(()));
    let RecordBody::Introduction { name: signed, .. } = &record.body else {
        panic!("not an introduction")
    };
    assert_eq!(signed, &new, "the newest ask is the one let in");
    for name in ["cedar", new.as_str()] {
        admitted(&mut db, &founder, &code, &cedar, name);
    }
}

#[test]
fn an_introduction_names_its_newcomer_by_its_key_here() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let admitter = admitter(&mut db, &founder);
    let network = db.fleet().unwrap().unwrap();
    // Two introductions, both for a "cedar", and this computer is called that as well.
    for counter in 1..3 {
        let newcomer = iroh::SecretKey::generate();
        let record = network_introduction(&network, &admitter, &newcomer, counter, vec![]);
        assert_eq!(
            db.apply(&founder.public(), "cedar", &record, 20.0),
            Ok(Applied::Added { pending: false })
        );
        assert_eq!(
            db.computer(&public(&newcomer)).unwrap().name,
            Some(short_name(&public(&newcomer)))
        );
    }
}

#[test]
fn an_introduction_takes_in_a_computer_that_waits_here_under_another_name() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let newcomer = iroh::SecretKey::generate();
    let code = code(&mut db, &founder);
    network_ask(&mut db, &founder, &code, &newcomer, "maple").unwrap();
    let admitter = admitter(&mut db, &founder);
    let network = db.fleet().unwrap().unwrap();
    let record = network_introduction(&network, &admitter, &newcomer, 1, vec![]);
    assert_eq!(
        db.apply(&founder.public(), "birch", &record, 20.0),
        Ok(Applied::Added { pending: false })
    );
    let row = db.computer(&public(&newcomer)).unwrap();
    assert_eq!(row.state, State::Accepted);
    assert_eq!(row.name, Some(short_name(&public(&newcomer))));
}

/// An older Radio's join answer: its computers go by what they call themselves.
#[test]
fn an_older_radios_answer_joins_and_its_names_are_not_kept() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let (cedar, maple) = (iroh::SecretKey::generate(), iroh::SecretKey::generate());
    let code = code(&mut db, &founder);
    for key in [&cedar, &maple] {
        network_ask(&mut db, &founder, &code, key, "asked").unwrap();
        db.admit_accept(&founder, &public(key), 10.0).unwrap();
    }
    let mut view = admitted(&mut db, &founder, &code, &cedar, "asked");
    for (known, name) in view.computers.iter_mut().zip(["birch", "maple"]) {
        known.name = name.into();
    }
    view.records = vec![computer_record(&db, &maple, "maple", 1)];
    let fresh = Temp::new();
    let mut joined = fresh.open();
    joined
        .joined_network(&cedar.public(), &code, &view, 10.0)
        .unwrap();
    for key in [&founder, &maple] {
        assert_eq!(
            joined.computer(&public(key)).unwrap().name,
            Some(short_name(&public(key)))
        );
    }

    // Nor is a record that says such a name, in the answer or after it, until it is updated.
    assert_eq!(count(&joined, "computer_records"), 0);
    let newer = computer_record(&db, &maple, "maple", 2);
    assert_eq!(
        joined.apply_computer(&cedar.public(), &newer),
        Err("the record's name is not the computer's")
    );
    let updated = computer_record(&db, &maple, &short_name(&public(&maple)), 3);
    joined.apply_computer(&cedar.public(), &updated).unwrap();
    assert_eq!(
        joined.served_record(&cedar.public(), &maple.public()),
        Ok(Some(updated))
    );
}

#[test]
fn a_computers_own_record_in_a_network_says_its_key_name() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let own = founder.public();
    let new = db
        .resign(&founder, "birch", &[], "garden", None, None, 10.0)
        .unwrap();
    assert_eq!(new.body.name, short_name(&public(&founder)));
    assert_eq!(db.served_record(&own, &own), Ok(Some(new)));
}

#[test]
fn a_removed_computer_leaves_no_name_it_sent() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let cedar = iroh::SecretKey::generate();
    let code = code(&mut db, &founder);
    network_ask(&mut db, &founder, &code, &cedar, "cedar").unwrap();
    db.admit_accept(&founder, &public(&cedar), 10.0).unwrap();
    db.remove(&founder, &public(&cedar), 20.0).unwrap();
    assert_eq!(
        stored(
            &db,
            "SELECT name FROM tombstones WHERE key = ?1",
            &public(&cedar)
        ),
        Some(short_name(&public(&cedar)))
    );
    assert_eq!(count(&db, "join_requests"), 0);
}

const NAMES: &str = "SELECT name FROM computers WHERE key = ?1";
const GONE: &str = "SELECT name FROM tombstones WHERE key = ?1";

#[test]
fn migrates_schema_thirty_five_naming_a_networks_computers_by_key() {
    let temp = Temp::new();
    let (db, founder) = network_store(&temp);
    let keys: Vec<_> = (0..4)
        .map(|_| public(&iroh::SecretKey::generate()))
        .collect();
    // The second goes by the very name the first is about to be given.
    let squatted = short_name(&keys[0]);
    for (key, name) in keys.iter().zip(["cedar", squatted.as_str()]) {
        db.conn
            .execute(
                "INSERT INTO computers (key, name, state, trusted, addrs, added)
                 VALUES (?1, ?2, 'accepted', 0, '[]', 0)",
                [key.as_str(), name],
            )
            .unwrap();
    }
    for (key, name) in keys[2..].iter().zip([Some("maple"), None]) {
        db.conn
            .execute(
                "INSERT INTO tombstones VALUES (?1, ?2, ?1, 0)",
                params![key, name],
            )
            .unwrap();
    }
    let kept = iroh::SecretKey::generate();
    let kept_record = computer_record(&db, &kept, &short_name(&public(&kept)), 1);
    store_computer_record(&db.conn, &kept_record).unwrap();
    for (key, name) in [(&founder, "birch"), (&iroh::SecretKey::generate(), "cedar")] {
        store_computer_record(&db.conn, &computer_record(&db, key, name, 1)).unwrap();
    }
    db.conn.pragma_update(None, "user_version", 35).unwrap();
    drop(db);
    let db = temp.open();
    assert_eq!(stored_version(&temp.path()).unwrap(), SCHEMA_VERSION);
    assert_eq!(count(&db, "computer_records"), 1);
    assert_eq!(db.computer_record(&kept.public()), Ok(Some(kept_record)));
    for key in &keys[..2] {
        assert_eq!(stored(&db, NAMES, key), Some(short_name(key)));
    }
    assert_eq!(stored(&db, GONE, &keys[2]), Some(short_name(&keys[2])));
    // A removal known only from a join answer is told apart by having no name.
    assert_eq!(stored(&db, GONE, &keys[3]), None);
}

#[test]
fn migrates_schema_thirty_five_keeping_the_personal_networks_names() {
    let temp = Temp::new();
    let (db, _) = temp.found();
    let key = public(&iroh::SecretKey::generate());
    db.conn
        .execute(
            "INSERT INTO computers (key, name, state, trusted, addrs, added)
             VALUES (?1, 'cedar', 'accepted', 0, '[]', 0)",
            [&key],
        )
        .unwrap();
    db.conn.pragma_update(None, "user_version", 35).unwrap();
    drop(db);
    let db = temp.open();
    assert_eq!(stored(&db, NAMES, &key).as_deref(), Some("cedar"));
}
