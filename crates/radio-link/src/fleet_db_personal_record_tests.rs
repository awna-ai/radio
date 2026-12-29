// The personal network's own record as it changes: what the store keeps of it, and which one a
// newcomer is given.
use super::*;

/// A link's entry in a record. Which network it is for doesn't matter here.
fn entry() -> String {
    "e".repeat(64)
}

/// Signs the personal record's next version with `change`, and stores it.
fn change(
    db: &mut FleetDb,
    founder: &iroh::SecretKey,
    change: impl FnOnce(&mut fleet::FleetBody),
) -> FleetRecord {
    let mut body = db.fleet().unwrap().unwrap().body;
    body.version += 1;
    change(&mut body);
    let record = fleet::sign(body, fleet::Signer::Founder, founder);
    db.store_record(&record).unwrap();
    record
}

fn given(db: &mut FleetDb, founder: &iroh::SecretKey, name: &str) -> FleetRecord {
    admit_new(db, founder, &iroh::SecretKey::generate(), name, 10.0)
        .0
        .fleet
}

fn kept(db: &FleetDb) -> Vec<FleetRecord> {
    db.conn
        .prepare("SELECT record FROM fleet_records ORDER BY seq")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .map(|text| serde_json::from_str(&text.unwrap()).unwrap())
        .collect()
}

#[test]
fn a_newcomer_is_given_the_personal_networks_newest_record_that_names_no_link() {
    let temp = Temp::new();
    let (mut db, founder) = temp.found();
    let renamed = change(&mut db, &founder, |body| body.name = "orchard".into());
    assert_eq!(given(&mut db, &founder, "birch"), renamed);
    change(&mut db, &founder, |body| body.links.push(entry()));
    change(&mut db, &founder, |body| body.name = "harbor".into());
    assert_eq!(given(&mut db, &founder, "cedar"), renamed);
    let unlinked = change(&mut db, &founder, |body| body.links.clear());
    assert_eq!(given(&mut db, &founder, "maple"), unlinked);
}

#[test]
fn a_newcomer_is_never_given_a_record_of_a_founder_who_was_replaced() {
    let temp = Temp::new();
    let (mut db, founder) = temp.found();
    change(&mut db, &founder, |body| body.links.push(entry()));
    let text = fs::read_to_string(temp.link().join("recovery.key")).unwrap();
    let bytes = data_encoding::HEXLOWER.decode(text.trim().as_bytes());
    let recovery = iroh::SecretKey::from_bytes(&bytes.unwrap().try_into().unwrap());
    let new = iroh::SecretKey::generate();
    let mut body = db.fleet().unwrap().unwrap().body;
    body.epoch += 1;
    body.version += 1;
    body.founder = new.public().to_string();
    let recovered = fleet::sign(body, fleet::Signer::Recovery, &recovery);
    db.store_record(&recovered).unwrap();
    assert_eq!(given(&mut db, &founder, "birch"), recovered);
}

#[test]
fn a_store_gives_the_recovery_that_began_an_epoch_when_it_kept_that() {
    let temp = Temp::new();
    let (mut db, founder) = temp.found();
    let founded = db.fleet().unwrap().unwrap();
    assert_eq!(db.recovery_record(0), Ok(None));
    assert_eq!(db.recovery_before(&founded), Ok(None));
    let text = fs::read_to_string(temp.link().join("recovery.key")).unwrap();
    let bytes = data_encoding::HEXLOWER.decode(text.trim().as_bytes());
    let recovery = iroh::SecretKey::from_bytes(&bytes.unwrap().try_into().unwrap());
    let mut body = founded.body.clone();
    // The recovery key may name the same founder again, and skip an epoch.
    body.epoch = 2;
    let recovered = fleet::sign(body, fleet::Signer::Recovery, &recovery);
    db.store_record(&recovered).unwrap();
    assert_eq!(db.recovery_before(&recovered), Ok(None));
    let newest = change(&mut db, &founder, |body| body.name = "orchard".into());
    assert_eq!(db.recovery_record(2), Ok(Some(recovered.clone())));
    assert_eq!(db.recovery_before(&newest), Ok(Some(recovered)));
    for epoch in [0, 1, 3, u64::MAX] {
        assert_eq!(db.recovery_record(epoch), Ok(None), "epoch {epoch}");
    }

    // One that joins now is given the newest record alone.
    let temp = Temp::new();
    let mut later = temp.open();
    let (code, mut view) = answer_under(&newest.body.id, &founder);
    view.fleet = newest.clone();
    let node = iroh::SecretKey::generate();
    later.joined(&node.public(), &code, &view, 10.0).unwrap();
    assert_eq!(later.recovery_before(&newest), Ok(None));
}

#[test]
fn a_computer_joins_a_personal_network_whose_record_names_a_link() {
    let temp = Temp::new();
    let mut db = temp.open();
    let founder = iroh::SecretKey::generate();
    let (code, mut view) = answer(&founder);
    view.fleet.body.links.push(entry());
    view.fleet = fleet::sign(view.fleet.body, fleet::Signer::Founder, &founder);
    let node = iroh::SecretKey::generate();
    assert_eq!(db.joined(&node.public(), &code, &view, 10.0), Ok(()));
    assert_eq!(db.fleet().unwrap(), Some(view.fleet.clone()));
    // It has no other to give a newcomer of its own.
    assert_eq!(given(&mut db, &node, "birch"), view.fleet);
}

#[test]
fn the_personal_store_keeps_each_record_it_had_once() {
    let temp = Temp::new();
    let (mut db, founder) = temp.found();
    let first = db.fleet().unwrap().unwrap();
    let second = change(&mut db, &founder, |body| body.links.push(entry()));
    assert_eq!(kept(&db), [first.clone(), second.clone()]);
    // A member's change names the record it was made under, which is kept already.
    given(&mut db, &founder, "birch");
    let third = change(&mut db, &founder, |body| body.links.clear());
    assert_eq!(kept(&db), [first, second, third]);
}

#[test]
fn a_personal_record_that_names_an_admitter_or_a_moderator_is_refused() {
    let temp = Temp::new();
    let (mut db, founder) = temp.found();
    let held = db.fleet().unwrap().unwrap();
    let someone = || iroh::SecretKey::generate().public().to_string();
    let mut admitter = held.body.clone();
    admitter.admitters.push(someone());
    let mut moderator = held.body.clone();
    moderator.moderators.push(someone());
    for mut body in [admitter, moderator] {
        body.version += 1;
        let record = fleet::sign(body, fleet::Signer::Founder, &founder);
        assert_eq!(db.store_record(&record), Err("not a fleet record"));
    }
    assert_eq!(db.fleet().unwrap(), Some(held));
}
