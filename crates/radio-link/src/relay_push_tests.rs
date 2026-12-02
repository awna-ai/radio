use super::*;

#[test]
fn jitter_stays_in_the_requested_interval() {
    for _ in 0..1000 {
        assert!((0.0..1.0).contains(&jitter()));
    }
}

mod network {
    use super::*;
    use crate::{
        fleet,
        membership::{self, RecordBody, SignedRecord},
        relay_client::RelayMethod,
        relay_test_support::{Temp, URL},
    };
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    };

    fn founder_store(temp: &Temp) -> (FleetDb, iroh::SecretKey, iroh::SecretKey) {
        let founder = iroh::SecretKey::generate();
        let member = iroh::SecretKey::generate();
        let id = fleet::new_network_id().unwrap();
        let mut store = FleetDb::open(&temp.0.join("store.db")).unwrap();
        let mut record = store
            .found_network(&founder, &id, "garden", &temp.0.join("recovery.key"))
            .unwrap();
        let (code, _) = store
            .create_network_code(&founder, None, None, None, 10.0)
            .unwrap();
        let consent =
            membership::consent(&member, &id, &founder.public().to_string(), "maple", &[]);
        store
            .admit_network(
                &founder,
                "garden",
                &code,
                &member.public(),
                "maple",
                &[],
                &consent,
                10.0,
            )
            .unwrap();
        store
            .admit_accept(&founder, &member.public().to_string(), 11.0)
            .unwrap();
        record.body.relays = vec![URL.into()];
        record.body.version += 1;
        let record = fleet::sign(record.body, fleet::Signer::Founder, &founder);
        store.store_record(&record).unwrap();
        (store, founder, member)
    }

    struct Answers {
        unavailable: AtomicBool,
        refused: AtomicBool,
        calls: Mutex<Vec<(RelayMethod, String, Vec<SignedRecord>)>>,
    }
    impl Answers {
        fn new() -> Self {
            Self {
                unavailable: AtomicBool::new(false),
                refused: AtomicBool::new(false),
                calls: Mutex::new(vec![]),
            }
        }
    }
    impl RelayTransport for Answers {
        fn send(
            &self,
            method: RelayMethod,
            url: &str,
            body: Vec<u8>,
        ) -> Result<(u16, Vec<u8>), &'static str> {
            let records = match method {
                RelayMethod::Post => {
                    serde_json::from_slice::<serde_json::Value>(&body).unwrap()["records"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|record| serde_json::from_value(record.clone()).unwrap())
                        .collect()
                }
                RelayMethod::Put => vec![],
            };
            self.calls
                .lock()
                .unwrap()
                .push((method, url.into(), records));
            if self.unavailable.swap(false, Ordering::SeqCst) {
                return Err("private transport error");
            }
            let calls = self.calls.lock().unwrap();
            let (_, _, records) = calls.last().unwrap();
            let result = match method {
                RelayMethod::Put => serde_json::json!({"registered": true}),
                RelayMethod::Post => serde_json::json!({"results": records.iter().map(|record| {
                    if self.refused.load(Ordering::SeqCst) && matches!(&record.body, RecordBody::Removal { signer, subject, .. } if signer == subject) {
                        "refused: missing introduction"
                    } else { "applied" }
                }).collect::<Vec<_>>() }),
            };
            Ok((200, serde_json::to_vec(&result).unwrap()))
        }
    }

    #[test]
    fn not_registered_relay_is_reported() {
        struct Missing;
        impl RelayTransport for Missing {
            fn send(
                &self,
                _: RelayMethod,
                _: &str,
                _: Vec<u8>,
            ) -> Result<(u16, Vec<u8>), &'static str> {
                Ok((404, vec![]))
            }
        }
        let temp = Temp::new();
        let (mut store, _, _) = founder_store(&temp);
        let id = store.fleet().unwrap().unwrap().body.id;
        let missing = push_once(
            &mut store,
            &id,
            &Missing,
            100.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        assert_eq!(missing, 1);
        assert!(store.relay_push_due(100.0).unwrap().is_empty());
    }

    #[test]
    fn unavailable_relay_retries_only_after_its_backoff() {
        let temp = Temp::new();
        let (mut store, founder, member) = founder_store(&temp);
        let id = store.fleet().unwrap().unwrap().body.id;
        store
            .remove(&founder, &member.public().to_string(), 12.0)
            .unwrap();
        let transport = Answers::new();
        transport.unavailable.store(true, Ordering::SeqCst);
        push_once(
            &mut store,
            &id,
            &transport,
            100.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        assert_eq!(transport.calls.lock().unwrap().len(), 1);
        assert!(store.relay_push_due(100.5).unwrap().is_empty());
        push_once(
            &mut store,
            &id,
            &transport,
            100.5,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        assert_eq!(transport.calls.lock().unwrap().len(), 1);
        assert_eq!(store.relay_push_due(101.0).unwrap()[0].records.len(), 2);
        push_once(
            &mut store,
            &id,
            &transport,
            101.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        assert_eq!(transport.calls.lock().unwrap().len(), 2);
        assert!(store.relay_push_due(101.0).unwrap().is_empty());
    }

    #[test]
    fn refused_leave_is_sent_again_then_removed_when_taken() {
        let temp = Temp::new();
        let (mut store, founder, member) = founder_store(&temp);
        let id = store.fleet().unwrap().unwrap().body.id;
        let leave = membership::sign(
            RecordBody::Removal {
                fleet: id.clone(),
                signer: member.public().to_string(),
                counter: 1,
                subject: member.public().to_string(),
            },
            &member,
        );
        store
            .apply(&founder.public(), "garden", &leave, 12.0)
            .unwrap();
        let transport = Answers::new();
        transport.refused.store(true, Ordering::SeqCst);
        push_once(
            &mut store,
            &id,
            &transport,
            100.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        let due = store.relay_push_due(100.0).unwrap();
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].records.len(), 1);
        assert_eq!(due[0].records[0].1, leave);
        push_once(
            &mut store,
            &id,
            &transport,
            100.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        assert_eq!(transport.calls.lock().unwrap().len(), 2);
        assert!(store.relay_push_due(100.5).unwrap().is_empty());
        transport.refused.store(false, Ordering::SeqCst);
        push_once(
            &mut store,
            &id,
            &transport,
            101.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        assert_eq!(transport.calls.lock().unwrap().len(), 3);
        assert!(store.relay_push_due(101.0).unwrap().is_empty());
    }

    #[test]
    fn unreachable_put_skips_post_until_the_next_pass() {
        let temp = Temp::new();
        let (mut store, founder, _) = founder_store(&temp);
        let mut record = store.fleet().unwrap().unwrap();
        let id = record.body.id.clone();
        record.body.version += 1;
        store
            .store_record(&fleet::sign(record.body, fleet::Signer::Founder, &founder))
            .unwrap();
        let transport = Answers::new();
        transport.unavailable.store(true, Ordering::SeqCst);
        push_once(
            &mut store,
            &id,
            &transport,
            100.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        let calls = transport.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert!(matches!(calls[0].0, RelayMethod::Put));
        drop(calls);
        push_once(
            &mut store,
            &id,
            &transport,
            101.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        let calls = transport.calls.lock().unwrap();
        assert_eq!(calls.len(), 3);
        assert!(matches!(calls[1].0, RelayMethod::Put));
        assert!(matches!(calls[2].0, RelayMethod::Post));
        assert!(store.relay_push_due(101.0).unwrap().is_empty());
    }

    #[cfg(feature = "relay")]
    #[tokio::test]
    async fn pushed_removal_disconnects_an_active_relay_member() {
        use crate::{
            network_rule::registration_proof,
            relay_client,
            relay_test_support::{LoopbackTransport, network::*},
        };
        let temp = Temp::new();
        let registry = temp.registry();
        let (mut store, founder, member) = founder_store(&temp);
        let record = store.fleet().unwrap().unwrap();
        let id = record.body.id.clone();
        let history = store.relay_history().unwrap();
        let token = registry
            .mint_token(600, now(), crate::relay::Limits::DEFAULT)
            .unwrap();
        let server = server(registry.clone(), Some(URL.into())).await;
        let addr = server.http_addr().unwrap();
        let proof = registration_proof(&founder, URL, &id, &token);
        tokio::task::spawn_blocking(move || {
            relay_client::register(
                &LoopbackTransport { addr },
                URL,
                &token,
                &record,
                &history,
                &proof,
            )
        })
        .await
        .unwrap()
        .unwrap();
        let mut connection = connect(addr, member.clone()).await.unwrap();
        store
            .remove(&founder, &member.public().to_string(), 12.0)
            .unwrap();
        let id_copy = id.clone();
        let store = tokio::task::spawn_blocking(move || {
            push_once(
                &mut store,
                &id_copy,
                &LoopbackTransport { addr },
                now() as f64,
                &mut || 0.0,
                RelayBackoff::default(),
            )
            .unwrap();
            store
        })
        .await
        .unwrap();
        assert_closed(&mut connection).await;
        assert!(!registry.allows(&member.public()));
        assert!(connect(addr, member).await.is_err());
        assert!(store.relay_push_due(now() as f64).unwrap().is_empty());
        server.shutdown().await.unwrap();
    }
    #[cfg(feature = "relay")]
    fn now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }
}
