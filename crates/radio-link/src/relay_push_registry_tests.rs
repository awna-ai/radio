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
                Ok((registered, _)) => serde_json::json!({"registered":registered}),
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
    let recovery: SecretKey = std::fs::read_to_string(temp.0.join("recovery.key"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let mut body = db.fleet().unwrap().unwrap().body;
    body.epoch += 1;
    body.founder = new.public().to_string();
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

#[test]
fn a_full_relay_gets_the_removal_that_frees_a_place_and_then_the_recovery() {
    let temp = Temp::new();
    let (mut db, old) = store(&temp);
    let mut index = FleetDb::open(&temp.0.join("index.db")).unwrap();
    index.mark_relay(RELAY, 10.0).unwrap();
    let oak = SecretKey::generate();
    admit(&mut db, &old, &oak, "oak");
    let transport = transport(&temp, &mut db, &old, 2);
    assert!(transport.registry.allows(&oak.public()));
    // The relay is off from here on, and full.
    let new = SecretKey::generate();
    let mut db_new = joined(&temp, &mut db, &old, &new);
    let removal = removal(&transport.network, &old, 100, &oak);
    // Pine was let in after, and would take oak's place.
    let pine = SecretKey::generate();
    let introduction = introduction(&transport.network, &old, 101, &pine);
    for record in [&removal, &introduction] {
        db_new.apply(&new.public(), "cedar", record, 100.0).unwrap();
    }
    recover(&temp, &mut db_new, &new);
    let newest = db_new.bumped_record(&new, 1).unwrap();
    db_new.store_record(&newest).unwrap();
    push(&mut db_new, &index, &transport, 102.0);
    assert!(!transport.registry.allows(&oak.public()));
    assert_eq!(
        db_new.relay_push_due(102.0).unwrap()[0].record,
        Some(newest.clone())
    );
    push(&mut db_new, &index, &transport, 102.0);
    assert!(transport.registry.allows(&new.public()));
    assert!(!transport.registry.allows(&pine.public()));
    assert_eq!(
        transport
            .registry
            .update_record(RELAY, &transport.network, &newest, 103),
        Err(Refusal::BadRequest("the fleet record is not newer"))
    );
}

/// A known limit (D79): the relay goes by the recovery first, so it refuses these for good.
#[test]
fn what_the_replaced_founder_signed_and_the_relay_missed_is_refused_after_the_recovery() {
    for full in [true, false] {
        let temp = Temp::new();
        let (mut db, old) = store(&temp);
        let mut index = FleetDb::open(&temp.0.join("index.db")).unwrap();
        index.mark_relay(RELAY, 10.0).unwrap();
        let (oak, elm) = (SecretKey::generate(), SecretKey::generate());
        admit(&mut db, &old, &oak, "oak");
        admit(&mut db, &old, &elm, "elm");
        let limit = if full { 3 } else { Limits::DEFAULT.members };
        let transport = transport(&temp, &mut db, &old, limit);
        let new = SecretKey::generate();
        let mut db_new = joined(&temp, &mut db, &old, &new);
        let pine = SecretKey::generate();
        for record in [
            removal(&transport.network, &old, 100, &oak),
            removal(&transport.network, &old, 101, &elm),
            introduction(&transport.network, &old, 102, &pine),
        ] {
            db_new
                .apply(&new.public(), "cedar", &record, 100.0)
                .unwrap();
        }
        recover(&temp, &mut db_new, &new);
        let newest = db_new.bumped_record(&new, 1).unwrap();
        db_new.store_record(&newest).unwrap();
        for round in 0..6 {
            push(
                &mut db_new,
                &index,
                &transport,
                102.0 + 100_000.0 * f64::from(round),
            );
        }
        assert!(transport.registry.allows(&new.public()), "full: {full}");
        assert!(!transport.registry.allows(&pine.public()), "full: {full}");
        // Only a relay with no place for the founder is sent the removals first. The other goes on
        // admitting who was removed.
        for removed in [&oak, &elm] {
            assert_eq!(transport.registry.allows(&removed.public()), !full);
        }
        let due = db_new.relay_push_due(1_000_000.0).unwrap();
        assert!(due[0].record.is_none(), "full: {full}");
        assert!(
            due[0].records.iter().any(|(_, record)| matches!(
                &record.body,
                RecordBody::Introduction { newcomer, .. } if *newcomer == pine.public().to_string()
            )),
            "full: {full}"
        );
        // It is not for want of a place: the new founder's own newcomer gets in.
        let ash = SecretKey::generate();
        admit(&mut db_new, &new, &ash, "ash");
        push(&mut db_new, &index, &transport, 2_000_000.0);
        assert!(transport.registry.allows(&ash.public()), "full: {full}");
    }
}
