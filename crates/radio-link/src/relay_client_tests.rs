use super::*;
use crate::relay_test_support::LoopbackTransport;
use crate::{fleet, membership};
use std::sync::Mutex;
const URL: &str = "https://relay.example/base/";
struct Answer {
    status: u16,
    body: Vec<u8>,
    calls: Mutex<Vec<(RelayMethod, String, Vec<u8>)>>,
}
impl Answer {
    fn new(status: u16, body: &[u8]) -> Self {
        Self {
            status,
            body: body.to_vec(),
            calls: Mutex::new(vec![]),
        }
    }
}
impl RelayTransport for Answer {
    fn send(
        &self,
        method: RelayMethod,
        url: &str,
        body: Vec<u8>,
    ) -> Result<(u16, Vec<u8>), &'static str> {
        self.calls.lock().unwrap().push((method, url.into(), body));
        Ok((self.status, self.body.clone()))
    }
}
struct NoSend;
impl RelayTransport for NoSend {
    fn send(&self, _: RelayMethod, _: &str, _: Vec<u8>) -> Result<(u16, Vec<u8>), &'static str> {
        panic!("must refuse before sending")
    }
}
fn record() -> fleet::FleetRecord {
    fleet::found_network(
        &iroh::SecretKey::generate(),
        &fleet::new_network_id().unwrap(),
        "garden",
    )
    .unwrap()
    .0
}
#[test]
fn register_maps_fixed_phrases_and_keeps_the_given_url() {
    let record = record();
    for (status, body, expected) in [
        (
            201,
            br#"{"network":"registered","members":1}"#.as_slice(),
            Ok(()),
        ),
        (
            403,
            b"not a live token".as_slice(),
            Err("the relay did not take the token"),
        ),
        (
            403,
            b"not a live token\n".as_slice(),
            Err("the relay refused the network"),
        ),
        (
            409,
            b"private relay words".as_slice(),
            Err("the network is already on that relay"),
        ),
        (
            500,
            b"private relay words".as_slice(),
            Err("the relay refused the network"),
        ),
        (201, b"not json".as_slice(), Ok(())),
        (201, b"".as_slice(), Ok(())),
        (
            200,
            b"not json".as_slice(),
            Err("the relay refused the network"),
        ),
        (202, b"{}".as_slice(), Err("the relay refused the network")),
    ] {
        let transport = Answer::new(status, body);
        assert_eq!(
            register(
                &transport,
                URL,
                "test-token",
                &record,
                &RelayHistory::default(),
                "proof"
            ),
            expected
        );
        let calls = transport.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].1, "https://relay.example/base/radio/v1/networks");
        assert!(matches!(calls[0].0, RelayMethod::Post));
        let body: serde_json::Value = serde_json::from_slice(&calls[0].2).unwrap();
        assert_eq!(
            body,
            serde_json::json!({"token":"test-token", "proof":"proof", "record":record,"records":[record],"history":[]})
        );
    }
}
#[test]
fn update_maps_registration_state_without_relay_text() {
    let record = record();
    for (status, body, expected) in [
        (200, br#"{"registered":false}"#.as_slice(), Ok(false)),
        (200, br#"{"registered":true}"#.as_slice(), Ok(true)),
        (404, b"private relay words".as_slice(), Ok(false)),
        (
            500,
            b"private relay words".as_slice(),
            Err("the relay refused the record"),
        ),
        (
            200,
            b"not json".as_slice(),
            Err("the relay's answer is not understood"),
        ),
        (
            201,
            br#"{"registered":false}"#.as_slice(),
            Err("the relay refused the record"),
        ),
    ] {
        let transport = Answer::new(status, body);
        assert_eq!(update(&transport, URL, &record, None), expected);
        let calls = transport.calls.lock().unwrap();
        assert_eq!(
            calls[0].1,
            format!(
                "https://relay.example/base/radio/v1/networks/{}",
                record.body.id
            )
        );
        assert!(matches!(calls[0].0, RelayMethod::Put));
        assert_eq!(
            serde_json::from_slice::<fleet::FleetRecord>(&calls[0].2).unwrap(),
            record
        );
    }
}
#[test]
fn registration_caps_refuse_before_transport() {
    let mut record = record();
    let key = iroh::SecretKey::generate();
    let entry = membership::sign(
        membership::RecordBody::Removal {
            fleet: record.body.id.clone(),
            signer: key.public().to_string(),
            counter: 1,
            subject: key.public().to_string(),
        },
        &key,
    );
    assert_eq!(
        register(
            &NoSend,
            URL,
            "test-token",
            &record,
            &crate::relay_test_support::single_history(
                &record,
                &vec![entry; RELAY_HISTORY_MAX + 1]
            ),
            "proof"
        ),
        Err("the network's history is too large for a relay")
    );
    let records = (1..=crate::network_rule::FLEET_RECORDS_MAX)
        .map(|version| {
            let mut body = record.body.clone();
            body.version = version as u64;
            crate::fleet::sign(body, crate::fleet::Signer::Founder, &key)
        })
        .collect();
    let history = RelayHistory {
        records,
        history: vec![],
    };
    record.body.version = crate::network_rule::FLEET_RECORDS_MAX as u64 + 1;
    record = crate::fleet::sign(record.body, crate::fleet::Signer::Founder, &key);
    assert_eq!(
        register(&NoSend, URL, "test-token", &record, &history, "proof"),
        Err("the network's history is too large for a relay")
    );
    record.body.name = "x".repeat(REQUEST_BYTES_MAX);
    assert_eq!(
        register(
            &NoSend,
            URL,
            "test-token",
            &record,
            &RelayHistory::default(),
            "proof"
        ),
        Err("the network's history is too large for a relay")
    );
}
#[test]
fn real_transport_refuses_plain_http_before_connecting() {
    assert_eq!(
        HttpsTransport.send(RelayMethod::Post, "http://127.0.0.1:1", vec![]),
        Err("not a relay address")
    );
}

fn accept_request(listener: &std::net::TcpListener) -> std::net::TcpStream {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(5);
    let socket = loop {
        match listener.accept() {
            Ok((socket, _)) => break socket,
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(5))
            }
            Err(error) => panic!("no request arrived: {error}"),
        }
    };
    // An accepted socket inherits the listener's non-blocking mode on macOS.
    socket.set_nonblocking(false).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    socket
}

#[test]
fn an_accepted_request_socket_waits_for_a_slow_client() {
    use std::{
        io::{BufRead, BufReader, Write},
        time::Duration,
    };
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let client = std::thread::spawn(move || {
        let mut socket = std::net::TcpStream::connect(addr).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        socket.write_all(b"ping\n").unwrap();
        std::thread::sleep(Duration::from_millis(200));
    });
    let socket = accept_request(&listener);
    let mut reader = BufReader::new(socket);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(line, "ping\n");
    client.join().unwrap();
}

fn local_answer(oversized: bool) {
    use std::io::{BufRead, BufReader, Write};
    {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let transport = LoopbackTransport {
            addr: listener.local_addr().unwrap(),
        };
        listener.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            let mut socket = accept_request(&listener);
            let mut reader = BufReader::new(&socket);
            let mut content_type = false;
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                content_type |= line.eq_ignore_ascii_case("content-type: application/json\r\n");
            }
            assert!(content_type);
            if oversized {
                let _ = socket.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        RELAY_ANSWER_MAX + 1
                    )
                    .as_bytes(),
                );
                let _ = socket.write_all(&vec![b'x'; RELAY_ANSWER_MAX + 1]);
            } else {
                socket.write_all(b"HTTP/1.1 302 Found\r\nLocation: https://redirect.invalid/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            }
        });
        let result = transport.send(RelayMethod::Post, "https://relay.example/", vec![]);
        server.join().unwrap();
        if oversized {
            assert_eq!(result, Err("the relay's answer is too large"));
        } else {
            assert_eq!(result, Ok((302, vec![])));
        }
    }
}

#[test]
fn transport_caps_answers() {
    local_answer(true);
}
#[test]
fn transport_never_follows_redirects() {
    local_answer(false);
}

#[cfg(feature = "relay")]
mod live {
    use super::*;
    use crate::{fleet_db::FleetDb, network_rule::registration_proof, relay};
    use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf};
    const ADDRESS: &str = "https://relay.example";
    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    struct Fixture {
        _temp: Temp,
        registry: relay::Registry,
        founder: iroh::SecretKey,
        record: FleetRecord,
        history: RelayHistory,
        store: FleetDb,
        server: relay::RelayServer,
    }
    impl Fixture {
        async fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "radio-relay-client-{}",
                fleet::new_network_id().unwrap()
            ));
            fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
            let temp = Temp(path.clone());
            let registry = relay::Registry::open(&path.join("relay")).unwrap();
            let founder = iroh::SecretKey::generate();
            let mut store = FleetDb::open(&path.join("store.db")).unwrap();
            let id = fleet::new_network_id().unwrap();
            let mut record = store
                .found_network(&founder, &id, "garden", &path.join("recovery.key"))
                .unwrap();
            let member = iroh::SecretKey::generate();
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
            record.body.relays = vec![ADDRESS.into()];
            record.body.version += 1;
            record = fleet::sign(record.body, fleet::Signer::Founder, &founder);
            let history = store.relay_history().unwrap();
            let server = relay::serve(
                relay::RelayOptions {
                    per_ip: crate::relay::PER_IP_DEFAULT,
                    url: Some(ADDRESS.into()),
                    http: "127.0.0.1:0".parse().unwrap(),
                    tls: None,
                },
                registry.clone(),
            )
            .await
            .unwrap();
            Self {
                _temp: temp,
                registry,
                founder,
                record,
                history,
                store,
                server,
            }
        }
        fn token(&self) -> String {
            self.registry
                .mint_token(600, now(), crate::relay::Limits::DEFAULT)
                .unwrap()
        }
        fn seed(&self, token: &str) {
            let history =
                crate::relay_test_support::registration_history(&self.history, &self.record);
            self.registry
                .register(
                    ADDRESS,
                    token,
                    &self.record,
                    &history,
                    &registration_proof(&self.founder, ADDRESS, &self.record.body.id, token),
                    now(),
                )
                .unwrap();
        }
        async fn register(&self, token: String) -> Result<(), &'static str> {
            let addr = self.server.http_addr().unwrap();
            let key = self.founder.clone();
            let record = self.record.clone();
            let history = self.history.clone();
            tokio::task::spawn_blocking(move || {
                register(
                    &LoopbackTransport { addr },
                    ADDRESS,
                    &token,
                    &record,
                    &history,
                    &registration_proof(&key, ADDRESS, &record.body.id, &token),
                )
            })
            .await
            .unwrap()
        }
    }
    fn now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }
    #[tokio::test]
    async fn founder_registers_store_history_with_exact_member_set() {
        let fixture = Fixture::new().await;
        assert_eq!(fixture.register(fixture.token()).await, Ok(()));
        let expected: std::collections::BTreeSet<_> = fixture
            .store
            .computers()
            .unwrap()
            .into_iter()
            .filter(|computer| computer.state == crate::fleet_db::State::Accepted)
            .map(|computer| computer.key)
            .chain([fixture.founder.public().to_string()])
            .collect();
        assert_eq!(
            fixture.registry.networks(),
            vec![(
                fixture.record.body.id.clone(),
                expected.len(),
                crate::relay::Limits::DEFAULT
            )]
        );
        for key in expected {
            assert!(fixture.registry.allows(&key.parse().unwrap()));
        }
        fixture.server.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn spent_registration_token_gets_fixed_phrase() {
        let fixture = Fixture::new().await;
        let token = fixture.token();
        fixture.seed(&token);
        assert_eq!(
            fixture.register(token).await,
            Err("the relay did not take the token")
        );
        fixture.server.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn second_registration_gets_conflict_phrase() {
        let fixture = Fixture::new().await;
        fixture.seed(&fixture.token());
        assert_eq!(
            fixture.register(fixture.token()).await,
            Err("the network is already on that relay")
        );
        fixture.server.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn relay_refusal_never_returns_the_relay_body() {
        let mut fixture = Fixture::new().await;
        fixture.record.body.relays.clear();
        fixture.record = fleet::sign(
            fixture.record.body.clone(),
            fleet::Signer::Founder,
            &fixture.founder,
        );
        assert_eq!(
            fixture.register(fixture.token()).await,
            Err("the relay refused the network")
        );
        fixture.server.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn a_missed_recovery_goes_to_the_relay_before_the_newest_record() {
        let fixture = Fixture::new().await;
        fixture.seed(&fixture.token());
        let recovery: iroh::SecretKey = fs::read_to_string(fixture._temp.0.join("recovery.key"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let new = iroh::SecretKey::generate();
        let mut body = fixture.record.body.clone();
        body.epoch += 1;
        body.founder = new.public().to_string();
        let recovered = fleet::sign(body.clone(), fleet::Signer::Recovery, &recovery);
        body.version += 1;
        let newest = fleet::sign(body, fleet::Signer::Founder, &new);
        let addr = fixture.server.http_addr().unwrap();
        let put = |recovery: Option<FleetRecord>| {
            let newest = newest.clone();
            tokio::task::spawn_blocking(move || {
                put_record(
                    &LoopbackTransport { addr },
                    ADDRESS,
                    &newest,
                    recovery.as_ref(),
                )
            })
        };
        assert_eq!(put(None).await.unwrap(), Ok(PutAnswer::NotNewer));
        assert!(!fixture.registry.allows(&new.public()));
        assert_eq!(put(Some(recovered)).await.unwrap(), Ok(PutAnswer::Taken));
        assert!(fixture.registry.allows(&new.public()));
        fixture.server.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn update_unregisters_and_later_records_get_not_found() {
        let fixture = Fixture::new().await;
        fixture.seed(&fixture.token());
        let mut record = fixture.record.clone();
        record.body.relays.clear();
        record.body.version += 1;
        record = fleet::sign(record.body, fleet::Signer::Founder, &fixture.founder);
        let addr = fixture.server.http_addr().unwrap();
        assert_eq!(
            tokio::task::spawn_blocking(move || update(
                &LoopbackTransport { addr },
                ADDRESS,
                &record,
                None
            ))
            .await
            .unwrap(),
            Ok(false)
        );
        assert!(fixture.registry.networks().is_empty());
        let id = fixture.record.body.id.clone();
        let records = serde_json::to_vec(&serde_json::json!({"records": fixture.history.history.iter().map(|e| &e.record).collect::<Vec<_>>()})).unwrap();
        let result = tokio::task::spawn_blocking(move || {
            LoopbackTransport { addr }.send(
                RelayMethod::Post,
                &format!("{ADDRESS}/radio/v1/networks/{id}/records"),
                records,
            )
        })
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result.0, 404);
        fixture.server.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn answer_reader_caps_bodies_at_exact_limit() {
    for length in [RELAY_ANSWER_MAX - 1, RELAY_ANSWER_MAX, RELAY_ANSWER_MAX + 1] {
        let answer = reqwest::Response::from(http::Response::new(vec![b'x'; length]));
        let result = read_capped(answer).await;
        if length > RELAY_ANSWER_MAX {
            assert_eq!(result, Err("the relay's answer is too large"));
        } else {
            assert_eq!(result.unwrap().len(), length);
        }
    }
}

#[test]
fn push_post_parses_fixed_kinds_and_builds_records_request() {
    let record = record();
    let key = iroh::SecretKey::generate();
    let entry = membership::sign(
        membership::RecordBody::Removal {
            fleet: record.body.id.clone(),
            signer: key.public().to_string(),
            counter: 1,
            subject: key.public().to_string(),
        },
        &key,
    );
    let entries = vec![entry; 3];
    let transport = Answer::new(
        200,
        br#"{"results":["applied","already","refused: private relay words"]}"#,
    );
    assert_eq!(
        post_records(&transport, URL, &record.body.id, &entries),
        Ok(vec![
            RecordAnswer::Applied,
            RecordAnswer::Already,
            RecordAnswer::Refused
        ])
    );
    let calls = transport.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert!(matches!(calls[0].0, RelayMethod::Post));
    assert_eq!(
        calls[0].1,
        format!(
            "https://relay.example/base/radio/v1/networks/{}/records",
            record.body.id
        )
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&calls[0].2).unwrap(),
        serde_json::json!({"records": entries})
    );
}

#[test]
fn push_post_retries_invalid_answers_without_losing_records() {
    for (status, body, expected) in [
        (
            200,
            br#"{"results":["applied"]}"#.as_slice(),
            Err(Fail::Unreachable),
        ),
        (
            200,
            br#"{"results":["private relay words"]}"#.as_slice(),
            Err(Fail::Unreachable),
        ),
        (200, b"not json".as_slice(), Err(Fail::Unreachable)),
        (
            404,
            b"private relay words".as_slice(),
            Err(Fail::NotRegistered),
        ),
        (
            429,
            b"private relay words".as_slice(),
            Err(Fail::Unreachable),
        ),
        (
            500,
            b"private relay words".as_slice(),
            Err(Fail::Unreachable),
        ),
        (200, br#"{"results":[]}"#.as_slice(), Ok(vec![])),
    ] {
        assert_eq!(
            post_records(&Answer::new(status, body), URL, &record().body.id, &[]),
            expected
        );
    }
}

#[test]
fn push_post_counts_every_record_refused_when_the_relay_does_not_take_the_request() {
    let record = record();
    let who = iroh::SecretKey::generate();
    let removal = crate::membership::sign(
        crate::membership::RecordBody::Removal {
            fleet: record.body.id.clone(),
            signer: who.public().to_string(),
            counter: 1,
            subject: who.public().to_string(),
        },
        &who,
    );
    for status in [400, 413] {
        assert_eq!(
            post_records(
                &Answer::new(status, b"private relay words"),
                URL,
                &record.body.id,
                &[removal.clone(), removal.clone()]
            ),
            Ok(vec![RecordAnswer::Refused; 2])
        );
    }
}

#[test]
fn push_put_maps_version_and_registration_answers() {
    let record = record();
    for (status, body, expected) in [
        (
            200,
            br#"{"registered":true}"#.as_slice(),
            Ok(PutAnswer::Taken),
        ),
        (
            200,
            br#"{"registered":false}"#.as_slice(),
            Ok(PutAnswer::NotRegistered),
        ),
        (
            400,
            b"private relay words".as_slice(),
            Ok(PutAnswer::NotNewer),
        ),
        (
            404,
            b"private relay words".as_slice(),
            Ok(PutAnswer::NotRegistered),
        ),
        (
            429,
            b"private relay words".as_slice(),
            Err(Fail::Unreachable),
        ),
        (
            500,
            b"private relay words".as_slice(),
            Err(Fail::Unreachable),
        ),
        (200, b"not json".as_slice(), Err(Fail::Unreachable)),
        (
            201,
            br#"{"registered":true}"#.as_slice(),
            Err(Fail::Unreachable),
        ),
    ] {
        let transport = Answer::new(status, body);
        assert_eq!(put_record(&transport, URL, &record, None), expected);
        let calls = transport.calls.lock().unwrap();
        assert!(matches!(calls[0].0, RelayMethod::Put));
        assert_eq!(
            calls[0].1,
            format!(
                "https://relay.example/base/radio/v1/networks/{}",
                record.body.id
            )
        );
        assert_eq!(
            serde_json::from_slice::<fleet::FleetRecord>(&calls[0].2).unwrap(),
            record
        );
    }
}

type Says = Result<(u16, Vec<u8>), &'static str>;

/// Answers each request with the next of `answers`, and keeps the records it was sent.
struct Script {
    answers: Mutex<Vec<Says>>,
    sent: Mutex<Vec<fleet::FleetRecord>>,
}
impl RelayTransport for Script {
    fn send(
        &self,
        method: RelayMethod,
        url: &str,
        body: Vec<u8>,
    ) -> Result<(u16, Vec<u8>), &'static str> {
        assert!(matches!(method, RelayMethod::Put));
        let record: fleet::FleetRecord = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            url,
            format!(
                "https://relay.example/base/radio/v1/networks/{}",
                record.body.id
            )
        );
        self.sent.lock().unwrap().push(record);
        self.answers.lock().unwrap().remove(0)
    }
}

#[test]
fn a_relay_that_refuses_a_record_is_sent_the_recovery_first() {
    let founder = iroh::SecretKey::generate();
    let (founded, recovery_key) =
        fleet::found_network(&founder, &fleet::new_network_id().unwrap(), "garden").unwrap();
    let mut body = founded.body;
    body.epoch += 1;
    let recovery = fleet::sign(body.clone(), fleet::Signer::Recovery, &recovery_key);
    body.version += 1;
    let record = fleet::sign(body, fleet::Signer::Founder, &founder);
    let says = |status: u16, body: &str| Ok((status, body.as_bytes().to_vec()));
    let holds = || says(200, r#"{"registered":true}"#);
    let dropped = || says(200, r#"{"registered":false}"#);
    let refuses = || says(400, "only the recovery key starts a new epoch");
    let away = || Err("the relay could not be reached");
    let both = vec![&record, &recovery];
    let all = vec![&record, &recovery, &record];
    const REFUSED: &str = "the relay refused the record";
    for (answers, sent, put, told) in [
        (vec![holds()], vec![&record], Ok(PutAnswer::Taken), Ok(true)),
        (
            vec![away()],
            vec![&record],
            Err(Fail::Unreachable),
            Err("the relay could not be reached"),
        ),
        (
            vec![says(404, "")],
            vec![&record],
            Ok(PutAnswer::NotRegistered),
            Ok(false),
        ),
        (
            vec![says(403, "the network is full")],
            vec![&record],
            Ok(PutAnswer::Full),
            Err(REFUSED),
        ),
        (
            vec![refuses(), holds(), holds()],
            all.clone(),
            Ok(PutAnswer::Taken),
            Ok(true),
        ),
        (
            vec![refuses(), holds(), dropped()],
            all.clone(),
            Ok(PutAnswer::NotRegistered),
            Ok(false),
        ),
        (
            vec![refuses(), holds(), refuses()],
            all.clone(),
            Ok(PutAnswer::NotNewer),
            Err(REFUSED),
        ),
        (
            vec![refuses(), holds(), away()],
            all,
            Err(Fail::Unreachable),
            Err("the relay could not be reached"),
        ),
        (
            vec![refuses(), refuses()],
            both.clone(),
            Ok(PutAnswer::NotNewer),
            Err(REFUSED),
        ),
        (
            vec![refuses(), dropped()],
            both.clone(),
            Ok(PutAnswer::NotRegistered),
            Ok(false),
        ),
        (
            vec![refuses(), says(403, "the network is full")],
            both.clone(),
            Ok(PutAnswer::Full),
            Err(REFUSED),
        ),
        (
            vec![refuses(), says(201, r#"{"registered":true}"#)],
            both.clone(),
            Err(Fail::Unreachable),
            Err(REFUSED),
        ),
        (
            vec![refuses(), says(200, "not json")],
            both.clone(),
            Err(Fail::Unreachable),
            Err("the relay's answer is not understood"),
        ),
        (
            vec![refuses(), away()],
            both,
            Err(Fail::Unreachable),
            Err("the relay could not be reached"),
        ),
    ] {
        let script = |answers: &Vec<_>| Script {
            answers: Mutex::new(answers.clone()),
            sent: Mutex::new(vec![]),
        };
        let transport = script(&answers);
        assert_eq!(
            put_record(&transport, URL, &record, Some(&recovery)),
            put,
            "{answers:?}"
        );
        assert_eq!(
            transport.sent.lock().unwrap().iter().collect::<Vec<_>>(),
            sent
        );
        let transport = script(&answers);
        assert_eq!(
            update(&transport, URL, &record, Some(&recovery)),
            told,
            "{answers:?}"
        );
        assert_eq!(
            transport.sent.lock().unwrap().iter().collect::<Vec<_>>(),
            sent
        );
    }
    // Nothing to hand over: the refusal stands.
    let transport = Script {
        answers: Mutex::new(vec![refuses()]),
        sent: Mutex::new(vec![]),
    };
    assert_eq!(
        put_record(&transport, URL, &record, None),
        Ok(PutAnswer::NotNewer)
    );
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "too many records")]
fn push_post_rejects_batches_over_the_record_cap() {
    let record = record();
    let key = iroh::SecretKey::generate();
    let entry = membership::sign(
        membership::RecordBody::Removal {
            fleet: record.body.id.clone(),
            signer: key.public().to_string(),
            counter: 1,
            subject: key.public().to_string(),
        },
        &key,
    );
    let _ = post_records(&NoSend, URL, &record.body.id, &vec![entry; 257]);
}

#[test]
fn registration_appends_pending_record_without_retagging_history() {
    let founder = iroh::SecretKey::generate();
    let (record, _) =
        fleet::found_network(&founder, &fleet::new_network_id().unwrap(), "garden").unwrap();
    let mut next = record.clone();
    next.body.version += 1;
    next = fleet::sign(next.body, fleet::Signer::Founder, &founder);
    let history = RelayHistory {
        records: vec![record.clone()],
        history: vec![],
    };
    let bytes = serialized_registration("test-token", &next, &history, "proof").unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["records"], serde_json::json!([record, next]));
    assert_eq!(body["history"], serde_json::json!([]));
    assert_eq!(history.records.len(), 1);
}

fn out_list() -> crate::relay_out::OutList {
    crate::relay_out::OutList {
        body: crate::relay_out::OutBody {
            network: "a".repeat(64),
            relay: URL.into(),
            version: 3,
            out: vec![],
            epoch: 0,
            record: 1,
            notices: vec![],
        },
        signature: "0".repeat(128),
    }
}

#[test]
fn put_out_maps_answers_and_sends_the_list_to_its_network() {
    let list = out_list();
    for (status, body, expected) in [
        (200, br#"{"version":3}"#.as_slice(), OutAnswer::Taken(3)),
        (409, br#"{"version":9}"#.as_slice(), OutAnswer::NotNewer(9)),
        (
            404,
            b"the network is not registered here".as_slice(),
            OutAnswer::NotRegistered,
        ),
        (404, b"Not Found".as_slice(), OutAnswer::NotUnderstood),
        (
            404,
            b"the network is not registered here\n".as_slice(),
            OutAnswer::NotUnderstood,
        ),
        (
            404,
            b"private relay words".as_slice(),
            OutAnswer::NotUnderstood,
        ),
    ] {
        let transport = Answer::new(status, body);
        assert_eq!(put_out(&transport, URL, &list), Ok(expected));
        let calls = transport.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert!(matches!(calls[0].0, RelayMethod::Put));
        assert_eq!(
            calls[0].1,
            format!(
                "https://relay.example/base/radio/v1/networks/{}/out",
                "a".repeat(64)
            )
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&calls[0].2).unwrap(),
            serde_json::to_value(&list).unwrap()
        );
    }
}

#[test]
fn put_out_refuses_malformed_or_exhausted_versions() {
    let list = out_list();
    for status in [200, 409] {
        for body in [
            "{}",
            "not json",
            r#"{"version":0}"#,
            r#"{"version":-1}"#,
            r#"{"version":null}"#,
            r#"{"version":"1"}"#,
            r#"{"version":1.5}"#,
            r#"{"version":9223372036854775807}"#,
            r#"{"version":9223372036854775808}"#,
        ] {
            assert_eq!(
                put_out(&Answer::new(status, body.as_bytes()), URL, &list),
                Err(Fail::Unreachable),
                "status {status}, body {body}"
            );
        }
    }
    assert_eq!(
        put_out(&Answer::new(200, br#"{"version":1}"#), URL, &list),
        Ok(OutAnswer::Taken(1))
    );
    assert_eq!(
        put_out(
            &Answer::new(409, br#"{"version":9223372036854775806}"#),
            URL,
            &list
        ),
        Ok(OutAnswer::NotNewer(9_223_372_036_854_775_806))
    );
}

#[test]
fn put_out_refuses_other_statuses_and_oversized_answers() {
    let list = out_list();
    for status in [201, 400, 403, 500] {
        assert_eq!(
            put_out(&Answer::new(status, br#"{"version":3}"#), URL, &list),
            Err(Fail::Unreachable)
        );
    }
    for status in [200, 409, 404] {
        assert_eq!(
            put_out(
                &Answer::new(status, &vec![b' '; RELAY_ANSWER_MAX + 1]),
                URL,
                &list
            ),
            Err(Fail::Unreachable)
        );
    }
}
