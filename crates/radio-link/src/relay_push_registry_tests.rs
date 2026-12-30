use super::*;
use crate::{
    fleet_db::Role,
    membership::{self, RecordBody},
    moderation::{self, Act, ModerationBody},
    network_rule::registration_proof,
    relay::{Limits, RecordOutcome, Refusal, Registry},
    relay_client::{OutAnswer, RelayMethod},
    relay_out::OutList,
    relay_test_support::{Temp, URL as RELAY},
};
use iroh::SecretKey;
use std::sync::Mutex;

struct LocalRelay {
    registry: Registry,
    network: String,
    calls: Mutex<Vec<String>>,
    outcomes: Mutex<Vec<Vec<RecordOutcome>>>,
    /// The network's record it took last.
    taken: Mutex<Option<crate::fleet::FleetRecord>>,
}

impl RelayTransport for LocalRelay {
    fn send(
        &self,
        method: RelayMethod,
        url: &str,
        body: Vec<u8>,
    ) -> Result<(u16, Vec<u8>), &'static str> {
        self.calls.lock().unwrap().push(url.into());
        let answer = if url.ends_with("/out") {
            assert!(matches!(method, RelayMethod::Put));
            let list: OutList = serde_json::from_slice(&body).unwrap();
            let (answer, _) = self
                .registry
                .update_out(RELAY, &self.network, &list, 100)
                .unwrap();
            let (status, version) = match answer {
                OutAnswer::Taken(version) => (200, version),
                OutAnswer::NotNewer(version) => (409, version),
                _ => panic!("the registered relay must understand the list"),
            };
            return Ok((
                status,
                serde_json::to_vec(&serde_json::json!({"version":version})).unwrap(),
            ));
        } else if url.ends_with("/records") {
            assert!(matches!(method, RelayMethod::Post));
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let records: Vec<membership::SignedRecord> =
                serde_json::from_value(body["records"].clone()).unwrap();
            let (answers, _) = self
                .registry
                .apply_records(&self.network, &records, 100)
                .unwrap();
            self.outcomes.lock().unwrap().push(answers.clone());
            let answers: Vec<_> = answers
                .into_iter()
                .map(|answer| match answer {
                    RecordOutcome::Applied => "applied".to_owned(),
                    RecordOutcome::Already => "already".to_owned(),
                    RecordOutcome::Refused(reason) => format!("refused: {reason}"),
                })
                .collect();
            serde_json::json!({"results":answers})
        } else {
            assert!(matches!(method, RelayMethod::Put));
            let record = serde_json::from_slice(&body).unwrap();
            match self
                .registry
                .update_record(RELAY, &self.network, &record, 100)
            {
                Ok((registered, _)) => {
                    *self.taken.lock().unwrap() = Some(record);
                    serde_json::json!({"registered":registered})
                }
                Err(Refusal::BadRequest(phrase)) => return Ok((400, phrase.into())),
                Err(Refusal::Forbidden(phrase)) => return Ok((403, phrase.into())),
                Err(error) => panic!("the relay must not answer {error:?}"),
            }
        };
        Ok((200, serde_json::to_vec(&answer).unwrap()))
    }
}

fn admit(db: &mut FleetDb, founder: &SecretKey, key: &SecretKey, name: &str) {
    let id = db.fleet().unwrap().unwrap().body.id;
    let (code, _) = db
        .create_network_code(founder, None, None, None, 10.0)
        .unwrap();
    let consent = membership::consent(key, &id, &founder.public().to_string(), name, &[]);
    db.admit_network(founder, &code, &key.public(), name, &[], &consent, 10.0)
        .unwrap();
    db.admit_accept(founder, &key.public().to_string(), 11.0)
        .unwrap();
}

fn store(temp: &Temp) -> (FleetDb, SecretKey) {
    let founder = SecretKey::generate();
    let mut db = FleetDb::open(&temp.0.join("store.db")).unwrap();
    db.found_network(
        &founder,
        &crate::fleet::new_network_id().unwrap(),
        "orchard",
        &temp.0.join("recovery.key"),
    )
    .unwrap();
    (db, founder)
}

fn transport(temp: &Temp, db: &mut FleetDb, founder: &SecretKey, members: u32) -> LocalRelay {
    let record = db
        .relay_record(founder, vec![RELAY.into()], vec![])
        .unwrap();
    db.store_record(&record).unwrap();
    let registry = Registry::open(&temp.0.join("registry")).unwrap();
    let token = registry
        .mint_token(
            600,
            100,
            Limits {
                members,
                ..Limits::DEFAULT
            },
        )
        .unwrap();
    let id = record.body.id.clone();
    registry
        .register(
            RELAY,
            &token,
            &record,
            &db.relay_history().unwrap(),
            &registration_proof(founder, RELAY, &id, &token),
            100,
        )
        .unwrap();
    LocalRelay {
        registry,
        network: id,
        calls: Mutex::new(vec![]),
        outcomes: Mutex::new(vec![]),
        taken: Mutex::new(None),
    }
}

fn push(db: &mut FleetDb, index: &FleetDb, transport: &LocalRelay, now: f64) {
    push_marked(
        db,
        index,
        &transport.network,
        transport,
        now,
        now + 1.0,
        &mut || 0.0,
        RelayBackoff::default(),
    )
    .unwrap();
}

fn push_out(
    db: &mut FleetDb,
    index: &FleetDb,
    founder: &SecretKey,
    transport: &LocalRelay,
    now: f64,
) {
    push_out_marked(
        db,
        index,
        &transport.network,
        founder,
        transport,
        now,
        now + 1.0,
        &mut || 0.0,
        RelayBackoff::default(),
    )
    .unwrap();
}

#[test]
fn moderator_removal_and_lapse_change_registry_access() {
    let temp = Temp::new();
    let (mut db, founder) = store(&temp);
    let index = FleetDb::open(&temp.0.join("index.db")).unwrap();
    let moderator = SecretKey::generate();
    let member = SecretKey::generate();
    admit(&mut db, &founder, &moderator, "cedar");
    admit(&mut db, &founder, &member, "maple");
    db.change_role(
        &founder,
        &moderator.public().to_string(),
        Role::Moderator,
        true,
    )
    .unwrap();
    let transport = transport(&temp, &mut db, &founder, Limits::DEFAULT.members);
    push(&mut db, &index, &transport, 100.0);
    let removal = moderation::sign(
        ModerationBody::new(
            transport.network.clone(),
            moderator.public().to_string(),
            Act::Remove {
                subject: member.public().to_string(),
            },
        )
        .unwrap(),
        &moderator,
    );
    db.apply_moderation(&removal, &moderator.public()).unwrap();
    push(&mut db, &index, &transport, 101.0);
    push_out(&mut db, &index, &founder, &transport, 101.0);
    assert!(!transport.registry.allows(&member.public()));
    assert!(transport.registry.allows(&founder.public()));
    assert!(transport.registry.allows(&moderator.public()));
    db.change_role(
        &founder,
        &member.public().to_string(),
        Role::Moderator,
        true,
    )
    .unwrap();
    push(&mut db, &index, &transport, 102.0);
    push_out(&mut db, &index, &founder, &transport, 102.0);
    assert!(transport.registry.allows(&member.public()));
    assert!(transport.registry.allows(&founder.public()));
    assert!(transport.registry.allows(&moderator.public()));
}

#[test]
fn refused_introduction_precedes_its_dependent_records_on_retry() {
    let temp = Temp::new();
    let (mut db, founder) = store(&temp);
    let index = FleetDb::open(&temp.0.join("index.db")).unwrap();
    let birch = SecretKey::generate();
    let cedar = SecretKey::generate();
    admit(&mut db, &founder, &birch, "birch");
    admit(&mut db, &founder, &cedar, "cedar");
    let transport = transport(&temp, &mut db, &founder, 3);
    push(&mut db, &index, &transport, 100.0);
    let maple = SecretKey::generate();
    admit(&mut db, &founder, &maple, "maple");
    push(&mut db, &index, &transport, 101.0);
    assert!(!transport.registry.allows(&maple.public()));
    assert_eq!(db.relay_push_due(102.0).unwrap()[0].records.len(), 1);
    db.change_role(&founder, &maple.public().to_string(), Role::Admitter, true)
        .unwrap();
    let willow = SecretKey::generate();
    let intro = membership::sign(
        RecordBody::Introduction {
            fleet: transport.network.clone(),
            inviter: maple.public().to_string(),
            counter: 1,
            newcomer: willow.public().to_string(),
            name: "willow".into(),
            addrs: vec![],
            consent: membership::consent(
                &willow,
                &transport.network,
                &maple.public().to_string(),
                "willow",
                &[],
            ),
        },
        &maple,
    );
    db.apply(&founder.public(), "orchard", &intro, 102.0)
        .unwrap();
    db.remove(&founder, &maple.public().to_string(), 102.0)
        .unwrap();
    for (counter, key) in [(100, &birch), (101, &cedar)] {
        let removal = membership::sign(
            RecordBody::Removal {
                fleet: transport.network.clone(),
                signer: founder.public().to_string(),
                counter,
                subject: key.public().to_string(),
            },
            &founder,
        );
        assert_eq!(
            transport
                .registry
                .apply_records(&transport.network, &[removal], 100)
                .unwrap()
                .0,
            vec![RecordOutcome::Applied]
        );
    }
    push(&mut db, &index, &transport, 102.0);
    assert_eq!(
        transport.outcomes.lock().unwrap().last().unwrap(),
        &vec![RecordOutcome::Applied; 3]
    );
    assert!(db.relay_push_due(103.0).unwrap().is_empty());
    assert!(transport.registry.allows(&willow.public()));
    assert!(!transport.registry.allows(&maple.public()));
}

/// The network of `store` as a member that joined it keeps it.
fn joined(temp: &Temp, db: &mut FleetDb, founder: &SecretKey, key: &SecretKey) -> FleetDb {
    let id = db.fleet().unwrap().unwrap().body.id;
    let (code, _) = db
        .create_network_code(founder, None, None, None, 10.0)
        .unwrap();
    let consent = membership::consent(key, &id, &founder.public().to_string(), "cedar", &[]);
    let ask = |db: &mut FleetDb| {
        db.admit_network(founder, &code, &key.public(), "cedar", &[], &consent, 10.0)
            .unwrap()
    };
    ask(db);
    db.admit_accept(founder, &key.public().to_string(), 11.0)
        .unwrap();
    let membership::NetworkJoinAnswer::Admitted { view } = ask(db) else {
        panic!("the computer was not admitted");
    };
    let mut joined = FleetDb::open(&temp.0.join("joined.db")).unwrap();
    joined
        .joined_network(&key.public(), &code, &view, 12.0)
        .unwrap();
    joined
}

/// Names `new` the founder with the recovery key.
fn recover(temp: &Temp, db: &mut FleetDb, new: &SecretKey) {
    let admitters = db.fleet().unwrap().unwrap().body.admitters;
    recover_with(temp, db, new, admitters);
}

fn recover_with(temp: &Temp, db: &mut FleetDb, new: &SecretKey, admitters: Vec<String>) {
    let recovery: SecretKey = std::fs::read_to_string(temp.0.join("recovery.key"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let mut body = db.fleet().unwrap().unwrap().body;
    body.epoch += 1;
    body.founder = new.public().to_string();
    body.admitters = admitters;
    db.store_record(&crate::fleet::sign(
        body,
        crate::fleet::Signer::Recovery,
        &recovery,
    ))
    .unwrap();
}

#[test]
fn a_relay_that_missed_the_recovery_gets_it_and_goes_by_the_new_founder() {
    let temp = Temp::new();
    let (mut db, old) = store(&temp);
    let mut index = FleetDb::open(&temp.0.join("index.db")).unwrap();
    index.mark_relay(RELAY, 10.0).unwrap();
    let transport = transport(&temp, &mut db, &old, Limits::DEFAULT.members);
    let new = SecretKey::generate();
    let mut db_new = joined(&temp, &mut db, &old, &new);
    push(&mut db, &index, &transport, 100.0);
    assert!(transport.registry.allows(&new.public()));
    recover(&temp, &mut db_new, &new);
    // The relay is off, and the new founder signs more meanwhile.
    let newest = db_new.bumped_record(&new, 1).unwrap();
    db_new.store_record(&newest).unwrap();
    db_new
        .remove(&new, &old.public().to_string(), 101.0)
        .unwrap();
    push(&mut db_new, &index, &transport, 102.0);
    assert!(transport.registry.allows(&new.public()));
    assert!(!transport.registry.allows(&old.public()));
    assert!(db_new.relay_push_due(200.0).unwrap().is_empty());
    // It holds the newest record, so the replaced founder's next one is refused.
    let theirs = db.bumped_record(&old, 5).unwrap();
    assert!(
        transport
            .registry
            .update_record(RELAY, &transport.network, &theirs, 103)
            .is_err()
    );
    assert_eq!(
        transport
            .registry
            .update_record(RELAY, &transport.network, &newest, 103),
        Err(Refusal::BadRequest("the fleet record is not newer"))
    );
}

fn removal(network: &str, signer: &SecretKey, counter: u64, who: &SecretKey) -> SignedRecord {
    membership::sign(
        RecordBody::Removal {
            fleet: network.into(),
            signer: signer.public().to_string(),
            counter,
            subject: who.public().to_string(),
        },
        signer,
    )
}

fn introduction(network: &str, signer: &SecretKey, counter: u64, who: &SecretKey) -> SignedRecord {
    let inviter = signer.public().to_string();
    membership::sign(
        RecordBody::Introduction {
            fleet: network.into(),
            inviter: inviter.clone(),
            counter,
            newcomer: who.public().to_string(),
            name: "pine".into(),
            addrs: vec![],
            consent: membership::consent(who, network, &inviter, "pine", &[]),
        },
        signer,
    )
}

/// Pushes until nothing is due at `now`; answers how many passes it took.
fn push_all(db: &mut FleetDb, index: &FleetDb, transport: &LocalRelay, now: f64) -> usize {
    for passes in 0..100 {
        if db.relay_push_due(now).unwrap().is_empty() {
            return passes;
        }
        push(db, index, transport, now);
    }
    panic!("the push doesn't end");
}

/// A network whose relay is off from here on: `old` founded it and `new` joined it since.
struct Missed {
    temp: Temp,
    old: SecretKey,
    new: SecretKey,
    db: FleetDb,
    index: FleetDb,
    transport: LocalRelay,
}

impl Missed {
    /// `known` are members on the relay, the first an admitter, and it takes `limit` with the founder.
    fn new(known: &[&SecretKey], limit: u32) -> Self {
        let temp = Temp::new();
        let (mut db, old) = store(&temp);
        let mut index = FleetDb::open(&temp.0.join("index.db")).unwrap();
        index.mark_relay(RELAY, 10.0).unwrap();
        for (key, name) in known.iter().zip(["oak", "elm"]) {
            admit(&mut db, &old, key, name);
        }
        if let Some(first) = known.first() {
            db.change_role(&old, &first.public().to_string(), Role::Admitter, true)
                .unwrap();
        }
        let transport = transport(&temp, &mut db, &old, limit);
        let new = SecretKey::generate();
        let db = joined(&temp, &mut db, &old, &new);
        Self {
            temp,
            old,
            new,
            db,
            index,
            transport,
        }
    }

    fn hears(&mut self, records: &[SignedRecord]) {
        for record in records {
            self.db
                .apply(&self.new.public(), "cedar", record, 100.0)
                .unwrap();
        }
    }

    fn recover(&mut self) {
        recover(&self.temp, &mut self.db, &self.new);
    }

    fn sign_newer(&mut self) {
        let newest = self.db.bumped_record(&self.new, 1).unwrap();
        self.db.store_record(&newest).unwrap();
    }

    fn push_all(&mut self, now: f64) -> usize {
        push_all(&mut self.db, &self.index, &self.transport, now)
    }

    fn allows(&self, key: &SecretKey) -> bool {
        self.transport.registry.allows(&key.public())
    }

    /// The relay took the newest record.
    fn settled(&self) -> bool {
        *self.transport.taken.lock().unwrap() == self.db.fleet().unwrap()
    }
}

#[test]
fn what_the_replaced_founder_signed_and_the_relay_missed_goes_before_the_recovery() {
    for full in [true, false] {
        for newer in [true, false] {
            let (oak, elm, pine) = (
                SecretKey::generate(),
                SecretKey::generate(),
                SecretKey::generate(),
            );
            let limit = if full { 3 } else { Limits::DEFAULT.members };
            let mut missed = Missed::new(&[&oak, &elm], limit);
            let id = missed.transport.network.clone();
            missed.hears(&[
                removal(&id, &missed.old, 100, &oak),
                removal(&id, &missed.old, 101, &elm),
                introduction(&id, &missed.old, 102, &pine),
            ]);
            missed.recover();
            if newer {
                missed.sign_newer();
            }
            // Nothing waits for a retry.
            assert_eq!(missed.push_all(102.0), 2, "full: {full}, newer: {newer}");
            assert!(missed.settled());
            assert!(missed.allows(&missed.new) && missed.allows(&pine));
            assert!(!missed.allows(&oak) && !missed.allows(&elm));
        }
    }
}

#[test]
fn a_newcomer_in_the_last_place_does_not_keep_the_new_founder_out() {
    let (oak, pine) = (SecretKey::generate(), SecretKey::generate());
    let mut missed = Missed::new(&[&oak], 2);
    let id = missed.transport.network.clone();
    missed.hears(&[
        removal(&id, &missed.old, 100, &oak),
        introduction(&id, &missed.old, 101, &pine),
    ]);
    missed.recover();
    missed.sign_newer();
    missed.push_all(102.0);
    assert!(missed.settled());
    assert!(missed.allows(&missed.new) && missed.allows(&pine));
    assert!(!missed.allows(&missed.old) && !missed.allows(&oak));
}

#[test]
fn a_place_freed_before_the_recovery_goes_to_the_introduction_ahead_of_the_removal() {
    let (oak, pine) = (SecretKey::generate(), SecretKey::generate());
    let mut missed = Missed::new(&[&oak], 2);
    let id = missed.transport.network.clone();
    missed.hears(&[
        introduction(&id, &missed.old, 100, &pine),
        removal(&id, &missed.old, 101, &oak),
    ]);
    missed.recover();
    missed.push_all(102.0);
    assert!(missed.settled());
    assert!(missed.allows(&missed.new) && missed.allows(&pine));
    assert!(!missed.allows(&oak));
}

#[test]
fn whom_an_admitter_let_in_before_leaving_gets_in_before_the_recovery() {
    let (oak, pine) = (SecretKey::generate(), SecretKey::generate());
    let mut missed = Missed::new(&[&oak], Limits::DEFAULT.members);
    let id = missed.transport.network.clone();
    missed.hears(&[
        introduction(&id, &oak, 1, &pine),
        removal(&id, &oak, 2, &oak),
    ]);
    // The new record names no admitter, so after it the relay would refuse what oak signed.
    recover_with(&missed.temp, &mut missed.db, &missed.new, vec![]);
    missed.push_all(102.0);
    assert!(missed.settled());
    assert!(missed.allows(&missed.new) && missed.allows(&pine));
    assert!(!missed.allows(&oak));
}

#[test]
fn the_replaced_founders_own_leave_goes_after_the_recovery() {
    for full in [true, false] {
        let (oak, pine) = (SecretKey::generate(), SecretKey::generate());
        let limit = if full { 2 } else { Limits::DEFAULT.members };
        let mut missed = Missed::new(&[&oak], limit);
        let id = missed.transport.network.clone();
        missed.hears(&[
            removal(&id, &missed.old, 100, &missed.old),
            introduction(&id, &oak, 1, &pine),
        ]);
        missed.recover();
        missed.push_all(102.0);
        assert!(missed.settled(), "full: {full}");
        assert!(missed.allows(&missed.new) && missed.allows(&oak));
        assert!(!missed.allows(&missed.old), "full: {full}");
        // Before it, the leave would give pine the place that the new founder needs.
        assert_eq!(missed.allows(&pine), !full);
    }
}

#[test]
fn every_batch_that_waits_goes_before_the_recovery() {
    for limit in [2, Limits::DEFAULT.members] {
        let oak = SecretKey::generate();
        let mut missed = Missed::new(&[&oak], limit);
        let id = missed.transport.network.clone();
        let mut records: Vec<_> = (100..400)
            .map(|counter| removal(&id, &missed.old, counter, &SecretKey::generate()))
            .collect();
        records.push(removal(&id, &missed.old, 400, &oak));
        missed.hears(&records);
        missed.recover();
        missed.sign_newer();
        assert_eq!(missed.push_all(102.0), 3, "limit: {limit}");
        assert!(missed.settled());
        assert!(missed.allows(&missed.new));
        assert!(!missed.allows(&oak), "limit: {limit}");
    }
}

#[test]
fn what_a_relay_refuses_before_the_recovery_does_not_hold_the_recovery_up() {
    let oak = SecretKey::generate();
    let mut missed = Missed::new(&[&oak], Limits::DEFAULT.members);
    let id = missed.transport.network.clone();
    // The relay went by a founder it took from elsewhere, so it refuses the replaced one's removal.
    missed.hears(&[removal(&id, &missed.old, 100, &oak)]);
    missed.recover();
    let recovery = missed.db.fleet().unwrap().unwrap();
    missed
        .transport
        .registry
        .update_record(RELAY, &id, &recovery, 100)
        .unwrap();
    missed.sign_newer();
    push(&mut missed.db, &missed.index, &missed.transport, 102.0);
    assert_eq!(
        missed.transport.outcomes.lock().unwrap().len(),
        1,
        "the removal goes first"
    );
    assert!(!missed.settled());
    push(&mut missed.db, &missed.index, &missed.transport, 102.0);
    assert!(missed.settled());
}

/// The relay, but it answers membership records with `status`.
struct NoRecords<'a> {
    relay: &'a LocalRelay,
    status: u16,
}

impl RelayTransport for NoRecords<'_> {
    fn send(
        &self,
        method: RelayMethod,
        url: &str,
        body: Vec<u8>,
    ) -> Result<(u16, Vec<u8>), &'static str> {
        if url.ends_with("/records") {
            return Ok((self.status, b"no".to_vec()));
        }
        self.relay.send(method, url, body)
    }
}

#[test]
fn the_recovery_waits_for_records_that_failed_but_not_for_ones_the_relay_cannot_read() {
    for (status, waits) in [(500, true), (400, false), (413, false)] {
        let oak = SecretKey::generate();
        let mut missed = Missed::new(&[&oak], Limits::DEFAULT.members);
        let id = missed.transport.network.clone();
        missed.hears(&[removal(&id, &missed.old, 100, &oak)]);
        missed.recover();
        let relay = NoRecords {
            relay: &missed.transport,
            status,
        };
        for _ in 0..2 {
            push_marked(
                &mut missed.db,
                &missed.index,
                &id,
                &relay,
                102.0,
                103.0,
                &mut || 0.0,
                RelayBackoff::default(),
            )
            .unwrap();
        }
        assert_eq!(missed.settled(), !waits, "{status}");
        if waits {
            missed.push_all(200.0);
            assert!(missed.settled() && !missed.allows(&oak));
        }
    }
}

#[test]
fn a_full_relay_without_the_replaced_founder_gets_the_removal_that_frees_a_place() {
    let (oak, elm, fir, pine) = (
        SecretKey::generate(),
        SecretKey::generate(),
        SecretKey::generate(),
        SecretKey::generate(),
    );
    let mut missed = Missed::new(&[&oak, &elm], 3);
    let id = missed.transport.network.clone();
    let introduced = introduction(&id, &oak, 1, &fir);
    let left = removal(&id, &missed.old, 100, &missed.old);
    missed
        .transport
        .registry
        .apply_records(&id, &[left, introduced.clone()], 100)
        .unwrap();
    assert!(missed.allows(&fir));
    missed.hears(&[introduced]);
    missed.recover();
    // Pine was let in after, and would take fir's place.
    missed.hears(&[
        removal(&id, &oak, 2, &fir),
        introduction(&id, &oak, 3, &pine),
    ]);
    for _ in 0..3 {
        push(&mut missed.db, &missed.index, &missed.transport, 102.0);
    }
    assert!(missed.settled());
    assert!(missed.allows(&missed.new) && !missed.allows(&fir) && !missed.allows(&pine));
}

#[test]
fn a_refused_introduction_behind_300_others_gets_in_once_a_place_is_free() {
    let (oak, elm, pine) = (
        SecretKey::generate(),
        SecretKey::generate(),
        SecretKey::generate(),
    );
    let mut missed = Missed::new(&[&oak, &elm], 3);
    let id = missed.transport.network.clone();
    // The full relay refuses these, and then for good: the new founder replaced who signed them.
    let refused: Vec<_> = (100..400)
        .map(|counter| introduction(&id, &missed.old, counter, &SecretKey::generate()))
        .collect();
    missed.hears(&refused);
    missed.recover();
    missed.push_all(102.0);
    assert!(missed.settled());
    missed.hears(&[introduction(&id, &oak, 1, &pine)]);
    missed.push_all(1000.0);
    assert!(!missed.allows(&pine), "the relay is full");
    missed
        .db
        .remove(&missed.new, &elm.public().to_string(), 1001.0)
        .unwrap();
    missed.push_all(2000.0);
    assert!(!missed.allows(&elm));
    assert!(missed.allows(&pine));
}

#[test]
fn what_the_new_founder_signed_goes_first_once_a_full_relay_takes_the_recovery() {
    let (oak, elm, fir) = (
        SecretKey::generate(),
        SecretKey::generate(),
        SecretKey::generate(),
    );
    let mut missed = Missed::new(&[&oak, &elm], 3);
    let id = missed.transport.network.clone();
    // The replaced founder left the relay, and fir took the place.
    let introduced = introduction(&id, &oak, 1, &fir);
    let left = removal(&id, &missed.old, 99, &missed.old);
    missed
        .transport
        .registry
        .apply_records(&id, &[left, introduced.clone()], 100)
        .unwrap();
    assert!(missed.allows(&fir));
    let mut before: Vec<_> = (100..2000)
        .map(|counter| removal(&id, &missed.old, counter, &SecretKey::generate()))
        .collect();
    before.push(introduced);
    missed.hears(&before);
    missed.recover();
    missed
        .db
        .remove(&missed.new, &fir.public().to_string(), 101.0)
        .unwrap();
    missed.push_all(102.0);
    assert!(
        !missed.settled() && missed.allows(&fir),
        "the relay is full"
    );
    // Elm leaves, so a place comes free.
    missed.hears(&[removal(&id, &elm, 1, &elm)]);
    let mut now = 1000.0;
    while !missed.settled() {
        push(&mut missed.db, &missed.index, &missed.transport, now);
        now += 1.0;
        assert!(now < 1010.0, "the relay doesn't take the recovery");
    }
    assert!(missed.allows(&missed.new) && missed.allows(&fir));
    push(&mut missed.db, &missed.index, &missed.transport, now);
    assert!(!missed.allows(&fir));
}
