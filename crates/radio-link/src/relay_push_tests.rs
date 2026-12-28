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

    struct OutAnswers {
        status: u16,
        calls: Mutex<Vec<(String, serde_json::Value)>>,
    }

    impl RelayTransport for OutAnswers {
        fn send(
            &self,
            _: RelayMethod,
            url: &str,
            body: Vec<u8>,
        ) -> Result<(u16, Vec<u8>), &'static str> {
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            self.calls.lock().unwrap().push((url.into(), body.clone()));
            if url.ends_with("/out") {
                if self.status == 404 {
                    return Ok((404, b"Not Found".to_vec()));
                }
                return Ok((
                    200,
                    serde_json::to_vec(&serde_json::json!({
                        "version": body["body"]["version"]
                    }))
                    .unwrap(),
                ));
            }
            let answer = if url.ends_with("/records") {
                serde_json::json!({"results": body["records"].as_array().unwrap().iter()
                    .map(|_| "applied").collect::<Vec<_>>()})
            } else {
                serde_json::json!({"registered": true})
            };
            Ok((200, serde_json::to_vec(&answer).unwrap()))
        }
    }

    #[test]
    fn out_push_follows_records_and_sends_a_changed_list_once() {
        use crate::{
            fleet_db::Role,
            moderation::{self, Act, ModerationBody},
        };
        let temp = Temp::new();
        let (mut store, founder, member) = founder_store(&temp);
        let index = FleetDb::open(&temp.0.join("index.db")).unwrap();
        let id = store.fleet().unwrap().unwrap().body.id;
        let moderator = iroh::SecretKey::generate();
        let (code, _) = store
            .create_network_code(&founder, None, None, None, 12.0)
            .unwrap();
        let consent =
            membership::consent(&moderator, &id, &founder.public().to_string(), "cedar", &[]);
        store
            .admit_network(
                &founder,
                &code,
                &moderator.public(),
                "cedar",
                &[],
                &consent,
                12.0,
            )
            .unwrap();
        store
            .admit_accept(&founder, &moderator.public().to_string(), 12.0)
            .unwrap();
        store
            .change_role(
                &founder,
                &moderator.public().to_string(),
                Role::Moderator,
                true,
            )
            .unwrap();
        let record = moderation::sign(
            ModerationBody::new(
                id.clone(),
                moderator.public().to_string(),
                Act::Remove {
                    subject: member.public().to_string(),
                },
            )
            .unwrap(),
            &moderator,
        );
        store
            .apply_moderation(&record, &moderator.public())
            .unwrap();
        let transport = OutAnswers {
            status: 200,
            calls: Mutex::new(vec![]),
        };
        push_marked(
            &mut store,
            &index,
            &id,
            &transport,
            100.0,
            101.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        assert_eq!(transport.calls.lock().unwrap().len(), 2);
        push_out_marked(
            &mut store,
            &index,
            &id,
            &founder,
            &transport,
            100.0,
            101.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        {
            let calls = transport.calls.lock().unwrap();
            assert_eq!(calls.len(), 3);
            assert!(calls[1].0.ends_with("/records"));
            assert!(calls[2].0.ends_with("/out"));
            let list: crate::relay_out::OutList =
                serde_json::from_value(calls[2].1.clone()).unwrap();
            list.verify(&founder.public().to_string()).unwrap();
            assert_eq!(list.body.out, vec![member.public().to_string()]);
            assert_eq!(list.body.version, 1);
            assert_eq!(list.body.relay, URL);
        }
        push_out_marked(
            &mut store,
            &index,
            &id,
            &founder,
            &transport,
            101.0,
            102.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        assert_eq!(transport.calls.lock().unwrap().len(), 3);
        store
            .change_role(
                &founder,
                &member.public().to_string(),
                Role::Moderator,
                true,
            )
            .unwrap();
        push_marked(
            &mut store,
            &index,
            &id,
            &transport,
            102.0,
            103.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        push_out_marked(
            &mut store,
            &index,
            &id,
            &founder,
            &transport,
            102.0,
            103.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        let calls = transport.calls.lock().unwrap();
        assert_eq!(calls.len(), 5);
        let list: crate::relay_out::OutList = serde_json::from_value(calls[4].1.clone()).unwrap();
        assert!(list.body.out.is_empty());
        assert_eq!(list.body.version, 2);
    }

    #[test]
    fn a_record_change_resends_the_nonempty_list_after_the_record_once() {
        let temp = Temp::new();
        let (mut store, founder, member) = founder_store(&temp);
        let index = FleetDb::open(&temp.0.join("index.db")).unwrap();
        let id = store.fleet().unwrap().unwrap().body.id;
        store
            .moderate(
                &founder,
                crate::moderation::Act::Remove {
                    subject: member.public().to_string(),
                },
            )
            .unwrap();
        let transport = OutAnswers {
            status: 200,
            calls: Mutex::new(vec![]),
        };
        let push = |store: &mut FleetDb, records: bool| {
            if records {
                push_marked(
                    store,
                    &index,
                    &id,
                    &transport,
                    100.0,
                    101.0,
                    &mut || 0.0,
                    RelayBackoff::default(),
                )
                .unwrap();
            }
            push_out_marked(
                store,
                &index,
                &id,
                &founder,
                &transport,
                100.0,
                101.0,
                &mut || 0.0,
                RelayBackoff::default(),
            )
            .unwrap();
        };
        push(&mut store, true);
        transport.calls.lock().unwrap().clear();
        let record = store
            .relay_record(&founder, vec![URL.into()], vec![])
            .unwrap();
        store.store_record(&record).unwrap();
        push(&mut store, false);
        assert!(transport.calls.lock().unwrap().is_empty());
        push(&mut store, true);
        push(&mut store, true);
        let calls = transport.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert!(!calls[0].0.ends_with("/out"));
        assert!(calls[1].0.ends_with("/out"));
        let list: crate::relay_out::OutList = serde_json::from_value(calls[1].1.clone()).unwrap();
        assert_eq!(list.body.out, vec![member.public().to_string()]);
        assert_eq!(list.body.epoch, record.body.epoch);
        assert_eq!(list.body.record, record.body.version);
        let notice = crate::relay_out::Notice {
            network: id,
            epoch: list.body.epoch,
            record: list.body.record,
            signature: list.body.notices[0].clone(),
        };
        assert_eq!(
            notice.verify(&member.public().to_string(), &founder.public().to_string()),
            Ok(())
        );
    }

    #[cfg(feature = "relay")]
    struct LostOutReply {
        registry: crate::relay::Registry,
        lose_reply: AtomicBool,
        lists: Mutex<Vec<crate::relay_out::OutList>>,
    }

    #[cfg(feature = "relay")]
    impl RelayTransport for LostOutReply {
        fn send(
            &self,
            _: RelayMethod,
            _: &str,
            body: Vec<u8>,
        ) -> Result<(u16, Vec<u8>), &'static str> {
            let list: crate::relay_out::OutList = serde_json::from_slice(&body).unwrap();
            let (answer, _) = self
                .registry
                .update_out(URL, &list.body.network, &list, 100)
                .unwrap();
            self.lists.lock().unwrap().push(list);
            if self.lose_reply.swap(false, Ordering::SeqCst) {
                return Err("the reply was lost");
            }
            let (status, version) = match answer {
                crate::relay_client::OutAnswer::Taken(version) => (200, version),
                crate::relay_client::OutAnswer::NotNewer(version) => (409, version),
                _ => panic!("unexpected list answer"),
            };
            Ok((
                status,
                serde_json::to_vec(&serde_json::json!({"version": version})).unwrap(),
            ))
        }
    }

    #[cfg(feature = "relay")]
    #[test]
    fn a_lost_out_reply_still_sends_an_empty_list_when_the_removal_lapses() {
        uncertain_out_reply(false);
    }

    #[cfg(feature = "relay")]
    #[test]
    fn an_out_send_without_done_survives_reopening_when_the_removal_lapses() {
        uncertain_out_reply(true);
    }

    #[cfg(feature = "relay")]
    fn uncertain_out_reply(reopen: bool) {
        fn record_taken(store: &mut FleetDb) {
            let sent = store.relay_push_due(100.0).unwrap().remove(0);
            store
                .relay_push_done(
                    URL,
                    &sent,
                    &crate::relay_client::PushOutcome {
                        put: Some(Ok(crate::relay_client::PutAnswer::Taken)),
                        post: None,
                    },
                    100.0,
                    0.0,
                    RelayBackoff::default(),
                )
                .unwrap();
        }
        use crate::{
            fleet_db::Role,
            moderation::{self, Act, ModerationBody},
            network_rule::registration_proof,
        };
        let temp = Temp::new();
        let (mut store, founder, member) = founder_store(&temp);
        let index = FleetDb::open(&temp.0.join("index.db")).unwrap();
        let moderator = iroh::SecretKey::generate();
        let id = store.fleet().unwrap().unwrap().body.id;
        let (code, _) = store
            .create_network_code(&founder, None, None, None, 12.0)
            .unwrap();
        let consent =
            membership::consent(&moderator, &id, &founder.public().to_string(), "cedar", &[]);
        store
            .admit_network(
                &founder,
                &code,
                &moderator.public(),
                "cedar",
                &[],
                &consent,
                12.0,
            )
            .unwrap();
        store
            .admit_accept(&founder, &moderator.public().to_string(), 12.0)
            .unwrap();
        store
            .change_role(
                &founder,
                &moderator.public().to_string(),
                Role::Moderator,
                true,
            )
            .unwrap();
        let record = store.fleet().unwrap().unwrap();
        let id = record.body.id.clone();
        let registry = temp.registry();
        let token = registry
            .mint_token(600, 100, crate::relay::Limits::DEFAULT)
            .unwrap();
        registry
            .register(
                URL,
                &token,
                &record,
                &store.relay_history().unwrap(),
                &registration_proof(&founder, URL, &id, &token),
                100,
            )
            .unwrap();
        record_taken(&mut store);
        let removal = moderation::sign(
            ModerationBody::new(
                id.clone(),
                moderator.public().to_string(),
                Act::Remove {
                    subject: member.public().to_string(),
                },
            )
            .unwrap(),
            &moderator,
        );
        store
            .apply_moderation(&removal, &moderator.public())
            .unwrap();
        let transport = LostOutReply {
            registry,
            lose_reply: AtomicBool::new(true),
            lists: Mutex::new(vec![]),
        };
        if reopen {
            let sent = store.relay_out_due(100.0).unwrap().remove(0);
            store.relay_out_sending(&sent.relay).unwrap();
            let list = crate::relay_out::sign(
                &id,
                &sent.relay,
                sent.version,
                sent.out,
                sent.epoch,
                sent.record,
                &founder,
            );
            assert!(crate::relay_client::put_out(&transport, URL, &list).is_err());
            drop(store);
            store = FleetDb::open_existing(&temp.0.join("store.db")).unwrap();
        } else {
            push_out_marked(
                &mut store,
                &index,
                &id,
                &founder,
                &transport,
                100.0,
                101.0,
                &mut || 0.0,
                RelayBackoff::default(),
            )
            .unwrap();
        }
        assert!(!transport.registry.allows(&member.public()));
        store
            .change_role(
                &founder,
                &member.public().to_string(),
                Role::Moderator,
                true,
            )
            .unwrap();
        let record = store.fleet().unwrap().unwrap();
        transport
            .registry
            .update_record(URL, &id, &record, 100)
            .unwrap();
        record_taken(&mut store);
        push_out_marked(
            &mut store,
            &index,
            &id,
            &founder,
            &transport,
            102.0,
            103.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        push_out_marked(
            &mut store,
            &index,
            &id,
            &founder,
            &transport,
            104.0,
            105.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        let lists = transport.lists.lock().unwrap();
        assert_eq!(lists.len(), 3);
        assert!(lists[1..].iter().all(|list| list.body.out.is_empty()));
        assert!(transport.registry.allows(&member.public()));
        assert!(store.relay_out_due(104.0).unwrap().is_empty());
    }

    #[test]
    fn ordinary_founder_with_nobody_out_makes_no_list_request() {
        let temp = Temp::new();
        let (mut store, founder, _) = founder_store(&temp);
        let index = FleetDb::open(&temp.0.join("index.db")).unwrap();
        let id = store.fleet().unwrap().unwrap().body.id;
        let transport = OutAnswers {
            status: 200,
            calls: Mutex::new(vec![]),
        };
        push_out_marked(
            &mut store,
            &index,
            &id,
            &founder,
            &transport,
            100.0,
            101.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        assert!(transport.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn older_relays_retry_lists_in_an_hour_while_records_still_go() {
        use crate::moderation::Act;
        let temp = Temp::new();
        let (mut store, founder, member) = founder_store(&temp);
        let index = FleetDb::open(&temp.0.join("index.db")).unwrap();
        let id = store.fleet().unwrap().unwrap().body.id;
        store
            .moderate(
                &founder,
                Act::Remove {
                    subject: member.public().to_string(),
                },
            )
            .unwrap();
        let transport = OutAnswers {
            status: 404,
            calls: Mutex::new(vec![]),
        };
        push_out_marked(
            &mut store,
            &index,
            &id,
            &founder,
            &transport,
            100.0,
            101.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        assert_eq!(transport.calls.lock().unwrap().len(), 1);
        push_marked(
            &mut store,
            &index,
            &id,
            &transport,
            101.0,
            102.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        assert_eq!(transport.calls.lock().unwrap().len(), 2);
        push_out_marked(
            &mut store,
            &index,
            &id,
            &founder,
            &transport,
            3699.0,
            3700.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        assert_eq!(transport.calls.lock().unwrap().len(), 2);
        push_out_marked(
            &mut store,
            &index,
            &id,
            &founder,
            &transport,
            3700.0,
            3701.0,
            &mut || 0.0,
            RelayBackoff::default(),
        )
        .unwrap();
        let calls = transport.calls.lock().unwrap();
        assert_eq!(calls.len(), 3);
        assert!(calls[0].0.ends_with("/out"));
        assert!(calls[1].0.ends_with("/records"));
        assert!(calls[2].0.ends_with("/out"));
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
