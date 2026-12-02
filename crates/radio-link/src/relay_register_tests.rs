use super::*;
use crate::{
    fleet::{self, FleetRecord, Signer},
    membership::{self, RecordBody, SignedRecord},
};

const URL: &str = "https://relay.example";
struct Fixture {
    path: PathBuf,
    registry: Registry,
    founder: iroh::SecretKey,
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
        let (mut record, _) =
            fleet::found_network(&founder, &fleet::new_network_id().unwrap(), "test-network")
                .unwrap();
        record.body.relays = vec![URL.into()];
        record = fleet::sign(record.body, Signer::Founder, &founder);
        Self {
            path,
            registry,
            founder,
            record,
        }
    }
    fn register(&self, history: &[SignedRecord]) -> Result<usize, Refusal> {
        let token = self.registry.mint_token(60, 100).unwrap();
        self.registry
            .register(URL, &token, &self.record, history, 100)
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
    let token = f.registry.mint_token(60, 100).unwrap();
    let mut intro = f.intro(&f.founder, &iroh::SecretKey::generate(), 1);
    intro.signature = "00".repeat(64);
    assert_eq!(
        f.registry.register(URL, &token, &f.record, &[intro], 100),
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
    let token = f.registry.mint_token(60, 100).unwrap();
    f.registry
        .register(URL, &token, &f.record, &[], 100)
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
        f.registry.register(URL, &token, &other, &[], 100),
        Err(Refusal::Forbidden("not a live token"))
    );
    let expired = f.registry.mint_token(60, 100).unwrap();
    assert_eq!(
        f.registry.register(URL, &expired, &other, &[], 160),
        Err(Refusal::Forbidden("not a live token"))
    );
}

#[test]
fn the_record_must_name_this_relay_before_spending() {
    let f = Fixture::new();
    let token = f.registry.mint_token(60, 100).unwrap();
    assert_eq!(
        f.registry
            .register("https://other.example", &token, &f.record, &[], 100),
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
        f.registry.update_record(URL, &f.record.body.id, &f.record),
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
    assert_eq!(f.register(&history), Ok(1003));
    let mut other = Fixture::new();
    let other_admitter = iroh::SecretKey::generate();
    other
        .record
        .body
        .admitters
        .push(other_admitter.public().to_string());
    other.record = fleet::sign(other.record.body.clone(), Signer::Founder, &other.founder);
    other
        .register(&[other.intro(&other.founder, &other_admitter, 1)])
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
        Err(Refusal::NotFound)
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
