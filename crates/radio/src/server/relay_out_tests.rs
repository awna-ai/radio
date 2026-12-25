use super::*;
use crate::server::tests::{Fixture, room_network_server};
use radio_link::{
    SecretKey, fleet,
    fleet_db::Role,
    membership,
    moderation::{self, Act, ModerationBody},
    network_rule::registration_proof,
    relay::{Limits, RecordOutcome, Registry},
    relay_client::{OutAnswer, RelayMethod},
    relay_out::OutList,
};

const RELAY: &str = "https://relay.example/";

struct LocalRelay {
    registry: Registry,
    network: String,
    calls: Mutex<Vec<String>>,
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
            let (registered, _) = self
                .registry
                .update_record(RELAY, &self.network, &record, 100)
                .unwrap();
            serde_json::json!({"registered":registered})
        };
        Ok((200, serde_json::to_vec(&answer).unwrap()))
    }
}

fn worker(server: &Server, transport: Arc<dyn RelayTransport>) -> Pusher {
    Pusher {
        fleet_db: server.fleet_db_path.clone().unwrap(),
        link_dir: server.link_dir.clone().unwrap(),
        transport,
        stopping: server.stopping.clone(),
        changes: server.relay_changes.clone(),
        wake: server.relay_push_wake.clone(),
        tick: server.relay_push_tick,
        backoff: server.relay_push_backoff,
        log: server.log.clone(),
    }
}

#[test]
fn pusher_sends_a_moderators_removal_and_its_lapse_to_the_relay() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let id = server
        .dispatch(
            serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"}),
        )
        .unwrap()
        .network
        .unwrap()
        .id;
    let (mut db, founder) = server.network_store_and_key(&id).unwrap();
    let moderator = SecretKey::generate();
    let member = SecretKey::generate();
    for (key, name) in [(&moderator, "cedar"), (&member, "maple")] {
        let (code, _) = db
            .create_network_code(&founder, None, None, None, 10.0)
            .unwrap();
        let consent = membership::consent(key, &id, &founder.public().to_string(), name, &[]);
        db.admit_network(
            &founder,
            "orchard",
            &code,
            &key.public(),
            name,
            &[],
            &consent,
            10.0,
        )
        .unwrap();
        db.admit_accept(&founder, name, 11.0).unwrap();
    }
    db.change_role(
        &founder,
        &moderator.public().to_string(),
        Role::Moderator,
        true,
    )
    .unwrap();
    let record = db
        .relay_record(&founder, vec![RELAY.into()], vec![])
        .unwrap();
    db.store_record(&record).unwrap();
    let registry = Registry::open(&server.link_dir.as_ref().unwrap().join("registry")).unwrap();
    let token = registry.mint_token(600, 100, Limits::DEFAULT).unwrap();
    let proof = registration_proof(&founder, RELAY, &id, &token);
    registry
        .register(
            RELAY,
            &token,
            &record,
            &db.relay_history().unwrap(),
            &proof,
            100,
        )
        .unwrap();
    let transport = Arc::new(LocalRelay {
        registry,
        network: id.clone(),
        calls: Mutex::new(vec![]),
    });
    let worker = worker(&server, transport.clone());
    worker.push_network(&id).unwrap();
    assert!(transport.registry.allows(&founder.public()));
    assert!(transport.registry.allows(&moderator.public()));
    assert!(transport.registry.allows(&member.public()));
    let remove = moderation::sign(
        ModerationBody {
            network: id.clone(),
            signer: moderator.public().to_string(),
            nonce: "11".repeat(16),
            act: Act::Remove {
                subject: member.public().to_string(),
            },
        },
        &moderator,
    );
    assert!(db.apply_moderation(&remove, &moderator.public()).unwrap());
    let record = db.bumped_record(&founder, 1).unwrap();
    db.store_record(&record).unwrap();
    let key_path = server
        .link_dir
        .as_ref()
        .unwrap()
        .join("networks")
        .join(format!("{id}.key"));
    let held_key = key_path.with_extension("held");
    fs::rename(&key_path, &held_key).unwrap();
    let next = worker.push_network(&id).unwrap().unwrap();
    assert!(next > now().unwrap());
    assert!(db.relay_push_due(next).unwrap().is_empty());
    assert!(transport.registry.allows(&member.public()));
    fs::rename(&held_key, &key_path).unwrap();
    db.relay_out_hold(RELAY, 0.0).unwrap();
    worker.push_network(&id).unwrap();
    assert!(!transport.registry.allows(&member.public()));
    assert!(transport.registry.allows(&founder.public()));
    assert!(transport.registry.allows(&moderator.public()));
    let calls = transport.calls.lock().unwrap().len();
    worker.push_network(&id).unwrap();
    assert_eq!(transport.calls.lock().unwrap().len(), calls);
    db.change_role(
        &founder,
        &member.public().to_string(),
        Role::Moderator,
        true,
    )
    .unwrap();
    worker.push_network(&id).unwrap();
    assert!(transport.registry.allows(&member.public()));
    let calls = transport.calls.lock().unwrap();
    assert!(calls.last().unwrap().ends_with("/out"));
    assert!(!calls[calls.len() - 2].ends_with("/out"));
}

#[test]
fn an_idle_out_list_does_not_need_the_network_key_to_push_records() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let id = server
        .dispatch(
            serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"}),
        )
        .unwrap()
        .network
        .unwrap()
        .id;
    let (mut db, founder) = server.network_store_and_key(&id).unwrap();
    let record = db
        .relay_record(&founder, vec![RELAY.into()], vec![])
        .unwrap();
    db.store_record(&record).unwrap();
    let registry = Registry::open(&server.link_dir.as_ref().unwrap().join("registry")).unwrap();
    let token = registry.mint_token(600, 100, Limits::DEFAULT).unwrap();
    registry
        .register(
            RELAY,
            &token,
            &record,
            &db.relay_history().unwrap(),
            &registration_proof(&founder, RELAY, &id, &token),
            100,
        )
        .unwrap();
    let mut body = record.body;
    body.version += 1;
    db.store_record(&fleet::sign(body, fleet::Signer::Founder, &founder))
        .unwrap();
    let key_path = server
        .link_dir
        .as_ref()
        .unwrap()
        .join("networks")
        .join(format!("{id}.key"));
    fs::remove_file(&key_path).unwrap();
    let transport = Arc::new(LocalRelay {
        registry,
        network: id.clone(),
        calls: Mutex::new(vec![]),
    });
    let worker = worker(&server, transport.clone());
    assert_eq!(worker.push_network(&id).unwrap(), None);
    assert_eq!(transport.calls.lock().unwrap().len(), 1);
    assert!(!key_path.exists());
    worker.push_network(&id).unwrap();
    assert_eq!(transport.calls.lock().unwrap().len(), 1);
}
