use super::*;
use crate::network_rule::{self, registration_proof};
use crate::{
    fleet::{self, FleetRecord, Signer},
    membership::{self, RecordBody, SignedRecord},
};

const URL: &str = "https://relay.example";
struct Fixture {
    path: PathBuf,
    registry: Registry,
    founder: iroh::SecretKey,
    recovery: iroh::SecretKey,
    record: FleetRecord,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "radio-register-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let registry = Registry::open(&path).unwrap();
        let founder = iroh::SecretKey::generate();
        let (mut record, recovery) =
            fleet::found_network(&founder, &fleet::new_network_id().unwrap(), "test-network")
                .unwrap();
        record.body.relays = vec![URL.into()];
        record = fleet::sign(record.body, Signer::Founder, &founder);
        Self {
            path,
            registry,
            founder,
            recovery,
            record,
        }
    }
    fn register(&self, history: &[SignedRecord]) -> Result<usize, Refusal> {
        self.register_with_limits(history, Limits::DEFAULT)
    }
    fn register_with_limits(
        &self,
        history: &[SignedRecord],
        limits: Limits,
    ) -> Result<usize, Refusal> {
        let token = self.registry.mint_token(60, 100, limits).unwrap();
        self.registry.register(
            URL,
            &token,
            &self.record,
            &crate::relay_test_support::single_history(&self.record, history),
            &registration_proof(&self.founder, URL, &self.record.body.id, &token),
            100,
        )
    }
    fn intro(
        &self,
        inviter: &iroh::SecretKey,
        newcomer: &iroh::SecretKey,
        counter: u64,
    ) -> SignedRecord {
        let fleet = &self.record.body.id;
        let inviter_id = inviter.public().to_string();
        membership::sign(
            RecordBody::Introduction {
                fleet: fleet.clone(),
                inviter: inviter_id.clone(),
                counter,
                newcomer: newcomer.public().to_string(),
                name: "computer".into(),
                addrs: vec![],
                consent: membership::consent(newcomer, fleet, &inviter_id, "computer", &[]),
            },
            inviter,
        )
    }
    fn removal(
        &self,
        signer: &iroh::SecretKey,
        subject: &iroh::SecretKey,
        counter: u64,
    ) -> SignedRecord {
        membership::sign(
            RecordBody::Removal {
                fleet: self.record.body.id.clone(),
                signer: signer.public().to_string(),
                counter,
                subject: subject.public().to_string(),
            },
            signer,
        )
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn forged_history_preserves_the_token_and_writes_nothing() {
    let f = Fixture::new();
    let token = f
        .registry
        .mint_token(60, 100, crate::relay::Limits::DEFAULT)
        .unwrap();
    let mut intro = f.intro(&f.founder, &iroh::SecretKey::generate(), 1);
    intro.signature = "00".repeat(64);
    assert_eq!(
        f.registry.register(
            URL,
            &token,
            &f.record,
            &crate::relay_test_support::single_history(&f.record, &[intro]),
            &registration_proof(&f.founder, URL, &f.record.body.id, &token),
            100
        ),
        Err(Refusal::BadRequest("the history does not replay"))
    );
    assert_eq!(f.registry.live_tokens(100).unwrap(), 1);
    assert!(f.registry.networks().is_empty());
    assert!(!f.path.join(format!("{}.json", f.record.body.id)).exists());
}

#[test]
fn duplicate_records_are_already_and_do_not_write() {
    let f = Fixture::new();
    f.register(&[]).unwrap();
    let intro = f.intro(&f.founder, &iroh::SecretKey::generate(), 1);
    assert_eq!(
        f.registry
            .apply_records(&f.record.body.id, std::slice::from_ref(&intro), 100)
            .unwrap()
            .0,
        vec![RecordOutcome::Applied]
    );
    let path = f.path.join(format!("{}.json", f.record.body.id));
    let bytes = fs::read(&path).unwrap();
    assert_eq!(
        f.registry
            .apply_records(&f.record.body.id, &[intro], 101)
            .unwrap()
            .0,
        vec![RecordOutcome::Already]
    );
    assert_eq!(bytes, fs::read(path).unwrap());
}

#[test]
fn only_the_inviter_or_founder_removes_a_member() {
    let mut f = Fixture::new();
    let admitter = iroh::SecretKey::generate();
    f.record.body.admitters.push(admitter.public().to_string());
    f.record = fleet::sign(f.record.body.clone(), Signer::Founder, &f.founder);
    let member = iroh::SecretKey::generate();
    f.register(&[
        f.intro(&f.founder, &admitter, 1),
        f.intro(&f.founder, &member, 2),
    ])
    .unwrap();
    let outcomes = f
        .registry
        .apply_records(
            &f.record.body.id,
            &[
                f.removal(&admitter, &member, 1),
                f.removal(&f.founder, &member, 3),
            ],
            100,
        )
        .unwrap();
    assert!(matches!(outcomes.0[0], RecordOutcome::Refused(_)));
    assert_eq!(outcomes.0[1], RecordOutcome::Applied);
    assert_eq!(outcomes.1, vec![member.public()]);
    assert!(!f.registry.allows(&member.public()));
    assert!(f.registry.allows(&admitter.public()));
}

#[test]
fn spent_and_expired_tokens_cannot_register() {
    let f = Fixture::new();
    let token = f
        .registry
        .mint_token(60, 100, crate::relay::Limits::DEFAULT)
        .unwrap();
    f.registry
        .register(
            URL,
            &token,
            &f.record,
            &crate::relay_test_support::single_history(&f.record, &[]),
            &registration_proof(&f.founder, URL, &f.record.body.id, &token),
            100,
        )
        .unwrap();
    let (mut other, _) = fleet::found_network(
        &f.founder,
        &fleet::new_network_id().unwrap(),
        "other-network",
    )
    .unwrap();
    other.body.relays = vec![URL.into()];
    other = fleet::sign(other.body, Signer::Founder, &f.founder);
    assert_eq!(
        f.registry.register(
            URL,
            &token,
            &other,
            &crate::relay_test_support::single_history(&other, &[]),
            &registration_proof(&f.founder, URL, &other.body.id, &token),
            100
        ),
        Err(Refusal::Forbidden("not a live token"))
    );
    let expired = f
        .registry
        .mint_token(60, 100, crate::relay::Limits::DEFAULT)
        .unwrap();
    assert_eq!(
        f.registry.register(
            URL,
            &expired,
            &other,
            &crate::relay_test_support::single_history(&other, &[]),
            &registration_proof(&f.founder, URL, &other.body.id, &expired),
            160
        ),
        Err(Refusal::Forbidden("not a live token"))
    );
}

#[test]
fn the_record_must_name_this_relay_before_spending() {
    let f = Fixture::new();
    let token = f
        .registry
        .mint_token(60, 100, crate::relay::Limits::DEFAULT)
        .unwrap();
    assert_eq!(
        f.registry.register(
            "https://other.example",
            &token,
            &f.record,
            &crate::relay_test_support::single_history(&f.record, &[]),
            &registration_proof(
                &f.founder,
                "https://other.example",
                &f.record.body.id,
                &token
            ),
            100
        ),
        Err(Refusal::Forbidden("the record does not name this relay"))
    );
    assert_eq!(f.registry.live_tokens(100).unwrap(), 1);
}

#[test]
fn stale_updates_change_nothing() {
    let f = Fixture::new();
    f.register(&[]).unwrap();
    let path = f.path.join(format!("{}.json", f.record.body.id));
    let bytes = fs::read(&path).unwrap();
    assert_eq!(
        f.registry
            .update_record(URL, &f.record.body.id, &f.record, 100),
        Err(Refusal::BadRequest("the fleet record is not newer"))
    );
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn removed_keys_never_return() {
    let f = Fixture::new();
    let member = iroh::SecretKey::generate();
    f.register(&[
        f.intro(&f.founder, &member, 1),
        f.removal(&f.founder, &member, 2),
    ])
    .unwrap();
    assert_eq!(
        f.registry
            .apply_records(&f.record.body.id, &[f.intro(&f.founder, &member, 3)], 100)
            .map(|(outcomes, _)| outcomes),
        Ok(vec![RecordOutcome::Refused(
            "the computer is already known"
        )])
    );
    assert!(!f.registry.allows(&member.public()));
}

#[test]
fn held_removals_win_when_the_inviter_introduces() {
    let mut f = Fixture::new();
    let admitter = iroh::SecretKey::generate();
    let member = iroh::SecretKey::generate();
    f.record.body.admitters.push(admitter.public().to_string());
    f.record = fleet::sign(f.record.body.clone(), Signer::Founder, &f.founder);
    f.register(&[f.intro(&f.founder, &admitter, 1)]).unwrap();
    assert_eq!(
        f.registry
            .apply_records(
                &f.record.body.id,
                &[
                    f.removal(&admitter, &member, 1),
                    f.intro(&admitter, &member, 2)
                ],
                100
            )
            .unwrap()
            .0,
        vec![RecordOutcome::Applied; 2]
    );
    assert!(!f.registry.allows(&member.public()));
    let reopened = Registry::open_existing(&f.path).unwrap();
    assert_eq!(
        reopened
            .apply_records(&f.record.body.id, &[f.intro(&admitter, &member, 3)], 100)
            .unwrap()
            .0,
        vec![RecordOutcome::Refused("the computer is already known")]
    );
}

#[test]
fn hourly_admissions_are_capped_but_history_is_exempt() {
    let mut f = Fixture::new();
    let admitter = iroh::SecretKey::generate();
    f.record.body.admitters.push(admitter.public().to_string());
    f.record = fleet::sign(f.record.body.clone(), Signer::Founder, &f.founder);
    let mut history = vec![f.intro(&f.founder, &admitter, 1)];
    history.extend(
        (1..=1001).map(|counter| f.intro(&admitter, &iroh::SecretKey::generate(), counter)),
    );
    assert_eq!(
        f.register_with_limits(
            &history,
            Limits {
                members: 2000,
                ..Limits::DEFAULT
            }
        ),
        Ok(1003)
    );
    let mut other = Fixture::new();
    let other_admitter = iroh::SecretKey::generate();
    other
        .record
        .body
        .admitters
        .push(other_admitter.public().to_string());
    other.record = fleet::sign(other.record.body.clone(), Signer::Founder, &other.founder);
    other
        .register_with_limits(
            &[other.intro(&other.founder, &other_admitter, 1)],
            Limits {
                members: 2000,
                ..Limits::DEFAULT
            },
        )
        .unwrap();
    for chunk in history[1..].chunks(250) {
        let records: Vec<_> = chunk
            .iter()
            .map(|record| {
                other.intro(
                    &other_admitter,
                    &iroh::SecretKey::generate(),
                    record.counter(),
                )
            })
            .collect();
        let outcomes = other
            .registry
            .apply_records(&other.record.body.id, &records, 0)
            .unwrap()
            .0;
        if records.last().unwrap().counter() == 1001 {
            assert_eq!(
                outcomes,
                vec![RecordOutcome::Refused(
                    "too many admissions from that computer this hour"
                )]
            );
        } else {
            assert!(
                outcomes
                    .iter()
                    .all(|outcome| *outcome == RecordOutcome::Applied)
            );
        }
    }
}

#[test]
fn registered_state_survives_reopen_and_old_files_still_admit() {
    let f = Fixture::new();
    let member = iroh::SecretKey::generate();
    let intro = f.intro(&f.founder, &member, 1);
    f.register(std::slice::from_ref(&intro)).unwrap();
    let reopened = Registry::open_existing(&f.path).unwrap();
    assert!(reopened.allows(&member.public()));
    assert_eq!(
        reopened
            .apply_records(&f.record.body.id, &[intro], 100)
            .unwrap()
            .0,
        vec![RecordOutcome::Already]
    );
    let data = reopened.state.read().unwrap().data[&f.record.body.id].clone();
    assert_eq!(
        data.inviters[&member.public().to_string()],
        f.founder.public().to_string()
    );
    assert_eq!(data.record, Some(f.record.clone()));
    let legacy = fleet::new_network_id().unwrap();
    f.registry
        .admit(&legacy, &[member.public().to_string()])
        .unwrap();
    let reopened = Registry::open_existing(&f.path).unwrap();
    assert!(reopened.allows(&member.public()));
    assert_eq!(
        reopened.apply_records(&legacy, &[], 100),
        Ok((vec![], vec![]))
    );
}

#[test]
fn overlapping_or_forged_network_files_are_unreadable() {
    for forged in [false, true] {
        let f = Fixture::new();
        f.register(&[]).unwrap();
        let path = f.path.join(format!("{}.json", f.record.body.id));
        let mut data: Network = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        if forged {
            data.record.as_mut().unwrap().signature = "00".repeat(64);
        } else {
            data.removed.insert(f.founder.public().to_string());
        }
        fs::write(path, serde_json::to_vec(&data).unwrap()).unwrap();
        let reopened = Registry::open_existing(&f.path).unwrap();
        assert!(!reopened.allows(&f.founder.public()));
        assert_eq!(
            reopened.unreadable(),
            vec![format!("{}.json", f.record.body.id)]
        );
    }
}

#[tokio::test]
async fn timed_out_requests_still_disconnect_removed_members() {
    use futures_lite::StreamExt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let f = Fixture::new();
    f.register(&[]).unwrap();
    let server = serve_with(
        RelayOptions {
            per_ip: crate::relay::PER_IP_DEFAULT,
            url: Some(URL.into()),
            http: "127.0.0.1:0".parse().unwrap(),
            tls: None,
        },
        f.registry.clone(),
        std::time::Duration::from_millis(200),
    )
    .await
    .unwrap();
    let url = format!("http://{}", server.http_addr().unwrap())
        .parse::<iroh::RelayUrl>()
        .unwrap();
    let mut client = iroh_relay::client::ClientBuilder::new(
        url,
        f.founder.clone(),
        iroh::dns::DnsResolver::new(),
    )
    .tls_client_config(
        iroh_relay::tls::CaTlsConfig::default()
            .client_config(Arc::new(rustls::crypto::ring::default_provider()))
            .unwrap(),
    )
    .connect()
    .await
    .unwrap();
    // Queue the blocking mutation until the HTTP establishment deadline has passed.
    let registry = f.registry.clone();
    let (locked, locked_rx) = std::sync::mpsc::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    let writer = std::thread::spawn(move || {
        let _guard = registry.writers.lock().unwrap();
        locked.send(()).unwrap();
        let _ = release_rx.recv();
    });
    locked_rx.recv().unwrap();
    let body = serde_json::json!({"records":[f.removal(&f.founder, &f.founder, 1)]}).to_string();
    let mut stream = tokio::net::TcpStream::connect(server.http_addr().unwrap())
        .await
        .unwrap();
    let request = format!(
        "POST /radio/v1/networks/{}/records HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        f.record.body.id,
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = vec![];
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        stream.read_to_end(&mut response),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(response.is_empty(), "the handler must have timed out");
    release.send(()).unwrap();
    writer.join().unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while f.registry.allows(&f.founder.public()) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let closed = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while let Some(message) = client.next().await {
            if message.is_err() {
                break;
            }
        }
    })
    .await;
    assert!(
        closed.is_ok(),
        "a cancelled HTTP handler must not lose disconnections"
    );
    server.shutdown().await.unwrap();
}

#[test]
fn strangers_cannot_hold_leaves_live_or_in_replay() {
    let f = Fixture::new();
    let stranger = iroh::SecretKey::generate();
    let leave = f.removal(&stranger, &stranger, 1);
    assert_eq!(
        f.register(std::slice::from_ref(&leave)),
        Err(Refusal::BadRequest("the signer is not accepted here"))
    );
    f.register(&[]).unwrap();
    assert_eq!(
        f.registry
            .apply_records(&f.record.body.id, &[leave], 100)
            .unwrap()
            .0,
        vec![RecordOutcome::Refused("the signer is not accepted here")]
    );
    let state = f.registry.state.read().unwrap();
    let data = &state.data[&f.record.body.id];
    assert!(data.held.is_empty());
    assert!(data.seen.is_empty());
}

#[test]
fn token_checks_precede_record_history_and_conflict() {
    let f = Fixture::new();
    let bad = "rt1.".to_owned() + &"0".repeat(64);
    let history = vec![f.removal(&f.founder, &f.founder, 1); 4097];
    assert_eq!(
        f.registry.register(
            "https://other.example",
            &bad,
            &f.record,
            &crate::relay_test_support::single_history(&f.record, &history),
            &registration_proof(&f.founder, "https://other.example", &f.record.body.id, &bad),
            100
        ),
        Err(Refusal::Forbidden("not a live token"))
    );
    let mut invalid_chain = crate::relay_test_support::single_history(&f.record, &[]);
    invalid_chain.records.insert(0, f.record.clone());
    assert_eq!(
        f.registry.register(
            URL,
            &bad,
            &f.record,
            &invalid_chain,
            &registration_proof(&f.founder, URL, &f.record.body.id, &bad),
            100,
        ),
        Err(Refusal::Forbidden("not a live token"))
    );
    f.register(&[]).unwrap();
    assert_eq!(
        f.registry.register(
            URL,
            &bad,
            &f.record,
            &crate::relay_test_support::single_history(&f.record, &[]),
            &registration_proof(&f.founder, URL, &f.record.body.id, &bad),
            100
        ),
        Err(Refusal::Forbidden("not a live token"))
    );
}

#[test]
fn invalid_records_and_empty_batches_do_not_take_the_writer_lock() {
    let f = Fixture::new();
    f.register(&[]).unwrap();
    // Poisoning makes an accidental lock observable without hanging the test.
    let registry = f.registry.clone();
    let _ = std::thread::spawn(move || {
        let _guard = registry.writers.lock().unwrap();
        panic!("poison the writer lock");
    })
    .join();
    assert_eq!(
        f.registry.apply_records(&f.record.body.id, &[], 100),
        Ok((vec![], vec![]))
    );
    let mut forged = f.removal(&f.founder, &f.founder, 1);
    forged.signature = "00".repeat(64);
    let phrase = forged.verify().unwrap_err();
    assert_eq!(
        f.registry.apply_records(&f.record.body.id, &[forged], 100),
        Ok((vec![RecordOutcome::Refused(phrase)], vec![]))
    );
    let other = Fixture::new();
    assert_eq!(
        f.registry.apply_records(
            &f.record.body.id,
            &[other.removal(&other.founder, &other.founder, 1)],
            100
        ),
        Ok((
            vec![RecordOutcome::Refused("the record is for another fleet")],
            vec![]
        ))
    );
}

#[test]
fn stranger_batches_do_not_take_the_writer_lock() {
    let f = Fixture::new();
    f.register(&[]).unwrap();
    let stranger = iroh::SecretKey::generate();
    let records: Vec<_> = (1..=256)
        .map(|counter| f.removal(&stranger, &stranger, counter))
        .collect();
    let path = f.path.join(format!("{}.json", f.record.body.id));
    let before = fs::read(&path).unwrap();
    let registry = f.registry.clone();
    let _ = std::thread::spawn(move || {
        let _guard = registry.writers.lock().unwrap();
        panic!("poison the writer lock");
    })
    .join();
    assert_eq!(
        f.registry.apply_records(&f.record.body.id, &records, 100),
        Ok((
            vec![RecordOutcome::Refused("the signer is not accepted here"); 256],
            vec![]
        ))
    );
    let mut forged = f.removal(&f.founder, &f.founder, 1);
    forged.signature = "00".repeat(64);
    let phrase = forged.verify().unwrap_err();
    assert_eq!(
        f.registry
            .apply_records(&f.record.body.id, &[records[0].clone(), forged], 100),
        Ok((
            vec![
                RecordOutcome::Refused("the signer is not accepted here"),
                RecordOutcome::Refused(phrase)
            ],
            vec![]
        ))
    );
    assert_eq!(fs::read(path).unwrap(), before);
    let state = f.registry.state.read().unwrap();
    let data = &state.data[&f.record.body.id];
    assert!(data.held.is_empty());
    assert!(data.seen.is_empty());
}

#[test]
fn seen_records_do_not_get_stranger_batches_under_the_writer_lock() {
    let f = Fixture::new();
    let member = iroh::SecretKey::generate();
    let old = f.intro(&f.founder, &member, 1);
    f.register(std::slice::from_ref(&old)).unwrap();
    let mut records = vec![old];
    records.extend((0..255).map(|_| {
        let stranger = iroh::SecretKey::generate();
        f.removal(&stranger, &stranger, 1)
    }));
    let registry = f.registry.clone();
    let _ = std::thread::spawn(move || {
        let _guard = registry.writers.lock().unwrap();
        panic!("poison the writer lock");
    })
    .join();
    let refused = RecordOutcome::Refused("the signer is not accepted here");
    let mut expected = vec![refused; 256];
    expected[0] = RecordOutcome::Already;
    assert_eq!(
        f.registry.apply_records(&f.record.body.id, &records, 100),
        Ok((expected, vec![]))
    );
}

#[test]
fn seen_leave_still_answers_already() {
    let f = Fixture::new();
    let leave = f.removal(&f.founder, &f.founder, 1);
    assert_eq!(f.register(std::slice::from_ref(&leave)), Ok(0));
    assert_eq!(
        f.registry.apply_records(&f.record.body.id, &[leave], 100),
        Ok((vec![RecordOutcome::Already], vec![]))
    );
}

#[test]
fn stranger_removals_do_not_reveal_tombstones() {
    let f = Fixture::new();
    let removed = iroh::SecretKey::generate();
    f.register(&[f.removal(&f.founder, &removed, 1)]).unwrap();
    let stranger = iroh::SecretKey::generate();
    for subject in [&removed, &iroh::SecretKey::generate()] {
        assert_eq!(
            f.registry
                .apply_records(&f.record.body.id, &[f.removal(&stranger, subject, 1)], 100),
            Ok((
                vec![RecordOutcome::Refused("the signer is not accepted here")],
                vec![]
            ))
        );
    }
}

fn proof(key: &iroh::SecretKey, url: &str, network: &str, token: &str) -> String {
    let hash = token_hash(token);
    let bytes = format!("radio relay registration 1\n{url}\n{network}\n{hash}");
    data_encoding::HEXLOWER.encode(&key.sign(bytes.as_bytes()).to_bytes())
}

#[test]
fn registration_proof_binds_founder_url_network_and_token() {
    let f = Fixture::new();
    let token = f
        .registry
        .mint_token(60, 100, crate::relay::Limits::DEFAULT)
        .unwrap();
    let stranger = iroh::SecretKey::generate();
    for signature in [
        String::new(),
        proof(&stranger, URL, &f.record.body.id, &token),
        proof(
            &f.founder,
            "https://other.example",
            &f.record.body.id,
            &token,
        ),
        proof(&f.founder, URL, &fleet::new_network_id().unwrap(), &token),
        proof(&f.founder, URL, &f.record.body.id, "rt1.other"),
    ] {
        assert_eq!(
            f.registry.register(
                URL,
                &token,
                &f.record,
                &crate::relay_test_support::single_history(&f.record, &[]),
                &signature,
                100
            ),
            Err(Refusal::Forbidden("the registration is not the founder's"))
        );
        assert_eq!(f.registry.live_tokens(100).unwrap(), 1);
        assert!(f.registry.networks().is_empty());
    }
    assert_eq!(
        f.registry.register(
            URL,
            &token,
            &f.record,
            &crate::relay_test_support::single_history(&f.record, &[]),
            &proof(&f.founder, URL, &f.record.body.id, &token),
            100
        ),
        Ok(1)
    );
}

#[test]
fn failed_folder_sync_returns_disconnections_for_records_and_updates() {
    for update in [false, true] {
        let f = Fixture::new();
        f.register(&[]).unwrap();
        f.registry.fail_folder_sync.store(true, Ordering::Relaxed);
        let error = if update {
            let mut body = f.record.body.clone();
            body.version += 1;
            body.relays.clear();
            f.registry
                .update_record(
                    URL,
                    &body.id.clone(),
                    &fleet::sign(body, Signer::Founder, &f.founder),
                    100,
                )
                .unwrap_err()
        } else {
            f.registry
                .apply_records(
                    &f.record.body.id,
                    &[f.removal(&f.founder, &f.founder, 1)],
                    100,
                )
                .unwrap_err()
        };
        assert_eq!(error, Refusal::FolderAfterUpdate(vec![f.founder.public()]));
        assert!(!f.registry.allows(&f.founder.public()));
    }
}

#[test]
fn registration_conflicts_in_memory_and_with_an_unreadable_file() {
    for unreadable in [false, true] {
        let f = Fixture::new();
        if unreadable {
            fs::write(f.path.join(format!("{}.json", f.record.body.id)), b"broken").unwrap();
        } else {
            f.register(&[]).unwrap();
        }
        assert_eq!(f.register(&[]), Err(Refusal::Conflict));
        assert_eq!(f.registry.live_tokens(100).unwrap(), 1);
    }
}

#[test]
fn registration_history_is_bounded_before_replay() {
    let f = Fixture::new();
    assert_eq!(
        f.register(&vec![f.removal(&f.founder, &f.founder, 1); 4097]),
        Err(Refusal::BadRequest("the history is too long"))
    );
    assert_eq!(f.registry.live_tokens(100).unwrap(), 1);
}

#[test]
fn independent_registries_spend_a_shared_token_only_once() {
    let f = Fixture::new();
    let token = f
        .registry
        .mint_token(60, 100, crate::relay::Limits::DEFAULT)
        .unwrap();
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let workers: Vec<_> = (0..2)
        .map(|_| {
            let registry = Registry::open_existing(&f.path).unwrap();
            let token = token.clone();
            let barrier = barrier.clone();
            let mut body = f.record.body.clone();
            body.id = fleet::new_network_id().unwrap();
            let record = fleet::sign(body, Signer::Founder, &f.founder);
            let signature = registration_proof(&f.founder, URL, &record.body.id, &token);
            std::thread::spawn(move || {
                barrier.wait();
                registry.register(
                    URL,
                    &token,
                    &record,
                    &crate::relay_test_support::single_history(&record, &[]),
                    &signature,
                    100,
                )
            })
        })
        .collect();
    let results: Vec<_> = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect();
    assert_eq!(results.iter().filter(|result| **result == Ok(1)).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| **result == Err(Refusal::Forbidden("not a live token")))
            .count(),
        1
    );
    assert_eq!(
        Registry::open_existing(&f.path).unwrap().networks().len(),
        1
    );
}

#[test]
fn removing_one_membership_disconnects_but_still_allows_another_networks_member() {
    let f = Fixture::new();
    let member = iroh::SecretKey::generate();
    f.register(&[f.intro(&f.founder, &member, 1)]).unwrap();
    f.registry
        .admit(
            &fleet::new_network_id().unwrap(),
            &[member.public().to_string()],
        )
        .unwrap();
    let (_, gone) = f
        .registry
        .apply_records(&f.record.body.id, &[f.removal(&f.founder, &member, 2)], 100)
        .unwrap();
    assert_eq!(gone, vec![member.public()]);
    assert!(f.registry.allows(&member.public()));
}

#[test]
fn recovery_updates_keep_the_old_founder_and_add_the_new_one() {
    let f = Fixture::new();
    f.register(&[]).unwrap();
    let new = iroh::SecretKey::generate();
    let mut body = f.record.body.clone();
    body.epoch += 1;
    body.founder = new.public().to_string();
    let record = fleet::sign(body, Signer::Recovery, &f.recovery);
    assert_eq!(
        f.registry.update_record(URL, &record.body.id, &record, 123),
        Ok((true, vec![]))
    );
    assert!(f.registry.allows(&new.public()));
    assert!(f.registry.allows(&f.founder.public()));
    let reopened = Registry::open_existing(&f.path).unwrap();
    assert!(reopened.allows(&new.public()));
    assert!(reopened.allows(&f.founder.public()));
}

#[test]
fn updates_refuse_removed_founders_wrong_ids_and_list_only_networks() {
    let f = Fixture::new();
    let removed = iroh::SecretKey::generate();
    f.register(&[f.removal(&f.founder, &removed, 1)]).unwrap();
    let mut body = f.record.body.clone();
    body.epoch += 1;
    body.founder = removed.public().to_string();
    let record = fleet::sign(body, Signer::Recovery, &f.recovery);
    assert_eq!(
        f.registry.update_record(URL, &record.body.id, &record, 100),
        Err(Refusal::BadRequest("the record names a removed computer"))
    );
    let mut body = f.record.body.clone();
    body.id = fleet::new_network_id().unwrap();
    body.version += 1;
    let record = fleet::sign(body, Signer::Founder, &f.founder);
    assert_eq!(
        f.registry
            .update_record(URL, &f.record.body.id, &record, 100),
        Err(Refusal::BadRequest("the fleet record is for another fleet"))
    );
    f.registry
        .admit(&record.body.id, &[f.founder.public().to_string()])
        .unwrap();
    assert_eq!(
        f.registry.update_record(URL, &record.body.id, &record, 100),
        Err(Refusal::NotFound)
    );
}

#[test]
fn malformed_registration_tokens_do_not_take_the_writer_lock() {
    let f = Fixture::new();
    let registry = f.registry.clone();
    let _ = std::thread::spawn(move || {
        let _guard = registry.writers.lock().unwrap();
        panic!("poison the writer lock");
    })
    .join();
    assert_eq!(
        f.registry.register(
            URL,
            "invalid",
            &f.record,
            &crate::relay_test_support::single_history(&f.record, &[]),
            "",
            100
        ),
        Err(Refusal::Forbidden("not a live token"))
    );
}

#[test]
fn accepted_admitters_can_hold_unknown_removals_live_and_in_replay() {
    for replay in [false, true] {
        let mut f = Fixture::new();
        let admitter = iroh::SecretKey::generate();
        let unknown = iroh::SecretKey::generate();
        f.record.body.admitters.push(admitter.public().to_string());
        f.record = fleet::sign(f.record.body.clone(), Signer::Founder, &f.founder);
        let intro = f.intro(&f.founder, &admitter, 1);
        let removal = f.removal(&admitter, &unknown, 1);
        if replay {
            f.register(&[intro, removal]).unwrap();
        } else {
            f.register(&[intro]).unwrap();
            assert_eq!(
                f.registry
                    .apply_records(&f.record.body.id, &[removal], 100)
                    .unwrap()
                    .0,
                vec![RecordOutcome::Applied]
            );
        }
        let state = f.registry.state.read().unwrap();
        assert!(
            state.data[&f.record.body.id]
                .held
                .contains(&(admitter.public().to_string(), unknown.public().to_string()))
        );
    }
}

#[test]
fn record_updates_use_the_supplied_time_for_admission_expiry() {
    let f = Fixture::new();
    f.register(&[]).unwrap();
    f.registry
        .apply_records(
            &f.record.body.id,
            &[f.intro(&f.founder, &iroh::SecretKey::generate(), 1)],
            100,
        )
        .unwrap();
    let mut body = f.record.body.clone();
    body.version += 1;
    let record = fleet::sign(body, Signer::Founder, &f.founder);
    f.registry
        .update_record(URL, &record.body.id, &record, 101)
        .unwrap();
    assert_eq!(
        f.registry.state.read().unwrap().data[&record.body.id]
            .admissions
            .len(),
        1
    );
    let mut body = record.body;
    body.version += 1;
    let record = fleet::sign(body, Signer::Founder, &f.founder);
    f.registry
        .update_record(URL, &record.body.id, &record, 3700)
        .unwrap();
    assert!(
        f.registry.state.read().unwrap().data[&record.body.id]
            .admissions
            .is_empty()
    );
}

#[test]
fn invalid_updates_do_not_take_the_writer_lock() {
    let f = Fixture::new();
    f.register(&[]).unwrap();
    let mut forged = f.record.clone();
    forged.signature = "00".repeat(64);
    let phrase = forged.verify().unwrap_err();
    let mut body = f.record.body.clone();
    body.id = fleet::new_network_id().unwrap();
    body.version += 1;
    let other = fleet::sign(body, Signer::Founder, &f.founder);
    let registry = f.registry.clone();
    let _ = std::thread::spawn(move || {
        let _guard = registry.writers.lock().unwrap();
        panic!("poison the writer lock");
    })
    .join();
    assert_eq!(
        f.registry
            .update_record(URL, &f.record.body.id, &forged, 100),
        Err(Refusal::BadRequest(phrase))
    );
    assert_eq!(
        f.registry
            .update_record(URL, &f.record.body.id, &other, 100),
        Err(Refusal::BadRequest("the fleet record is for another fleet"))
    );
}

#[test]
fn founder_and_new_admitter_introductions_apply_in_one_batch() {
    let mut f = Fixture::new();
    let admitter = iroh::SecretKey::generate();
    let newcomer = iroh::SecretKey::generate();
    f.record.body.admitters.push(admitter.public().to_string());
    f.record = fleet::sign(f.record.body.clone(), Signer::Founder, &f.founder);
    f.register(&[]).unwrap();
    assert_eq!(
        f.registry.apply_records(
            &f.record.body.id,
            &[
                f.intro(&f.founder, &admitter, 1),
                f.intro(&admitter, &newcomer, 1)
            ],
            100,
        ),
        Ok((vec![RecordOutcome::Applied; 2], vec![]))
    );
    assert!(f.registry.allows(&admitter.public()));
    assert!(f.registry.allows(&newcomer.public()));
}

#[test]
fn valid_batches_for_unregistered_networks_are_not_found() {
    for list_only in [false, true] {
        let f = Fixture::new();
        if list_only {
            f.registry
                .admit(&f.record.body.id, &[f.founder.public().to_string()])
                .unwrap();
        }
        assert_eq!(
            f.registry.apply_records(
                &f.record.body.id,
                &[f.removal(&f.founder, &f.founder, 1)],
                100
            ),
            Err(Refusal::NotFound)
        );
    }
}

#[test]
fn store_history_registers_and_replays_to_the_same_members() {
    use crate::fleet_db::{Applied, FleetDb};
    let mut f = Fixture::new();
    let mut db = FleetDb::open(&f.path.join("store.db")).unwrap();
    db.found_network(
        &f.founder,
        &f.record.body.id,
        "birch",
        &f.path.join("recovery.key"),
    )
    .unwrap();
    let admitter = iroh::SecretKey::generate();
    db.add_admitter(&f.founder, &admitter.public().to_string())
        .unwrap();
    f.record = db.fleet().unwrap().unwrap();
    f.record.body.relays = vec![URL.into()];
    f.record.body.version += 1;
    f.record = fleet::sign(f.record.body.clone(), Signer::Founder, &f.founder);
    let admit = |db: &mut FleetDb, newcomer: &iroh::SecretKey, name: &str| {
        let (code, _) = db
            .create_network_code(&f.founder, None, None, None, 10.0)
            .unwrap();
        let consent = membership::consent(
            newcomer,
            &f.record.body.id,
            &f.founder.public().to_string(),
            name,
            &[],
        );
        db.admit_network(
            &f.founder,
            &code,
            &newcomer.public(),
            name,
            &[],
            &consent,
            10.0,
        )
        .unwrap();
        db.admit_accept(&f.founder, &newcomer.public().to_string(), 11.0)
            .unwrap();
    };
    admit(&mut db, &admitter, "maple");
    let removed = iroh::SecretKey::generate();
    admit(&mut db, &removed, "computer");
    db.remove(&f.founder, &removed.public().to_string(), 12.0)
        .unwrap();
    let observer = f.founder.public();
    let late = iroh::SecretKey::generate();
    assert_eq!(
        db.apply(&observer, "birch", &f.removal(&admitter, &late, 1), 13.0),
        Ok(Applied::Held)
    );
    assert_eq!(
        db.apply(&observer, "birch", &f.intro(&admitter, &late, 2), 14.0),
        Ok(Applied::Removed(late.public()))
    );
    let mut expected: std::collections::BTreeSet<_> = db
        .computers()
        .unwrap()
        .into_iter()
        .filter(|computer| computer.state == crate::fleet_db::State::Accepted)
        .map(|computer| computer.key)
        .collect();
    expected.insert(f.founder.public().to_string());
    let mut history = db.relay_history().unwrap();
    history.records.push(f.record.clone());
    assert_eq!(
        register_chain(
            &f,
            &history.records,
            &history
                .history
                .iter()
                .map(|e| (e.under, e.record.clone()))
                .collect::<Vec<_>>()
        ),
        Ok(expected.len())
    );
    assert_eq!(
        f.registry.state.read().unwrap().data[&f.record.body.id].members,
        expected
    );
}

// This adapter exercises the registration boundary with an explicit chain and tags.
fn register_chain(
    f: &Fixture,
    records: &[FleetRecord],
    history: &[(usize, SignedRecord)],
) -> Result<usize, Refusal> {
    let token = f
        .registry
        .mint_token(60, 100, crate::relay::Limits::DEFAULT)
        .unwrap();
    f.registry.register(
        URL,
        &token,
        &f.record,
        &network_rule::RelayHistory {
            records: records.to_vec(),
            history: history
                .iter()
                .map(|(under, record)| network_rule::HistoryEntry {
                    under: *under,
                    record: record.clone(),
                })
                .collect(),
        },
        &registration_proof(&f.founder, URL, &f.record.body.id, &token),
        100,
    )
}

#[test]
fn registration_replays_before_demotion_and_refuses_later_authority() {
    let mut f = Fixture::new();
    let admitter = iroh::SecretKey::generate();
    let member = iroh::SecretKey::generate();
    f.record.body.admitters.push(admitter.public().to_string());
    f.record = fleet::sign(f.record.body.clone(), Signer::Founder, &f.founder);
    let earlier = f.record.clone();
    let history = vec![
        (0, f.intro(&f.founder, &admitter, 1)),
        (0, f.intro(&admitter, &member, 1)),
    ];
    f.record.body.version += 1;
    f.record.body.admitters.clear();
    f.record = fleet::sign(f.record.body.clone(), Signer::Founder, &f.founder);
    let chain = vec![earlier, f.record.clone()];
    for (suffix, proof_present, under) in [("unproved", false, 0), ("late", true, 1)] {
        let registry = Registry::open(&f.path.join(suffix)).unwrap();
        let token = registry
            .mint_token(60, 100, crate::relay::Limits::DEFAULT)
            .unwrap();
        let proof = if proof_present {
            registration_proof(&f.founder, URL, &f.record.body.id, &token)
        } else {
            String::new()
        };
        let mut tagged = history.clone();
        tagged[1].0 = under;
        let result = registry.register(
            URL,
            &token,
            &f.record,
            &network_rule::RelayHistory {
                records: chain.clone(),
                history: tagged
                    .iter()
                    .map(|(under, record)| network_rule::HistoryEntry {
                        under: *under,
                        record: record.clone(),
                    })
                    .collect(),
            },
            &proof,
            100,
        );
        assert_eq!(
            result,
            Err(if proof_present {
                Refusal::BadRequest("the history does not replay")
            } else {
                Refusal::Forbidden("the registration is not the founder's")
            })
        );
        assert!(registry.networks().is_empty());
        assert_eq!(registry.live_tokens(100).unwrap(), 1);
    }
    assert_eq!(register_chain(&f, &chain, &history), Ok(3));
    assert!(f.registry.allows(&member.public()));
    let later = f.intro(&admitter, &iroh::SecretKey::generate(), 2);
    assert!(matches!(
        f.registry
            .apply_records(&f.record.body.id, &[later], 101)
            .unwrap()
            .0[0],
        RecordOutcome::Refused(_)
    ));
}

fn rejects_chain_case(case: usize) {
    let f = Fixture::new();
    let mut next = f.record.clone();
    next.body.version += 1;
    next = fleet::sign(next.body, Signer::Founder, &f.founder);
    let mut last = next.clone();
    last.body.version += 1;
    last = fleet::sign(last.body, Signer::Founder, &f.founder);
    let mut records = vec![f.record.clone(), next.clone(), last.clone()];
    let mut history = vec![];
    let mut fixture = f;
    fixture.record = last;
    match case {
        0 => records.swap(0, 1),
        1 => records[0] = Fixture::new().record.clone(),
        2 => {
            records.pop();
        }
        3 => {
            records = (1..=1025)
                .map(|version| {
                    let mut body = fixture.record.body.clone();
                    body.version = version;
                    fleet::sign(body, Signer::Founder, &fixture.founder)
                })
                .collect();
            fixture.record = records.last().unwrap().clone();
            assert_eq!(
                network_rule::replay(&records, &[]).unwrap_err(),
                "the history does not replay"
            );
        }
        4 => history.push((
            3,
            fixture.intro(&fixture.founder, &iroh::SecretKey::generate(), 1),
        )),
        5 => {
            history.push((
                1,
                fixture.intro(&fixture.founder, &iroh::SecretKey::generate(), 1),
            ));
            history.push((
                0,
                fixture.intro(&fixture.founder, &iroh::SecretKey::generate(), 2),
            ));
        }
        _ => unreachable!(),
    }
    assert_eq!(
        register_chain(&fixture, &records, &history),
        Err(Refusal::BadRequest("the history does not replay")),
        "case {case}"
    );
    assert!(fixture.registry.networks().is_empty());
    assert!(
        !fixture
            .path
            .join(format!("{}.json", fixture.record.body.id))
            .exists()
    );
}
#[test]
fn chain_refuses_out_of_order() {
    rejects_chain_case(0);
}
#[test]
fn chain_refuses_other_network() {
    rejects_chain_case(1);
}
#[test]
fn chain_refuses_different_last_record() {
    rejects_chain_case(2);
}
#[test]
fn chain_refuses_too_many_links() {
    rejects_chain_case(3);
}
#[test]
fn chain_refuses_under_out_of_range() {
    rejects_chain_case(4);
}
#[test]
fn chain_refuses_decreasing_under() {
    rejects_chain_case(5);
}

#[test]
fn recovery_replays_old_founder_and_inserts_new_founder() {
    let mut f = Fixture::new();
    let member = iroh::SecretKey::generate();
    let history = vec![(0, f.intro(&f.founder, &member, 1))];
    let earlier = f.record.clone();
    let next_founder = iroh::SecretKey::generate();
    f.record.body.epoch += 1;
    f.record.body.founder = next_founder.public().to_string();
    f.record = fleet::sign(f.record.body.clone(), Signer::Recovery, &f.recovery);
    f.founder = next_founder;
    assert_eq!(
        register_chain(&f, &[earlier, f.record.clone()], &history),
        Ok(3)
    );
    assert!(f.registry.allows(&f.founder.public()));
    assert!(f.registry.allows(&member.public()));
}

#[test]
fn proof_check_precedes_invalid_chain() {
    let f = Fixture::new();
    let token = f
        .registry
        .mint_token(60, 100, crate::relay::Limits::DEFAULT)
        .unwrap();
    let mut history = crate::relay_test_support::single_history(&f.record, &[]);
    history.records.insert(0, f.record.clone());
    assert_eq!(
        f.registry
            .register(URL, &token, &f.record, &history, "", 100),
        Err(Refusal::Forbidden("the registration is not the founder's"))
    );
    assert!(f.registry.networks().is_empty());
    assert_eq!(f.registry.live_tokens(100).unwrap(), 1);
}

#[test]
fn recovery_refuses_an_already_removed_founder() {
    let mut f = Fixture::new();
    let next_founder = iroh::SecretKey::generate();
    let history = vec![
        (0, f.intro(&f.founder, &next_founder, 1)),
        (0, f.removal(&f.founder, &next_founder, 2)),
    ];
    let earlier = f.record.clone();
    f.record.body.epoch += 1;
    f.record.body.founder = next_founder.public().to_string();
    f.record = fleet::sign(f.record.body.clone(), Signer::Recovery, &f.recovery);
    f.founder = next_founder;
    assert_eq!(
        register_chain(&f, &[earlier, f.record.clone()], &history),
        Err(Refusal::BadRequest("the history does not replay"))
    );
    assert!(f.registry.networks().is_empty());
    assert!(!f.path.join(format!("{}.json", f.record.body.id)).exists());
    assert_eq!(f.registry.live_tokens(100).unwrap(), 1);
}

#[test]
fn registration_cap_preserves_token_and_persists_limits() {
    for cap in [2, 3] {
        let f = Fixture::new();
        let limits = Limits {
            members: cap,
            rate: 65536,
        };
        let token = f.registry.mint_token(60, 100, limits).unwrap();
        let history = [
            f.intro(&f.founder, &iroh::SecretKey::generate(), 1),
            f.intro(&f.founder, &iroh::SecretKey::generate(), 2),
        ];
        let result = f.registry.register(
            URL,
            &token,
            &f.record,
            &crate::relay_test_support::single_history(&f.record, &history),
            &registration_proof(&f.founder, URL, &f.record.body.id, &token),
            100,
        );
        let file = f.path.join(format!("{}.json", f.record.body.id));
        if cap == 2 {
            assert_eq!(result, Err(Refusal::Forbidden("the network is full")));
            assert_eq!(f.registry.live_tokens(100).unwrap(), 1);
            assert!(!file.exists());
        } else {
            assert_eq!(result, Ok(3));
            let saved: serde_json::Value =
                serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
            assert_eq!(
                saved["limits"],
                serde_json::json!({"members":3,"rate":65536})
            );
        }
    }
}

#[test]
fn full_network_removes_then_retries_the_same_introduction() {
    let f = Fixture::new();
    let old = iroh::SecretKey::generate();
    f.register_with_limits(
        &[f.intro(&f.founder, &old, 1)],
        Limits {
            members: 2,
            rate: 65536,
        },
    )
    .unwrap();
    let registry = Registry::open_existing(&f.path).unwrap();
    let newcomer = iroh::SecretKey::generate();
    let intro = f.intro(&f.founder, &newcomer, 2);
    assert_eq!(
        registry.apply_records(
            &f.record.body.id,
            &[intro.clone(), f.removal(&f.founder, &old, 3)],
            100
        ),
        Ok((
            vec![
                RecordOutcome::Refused("the network is full"),
                RecordOutcome::Applied
            ],
            vec![old.public()]
        ))
    );
    assert!(!registry.allows(&newcomer.public()));
    assert_eq!(
        registry.apply_records(&f.record.body.id, &[intro], 100),
        Ok((vec![RecordOutcome::Applied], vec![]))
    );
    assert!(registry.allows(&newcomer.public()));
}

#[test]
fn old_token_registers_with_default_limits() {
    let f = Fixture::new();
    let token = format!("rt1.{}", "ab".repeat(32));
    fs::write(
        f.path.join("tokens.json"),
        format!(
            "{{\"tokens\":[{{\"hash\":\"{}\",\"expires\":200}}]}}",
            token_hash(&token)
        ),
    )
    .unwrap();
    fs::set_permissions(
        f.path.join("tokens.json"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    assert_eq!(
        f.registry.register(
            URL,
            &token,
            &f.record,
            &crate::relay_test_support::single_history(&f.record, &[]),
            &registration_proof(&f.founder, URL, &f.record.body.id, &token),
            100
        ),
        Ok(1)
    );
    assert_eq!(
        f.registry.networks(),
        vec![(f.record.body.id.clone(), 1, Limits::DEFAULT)]
    );
}

fn recovered(f: &Fixture, new: &iroh::SecretKey) -> FleetRecord {
    let mut body = f.record.body.clone();
    body.epoch += 1;
    body.founder = new.public().to_string();
    fleet::sign(body, Signer::Recovery, &f.recovery)
}

#[test]
fn on_a_full_network_a_new_founder_takes_the_replaced_founders_place() {
    let f = Fixture::new();
    let oak = iroh::SecretKey::generate();
    f.register_with_limits(
        &[f.intro(&f.founder, &oak, 1)],
        Limits {
            members: 2,
            ..Limits::DEFAULT
        },
    )
    .unwrap();
    let new = iroh::SecretKey::generate();
    let record = recovered(&f, &new);
    assert_eq!(
        f.registry.update_record(URL, &record.body.id, &record, 100),
        Ok((true, vec![f.founder.public()]))
    );
    let reopened = Registry::open_existing(&f.path).unwrap();
    for registry in [&f.registry, &reopened] {
        assert!(registry.allows(&new.public()));
        assert!(registry.allows(&oak.public()));
        assert!(!registry.allows(&f.founder.public()));
        assert_eq!(registry.networks()[0].1, 2);
    }
}

#[test]
fn a_full_network_without_the_replaced_founder_has_no_place_for_the_new_one() {
    let mut f = Fixture::new();
    let (oak, fir) = (iroh::SecretKey::generate(), iroh::SecretKey::generate());
    let mut body = f.record.body.clone();
    body.admitters = vec![oak.public().to_string()];
    f.record = fleet::sign(body, Signer::Founder, &f.founder);
    f.register_with_limits(
        &[f.intro(&f.founder, &oak, 1)],
        Limits {
            members: 2,
            ..Limits::DEFAULT
        },
    )
    .unwrap();
    let left = f.removal(&f.founder, &f.founder, 2);
    f.registry
        .apply_records(&f.record.body.id, &[left, f.intro(&oak, &fir, 1)], 100)
        .unwrap();
    assert!(f.registry.allows(&fir.public()));
    let record = recovered(&f, &iroh::SecretKey::generate());
    assert_eq!(
        f.registry.update_record(URL, &record.body.id, &record, 100),
        Err(Refusal::Forbidden("the network is full"))
    );
    assert_eq!(f.registry.networks()[0].1, 2);
}

#[test]
fn membership_updates_preserve_budget_and_changed_limits_rebuild_it() {
    let f = Fixture::new();
    f.register_with_limits(
        &[],
        Limits {
            members: 3,
            rate: 65536,
        },
    )
    .unwrap();
    let before = f.registry.budgets(&f.founder.public()).pop().unwrap();
    f.registry
        .apply_records(
            &f.record.body.id,
            &[f.intro(&f.founder, &iroh::SecretKey::generate(), 1)],
            100,
        )
        .unwrap();
    assert!(Arc::ptr_eq(
        &before,
        &f.registry.budgets(&f.founder.public())[0]
    ));
    f.registry
        .admit(&f.record.body.id, &[f.founder.public().to_string()])
        .unwrap();
    assert!(!Arc::ptr_eq(
        &before,
        &f.registry.budgets(&f.founder.public())[0]
    ));
}

fn out_list(f: &Fixture, version: u64, keys: &[&iroh::SecretKey]) -> crate::relay_out::OutList {
    let mut out: Vec<_> = keys.iter().map(|key| key.public().to_string()).collect();
    out.sort();
    crate::relay_out::sign(
        &f.record.body.id,
        URL,
        version,
        out,
        f.record.body.epoch,
        f.record.body.version,
        &f.founder,
    )
}

#[test]
fn out_lists_replace_and_replays_keep_the_held_version_without_writing() {
    use crate::relay_client::OutAnswer;
    let f = Fixture::new();
    let member = iroh::SecretKey::generate();
    f.register(&[f.intro(&f.founder, &member, 1)]).unwrap();
    let path = f.path.join(format!("{}.json", f.record.body.id));
    let original: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(original.get("out").is_none());
    assert!(original.get("out_version").is_none());
    let list = out_list(&f, 2, &[&member]);
    assert_eq!(
        f.registry.update_out(URL, &f.record.body.id, &list, 100),
        Ok((OutAnswer::Taken(2), vec![member.public()]))
    );
    assert!(!f.registry.allows(&member.public()));
    assert!(f.registry.allows(&f.founder.public()));
    let before = fs::metadata(&path).unwrap();
    let bytes = fs::read(&path).unwrap();
    for (list, expected) in [
        (list, OutAnswer::Taken(2)),
        (out_list(&f, 1, &[]), OutAnswer::NotNewer(2)),
        (out_list(&f, 2, &[]), OutAnswer::NotNewer(2)),
    ] {
        assert_eq!(
            f.registry.update_out(URL, &f.record.body.id, &list, 101),
            Ok((expected, vec![]))
        );
        assert_eq!(fs::read(&path).unwrap(), bytes);
        let after = fs::metadata(&path).unwrap();
        assert_eq!(after.ino(), before.ino());
        assert_eq!(after.modified().unwrap(), before.modified().unwrap());
    }
    let reopened = Registry::open_existing(&f.path).unwrap();
    assert!(!reopened.allows(&member.public()));
    assert!(reopened.allows(&f.founder.public()));
    assert_eq!(
        reopened.update_out(URL, &f.record.body.id, &out_list(&f, 3, &[]), 102),
        Ok((OutAnswer::Taken(3), vec![]))
    );
    assert!(reopened.allows(&member.public()));
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["members"], original["members"]);
}

#[test]
fn a_registered_network_with_an_old_out_list_opens_and_takes_notices() {
    use crate::relay_client::OutAnswer;
    let f = Fixture::new();
    let member = iroh::SecretKey::generate();
    f.register(&[f.intro(&f.founder, &member, 1)]).unwrap();
    let path = f.path.join(format!("{}.json", f.record.body.id));
    let mut saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    saved["out"] = serde_json::json!([member.public().to_string()]);
    saved["out_version"] = 1.into();
    for field in ["out_epoch", "out_record", "notices"] {
        saved.as_object_mut().unwrap().remove(field);
    }
    fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
    let reopened = Registry::open_existing(&f.path).unwrap();
    assert!(
        reopened.unreadable().is_empty(),
        "an old out list must load"
    );
    assert!(reopened.allows(&f.founder.public()));
    assert!(!reopened.allows(&member.public()));
    assert!(reopened.notice(&member.public()).is_none());
    let list = out_list(&f, 2, &[&member]);
    assert_eq!(
        reopened.update_out(URL, &f.record.body.id, &list, 101),
        Ok((OutAnswer::Taken(2), vec![]))
    );
    assert!(!reopened.allows(&member.public()));
    let notice: crate::relay_out::Notice =
        serde_json::from_str(&reopened.notice(&member.public()).unwrap()).unwrap();
    assert_eq!(notice.network, f.record.body.id);
    assert_eq!(notice.epoch, f.record.body.epoch);
    assert_eq!(notice.record, f.record.body.version);
    assert_eq!(
        notice.verify(
            &member.public().to_string(),
            &f.founder.public().to_string()
        ),
        Ok(())
    );
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        saved["out"],
        serde_json::json!([member.public().to_string()])
    );
    assert_eq!(
        saved["notices"][member.public().to_string()],
        list.body.notices[0]
    );
    let reopened = Registry::open_existing(&f.path).unwrap();
    assert!(!reopened.allows(&member.public()));
    assert!(reopened.notice(&member.public()).is_some());
}

#[test]
fn out_lists_are_bound_to_the_registered_network_relay_and_founder() {
    let mut f = Fixture::new();
    let member = iroh::SecretKey::generate();
    let moderator = iroh::SecretKey::generate();
    f.record
        .body
        .moderators
        .push(moderator.public().to_string());
    f.record = fleet::sign(f.record.body.clone(), Signer::Founder, &f.founder);
    f.register(&[
        f.intro(&f.founder, &member, 1),
        f.intro(&f.founder, &moderator, 2),
    ])
    .unwrap();
    let list = out_list(&f, 1, &[&member]);
    let forbidden = Err(Refusal::Forbidden("the list is not the founder's"));
    for key in [&member, &moderator] {
        let body = &list.body;
        let signed = crate::relay_out::sign(
            &body.network,
            &body.relay,
            body.version,
            body.out.clone(),
            body.epoch,
            body.record,
            key,
        );
        assert_eq!(
            f.registry.update_out(URL, &f.record.body.id, &signed, 100),
            forbidden
        );
    }
    for field in ["relay", "network"] {
        let mut body = list.body.clone();
        if field == "relay" {
            body.relay = "https://other-relay.example".into();
        } else {
            body.network = fleet::new_network_id().unwrap();
        }
        let signed = crate::relay_out::sign(
            &body.network,
            &body.relay,
            body.version,
            body.out.clone(),
            body.epoch,
            body.record,
            &f.founder,
        );
        assert_eq!(
            f.registry.update_out(URL, &f.record.body.id, &signed, 100),
            forbidden
        );
    }
    assert_eq!(
        f.registry
            .update_out(URL, &fleet::new_network_id().unwrap(), &list, 100),
        Err(Refusal::NotFound)
    );
    assert!(f.registry.allows(&member.public()));
    let new_founder = iroh::SecretKey::generate();
    let mut body = f.record.body.clone();
    body.epoch += 1;
    body.founder = new_founder.public().to_string();
    let record = fleet::sign(body, Signer::Recovery, &f.recovery);
    f.registry
        .update_record(URL, &record.body.id, &record, 101)
        .unwrap();
    assert_eq!(
        f.registry.update_out(URL, &record.body.id, &list, 102),
        forbidden
    );
}

#[test]
fn malformed_out_lists_and_strangers_never_take_the_writer_lock() {
    let f = Fixture::new();
    f.register(&[]).unwrap();
    let member = iroh::SecretKey::generate();
    let other = iroh::SecretKey::generate();
    let mut bodies = Vec::new();
    let body = out_list(&f, 1, &[&member, &other]).body;
    let mut bad = body.clone();
    bad.out.reverse();
    bodies.push(bad);
    let mut bad = body.clone();
    bad.out = vec![member.public().to_string(); 2];
    bodies.push(bad);
    let mut bad = body.clone();
    bad.out = vec![member.public().to_string(); crate::relay_out::RELAY_OUT_MAX + 1];
    bodies.push(bad);
    let mut bad = body.clone();
    bad.version = 0;
    bodies.push(bad);
    let mut bad = body.clone();
    bad.version = i64::MAX as u64 + 1;
    bodies.push(bad);
    let mut bad = body.clone();
    bad.out = vec!["not a key".into()];
    bodies.push(bad);
    let mut bad = body.clone();
    bad.network = "not a network".into();
    bodies.push(bad);
    let registry = f.registry.clone();
    let _ = std::thread::spawn(move || {
        let _guard = registry.writers.lock().unwrap();
        panic!("poison the writer lock");
    })
    .join();
    for body in bodies {
        let list = crate::relay_out::sign(
            &body.network,
            &body.relay,
            body.version,
            body.out.clone(),
            body.epoch,
            body.record,
            &f.founder,
        );
        assert_eq!(
            f.registry.update_out(URL, &f.record.body.id, &list, 100),
            Err(Refusal::BadRequest("not a list of removed computers"))
        );
    }
    let mut forged = out_list(&f, 1, &[]);
    forged.signature = "00".repeat(64);
    assert_eq!(
        f.registry.update_out(URL, &f.record.body.id, &forged, 100),
        Err(Refusal::Forbidden("the list is not the founder's"))
    );
    let signed = crate::relay_out::sign(
        &body.network,
        &body.relay,
        body.version,
        body.out.clone(),
        body.epoch,
        body.record,
        &member,
    );
    assert_eq!(
        f.registry.update_out(URL, &f.record.body.id, &signed, 100),
        Err(Refusal::Forbidden("the list is not the founder's"))
    );
}

#[test]
fn out_founders_and_recovery_founders_are_carried() {
    let f = Fixture::new();
    let next = iroh::SecretKey::generate();
    f.register(&[f.intro(&f.founder, &next, 1)]).unwrap();
    let list = out_list(&f, i64::MAX as u64, &[&f.founder, &next]);
    assert_eq!(
        f.registry
            .update_out(URL, &f.record.body.id, &list, 100)
            .unwrap()
            .1,
        vec![next.public()]
    );
    assert!(f.registry.allows(&f.founder.public()));
    assert!(!f.registry.allows(&next.public()));
    let mut body = f.record.body.clone();
    body.epoch += 1;
    let same = fleet::sign(body.clone(), Signer::Recovery, &f.recovery);
    f.registry
        .update_record(URL, &same.body.id, &same, 101)
        .unwrap();
    assert!(!f.registry.allows(&next.public()));
    assert_eq!(
        f.registry
            .update_out(URL, &same.body.id, &out_list(&f, 1, &[]), 101)
            .unwrap()
            .0,
        crate::relay_client::OutAnswer::NotNewer(i64::MAX as u64)
    );
    body.epoch += 1;
    body.founder = next.public().to_string();
    let record = fleet::sign(body, Signer::Recovery, &f.recovery);
    assert_eq!(
        f.registry.update_record(URL, &record.body.id, &record, 101),
        Ok((true, vec![]))
    );
    assert!(f.registry.allows(&next.public()));
    assert!(f.registry.allows(&f.founder.public()));
    assert!(f.registry.notice(&next.public()).is_none());
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(f.path.join(format!("{}.json", record.body.id))).unwrap())
            .unwrap();
    for field in ["out", "notices", "out_version", "out_epoch", "out_record"] {
        assert!(saved.get(field).is_none());
    }
    let list = crate::relay_out::sign(
        &record.body.id,
        URL,
        1,
        vec![],
        record.body.epoch,
        record.body.version,
        &next,
    );
    assert_eq!(
        f.registry
            .update_out(URL, &record.body.id, &list, 102)
            .unwrap()
            .0,
        crate::relay_client::OutAnswer::Taken(1)
    );
    let reopened = Registry::open_existing(&f.path).unwrap();
    assert!(reopened.allows(&next.public()));
    assert!(reopened.allows(&f.founder.public()));
}

#[test]
fn an_out_admitter_cannot_introduce_or_remove_and_known_members_stay_known() {
    let mut f = Fixture::new();
    let admitter = iroh::SecretKey::generate();
    let member = iroh::SecretKey::generate();
    let newcomer = iroh::SecretKey::generate();
    f.record.body.admitters.push(admitter.public().to_string());
    f.record = fleet::sign(f.record.body.clone(), Signer::Founder, &f.founder);
    f.register(&[
        f.intro(&f.founder, &admitter, 1),
        f.intro(&admitter, &member, 1),
    ])
    .unwrap();
    f.registry
        .update_out(
            URL,
            &f.record.body.id,
            &out_list(&f, 1, &[&admitter, &member]),
            100,
        )
        .unwrap();
    let (outcomes, gone) = f
        .registry
        .apply_records(
            &f.record.body.id,
            &[
                f.intro(&admitter, &newcomer, 2),
                f.removal(&admitter, &member, 3),
                f.intro(&f.founder, &member, 2),
            ],
            101,
        )
        .unwrap();
    assert_eq!(
        outcomes[0],
        RecordOutcome::Refused("the signer is not accepted here")
    );
    assert_eq!(
        outcomes[1],
        RecordOutcome::Refused("the signer is not accepted here")
    );
    assert_eq!(
        outcomes[2],
        RecordOutcome::Refused("the computer is already known")
    );
    assert!(gone.is_empty());
    assert!(!f.registry.allows(&newcomer.public()));
    f.registry
        .update_out(URL, &f.record.body.id, &out_list(&f, 2, &[]), 102)
        .unwrap();
    assert!(f.registry.allows(&admitter.public()));
    assert!(f.registry.allows(&member.public()));
}

#[test]
fn an_out_key_introduced_later_stays_out_and_a_full_network_stays_full() {
    let f = Fixture::new();
    let member = iroh::SecretKey::generate();
    let newcomer = iroh::SecretKey::generate();
    let limits = Limits {
        members: 2,
        rate: 65536,
    };
    f.register_with_limits(&[], limits).unwrap();
    f.registry
        .update_out(URL, &f.record.body.id, &out_list(&f, 1, &[&member]), 100)
        .unwrap();
    assert_eq!(
        f.registry
            .apply_records(&f.record.body.id, &[f.intro(&f.founder, &member, 1)], 101),
        Ok((vec![RecordOutcome::Applied], vec![]))
    );
    assert!(!f.registry.allows(&member.public()));
    assert_eq!(
        f.registry.networks(),
        vec![(f.record.body.id.clone(), 2, limits)]
    );
    assert_eq!(
        f.registry
            .apply_records(&f.record.body.id, &[f.intro(&f.founder, &newcomer, 2)], 101),
        Ok((vec![RecordOutcome::Refused("the network is full")], vec![]))
    );
}

#[test]
fn out_lists_disconnect_only_the_network_that_lost_a_carried_key() {
    let f = Fixture::new();
    let member = iroh::SecretKey::generate();
    f.register(&[f.intro(&f.founder, &member, 1)]).unwrap();
    let other = fleet::new_network_id().unwrap();
    f.registry
        .admit(&other, &[member.public().to_string()])
        .unwrap();
    assert_eq!(
        f.registry
            .update_out(URL, &f.record.body.id, &out_list(&f, 1, &[&member]), 100)
            .unwrap()
            .1,
        vec![member.public()]
    );
    assert!(f.registry.allows(&member.public()));
    let state = f.registry.state.read().unwrap();
    assert!(state.networks[&other].contains(&member.public()));
    assert!(!state.networks[&f.record.body.id].contains(&member.public()));
}

#[test]
fn out_list_folder_sync_failure_still_names_disconnections() {
    let f = Fixture::new();
    let member = iroh::SecretKey::generate();
    f.register(&[f.intro(&f.founder, &member, 1)]).unwrap();
    f.registry.fail_folder_sync.store(true, Ordering::Relaxed);
    assert_eq!(
        f.registry
            .update_out(URL, &f.record.body.id, &out_list(&f, 1, &[&member]), 100),
        Err(Refusal::FolderAfterUpdate(vec![member.public()]))
    );
    assert!(!f.registry.allows(&member.public()));
}

#[test]
fn corrupt_persisted_out_lists_are_not_loaded() {
    let member = iroh::SecretKey::generate().public().to_string();
    let too_many: BTreeSet<_> = (0..=crate::relay_out::RELAY_OUT_MAX)
        .map(|_| iroh::SecretKey::generate().public().to_string())
        .collect();
    assert_eq!(too_many.len(), crate::relay_out::RELAY_OUT_MAX + 1);
    let f = Fixture::new();
    f.register(&[]).unwrap();
    let name = format!("{}.json", f.record.body.id);
    let path = f.path.join(&name);
    let base: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let valid = serde_json::json!({member.clone(): "ab".repeat(64)});
    let corrupt = [
        ("out", serde_json::json!(["not a key"])),
        ("notices", serde_json::json!({"not a key": "ab".repeat(64)})),
        (
            "notices",
            serde_json::json!({f.founder.public().to_string(): "ab".repeat(64)}),
        ),
        (
            "notices",
            serde_json::json!({member.clone(): "AB".repeat(64)}),
        ),
        (
            "notices",
            serde_json::json!({member.clone(): "ab".repeat(63)}),
        ),
        (
            "notices",
            serde_json::json!({member.clone(): "ag".repeat(64)}),
        ),
        ("out", serde_json::json!(too_many)),
        ("out_version", serde_json::json!(0)),
        ("out_version", serde_json::json!(i64::MAX as u64 + 1)),
        ("out_epoch", serde_json::json!(i64::MAX as u64 + 1)),
        ("out_record", serde_json::json!(0)),
        ("out_record", serde_json::json!(i64::MAX as u64 + 1)),
    ];
    for (field, bad) in corrupt {
        let mut value = base.clone();
        value["out"] = serde_json::json!([member.clone()]);
        value["notices"] = valid.clone();
        value["out_version"] = 1.into();
        value["out_epoch"] = 0.into();
        value["out_record"] = 1.into();
        value[field] = bad;
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        let reopened = Registry::open_existing(&f.path).unwrap();
        assert!(!reopened.allows(&f.founder.public()), "{field}");
        assert_eq!(reopened.unreadable(), vec![name.clone()], "{field}");
    }
    let mut value = base;
    value["out"] = serde_json::json!([member]);
    value["notices"] = valid;
    value["out_version"] = (i64::MAX as u64).into();
    value["out_epoch"] = (i64::MAX as u64).into();
    value["out_record"] = (i64::MAX as u64).into();
    fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    let reopened = Registry::open_existing(&f.path).unwrap();
    assert!(reopened.allows(&f.founder.public()));
    assert!(reopened.unreadable().is_empty());
}

#[test]
fn out_member_removed_by_its_inviter_stays_removed() {
    out_member_stays_removed(false);
}

#[test]
fn out_member_leaving_stays_removed() {
    out_member_stays_removed(true);
}

fn out_member_stays_removed(leaving: bool) {
    let mut f = Fixture::new();
    let admitter = iroh::SecretKey::generate();
    let member = iroh::SecretKey::generate();
    f.record.body.admitters.push(admitter.public().to_string());
    f.record = fleet::sign(f.record.body.clone(), Signer::Founder, &f.founder);
    f.register(&[
        f.intro(&f.founder, &admitter, 1),
        f.intro(&admitter, &member, 1),
    ])
    .unwrap();
    f.registry
        .update_out(URL, &f.record.body.id, &out_list(&f, 1, &[&member]), 100)
        .unwrap();
    let signer = if leaving { &member } else { &admitter };
    let removal = f.removal(signer, &member, 2);
    assert_eq!(
        f.registry
            .apply_records(&f.record.body.id, std::slice::from_ref(&removal), 101)
            .unwrap()
            .0,
        vec![RecordOutcome::Applied]
    );
    assert!(f.registry.notice(&member.public()).is_none());
    f.registry
        .update_out(URL, &f.record.body.id, &out_list(&f, 2, &[]), 102)
        .unwrap();
    assert!(!f.registry.allows(&member.public()));
    assert_eq!(
        f.registry
            .apply_records(&f.record.body.id, &[removal], 103)
            .unwrap()
            .0,
        vec![RecordOutcome::Already]
    );
}

#[test]
fn a_signer_removed_earlier_in_a_batch_cannot_introduce_or_remove() {
    let mut f = Fixture::new();
    let admitter = iroh::SecretKey::generate();
    let member = iroh::SecretKey::generate();
    let newcomer = iroh::SecretKey::generate();
    f.record.body.admitters.push(admitter.public().to_string());
    f.record = fleet::sign(f.record.body.clone(), Signer::Founder, &f.founder);
    f.register(&[
        f.intro(&f.founder, &admitter, 1),
        f.intro(&admitter, &member, 1),
    ])
    .unwrap();
    let answers = f
        .registry
        .apply_records(
            &f.record.body.id,
            &[
                f.removal(&f.founder, &admitter, 2),
                f.intro(&admitter, &newcomer, 2),
                f.removal(&admitter, &member, 3),
            ],
            101,
        )
        .unwrap()
        .0;
    assert_eq!(
        answers,
        vec![
            RecordOutcome::Applied,
            RecordOutcome::Refused("the signer is not accepted here"),
            RecordOutcome::Refused("the signer is not accepted here")
        ]
    );
    assert!(f.registry.allows(&member.public()));
    assert!(!f.registry.allows(&newcomer.public()));
}

#[test]
fn listed_members_receive_only_their_own_notice() {
    let mut f = Fixture::new();
    let maple = iroh::SecretKey::generate();
    let cedar = iroh::SecretKey::generate();
    let birch = iroh::SecretKey::generate();
    f.register(&[
        f.intro(&f.founder, &maple, 1),
        f.intro(&f.founder, &cedar, 2),
    ])
    .unwrap();
    f.record.body.epoch += 1;
    f.record.body.version += 1;
    f.record = fleet::sign(f.record.body.clone(), Signer::Recovery, &f.recovery);
    f.registry
        .update_record(URL, &f.record.body.id, &f.record, 100)
        .unwrap();
    let list = out_list(&f, 1, &[&maple, &birch, &f.founder]);
    f.registry
        .update_out(URL, &f.record.body.id, &list, 100)
        .unwrap();
    let text = f.registry.notice(&maple.public()).unwrap();
    let notice: crate::relay_out::Notice = serde_json::from_str(&text).unwrap();
    assert_eq!(notice.network, f.record.body.id);
    assert_eq!(notice.epoch, f.record.body.epoch);
    assert_eq!(notice.record, f.record.body.version);
    assert_eq!(
        notice.verify(&maple.public().to_string(), &f.founder.public().to_string()),
        Ok(())
    );
    assert!(
        notice
            .verify(&cedar.public().to_string(), &f.founder.public().to_string())
            .is_err()
    );
    assert!(f.registry.notice(&cedar.public()).is_none());
    assert!(f.registry.notice(&birch.public()).is_none());
    assert!(f.registry.notice(&f.founder.public()).is_none());
    let reopened = Registry::open_existing(&f.path).unwrap();
    assert_eq!(
        reopened.notice(&maple.public()),
        f.registry.notice(&maple.public())
    );
    f.registry
        .update_out(URL, &f.record.body.id, &out_list(&f, 2, &[]), 101)
        .unwrap();
    assert!(f.registry.notice(&maple.public()).is_none());
}

#[test]
fn a_legacy_registry_and_a_poisoned_lock_give_no_notice() {
    let f = Fixture::new();
    let maple = iroh::SecretKey::generate();
    f.registry
        .admit(&f.record.body.id, &[maple.public().to_string()])
        .unwrap();
    assert!(f.registry.notice(&maple.public()).is_none());
    let registry = f.registry.clone();
    let _ = std::thread::spawn(move || {
        let _guard = registry.state.write().unwrap();
        panic!("poison the registry lock");
    })
    .join();
    assert!(f.registry.notice(&maple.public()).is_none());
}

#[test]
fn an_out_replay_requires_the_same_record_and_notices() {
    use crate::relay_client::OutAnswer;
    let f = Fixture::new();
    let maple = iroh::SecretKey::generate();
    f.register(&[f.intro(&f.founder, &maple, 1)]).unwrap();
    let original = out_list(&f, 1, &[&maple]);
    f.registry
        .update_out(URL, &f.record.body.id, &original, 100)
        .unwrap();
    let path = f.path.join(format!("{}.json", f.record.body.id));
    let bytes = fs::read(&path).unwrap();
    for field in ["epoch", "record", "notices"] {
        let mut list = original.clone();
        match field {
            "epoch" => list.body.epoch += 1,
            "record" => list.body.record += 1,
            _ => list.body.notices[0] = "ab".repeat(64),
        }
        let mut signed = crate::relay_out::RELAY_OUT_DOMAIN.to_vec();
        signed.extend(serde_json::to_vec(&list.body).unwrap());
        list.signature = data_encoding::HEXLOWER.encode(&f.founder.sign(&signed).to_bytes());
        assert_eq!(
            f.registry.update_out(URL, &f.record.body.id, &list, 101),
            Ok((OutAnswer::NotNewer(1), vec![])),
            "{field}"
        );
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}

#[tokio::test]
async fn relay_access_gives_a_notice_only_when_no_network_carries_the_key() {
    use iroh_relay::http::ProtocolVersion;
    let f = Fixture::new();
    let maple = iroh::SecretKey::generate();
    f.register(&[f.intro(&f.founder, &maple, 1)]).unwrap();
    let list = out_list(&f, 1, &[&maple]);
    f.registry
        .update_out(URL, &f.record.body.id, &list, 100)
        .unwrap();
    let notice = crate::relay_out::Notice {
        network: f.record.body.id.clone(),
        epoch: f.record.body.epoch,
        record: f.record.body.version,
        signature: list.body.notices[0].clone(),
    };
    let (parts, _) = http::Request::new(()).into_parts();
    let request = ClientRequest::new(maple.public(), ProtocolVersion::V1, parts);
    let access = RelayAccess(f.registry.clone());
    assert_eq!(
        access.on_connect(&request).await,
        Access::Deny {
            reason: Some(serde_json::to_string(&notice).unwrap())
        }
    );
    f.registry
        .admit(
            &fleet::new_network_id().unwrap(),
            &[maple.public().to_string()],
        )
        .unwrap();
    assert_eq!(access.on_connect(&request).await, Access::Allow);
}
