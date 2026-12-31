use super::*;
use crate::endpoint::{ALPN, JOIN_ALPN};

#[test]
fn defaults_bound_connections_and_deadlines() {
    let limits = Limits::default();
    assert_eq!(limits.connections, 32);
    assert_eq!(limits.dialed, 64);
    assert_eq!(limits.per_key, 4);
    assert_eq!(limits.joins, 4);
    assert_eq!(limits.handshakes, 32);
    assert_eq!(limits.idle, Duration::from_secs(660));
    assert_eq!(limits.unused, Duration::from_secs(600));
    assert_eq!(limits.heartbeat, Duration::from_secs(15));
    assert_eq!(limits.failed, Duration::from_secs(45));
    assert_eq!(limits.backoff_min, Duration::from_secs(1));
    assert_eq!(limits.backoff_max, Duration::from_secs(60));
    assert_eq!(limits.frame, Duration::from_secs(5));
    assert_eq!(limits.dial, Duration::from_secs(5));
    assert_eq!(limits.close, Duration::from_secs(5));
    assert_eq!(limits.handshake, Duration::from_secs(5));
}

struct Book(Standing);

#[tokio::test]
async fn removal_during_handshake_closes_the_connection() {
    #[derive(Default)]
    struct Removing {
        refused: Arc<std::sync::atomic::AtomicBool>,
        gate: Mutex<Option<std::sync::Weak<Gate>>>,
    }
    impl Admission for Removing {
        fn standing(&self, key: &EndpointId) -> Standing {
            if self.refused.load(std::sync::atomic::Ordering::Acquire) {
                return Standing::Refused;
            }
            let gate = self.gate.lock().unwrap().as_ref().unwrap().clone();
            let refused = self.refused.clone();
            let key = *key;
            let (started, ready) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                refused.store(true, std::sync::atomic::Ordering::Release);
                started.send(()).unwrap();
                gate.upgrade().unwrap().close_key(&key);
            });
            ready.recv().unwrap();
            std::thread::sleep(Duration::from_millis(100));
            Standing::Accepted
        }
        fn join_open(&self) -> bool {
            false
        }
        fn fleet(&self) -> Option<String> {
            None
        }
    }
    let admission = Arc::new(Removing::default());
    let gate = Arc::new(Gate::new(admission.clone(), Limits::default()));
    *admission.gate.lock().unwrap() = Some(Arc::downgrade(&gate));
    let server = crate::endpoint::bind(
        crate::SecretKey::generate(),
        &["127.0.0.1:0".parse().unwrap()],
        gate,
    )
    .await
    .unwrap();
    let client = crate::endpoint::bind(
        crate::SecretKey::generate(),
        &["127.0.0.1:0".parse().unwrap()],
        Arc::new(Gate::new(
            Arc::new(Book(Standing::Accepted)),
            Limits::default(),
        )),
    )
    .await
    .unwrap();
    let addr = EndpointAddr::from(server.id()).with_ip_addr(server.bound_sockets()[0]);
    let (incoming, outgoing) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(
            async { server.accept().await.unwrap().await },
            client.connect(addr, ALPN)
        )
    })
    .await
    .unwrap();
    let closed = match outgoing {
        Ok(connection) => tokio::time::timeout(Duration::from_secs(1), connection.closed())
            .await
            .is_ok(),
        Err(_) => true,
    };
    drop(incoming);
    client.close().await;
    server.close().await;
    assert!(
        closed,
        "a removal during the handshake left the connection open"
    );
}

async fn accepting() -> (iroh::Endpoint, Arc<Gate>) {
    let gate = Arc::new(Gate::new(
        Arc::new(Book(Standing::Accepted)),
        Limits::default(),
    ));
    let endpoint = crate::endpoint::bind(
        crate::SecretKey::generate(),
        &["127.0.0.1:0".parse().unwrap()],
        gate.clone(),
    )
    .await
    .unwrap();
    (endpoint, gate)
}

/// A new connection from one to the other: its end there and its end here.
async fn between(
    client: &iroh::Endpoint,
    server: &iroh::Endpoint,
    alpn: &[u8],
) -> (Connection, Connection) {
    let addr = EndpointAddr::from(server.id()).with_ip_addr(server.bound_sockets()[0]);
    tokio::join!(
        async { server.accept().await.unwrap().await.unwrap() },
        async { client.connect(addr, alpn).await.unwrap() },
    )
}

#[tokio::test]
async fn a_topic_connection_is_counted_and_closed_by_its_rate() {
    use crate::{endpoint::GOSSIP_ALPN, topic_rate::Line};
    let ((server, _), (client, _)) = tokio::join!(accepting(), accepting());
    tokio::time::timeout(Duration::from_secs(5), async {
        let (incoming, outgoing) = between(&client, &server, GOSSIP_ALPN).await;
        let line = incoming.weak_handle();
        let before = line.received().unwrap();
        let mut send = outgoing.open_uni().await.unwrap();
        send.write_all(&[7; 20_000]).await.unwrap();
        while line.received().unwrap() < before + 20_000 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        line.close();
        assert_eq!(line.received(), None);
        let closed = outgoing.closed().await;
        assert!(
            matches!(&closed, iroh::endpoint::ConnectionError::ApplicationClosed(close)
                if close.error_code == crate::link::IDLE.into()),
            "{closed:?}"
        );
    })
    .await
    .unwrap();
    client.close().await;
    server.close().await;
}

#[tokio::test]
async fn only_a_topic_connection_is_held_to_the_first_window() {
    let ((server, _), (client, _)) = tokio::join!(accepting(), accepting());
    let much = vec![7; 1 << 20];
    // Nobody reads it there, so it all goes out only if there is room for all of it.
    let mut open = Vec::new();
    for (alpn, all) in [(ALPN, true), (crate::endpoint::GOSSIP_ALPN, false)] {
        let (incoming, outgoing) = between(&client, &server, alpn).await;
        let mut send = outgoing.open_bi().await.unwrap().0;
        let sent = tokio::time::timeout(Duration::from_secs(3), send.write_all(&much)).await;
        assert_eq!(sent.is_ok(), all, "{sent:?}");
        open.push((incoming, outgoing, send));
    }
    drop(open);
    client.close().await;
    server.close().await;
}

#[tokio::test]
async fn a_topic_connection_is_given_more_after_a_time_with_none() {
    use crate::endpoint::GOSSIP_ALPN;
    let ((server, gate), (client, _)) = tokio::join!(accepting(), accepting());
    tokio::time::timeout(Duration::from_secs(20), async {
        // One comes and goes, and once all of it is forgotten nobody takes turns.
        let (_incoming, outgoing) = between(&client, &server, GOSSIP_ALPN).await;
        outgoing.close(0u32.into(), &[]);
        while !gate.topic_rates.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let (incoming, outgoing) = between(&client, &server, GOSSIP_ALPN).await;
        // More than a connection may bring in at first, and then a second stream.
        for length in [300 << 10, 1] {
            let reading = async {
                let mut stream = incoming.accept_uni().await.unwrap();
                stream.read_to_end(1 << 20).await.unwrap().len()
            };
            let writing = async {
                let mut send = outgoing.open_uni().await.unwrap();
                send.write_all(&vec![7; length]).await.unwrap();
                send.finish().unwrap();
            };
            assert_eq!(tokio::join!(reading, writing).0, length);
        }
    })
    .await
    .unwrap();
    client.close().await;
    server.close().await;
}

#[test]
fn gossip_handshakes_only_keep_audited_accepted_members() {
    let key = iroh::SecretKey::generate().public();
    for (state, standing, expected) in [
        ("accepted", Standing::Accepted, true),
        ("pending", Standing::Unknown, false),
        ("blocked", Standing::Refused, false),
        ("unknown", Standing::Unknown, false),
    ] {
        let gate = Gate::new(Arc::new(Book(standing)), Limits::default());
        assert_eq!(
            gate.member_protocol(b"radio-gossip/1", &key, standing),
            expected,
            "{state}"
        );
    }
}

#[tokio::test]
async fn gossip_dials_only_accepted_members() {
    let remote = EndpointAddr::from(iroh::SecretKey::generate().public());
    for (state, standing, expected) in [
        ("accepted", Standing::Accepted, true),
        ("pending", Standing::Unknown, false),
        ("blocked", Standing::Refused, false),
        ("unknown", Standing::Unknown, false),
    ] {
        let gate = Gate::new(Arc::new(Book(standing)), Limits::default());
        assert_eq!(
            matches!(
                gate.before_connect(&remote, b"radio-gossip/1").await,
                BeforeConnectOutcome::Accept
            ),
            expected,
            "{state}"
        );
    }
}
impl Admission for Book {
    fn standing(&self, _: &EndpointId) -> Standing {
        self.0
    }
    fn join_open(&self) -> bool {
        false
    }
    fn fleet(&self) -> Option<String> {
        None
    }
}

#[tokio::test(flavor = "current_thread")]
async fn outgoing_admission_checks_standing_and_alpn() {
    let remote = EndpointAddr::from(iroh::SecretKey::generate().public());
    for (standing, outcomes) in [
        (Standing::Accepted, [true, true, false]),
        (Standing::Refused, [false, false, false]),
        (Standing::Unknown, [false, true, false]),
    ] {
        let gate = Gate::new(Arc::new(Book(standing)), Limits::default());
        for (alpn, expected) in [ALPN, JOIN_ALPN, b"radio/2"].into_iter().zip(outcomes) {
            let accepted = matches!(
                gate.before_connect(&remote, alpn).await,
                BeforeConnectOutcome::Accept
            );
            assert_eq!(accepted, expected);
        }
    }
}

#[test]
fn debug_hides_membership() {
    let gate = Gate::new(Arc::new(Book(Standing::Accepted)), Limits::default());
    assert_eq!(format!("{gate:?}"), "Gate { .. }");
}

#[test]
fn delivery_space_includes_reservations_in_other_folders() {
    let path = std::env::temp_dir().join(format!("radio-gate-space-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let mut db = FleetDb::open(&path.join("fleet.db")).unwrap();
    db.set_delivery_folder("notes", &path.join("inbox"), None)
        .unwrap();
    let folder = db.delivery_folder("notes").unwrap().unwrap();
    let dir = crate::delivery::open_folder(&folder).unwrap();
    let available = crate::delivery::available(&dir).unwrap();
    let gate = Gate::new(Arc::new(Book(Standing::Accepted)), Limits::default());
    // A reservation in a different folder exhausts this volume's available space.
    gate.files
        .lock()
        .unwrap()
        .folders
        .insert((folder.dev, folder.ino.wrapping_add(1)), (1, available));
    assert_eq!(
        gate.reserve_delivery(iroh::SecretKey::generate().public(), &folder, "one.txt", 1)
            .err(),
        Some(crate::wire::SPACE)
    );
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn delivery_reservations_bound_keys_slots_and_folder_bytes_and_drop_releases_them() {
    let path = std::env::temp_dir().join(format!("radio-gate-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let mut db = FleetDb::open(&path.join("fleet.db")).unwrap();
    db.set_delivery_folder("notes", &path.join("inbox"), None)
        .unwrap();
    let folder = db.delivery_folder("notes").unwrap().unwrap();
    let gate = Gate::new(
        Arc::new(Book(Standing::Accepted)),
        Limits {
            deliveries: 2,
            ..Limits::default()
        },
    );
    let a = iroh::SecretKey::generate().public();
    let b = iroh::SecretKey::generate().public();
    let c = iroh::SecretKey::generate().public();
    let (_, first) = gate.reserve_delivery(a, &folder, "one.txt", 3).unwrap();
    assert_eq!(
        gate.reserve_delivery(a, &folder, "two.txt", 1).err(),
        Some(crate::wire::BUSY)
    );
    let (_, second) = gate.reserve_delivery(b, &folder, "two.txt", 4).unwrap();
    assert_eq!(
        gate.reserve_delivery(c, &folder, "three.txt", 1).err(),
        Some(crate::wire::BUSY)
    );
    assert_eq!(
        gate.files.lock().unwrap().folders[&(folder.dev, folder.ino)],
        (2, 7)
    );
    drop(first);
    let (_, third) = gate.reserve_delivery(a, &folder, "one.txt", 5).unwrap();
    drop(second);
    drop(third);
    assert!(gate.files.lock().unwrap().keys.is_empty());
    assert!(gate.files.lock().unwrap().folders.is_empty());
    assert_eq!(gate.deliveries.available_permits(), 2);
    let (_, reservation) = gate.reserve_delivery(a, &folder, "one.txt", 1).unwrap();
    let dir = crate::delivery::prepare(&folder, "one.txt").unwrap();
    assert_eq!(
        crate::delivery::write_open(&dir, "one.txt", |_| Err("stopped")),
        Err("stopped")
    );
    drop(reservation);
    assert!(gate.reserve_delivery(a, &folder, "one.txt", 1).is_ok());
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn shared_gates_bound_folder_reservations_and_release_them() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("shared-gate-folder-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let mut db = FleetDb::open(&path.join("fleet.db")).unwrap();
    db.set_delivery_folder("notes", &path.join("inbox"), None)
        .unwrap();
    let folder = db.delivery_folder("notes").unwrap().unwrap();
    for index in 0..crate::wire::FOLDER_FILES - 1 {
        std::fs::write(path.join("inbox").join(format!("{index}.txt")), []).unwrap();
    }
    let shared = Arc::default();
    let first =
        Gate::new(Arc::new(Book(Standing::Accepted)), Limits::default()).with_shared(&shared);
    let second =
        Gate::new(Arc::new(Book(Standing::Accepted)), Limits::default()).with_shared(&shared);
    let key = iroh::SecretKey::generate().public();
    let (_, held) = first.reserve_delivery(key, &folder, "one.txt", 1).unwrap();
    assert_eq!(
        second
            .reserve_delivery(iroh::SecretKey::generate().public(), &folder, "two.txt", 1)
            .err(),
        Some(crate::wire::FULL)
    );
    assert_eq!(
        second.reserve_delivery(key, &folder, "two.txt", 1).err(),
        Some(crate::wire::BUSY)
    );
    drop(held);
    assert!(second.reserve_delivery(key, &folder, "two.txt", 1).is_ok());
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn shared_gates_bound_total_deliveries_and_release_them() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("shared-gate-deliveries-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let mut db = FleetDb::open(&path.join("fleet.db")).unwrap();
    db.set_delivery_folder("notes", &path.join("inbox"), None)
        .unwrap();
    let folder = db.delivery_folder("notes").unwrap().unwrap();
    let shared = Arc::default();
    let first =
        Gate::new(Arc::new(Book(Standing::Accepted)), Limits::default()).with_shared(&shared);
    let second =
        Gate::new(Arc::new(Book(Standing::Accepted)), Limits::default()).with_shared(&shared);
    let mut held = Vec::new();
    for index in 0..4 {
        let gate = if index % 2 == 0 { &first } else { &second };
        held.push(
            gate.reserve_delivery(
                iroh::SecretKey::generate().public(),
                &folder,
                &format!("{index}.txt"),
                1,
            )
            .unwrap(),
        );
    }
    for gate in [&first, &second] {
        assert_eq!(
            gate.reserve_delivery(
                iroh::SecretKey::generate().public(),
                &folder,
                "fifth.txt",
                1
            )
            .err(),
            Some(crate::wire::BUSY)
        );
    }
    held.pop();
    let smaller = Gate::new(
        Arc::new(Book(Standing::Accepted)),
        Limits {
            deliveries: 1,
            ..Limits::default()
        },
    )
    .with_shared(&shared);
    assert_eq!(
        smaller
            .reserve_delivery(
                iroh::SecretKey::generate().public(),
                &folder,
                "small.txt",
                1
            )
            .err(),
        Some(crate::wire::BUSY)
    );
    assert!(
        second
            .reserve_delivery(
                iroh::SecretKey::generate().public(),
                &folder,
                "fifth.txt",
                1
            )
            .is_ok()
    );
    drop(held);
    let (_, held) = smaller
        .reserve_delivery(
            iroh::SecretKey::generate().public(),
            &folder,
            "small.txt",
            1,
        )
        .unwrap();
    assert_eq!(
        smaller
            .reserve_delivery(
                iroh::SecretKey::generate().public(),
                &folder,
                "second.txt",
                1
            )
            .err(),
        Some(crate::wire::BUSY)
    );
    drop(held);
    std::fs::remove_dir_all(path).unwrap();
}

#[tokio::test(start_paused = true)]
async fn nonmembers_are_audited_once_without_another_standing_lookup() {
    struct Audit(std::sync::Mutex<Vec<String>>);
    impl crate::handler::Handlers for Audit {
        fn has_handler(&self, _app: &str) -> bool {
            false
        }
        fn run(&self, _envelope: &crate::handler::Envelope<'_>) -> crate::handler::Ran {
            crate::handler::Ran::NoHandler
        }
        fn refused(&self, _key: &EndpointId, name: Option<&str>, app: &str, reason: &str) {
            assert_eq!(name, None);
            assert_eq!(app, "");
            self.0.lock().unwrap().push(reason.into());
        }
    }
    let audit = Arc::new(Audit(std::sync::Mutex::new(Vec::new())));
    let gate = Gate::with_handlers(
        Arc::new(Book(Standing::Accepted)),
        Limits::default(),
        audit.clone(),
    );
    let key = crate::SecretKey::generate().public();
    assert!(gate.audited_member(&key, Standing::Accepted));
    assert!(audit.0.lock().unwrap().is_empty());
    for standing in [Standing::Unknown, Standing::Refused] {
        assert!(!gate.audited_member(&key, standing));
        assert_eq!(*audit.0.lock().unwrap(), vec!["not_member"]);
    }
    // Stream refusals and handshake refusals share this one budget.
    gate.messages.refused(
        &crate::handler::Envelope {
            network: &"a".repeat(64),
            scope: "personal",
            app: "",
            from: key,
            from_name: None,
            id: "",
            body: "",
        },
        "not_member",
    );
    assert_eq!(*audit.0.lock().unwrap(), vec!["not_member"]);
    // Accepted members' other refusal reasons remain visible even during a flood.
    for _ in 0..100 {
        gate.messages.audit(&key, None, "", "clock");
    }
    assert_eq!(audit.0.lock().unwrap().len(), 101);
}

#[tokio::test(start_paused = true)]
async fn nonmember_audit_is_capped_per_key_and_over_a_rolling_minute() {
    struct Audit(std::sync::Mutex<usize>);
    impl crate::handler::Handlers for Audit {
        fn has_handler(&self, _app: &str) -> bool {
            false
        }
        fn run(&self, _envelope: &crate::handler::Envelope<'_>) -> crate::handler::Ran {
            crate::handler::Ran::NoHandler
        }
        fn refused(&self, _key: &EndpointId, _name: Option<&str>, _app: &str, reason: &str) {
            assert_eq!(reason, "not_member");
            *self.0.lock().unwrap() += 1;
        }
    }
    let audit = Arc::new(Audit(std::sync::Mutex::new(0)));
    let gate = Gate::with_handlers(
        Arc::new(Book(Standing::Unknown)),
        Limits::default(),
        audit.clone(),
    );
    let key = crate::SecretKey::generate().public();
    assert!(!gate.audited_member(&key, Standing::Unknown));
    for _ in 1..100 {
        assert!(!gate.audited_member(&crate::SecretKey::generate().public(), Standing::Unknown));
    }
    assert_eq!(*audit.0.lock().unwrap(), 60);
    tokio::time::advance(Duration::from_secs(59)).await;
    assert!(!gate.audited_member(&key, Standing::Unknown));
    assert_eq!(*audit.0.lock().unwrap(), 60);
    tokio::time::advance(Duration::from_secs(1)).await;
    assert!(!gate.audited_member(&key, Standing::Unknown));
    assert_eq!(*audit.0.lock().unwrap(), 61);
    // Expiry is per entry, rather than resetting the counter on a wall-clock minute.
    tokio::time::advance(Duration::from_secs(1)).await;
    for _ in 0..59 {
        assert!(!gate.audited_member(&crate::SecretKey::generate().public(), Standing::Unknown));
    }
    tokio::time::advance(Duration::from_secs(59)).await;
    assert!(!gate.audited_member(&key, Standing::Unknown));
    assert!(!gate.audited_member(&crate::SecretKey::generate().public(), Standing::Unknown));
    assert_eq!(*audit.0.lock().unwrap(), 121);
}

#[tokio::test]
async fn waiting_requests_pass_the_join_gate_but_unknown_and_blocked_keys_do_not() {
    let path = std::env::temp_dir().join(format!("radio-waiting-gate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let founder = crate::SecretKey::generate();
    let newcomer = crate::SecretKey::generate();
    let mut db = FleetDb::open(&path.join("network.db")).unwrap();
    db.found_network(
        &founder,
        &"a".repeat(64),
        "garden",
        &path.join("recovery.key"),
    )
    .unwrap();
    let (code, _) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    let consent = crate::membership::consent(
        &newcomer,
        &code.network,
        &founder.public().to_string(),
        "cedar",
        &[],
    );
    db.admit_network(
        &founder,
        &code,
        &newcomer.public(),
        "cedar",
        &[],
        &consent,
        10.0,
    )
    .unwrap();
    assert!(!db.join_open(10.0).unwrap());
    let db = Arc::new(Mutex::new(db));
    for case in 0..4 {
        if case == 1 {
            db.lock()
                .unwrap()
                .admit_accept(&founder, &newcomer.public().to_string(), 10.0)
                .unwrap();
        }
        if case == 3 {
            db.lock()
                .unwrap()
                .block(&newcomer.public().to_string())
                .unwrap();
        }
        let key = if case == 2 {
            crate::SecretKey::generate()
        } else {
            newcomer.clone()
        };
        let server = crate::endpoint::bind(
            founder.clone(),
            &["127.0.0.1:0".parse().unwrap()],
            Arc::new(Gate::new(db.clone(), Limits::default())),
        )
        .await
        .unwrap();
        let client = crate::endpoint::bind(
            key,
            &["127.0.0.1:0".parse().unwrap()],
            Arc::new(Gate::new(
                Arc::new(Book(Standing::Unknown)),
                Limits::default(),
            )),
        )
        .await
        .unwrap();
        let remote = EndpointAddr::from(founder.public()).with_ip_addr(server.bound_sockets()[0]);
        let (incoming, _) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(
                async { server.accept().await.unwrap().await },
                client.connect(remote, JOIN_ALPN)
            )
        })
        .await
        .unwrap();
        assert_eq!(incoming.is_ok(), case < 2, "case {case}");
        client.close().await;
        server.close().await;
    }
    drop(db);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn waiting_requests_pass_the_join_rule_without_open_codes() {
    let path = std::env::temp_dir().join(format!("radio-waiting-rule-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let founder = crate::SecretKey::generate();
    let newcomer = crate::SecretKey::generate();
    let mut db = FleetDb::open(&path.join("network.db")).unwrap();
    db.found_network(
        &founder,
        &"a".repeat(64),
        "garden",
        &path.join("recovery.key"),
    )
    .unwrap();
    let (code, _) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    let consent = crate::membership::consent(
        &newcomer,
        &code.network,
        &founder.public().to_string(),
        "cedar",
        &[],
    );
    db.admit_network(
        &founder,
        &code,
        &newcomer.public(),
        "cedar",
        &[],
        &consent,
        10.0,
    )
    .unwrap();
    let db = Arc::new(Mutex::new(db));
    let gate = Gate::new(db.clone(), Limits::default());
    assert!(!gate.admission.join_open());
    assert!(gate.join_allowed(&newcomer.public(), Side::Server));
    assert!(!gate.join_allowed(&crate::SecretKey::generate().public(), Side::Server));
    db.lock()
        .unwrap()
        .admit_accept(&founder, &newcomer.public().to_string(), 10.0)
        .unwrap();
    assert!(gate.join_allowed(&newcomer.public(), Side::Server));
    db.lock()
        .unwrap()
        .block(&newcomer.public().to_string())
        .unwrap();
    assert!(!gate.join_allowed(&newcomer.public(), Side::Server));
    drop(gate);
    drop(db);
    std::fs::remove_dir_all(path).unwrap();
}

#[tokio::test]
async fn protocol_sets_never_cross_the_gate() {
    use crate::endpoint::Alpns;
    let remote = EndpointAddr::from(iroh::SecretKey::generate().public());
    for own in [Alpns::PERSONAL, Alpns::NETWORK] {
        for standing in [Standing::Accepted, Standing::Unknown, Standing::Refused] {
            let gate = Gate::new(Arc::new(Book(standing)), Limits::default()).with_alpns(own);
            for set in [Alpns::PERSONAL, Alpns::NETWORK] {
                for alpn in [set.main, set.join].into_iter().chain(set.gossip) {
                    let member = set == own && alpn != own.join && standing == Standing::Accepted;
                    assert_eq!(gate.member_protocol(alpn, &remote.id, standing), member);
                    let join = set == own && alpn == own.join && standing != Standing::Refused;
                    assert_eq!(
                        matches!(
                            gate.before_connect(&remote, alpn).await,
                            BeforeConnectOutcome::Accept
                        ),
                        member || join
                    );
                }
            }
        }
    }
}

#[tokio::test]
async fn network_gate_refuses_every_other_protocol() {
    use crate::endpoint::Alpns;
    let remote = EndpointAddr::from(iroh::SecretKey::generate().public());
    let gate =
        Gate::new(Arc::new(Book(Standing::Accepted)), Limits::default()).with_alpns(Alpns::NETWORK);
    for alpn in [
        b"radio-gossip/1".as_slice(),
        b"radio-net-gossip/1",
        b"unknown",
        b"",
    ] {
        assert!(!gate.member_protocol(alpn, &remote.id, Standing::Accepted));
        assert!(matches!(
            gate.before_connect(&remote, alpn).await,
            BeforeConnectOutcome::Reject
        ));
    }
}

#[tokio::test]
async fn a_notice_allows_only_the_member_dial_to_a_refused_key() {
    struct Notice;
    impl Admission for Notice {
        fn standing(&self, _: &EndpointId) -> Standing {
            Standing::Refused
        }
        fn refusal(&self, _: &EndpointId) -> Vec<u8> {
            b"notice".to_vec()
        }
        fn join_open(&self) -> bool {
            false
        }
        fn fleet(&self) -> Option<String> {
            None
        }
    }
    let remote = EndpointAddr::from(crate::SecretKey::generate().public());
    for alpns in [
        crate::endpoint::Alpns::PERSONAL,
        crate::endpoint::Alpns::NETWORK,
    ] {
        let gate = Gate::new(Arc::new(Notice), Limits::default()).with_alpns(alpns);
        assert!(matches!(
            gate.before_connect(&remote, alpns.main).await,
            BeforeConnectOutcome::Accept
        ));
        for alpn in [alpns.join, b"unknown"].into_iter().chain(alpns.gossip) {
            assert!(matches!(
                gate.before_connect(&remote, alpn).await,
                BeforeConnectOutcome::Reject
            ));
        }
    }
}

#[tokio::test]
async fn notice_watchers_bound_reasons_and_do_not_hold_connections() {
    #[derive(Default)]
    struct Notices(Mutex<Vec<(EndpointId, Vec<u8>)>>);
    impl Admission for Notices {
        fn standing(&self, _: &EndpointId) -> Standing {
            Standing::Accepted
        }
        fn join_open(&self) -> bool {
            false
        }
        fn fleet(&self) -> Option<String> {
            None
        }
        fn refused(&self, from: &EndpointId, reason: &[u8]) -> bool {
            self.0.lock().unwrap().push((*from, reason.to_vec()));
            false
        }
    }
    let notices = Arc::new(Notices::default());
    let client = crate::endpoint::bind(
        crate::SecretKey::generate(),
        &["127.0.0.1:0".parse().unwrap()],
        Arc::new(Gate::new(notices.clone(), Limits::default())),
    )
    .await
    .unwrap();
    let server = crate::endpoint::bind(
        crate::SecretKey::generate(),
        &["127.0.0.1:0".parse().unwrap()],
        Arc::new(Gate::new(
            Arc::new(Book(Standing::Accepted)),
            Limits::default(),
        )),
    )
    .await
    .unwrap();
    let addr = EndpointAddr::from(server.id()).with_ip_addr(server.bound_sockets()[0]);
    for (code, size) in [
        (REFUSED, 0),
        (REFUSED, 1),
        (REFUSED, REFUSAL_MAX),
        (REFUSED, REFUSAL_MAX + 1),
        (crate::link::IDLE, 1),
    ] {
        let (incoming, outgoing) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(
                async { server.accept().await.unwrap().await.unwrap() },
                client.connect(addr.clone(), ALPN)
            )
        })
        .await
        .unwrap();
        let outgoing = outgoing.unwrap();
        incoming.close(code.into(), &vec![b'x'; size]);
        outgoing.closed().await;
    }
    let _ = tokio::time::timeout(Duration::from_secs(5), async {
        while notices.0.lock().unwrap().len() < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert_eq!(
        *notices.0.lock().unwrap(),
        vec![
            (server.id(), vec![b'x'; 1]),
            (server.id(), vec![b'x'; REFUSAL_MAX])
        ]
    );
    let (incoming, outgoing) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(
            async { server.accept().await.unwrap().await.unwrap() },
            client.connect(addr, ALPN)
        )
    })
    .await
    .unwrap();
    let outgoing = outgoing.unwrap();
    let closed = outgoing.weak_handle().closed();
    drop(outgoing);
    tokio::time::timeout(Duration::from_secs(5), closed)
        .await
        .unwrap();
    drop(incoming);
    client.close().await;
    server.close().await;
}
