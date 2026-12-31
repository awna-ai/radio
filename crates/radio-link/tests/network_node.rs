#![cfg(feature = "relay")]
mod common;

use common::{SHA, bounded};
use radio_link::{
    SecretKey,
    admit::Limits,
    fleet_db::{FleetDb, Role, State},
    moderation::{Act, ModerationRecord},
    node::Node,
    participant::Record,
};
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

struct Store {
    db: Arc<Mutex<FleetDb>>,
    dir: PathBuf,
}

impl Store {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "radio-network-node-{}-{}",
            std::process::id(),
            SecretKey::generate().public()
        ));
        Self {
            db: Arc::new(Mutex::new(FleetDb::open(&dir.join("fleet.db")).unwrap())),
            dir,
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_network_node_refuses_no_relays_before_binding() {
    assert_eq!(
        radio_link::endpoint::NetworkRelays::new(&[], &[]).err(),
        Some("the network names no relay")
    );
}

#[test]
fn an_arriving_removal_stops_the_network_node_and_closes_its_link() {
    use radio_link::{
        handler::NoHandlers,
        link::{Link, Local},
        membership::{self, NetworkJoinAnswer},
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let founder_store = Store::new();
    let member_store = Store::new();
    let founder = SecretKey::generate();
    let member = SecretKey::generate();
    let network = radio_link::fleet::new_network_id().unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    {
        let mut db = founder_store.db.lock().unwrap();
        db.found_network(
            &founder,
            &network,
            "garden",
            &founder_store.dir.join("recovery.key"),
        )
        .unwrap();
        let (code, _) = db
            .create_network_code(&founder, None, None, None, now)
            .unwrap();
        let consent = membership::consent(
            &member,
            &network,
            &founder.public().to_string(),
            "orchard",
            &[],
        );
        assert!(matches!(
            db.admit_network(
                &founder,
                &code,
                &member.public(),
                "orchard",
                &[],
                &consent,
                now,
            )
            .unwrap(),
            NetworkJoinAnswer::Waiting
        ));
        db.admit_accept(&founder, &member.public().to_string(), now)
            .unwrap();
        let NetworkJoinAnswer::Admitted { view } = db
            .admit_network(
                &founder,
                &code,
                &member.public(),
                "orchard",
                &[],
                &consent,
                now,
            )
            .unwrap()
        else {
            panic!("the member was not admitted");
        };
        member_store
            .db
            .lock()
            .unwrap()
            .joined_network(&member.public(), &code, &view, now)
            .unwrap();
    }
    let server = runtime.block_on(common::test_relay());
    let relay = common::test_relay_url(&server);
    let node = Node::start_network(
        member.clone(),
        radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
        None,
        member_store.db.clone(),
        SHA.into(),
        Limits::default(),
        Arc::new(radio_link::link::Together::new(network.clone(), true)),
        Arc::new(radio_link::handler::NoHandlers),
        None,
        None,
        Arc::default(),
        None,
        None,
        None,
        None,
    )
    .unwrap();
    runtime.block_on(async {
        let link = bounded(Link::bind_network(
            founder.clone(),
            radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
            None,
            founder_store.db.clone(),
            Limits::default(),
            Local {
                rooms: None,
                room_cache: None,
                rooms_only: false,
                shared: Arc::default(),
                deliveries: None,
                name: "garden".into(),
                sha: SHA.into(),
                clients: None,
            },
            Arc::new(NoHandlers),
            Arc::new(radio_link::link::Together::new(network.clone(), true)),
        ))
        .await
        .unwrap();
        bounded(node.link().endpoint().online()).await;
        bounded(link.endpoint().online()).await;
        let peer = bounded(link.dial(node.id(), &[])).await.unwrap();
        let removal = founder_store
            .db
            .lock()
            .unwrap()
            .remove(&founder, &member.public().to_string(), now)
            .unwrap()
            .0;
        bounded(peer.send_record(&removal)).await.unwrap();
        bounded(async {
            while node.running() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(member_store.db.lock().unwrap().fleet().unwrap().is_none());
        bounded(peer.connection().closed()).await;
        bounded(link.close()).await;
    });
    drop(node);
    runtime.block_on(async { bounded(server.shutdown()).await.unwrap() });
}

#[test]
fn a_network_node_answers_a_relay_only_join_and_stores_the_waiter() {
    use radio_link::{
        frame::{self, CONTROL_CAP, RECORD_CAP},
        handler::NoHandlers,
        link::{Link, Local},
        membership::{self, NetworkJoinAnswer},
        wire::JoinRequest,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let store = Store::new();
    let founder = SecretKey::generate();
    let network = radio_link::fleet::new_network_id().unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let (code, _) = {
        let mut db = store.db.lock().unwrap();
        db.found_network(
            &founder,
            &network,
            "garden",
            &store.dir.join("recovery.key"),
        )
        .unwrap();
        db.create_network_code(&founder, None, None, None, now)
            .unwrap()
    };
    let server = runtime.block_on(common::test_relay());
    let relay = common::test_relay_url(&server);
    let node = Node::start_network(
        founder.clone(),
        radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
        None,
        store.db.clone(),
        SHA.into(),
        Limits::default(),
        Arc::new(radio_link::link::Together::new(network.clone(), true)),
        Arc::new(radio_link::handler::NoHandlers),
        None,
        None,
        Arc::default(),
        None,
        None,
        None,
        None,
    )
    .unwrap();
    assert!(node.running());
    assert!(node.addrs().is_empty());
    assert!(node.link().endpoint().bound_sockets().is_empty());
    let newcomer = SecretKey::generate();
    runtime.block_on(async {
        let link = bounded(Link::bind_network(
            newcomer.clone(),
            radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
            None,
            common::Book::new(),
            Limits::default(),
            Local {
                rooms: None,
                room_cache: None,
                rooms_only: false,
                shared: Arc::default(),
                deliveries: None,
                name: "orchard".into(),
                sha: SHA.into(),
                clients: None,
            },
            Arc::new(NoHandlers),
            Arc::new(radio_link::link::Together::new(network.clone(), true)),
        ))
        .await
        .unwrap();
        assert_eq!(
            link.name(),
            radio_link::wire::short_name(&newcomer.public().to_string())
        );
        bounded(node.link().endpoint().online()).await;
        bounded(link.endpoint().online()).await;
        let connection = bounded(link.dial_join(node.id(), &[])).await.unwrap();
        assert_eq!(connection.alpn(), radio_link::endpoint::NET_JOIN_ALPN);
        assert!(
            connection
                .paths()
                .iter()
                .all(|path| matches!(path.remote_addr(), iroh::TransportAddr::Relay(_)))
        );
        let (mut send, mut recv) = bounded(connection.open_bi()).await.unwrap();
        bounded(frame::write(
            &mut send,
            &JoinRequest {
                code: code.encode(),
                consent: membership::consent(
                    &newcomer,
                    &network,
                    &founder.public().to_string(),
                    "orchard",
                    &[],
                ),
                name: "orchard".into(),
                addrs: vec![],
                chosen: None,
            },
            CONTROL_CAP,
        ))
        .await
        .unwrap();
        send.finish().unwrap();
        let answer: NetworkJoinAnswer = bounded(frame::read(&mut recv, RECORD_CAP)).await.unwrap();
        assert!(matches!(answer, NetworkJoinAnswer::Waiting));
        let waiting = store
            .db
            .lock()
            .unwrap()
            .computer(&newcomer.public().to_string())
            .unwrap();
        assert_eq!(waiting.state, State::Pending);
        assert_eq!(waiting.name.as_deref(), Some(named(&newcomer).as_str()));
        assert!(waiting.addrs.is_empty());
        connection.close(0u32.into(), &[]);
        bounded(link.close()).await;
    });
    drop(node);
    runtime.block_on(async { bounded(server.shutdown()).await.unwrap() });
}

#[test]
fn a_network_ask_refuses_no_relays_before_binding() {
    let code = radio_link::code::NetworkCode::new(
        "a".repeat(64),
        SecretKey::generate().public(),
        radio_link::code::NetworkHints::default(),
    )
    .unwrap();
    assert_eq!(
        radio_link::node::ask_network(
            SecretKey::generate(),
            &[],
            &code,
            None,
            SHA.into(),
            Limits::default(),
        )
        .unwrap_err(),
        "the network names no relay"
    );
}

#[test]
fn a_one_shot_network_ask_waits_then_receives_the_admitted_record() {
    use radio_link::join::NetworkAsk;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let store = Store::new();
    let founder = SecretKey::generate();
    let network = radio_link::fleet::new_network_id().unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let (code, record) = {
        let mut db = store.db.lock().unwrap();
        let record = db
            .found_network(
                &founder,
                &network,
                "garden",
                &store.dir.join("recovery.key"),
            )
            .unwrap();
        let (code, _) = db
            .create_network_code(&founder, None, None, None, now)
            .unwrap();
        (code, record)
    };
    let server = runtime.block_on(common::test_relay());
    let relay = common::test_relay_url(&server);
    let node = Node::start_network(
        founder.clone(),
        radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
        None,
        store.db.clone(),
        SHA.into(),
        Limits::default(),
        Arc::new(radio_link::link::Together::new(network.clone(), true)),
        Arc::new(radio_link::handler::NoHandlers),
        None,
        None,
        Arc::default(),
        None,
        None,
        None,
        None,
    )
    .unwrap();
    let newcomer = SecretKey::generate();
    runtime.block_on(async {
        bounded(node.link().endpoint().online()).await;
        for accepted in [false, true] {
            if accepted {
                let (_, introduction) = store
                    .db
                    .lock()
                    .unwrap()
                    .admit_accept(&founder, &newcomer.public().to_string(), now)
                    .unwrap();
                let radio_link::membership::RecordBody::Introduction { name, .. } =
                    introduction.body
                else {
                    panic!("not an introduction")
                };
                assert_eq!(name, named(&newcomer), "the name its ask carried");
            }
            let key = newcomer.clone();
            let relay = relay.clone();
            let code = code.clone();
            let chosen =
                radio_link::participant::own_name(&key, &code.network, "Lee Park", now).unwrap();
            let answer = bounded(tokio::task::spawn_blocking(move || {
                radio_link::node::ask_network(
                    key,
                    &[relay],
                    &code,
                    Some(&chosen),
                    SHA.into(),
                    Limits::default(),
                )
            }))
            .await
            .unwrap()
            .unwrap();
            match (accepted, answer) {
                (false, NetworkAsk::Waiting) => {
                    assert_eq!(
                        store
                            .db
                            .lock()
                            .unwrap()
                            .computer(&newcomer.public().to_string())
                            .unwrap()
                            .state,
                        State::Pending
                    );
                    let waiting = store.db.lock().unwrap().waiting_participants().unwrap();
                    let name = &waiting[&newcomer.public().to_string()].name;
                    assert_eq!(name.as_deref(), Some("Lee Park"));
                }
                (true, NetworkAsk::Admitted(view)) => {
                    assert_eq!(view.fleet, record);
                    assert_eq!(view.computers[0].name, named(&founder));
                }
                _ => panic!("the network ask answered with the wrong admission state"),
            }
        }
    });
    drop(node);
    runtime.block_on(async { bounded(server.shutdown()).await.unwrap() });
}

#[test]
fn a_node_accept_refuses_before_sending() {
    use std::time::{Duration, Instant};
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let store = Store::new();
    let founder = SecretKey::generate();
    let network = radio_link::fleet::new_network_id().unwrap();
    store
        .db
        .lock()
        .unwrap()
        .found_network(
            &founder,
            &network,
            "garden",
            &store.dir.join("recovery.key"),
        )
        .unwrap();
    let node = Node::start_network(
        founder,
        radio_link::endpoint::NetworkRelays::new(&["https://relay.example".into()], &[]).unwrap(),
        None,
        store.db.clone(),
        SHA.into(),
        Limits::default(),
        Arc::new(radio_link::link::Together::new(network.clone(), true)),
        Arc::new(radio_link::handler::NoHandlers),
        None,
        None,
        Arc::default(),
        None,
        None,
        None,
        None,
    )
    .unwrap();
    let start = Instant::now();
    assert_eq!(
        node.admit_accept("unknown", 10.0).err(),
        Some("no such computer")
    );
    assert!(start.elapsed() < Duration::from_secs(1));
    assert_eq!(node.link().live_connections(), 0);
    assert!(store.db.lock().unwrap().computers().unwrap().is_empty());
    runtime.block_on(async {
        bounded(node.link().close()).await;
        tokio::time::timeout(Duration::from_secs(10), async {
            while node.running() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the closed node did not stop");
    });
    assert_eq!(
        node.admit_accept("unknown", 10.0).err(),
        Some("the link stopped")
    );
}

#[test]
fn an_admitters_accept_reaches_the_other_members_over_the_relay() {
    use radio_link::{
        join::NetworkAsk,
        membership::{self, NetworkJoinAnswer},
    };
    use std::time::Duration;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let founder_store = Store::new();
    let member_store = Store::new();
    let founder = SecretKey::generate();
    let member = SecretKey::generate();
    let newcomer = SecretKey::generate();
    let network = radio_link::fleet::new_network_id().unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let code = {
        let mut db = founder_store.db.lock().unwrap();
        db.found_network(
            &founder,
            &network,
            "garden",
            &founder_store.dir.join("recovery.key"),
        )
        .unwrap();
        let (code, _) = db
            .create_network_code(&founder, None, None, None, now)
            .unwrap();
        let consent = membership::consent(
            &member,
            &network,
            &founder.public().to_string(),
            "orchard",
            &[],
        );
        assert!(matches!(
            db.admit_network(
                &founder,
                &code,
                &member.public(),
                "orchard",
                &[],
                &consent,
                now,
            )
            .unwrap(),
            NetworkJoinAnswer::Waiting
        ));
        db.admit_accept(&founder, &member.public().to_string(), now)
            .unwrap();
        let NetworkJoinAnswer::Admitted { view } = db
            .admit_network(
                &founder,
                &code,
                &member.public(),
                "orchard",
                &[],
                &consent,
                now,
            )
            .unwrap()
        else {
            panic!("the member was not admitted");
        };
        member_store
            .db
            .lock()
            .unwrap()
            .joined_network(&member.public(), &code, &view, now)
            .unwrap();
        db.create_network_code(&founder, None, None, None, now)
            .unwrap()
            .0
    };
    let server = runtime.block_on(common::test_relay());
    let relay = common::test_relay_url(&server);
    let founder_node = Node::start_network(
        founder,
        radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
        None,
        founder_store.db.clone(),
        SHA.into(),
        Limits::default(),
        Arc::new(radio_link::link::Together::new(network.clone(), true)),
        Arc::new(radio_link::handler::NoHandlers),
        None,
        None,
        Arc::default(),
        None,
        None,
        None,
        None,
    )
    .unwrap();
    let member_node = Node::start_network(
        member,
        radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
        None,
        member_store.db.clone(),
        SHA.into(),
        Limits::default(),
        Arc::new(radio_link::link::Together::new(network.clone(), true)),
        Arc::new(radio_link::handler::NoHandlers),
        None,
        None,
        Arc::default(),
        None,
        None,
        None,
        None,
    )
    .unwrap();
    runtime.block_on(async {
        bounded(founder_node.link().endpoint().online()).await;
        bounded(member_node.link().endpoint().online()).await;
        let key = newcomer.clone();
        let joining_relay = relay.clone();
        let joining_code = code.clone();
        let answer = bounded(tokio::task::spawn_blocking(move || {
            radio_link::node::ask_network(
                key,
                &[joining_relay],
                &joining_code,
                None,
                SHA.into(),
                Limits::default(),
            )
        }))
        .await
        .unwrap()
        .unwrap();
        assert!(matches!(answer, NetworkAsk::Waiting));
        let pending = founder_node
            .admit_accept(&newcomer.public().to_string(), now)
            .unwrap();
        assert_eq!(pending.computer.state, State::Accepted);
        assert_eq!(
            founder_store
                .db
                .lock()
                .unwrap()
                .computer(&newcomer.public().to_string())
                .unwrap()
                .state,
            State::Accepted
        );
        let delivered = bounded(tokio::task::spawn_blocking(move || pending.wait()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(delivered, 1);
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if member_store
                    .db
                    .lock()
                    .unwrap()
                    .computers()
                    .unwrap()
                    .iter()
                    .any(|computer| {
                        computer.key == newcomer.public().to_string()
                            && computer.state == State::Accepted
                    })
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the other member did not receive the introduction");
        let answer = bounded(tokio::task::spawn_blocking(move || {
            radio_link::node::ask_network(
                newcomer,
                &[relay],
                &code,
                None,
                SHA.into(),
                Limits::default(),
            )
        }))
        .await
        .unwrap()
        .unwrap();
        let NetworkAsk::Admitted(view) = answer else {
            panic!("the accepted newcomer was still waiting");
        };
        assert_eq!(view.fleet.body.id, network);
    });
    drop(member_node);
    drop(founder_node);
    runtime.block_on(async { bounded(server.shutdown()).await.unwrap() });
}

#[test]
fn network_messages_and_sections_follow_work_together() {
    network_app_traffic(true);
}

#[test]
fn an_external_network_refuses_app_traffic_with_every_member_on() {
    network_app_traffic(false);
}

#[derive(Default)]
struct RoomRecorder(Mutex<Option<(radio_link::EndpointId, String)>>);

impl radio_link::room::RoomHome for RoomRecorder {
    fn post(&self, incoming: &radio_link::room::Incoming<'_>) -> Result<u64, &'static str> {
        *self.0.lock().unwrap() = Some((incoming.from, incoming.network.into()));
        Ok(17)
    }

    fn status(
        &self,
        _: &radio_link::room::IncomingStatus<'_>,
    ) -> Result<Option<u64>, &'static str> {
        panic!("network rooms do not take status edits")
    }
}

#[derive(Default)]
struct PushRecorder(Mutex<Option<(radio_link::EndpointId, String, String)>>);

impl radio_link::room::RoomCache for PushRecorder {
    fn push(
        &self,
        incoming: &radio_link::room::IncomingPush<'_>,
    ) -> Result<radio_link::room::Cached, &'static str> {
        *self.0.lock().unwrap() = Some((
            incoming.from,
            incoming.from_name.into(),
            incoming.network.into(),
        ));
        Ok(radio_link::room::Cached {
            through: 0,
            participants: Some(2),
        })
    }
}

/// What a computer is called in a network: by its key there.
fn named(key: &SecretKey) -> String {
    radio_link::wire::short_name(&key.public().to_string())
}

/// Founds a network and admits a computer that asks as "orchard" to it.
fn admitted(
    founder_store: &Store,
    founder: &SecretKey,
    member_store: &Store,
    member: &SecretKey,
    network: &str,
    now: f64,
) {
    use radio_link::membership::{self, NetworkJoinAnswer};
    let mut db = founder_store.db.lock().unwrap();
    db.found_network(
        founder,
        network,
        "garden",
        &founder_store.dir.join("recovery.key"),
    )
    .unwrap();
    let (code, _) = db
        .create_network_code(founder, None, None, None, now)
        .unwrap();
    let consent = membership::consent(
        member,
        network,
        &founder.public().to_string(),
        "orchard",
        &[],
    );
    assert!(matches!(
        db.admit_network(
            founder,
            &code,
            &member.public(),
            "orchard",
            &[],
            &consent,
            now,
        )
        .unwrap(),
        NetworkJoinAnswer::Waiting
    ));
    db.admit_accept(founder, &member.public().to_string(), now)
        .unwrap();
    let NetworkJoinAnswer::Admitted { view } = db
        .admit_network(
            founder,
            &code,
            &member.public(),
            "orchard",
            &[],
            &consent,
            now,
        )
        .unwrap()
    else {
        panic!("the member was not admitted");
    };
    member_store
        .db
        .lock()
        .unwrap()
        .joined_network(&member.public(), &code, &view, now)
        .unwrap();
}

fn network_app_traffic(internal: bool) {
    use std::time::Duration;

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let founder_store = Store::new();
    let member_store = Store::new();
    let personal_store = Store::new();
    let folder = personal_store.dir.join("received");
    personal_store
        .db
        .lock()
        .unwrap()
        .set_delivery_folder("notes", &folder, None)
        .unwrap();
    let clients = personal_store.dir.join("clients");
    fs::create_dir(&clients).unwrap();
    fs::write(clients.join("notes.json"), b"installed").unwrap();
    let file_source = personal_store.dir.join("letter");
    fs::write(&file_source, b"hello").unwrap();
    let founder = SecretKey::generate();
    let member = SecretKey::generate();
    let network = radio_link::fleet::new_network_id().unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    admitted(
        &founder_store,
        &founder,
        &member_store,
        &member,
        &network,
        now,
    );
    assert!(
        member_store
            .db
            .lock()
            .unwrap()
            .computer(&founder.public().to_string())
            .unwrap()
            .addrs
            .is_empty()
    );
    let server = runtime.block_on(common::test_relay());
    let relay = common::test_relay_url(&server);
    let audit = Arc::new(Recording::default());
    let home = Arc::new(RoomRecorder::default());
    let founder_node = Node::start_network(
        founder.clone(),
        radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
        None,
        founder_store.db.clone(),
        SHA.into(),
        Limits::default(),
        Arc::new(radio_link::link::Together::new(network.clone(), internal)),
        audit.clone(),
        Some(personal_store.db.clone()),
        Some(clients),
        Arc::default(),
        None,
        Some(home.clone()),
        None,
        None,
    )
    .unwrap();
    let cache = Arc::new(PushRecorder::default());
    let member_together = Arc::new(radio_link::link::Together::new(network.clone(), true));
    let member_node = Arc::new(
        Node::start_network(
            member.clone(),
            radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
            None,
            member_store.db.clone(),
            SHA.into(),
            Limits::default(),
            member_together.clone(),
            Arc::new(radio_link::handler::NoHandlers),
            None,
            None,
            Arc::default(),
            None,
            None,
            Some(cache.clone()),
            None,
        )
        .unwrap(),
    );
    assert_eq!(
        member_node
            .start_message(&named(&founder), "notes", "hi")
            .err(),
        Some(radio_link::node::NOT_TOGETHER)
    );
    assert_eq!(
        member_node
            .start_send(&named(&founder), "notes", "letter", &file_source)
            .err(),
        Some(radio_link::node::NOT_TOGETHER)
    );
    assert_eq!(
        member_node
            .start_send(
                "missing",
                "notes",
                "letter",
                &personal_store.dir.join("missing")
            )
            .err(),
        Some(radio_link::node::NOT_TOGETHER)
    );
    assert_eq!(
        member_node.keep("notes", &[named(&founder)]).err(),
        Some(radio_link::node::NOT_TOGETHER)
    );
    runtime.block_on(async {
        bounded(founder_node.link().endpoint().online()).await;
        bounded(member_node.link().endpoint().online()).await;
        assert!(!founder_store.db.lock().unwrap().works_together().unwrap());
        assert!(!member_store.db.lock().unwrap().works_together().unwrap());
        let peer = bounded(member_node.link().dial(founder_node.id(), &[]))
            .await
            .unwrap();
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let post = radio_link::wire::RoomPost {
            room: "garden".into(),
            id: "a".repeat(32),
            author_kind: "human".into(),
            author: "a member".into(),
            body: "hello".into(),
            sent: at,
            at,
            quote: None,
        };
        assert_eq!(bounded(peer.send_room_post(&post)).await, Ok(17));
        assert_eq!(
            home.0.lock().unwrap().take(),
            Some((member.public(), network.clone()))
        );
        // The home's worker dials the participant itself, through the relay.
        let pusher = founder_node.room_pusher();
        let stranger = pusher.clone();
        let push = radio_link::wire::RoomPush {
            room: "garden".into(),
            title: "Garden".into(),
            created: at,
            after: 0,
            from_start: true,
            messages: Vec::new(),
            status: Vec::new(),
            at,
            participants: Some(radio_link::wire::PushedParticipants {
                after: 0,
                keys: vec![founder.public().to_string(), member.public().to_string()],
            }),
            shared: None,
        };
        let unsent = push.clone();
        let to = member.public();
        assert_eq!(
            bounded(tokio::task::spawn_blocking(move || pusher.push(to, &push)))
                .await
                .unwrap(),
            Ok(radio_link::room::Cached {
                through: 0,
                participants: Some(2),
            })
        );
        let nobody = SecretKey::generate().public();
        assert_eq!(
            bounded(tokio::task::spawn_blocking(
                move || stranger.push(nobody, &unsent)
            ))
            .await
            .unwrap(),
            Err("no such computer"),
            "a key the network does not hold as accepted is never dialed"
        );
        assert_eq!(
            cache.0.lock().unwrap().take(),
            Some((founder.public(), named(&founder), network.clone()))
        );
        assert_eq!(
            app_answer(&peer).await,
            radio_link::wire::Answer::Refused {
                reason: "not_together".into()
            }
        );
        assert_eq!(
            bounded(peer.send_file("notes", "letter", fs::File::open(&file_source).unwrap(), 5))
                .await,
            Err("that computer refused the file")
        );
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        assert!(
            personal_store
                .db
                .lock()
                .unwrap()
                .arrivals("notes", 0, 10)
                .unwrap()
                .is_empty()
        );
        assert!(audit.runs.lock().unwrap().is_empty());
        assert_eq!(*audit.refusals.lock().unwrap(), vec!["not_together"]);
        let plain = member_store
            .db
            .lock()
            .unwrap()
            .resign(&member, &named(&member), &[], "notes", None, None, now)
            .unwrap();
        bounded(peer.send_computer(&plain)).await.unwrap();
        wait_record(&founder_store, &member.public(), &plain).await;
        let source = bounded(founder_node.link().dial(member_node.id(), &[]))
            .await
            .unwrap();
        assert_eq!(
            bounded(source.fetch(&member.public())).await,
            Ok(plain.clone())
        );
        let mut section = member_store
            .db
            .lock()
            .unwrap()
            .resign(
                &member,
                &named(&member),
                &[],
                "notes",
                Some("section"),
                None,
                now,
            )
            .unwrap();
        founder_store
            .db
            .lock()
            .unwrap()
            .apply_announcement(
                &founder_node.id(),
                &radio_link::topic::announce(&section, &member),
            )
            .unwrap();
        assert!(
            !bounded(radio_link::join::fetch(
                founder_node.link(),
                &founder_store.db,
                &member.public()
            ))
            .await
        );
        assert_eq!(
            bounded(source.fetch(&member.public())).await,
            Err("no such record")
        );
        let other_section = founder_store
            .db
            .lock()
            .unwrap()
            .resign(
                &founder,
                &named(&founder),
                &[],
                "notes",
                Some("section"),
                None,
                now,
            )
            .unwrap();
        member_store
            .db
            .lock()
            .unwrap()
            .apply_computer(&member.public(), &other_section)
            .unwrap();
        assert_eq!(
            bounded(source.fetch(&founder.public())).await,
            Err("no such record")
        );
        assert!(bounded(peer.send_computer(&section)).await.is_err());
        assert_eq!(
            radio_link::join::apply_computer(founder_node.link(), &founder_store.db, &section),
            Err("not_together")
        );
        assert_eq!(
            founder_store
                .db
                .lock()
                .unwrap()
                .computer_record(&member.public())
                .unwrap(),
            Some(plain.clone())
        );
        for (index, node) in [&founder_node, member_node.as_ref()]
            .into_iter()
            .enumerate()
        {
            let pending = node.set_work_together(true, now, None).unwrap();
            let delivered = bounded(tokio::task::spawn_blocking(move || pending.wait()))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(delivered, 1);
            if index == 0 {
                assert_eq!(
                    bounded(peer.send_file(
                        "notes",
                        "letter",
                        fs::File::open(&file_source).unwrap(),
                        5
                    ))
                    .await,
                    Err("that computer refused the file")
                );
                assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
                assert!(
                    personal_store
                        .db
                        .lock()
                        .unwrap()
                        .arrivals("notes", 0, 10)
                        .unwrap()
                        .is_empty()
                );
                assert_eq!(
                    app_answer(&peer).await,
                    radio_link::wire::Answer::Refused {
                        reason: "not_together".into()
                    }
                );
                assert!(audit.runs.lock().unwrap().is_empty());
            }
        }
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if founder_store.db.lock().unwrap().works_together().unwrap()
                    && member_store.db.lock().unwrap().works_together().unwrap()
                    && member_node.together_allowed()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the members did not receive each other's work together records");
        assert_eq!(
            bounded(source.fetch(&member.public())).await,
            Ok(section.clone())
        );
        assert_eq!(
            bounded(source.fetch(&founder.public())).await,
            Ok(other_section)
        );
        if !internal {
            assert_eq!(
                bounded(peer.fetch(&founder.public())).await,
                Err("no such record")
            );
            assert!(!founder_node.together_allowed());
            assert_eq!(
                founder_node
                    .start_message(&named(&member), "notes", "hi")
                    .err(),
                Some(radio_link::node::NOT_TOGETHER)
            );
            assert_eq!(
                founder_node
                    .start_send(&named(&member), "notes", "letter", &file_source)
                    .err(),
                Some(radio_link::node::NOT_TOGETHER)
            );
            assert_eq!(
                founder_node.keep("notes", &[named(&member)]).err(),
                Some(radio_link::node::NOT_TOGETHER)
            );
            assert_eq!(
                app_answer(&peer).await,
                radio_link::wire::Answer::Refused {
                    reason: "not_together".into(),
                }
            );
            assert!(audit.runs.lock().unwrap().is_empty());
            assert_eq!(
                audit.scopes.lock().unwrap().last().map(String::as_str),
                Some("external")
            );
            assert!(
                audit
                    .scopes
                    .lock()
                    .unwrap()
                    .iter()
                    .all(|scope| scope == "external")
            );
            assert_eq!(
                bounded(peer.send_file(
                    "notes",
                    "letter",
                    fs::File::open(&file_source).unwrap(),
                    5,
                ))
                .await,
                Err("that computer refused the file")
            );
            assert!(bounded(peer.send_computer(&section)).await.is_err());
            assert_eq!(
                founder_store
                    .db
                    .lock()
                    .unwrap()
                    .computer_record(&member.public())
                    .unwrap(),
                Some(plain)
            );
            assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
            assert!(
                personal_store
                    .db
                    .lock()
                    .unwrap()
                    .arrivals("notes", 0, 10)
                    .unwrap()
                    .is_empty()
            );
            return;
        }
        member_node.keep("notes", &[named(&founder)]).unwrap();
        assert_eq!(
            member_node.kept("notes")[0].name.as_deref(),
            Some(named(&founder).as_str())
        );
        let pending_send = member_node
            .start_send(&named(&founder), "notes", "paused", &file_source)
            .unwrap();
        let pending_message = member_node
            .start_message(&named(&founder), "notes", "hi")
            .unwrap();
        member_together.set_internal(false);
        member_node.refresh_together();
        assert!(member_node.kept("notes").is_empty());
        assert!(member_node.keep("notes", &[]).unwrap().is_empty());
        assert_eq!(
            bounded(tokio::task::spawn_blocking(move || pending_send.wait()))
                .await
                .unwrap(),
            Err(radio_link::node::NOT_TOGETHER)
        );
        assert_eq!(
            bounded(tokio::task::spawn_blocking(move || pending_message.wait()))
                .await
                .unwrap()
                .err(),
            Some(radio_link::node::NOT_TOGETHER)
        );
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        assert!(audit.runs.lock().unwrap().is_empty());
        member_together.set_internal(true);
        member_node.refresh_together();
        member_node.keep("notes", &[named(&founder)]).unwrap();
        assert_eq!(
            member_node.kept("notes")[0].name.as_deref(),
            Some(named(&founder).as_str())
        );
        let sender = member_node.clone();
        let to = named(&founder);
        let reply = bounded(tokio::task::spawn_blocking(move || {
            sender.message(&to, "notes", "hi")
        }))
        .await
        .unwrap()
        .unwrap();
        assert_eq!(reply.reply, "seen");
        assert_eq!(reply.exit, 0);
        let sender = member_node.clone();
        let source = file_source.clone();
        assert_eq!(
            bounded(tokio::task::spawn_blocking(move || sender.send_file(
                &named(&founder),
                "notes",
                "outgoing",
                &source
            )))
            .await
            .unwrap(),
            Ok(5)
        );
        assert_eq!(fs::read(folder.join("outgoing")).unwrap(), b"hello");
        assert_eq!(
            app_answer(&peer).await,
            radio_link::wire::Answer::Reply {
                reply: "seen".into(),
                exit: 0
            }
        );
        assert_eq!(
            *audit.runs.lock().unwrap(),
            vec![(network.clone(), "internal".into()); 2]
        );
        bounded(peer.send_file("notes", "letter", fs::File::open(&file_source).unwrap(), 5))
            .await
            .unwrap();
        assert_eq!(fs::read(folder.join("letter")).unwrap(), b"hello");
        bounded(async {
            loop {
                let rows = personal_store
                    .db
                    .lock()
                    .unwrap()
                    .arrivals("notes", 0, 10)
                    .unwrap();
                if rows.len() >= 2 {
                    assert_eq!(rows.len(), 2);
                    assert_eq!(rows[0].network, network);
                    assert_eq!(rows[0].scope, "internal");
                    assert_eq!(rows[0].computer, named(&member));
                    assert_eq!(rows[0].key, member.public().to_string());
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(
            founder_store
                .db
                .lock()
                .unwrap()
                .arrivals("notes", 0, 10)
                .unwrap()
                .is_empty()
        );
        bounded(peer.send_computer(&section)).await.unwrap();
        wait_record(&founder_store, &member.public(), &section).await;
        section = member_store
            .db
            .lock()
            .unwrap()
            .resign(
                &member,
                &named(&member),
                &[],
                "notes",
                Some("new-section"),
                None,
                now,
            )
            .unwrap();
        founder_store
            .db
            .lock()
            .unwrap()
            .apply_announcement(
                &founder_node.id(),
                &radio_link::topic::announce(&section, &member),
            )
            .unwrap();
        assert!(
            bounded(radio_link::join::fetch(
                founder_node.link(),
                &founder_store.db,
                &member.public()
            ))
            .await
        );
        wait_record(&founder_store, &member.public(), &section).await;
        let pending = member_node
            .set_work_together(false, now + 1.0, None)
            .unwrap();
        assert!(!member_node.together_allowed());
        assert!(member_node.kept("notes").is_empty());
        assert!(member_node.keep("notes", &[]).unwrap().is_empty());
        bounded(tokio::task::spawn_blocking(move || pending.wait()))
            .await
            .unwrap()
            .unwrap();
        bounded(async {
            while founder_node.together_allowed() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert_eq!(
            app_answer(&peer).await,
            radio_link::wire::Answer::Refused {
                reason: "not_together".into()
            }
        );
        assert_eq!(audit.runs.lock().unwrap().len(), 2);
        // Network refusal audits are limited per sender.
        assert_eq!(*audit.refusals.lock().unwrap(), vec!["not_together"]);
        let mut newer_body = section.body.clone();
        newer_body.version += 1;
        let newer = radio_link::computer_record::sign(newer_body, &member);
        assert!(bounded(peer.send_computer(&newer)).await.is_err());
        assert_eq!(
            founder_store
                .db
                .lock()
                .unwrap()
                .computer_record(&member.public())
                .unwrap(),
            Some(section)
        );
    });
    drop(member_node);
    drop(founder_node);
    runtime.block_on(async { bounded(server.shutdown()).await.unwrap() });
}

#[derive(Default)]
struct Recording {
    runs: Mutex<Vec<(String, String)>>,
    refusals: Mutex<Vec<String>>,
    scopes: Mutex<Vec<String>>,
}
impl radio_link::handler::Handlers for Recording {
    fn has_handler(&self, app: &str) -> bool {
        app == "notes"
    }
    fn run(&self, envelope: &radio_link::handler::Envelope<'_>) -> radio_link::handler::Ran {
        self.runs
            .lock()
            .unwrap()
            .push((envelope.network.into(), envelope.scope.into()));
        radio_link::handler::Ran::Reply {
            reply: "seen".into(),
            exit: 0,
        }
    }
    fn refused(&self, _: &radio_link::EndpointId, _: Option<&str>, _: &str, reason: &str) {
        self.refusals.lock().unwrap().push(reason.into());
    }
    fn refused_message(&self, envelope: &radio_link::handler::Envelope<'_>, reason: &str) {
        self.scopes.lock().unwrap().push(envelope.scope.into());
        self.refusals.lock().unwrap().push(reason.into());
    }
}

/// An app that takes files from the person's own computers only keeps its folder for them: a
/// computer of an internal network that filled it, or took a name in it, no longer can.
#[test]
fn a_personal_only_folder_keeps_its_room_and_names_from_an_internal_network() {
    use radio_link::{
        handler::NoHandlers,
        link::{Local, Together},
    };
    use std::time::Duration;

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let founder_store = Store::new();
    let member_store = Store::new();
    let own_store = Store::new();
    let birch_store = Store::new();
    let founder = SecretKey::generate();
    let member = SecretKey::generate();
    let network = radio_link::fleet::new_network_id().unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    admitted(
        &founder_store,
        &founder,
        &member_store,
        &member,
        &network,
        now,
    );
    let folder = own_store.dir.join("received");
    own_store
        .db
        .lock()
        .unwrap()
        .set_delivery_folder("notes", &folder, None)
        .unwrap();
    let clients = own_store.dir.join("clients");
    fs::create_dir(&clients).unwrap();
    fs::write(clients.join("notes.json"), b"installed").unwrap();
    let source = own_store.dir.join("letter");
    fs::write(&source, b"hello").unwrap();

    // The person's own two computers, on their personal network.
    let personal = |store: &Store, key: &SecretKey, name: &str, clients: Option<PathBuf>| {
        Node::start(
            key.clone(),
            &["127.0.0.1:0".parse().unwrap()],
            store.db.clone(),
            Local {
                rooms: None,
                room_cache: None,
                rooms_only: false,
                shared: Arc::default(),
                deliveries: None,
                name: name.into(),
                sha: SHA.into(),
                clients,
            },
            Limits::default(),
            Arc::new(NoHandlers),
            None,
            None,
        )
        .unwrap()
    };
    let own_key = SecretKey::generate();
    let own_node = personal(&own_store, &own_key, "harbor", Some(clients.clone()));
    let birch = Arc::new(personal(
        &birch_store,
        &SecretKey::generate(),
        "birch",
        None,
    ));
    let code = {
        let mut db = own_store.db.lock().unwrap();
        db.found(&own_key, "harbor", &own_store.dir.join("link"))
            .unwrap();
        let hints = radio_link::code::Hints {
            direct: own_node.addrs(),
        };
        db.create_code(&own_key, None, None, hints, now).unwrap().0
    };
    birch.join(code, now).unwrap();

    // The same computer on an internal network, taking files into the same folder.
    let server = runtime.block_on(common::test_relay());
    let relay = common::test_relay_url(&server);
    let network_node = |key: &SecretKey, store: &Store, own: bool| {
        Arc::new(
            Node::start_network(
                key.clone(),
                radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
                None,
                store.db.clone(),
                SHA.into(),
                Limits::default(),
                Arc::new(Together::new(network.clone(), true)),
                Arc::new(NoHandlers),
                own.then(|| own_store.db.clone()),
                own.then(|| clients.clone()),
                Arc::default(),
                None,
                None,
                None,
                None,
            )
            .unwrap(),
        )
    };
    let founder_node = network_node(&founder, &founder_store, true);
    let member_node = network_node(&member, &member_store, false);
    let from_own = |name: &str| birch.send_file("harbor", "notes", name, &source);
    runtime.block_on(async {
        bounded(founder_node.link().endpoint().online()).await;
        bounded(member_node.link().endpoint().online()).await;
        let peer = bounded(member_node.link().dial(founder_node.id(), &[]))
            .await
            .unwrap();
        for node in [&founder_node, &member_node] {
            let pending = node.set_work_together(true, now, None).unwrap();
            bounded(tokio::task::spawn_blocking(move || pending.wait()))
                .await
                .unwrap()
                .unwrap();
        }
        tokio::time::timeout(Duration::from_secs(10), async {
            while !(founder_node.together_allowed() && member_node.together_allowed()) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the members did not receive each other's work together records");
        let from_network = async |name: &str| {
            let file = fs::File::open(&source).unwrap();
            bounded(peer.send_file("notes", name, file, 5)).await
        };
        let choose = |personal_only| {
            own_store
                .db
                .lock()
                .unwrap()
                .set_delivery_folder("notes", &folder, Some(personal_only))
                .unwrap();
        };

        // Open to networks, the network's computer takes a name, then the whole folder.
        from_network("letter").await.unwrap();
        assert_eq!(
            from_own("letter"),
            Err("a file with that name is already there")
        );
        for index in 1..64 {
            from_network(&format!("letter-{index}")).await.unwrap();
        }
        assert_eq!(
            from_own("report"),
            Err("that app's folder on that computer is full")
        );

        // For the person's own computers only, the folder it empties stays theirs.
        choose(true);
        for entry in fs::read_dir(&folder).unwrap() {
            fs::remove_file(entry.unwrap().path()).unwrap();
        }
        for name in ["letter", "report", "another"] {
            assert_eq!(
                from_network(name).await,
                Err("that app takes no files on that computer")
            );
        }
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        assert_eq!(from_own("letter"), Ok(5));
        assert_eq!(from_own("report"), Ok(5));
        assert_eq!(fs::read(folder.join("letter")).unwrap(), b"hello");
        // The answer never says which names the person's own files took.
        assert_eq!(
            from_network("letter").await,
            Err("that app takes no files on that computer")
        );

        // Opened again, the network's files land again.
        choose(false);
        from_network("another").await.unwrap();
        assert_eq!(fs::read(folder.join("another")).unwrap(), b"hello");
    });
}

async fn app_answer(peer: &radio_link::link::Peer) -> radio_link::wire::Answer {
    use radio_link::{
        frame::{self, CONTROL_CAP},
        wire::Request,
    };
    let (mut send, mut recv) = bounded(peer.connection().open_bi()).await.unwrap();
    let sent = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    bounded(frame::write(
        &mut send,
        &Request::App {
            to: peer.id().to_string(),
            app: "notes".into(),
            body: "hello".into(),
            id: "0123456789abcdef0123456789abcdef".into(),
            sent,
        },
        CONTROL_CAP,
    ))
    .await
    .unwrap();
    send.finish().unwrap();
    bounded(frame::read(&mut recv, CONTROL_CAP)).await.unwrap()
}

async fn wait_record(
    store: &Store,
    key: &radio_link::EndpointId,
    record: &radio_link::computer_record::ComputerRecord,
) {
    bounded(async {
        while store
            .db
            .lock()
            .unwrap()
            .computer_record(key)
            .unwrap()
            .as_ref()
            != Some(record)
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
}

#[test]
fn a_direct_network_node_reports_its_fixed_address() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let server = runtime.block_on(common::test_relay());
    let relay = common::test_relay_url(&server);
    let store = Store::new();
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let addr = socket.local_addr().unwrap();
    drop(socket);
    let node = Node::start_network(
        SecretKey::generate(),
        radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
        Some(vec![addr]),
        store.db.clone(),
        SHA.into(),
        Limits::default(),
        Arc::new(radio_link::link::Together::new("a".repeat(64), true)),
        Arc::new(radio_link::handler::NoHandlers),
        None,
        None,
        Arc::default(),
        None,
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(node.addrs(), vec![addr]);
    drop(node);
    runtime.block_on(bounded(server.shutdown())).unwrap();
}

#[test]
fn pushed_network_records_store_only_newer_records_and_call_the_hook_once() {
    use radio_link::fleet;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let relay_server = runtime.block_on(common::test_relay());
    let relay = common::test_relay_url(&relay_server);
    let founder_store = Store::new();
    let member_store = Store::new();
    let founder = SecretKey::generate();
    let member = SecretKey::generate();
    let (network, original) = found_with_member(&founder_store, &member_store, &founder, &member);
    let calls = Arc::new(AtomicUsize::new(0));
    let hook_calls = calls.clone();
    let hook_store = member_store.db.clone();
    let member_node = Node::start_network(
        member.clone(),
        radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
        None,
        member_store.db.clone(),
        SHA.into(),
        Limits::default(),
        Arc::new(radio_link::link::Together::new(network.clone(), true)),
        Arc::new(radio_link::handler::NoHandlers),
        None,
        None,
        Arc::default(),
        Some(Arc::new(move || {
            // The store lock must be released before invoking the hook.
            assert!(hook_store.try_lock().is_ok());
            hook_calls.fetch_add(1, Ordering::SeqCst);
        })),
        None,
        None,
        None,
    )
    .unwrap();
    let founder_node = Node::start_network(
        founder.clone(),
        radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
        None,
        founder_store.db.clone(),
        SHA.into(),
        Limits::default(),
        Arc::new(radio_link::link::Together::new(network, true)),
        Arc::new(radio_link::handler::NoHandlers),
        None,
        None,
        Arc::default(),
        None,
        None,
        None,
        None,
    )
    .unwrap();
    runtime.block_on(async {
        bounded(member_node.link().endpoint().online()).await;
        bounded(founder_node.link().endpoint().online()).await;
        let changed = {
            let mut db = founder_store.db.lock().unwrap();
            let record = db
                .relay_record(&founder, original.body.relays, vec![7])
                .unwrap();
            db.store_record(&record).unwrap();
            record
        };
        let pending = founder_node
            .linking()
            .push_network_record(changed.clone())
            .unwrap();
        assert_eq!(
            bounded(tokio::task::spawn_blocking(move || pending.wait()))
                .await
                .unwrap(),
            Ok(1)
        );
        bounded(async {
            while calls.load(Ordering::SeqCst) != 1 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert_eq!(
            member_store.db.lock().unwrap().fleet().unwrap(),
            Some(changed.clone())
        );
        let pending = founder_node
            .linking()
            .push_network_record(changed.clone())
            .unwrap();
        assert_eq!(
            bounded(tokio::task::spawn_blocking(move || pending.wait()))
                .await
                .unwrap(),
            Ok(1)
        );
        let peer = bounded(founder_node.link().peer(member.public(), &[]))
            .await
            .unwrap();
        let (foreign, _) = fleet::found(&founder, "orchard").unwrap();
        bounded(peer.send_network(&foreign)).await.unwrap();
        let mut forged = changed.clone();
        forged.body.version += 1;
        assert!(bounded(peer.send_network(&forged)).await.is_err());
        // Signed by the founder, but only the recovery key starts a new epoch.
        let mut epoch = changed.body.clone();
        epoch.epoch += 1;
        let epoch = fleet::sign(epoch, fleet::Signer::Founder, &founder);
        assert!(
            bounded(peer.send_network(&epoch)).await.is_err(),
            "a newer record that was not stored is not answered as held"
        );
        // Allow queued equal/foreign records to reach the driver before checking no hook ran.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(
            member_store.db.lock().unwrap().fleet().unwrap(),
            Some(changed)
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    });
    drop(founder_node);
    drop(member_node);
    runtime.block_on(bounded(relay_server.shutdown())).unwrap();
}

#[test]
fn a_personal_link_takes_a_network_record_once_it_is_held() {
    use radio_link::admit::Standing;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let left_book = common::Book::new();
        let right_book = common::Book::new();
        let (left, _left_events) = common::bind(left_book.clone(), Limits::default()).await;
        let (right, mut right_events) = common::bind(right_book.clone(), Limits::default()).await;
        left_book.set(right.id(), Standing::Accepted);
        right_book.set(left.id(), Standing::Accepted);
        let peer = bounded(left.peer(right.id(), &right.addrs()))
            .await
            .unwrap();
        while right_events.try_recv().is_ok() {}
        let (record, _) = radio_link::fleet::found(&SecretKey::generate(), "garden").unwrap();
        for kept in [true, false] {
            let (sent, ()) = bounded(async {
                tokio::join!(peer.send_network(&record), async {
                    let Some(radio_link::link::Event::Network {
                        from,
                        record: got,
                        held,
                    }) = right_events.recv().await
                    else {
                        panic!("no network record arrived");
                    };
                    assert_eq!((from, &got), (left.id(), &record));
                    held.send(kept).unwrap();
                })
            })
            .await;
            assert_eq!(sent.is_ok(), kept);
        }
        let mut forged = record.clone();
        forged.body.name = "orchard".into();
        assert!(bounded(peer.send_network(&forged)).await.is_err());
        common::empty(&mut right_events).await;
        left.close().await;
        right.close().await;
    });
}

/// Founds a network at the founder with one relay and admits the member into it.
fn found_with_member(
    founder_store: &Store,
    member_store: &Store,
    founder: &SecretKey,
    member: &SecretKey,
) -> (String, radio_link::fleet::FleetRecord) {
    let network = radio_link::fleet::new_network_id().unwrap();
    let mut db = founder_store.db.lock().unwrap();
    db.found_network(
        founder,
        &network,
        "garden",
        &founder_store.dir.join("recovery.key"),
    )
    .unwrap();
    let record = db
        .relay_record(founder, vec!["https://relay.example/".into()], vec![])
        .unwrap();
    db.store_record(&record).unwrap();
    let_in(&mut db, founder, member_store, member, "orchard");
    (network, record)
}

/// Lets a computer into the founder's network, whose store is `db`; its own store then holds what
/// the network was at that time. Answers the introduction the other members are sent.
fn let_in(
    db: &mut FleetDb,
    founder: &SecretKey,
    store: &Store,
    member: &SecretKey,
    name: &str,
) -> radio_link::membership::SignedRecord {
    use radio_link::membership::{self, NetworkJoinAnswer};
    let network = db.fleet().unwrap().unwrap().body.id;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let (code, _) = db
        .create_network_code(founder, None, None, None, now)
        .unwrap();
    let founder_key = founder.public().to_string();
    let consent = membership::consent(member, &network, &founder_key, name, &[]);
    let ask = |db: &mut FleetDb| {
        db.admit_network(founder, &code, &member.public(), name, &[], &consent, now)
            .unwrap()
    };
    ask(db);
    let (_, introduction) = db
        .admit_accept(founder, &member.public().to_string(), now)
        .unwrap();
    let NetworkJoinAnswer::Admitted { view } = ask(db) else {
        panic!("the member was not admitted")
    };
    store
        .db
        .lock()
        .unwrap()
        .joined_network(&member.public(), &code, &view, now)
        .unwrap();
    introduction
}

#[test]
fn catch_up_resets_a_bad_id_without_spending_the_window() {
    network_version_window(true);
}

#[test]
fn a_network_version_ask_is_answered_once_per_window_with_a_newer_record_or_ok() {
    network_version_window(false);
}

fn network_version_window(malformed: bool) {
    use std::time::Duration;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let relay_server = runtime.block_on(common::test_relay());
    let relay = common::test_relay_url(&relay_server);
    let founder_store = Store::new();
    let member_store = Store::new();
    let founder = SecretKey::generate();
    let member = SecretKey::generate();
    let (network, original) = found_with_member(&founder_store, &member_store, &founder, &member);
    let window = Duration::from_secs(2);
    let founder_node = Node::start_network(
        founder.clone(),
        radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
        None,
        founder_store.db.clone(),
        SHA.into(),
        Limits {
            catch_up: window,
            ..Limits::default()
        },
        Arc::new(radio_link::link::Together::new(network.clone(), true)),
        Arc::new(radio_link::handler::NoHandlers),
        None,
        None,
        Arc::default(),
        None,
        None,
        None,
        None,
    )
    .unwrap();
    runtime.block_on(async {
        // A bare link, so no catch-up round of the member's own uses up the window.
        let member_link = radio_link::link::Link::bind_network(
            member.clone(),
            radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
            None,
            member_store.db.clone(),
            Limits::default(),
            radio_link::link::Local {
                rooms: None,
                room_cache: None,
                rooms_only: false,
                shared: Arc::default(),
                deliveries: None,
                name: "orchard".into(),
                sha: SHA.into(),
                clients: None,
            },
            Arc::new(radio_link::handler::NoHandlers),
            Arc::new(radio_link::link::Together::new(network.clone(), true)),
        )
        .await
        .unwrap();
        bounded(member_link.endpoint().online()).await;
        bounded(founder_node.link().endpoint().online()).await;
        let newer = {
            let mut db = founder_store.db.lock().unwrap();
            let record = db
                .relay_record(&founder, original.body.relays.clone(), vec![7])
                .unwrap();
            db.store_record(&record).unwrap();
            record
        };
        let peer = bounded(member_link.peer(founder.public(), &[]))
            .await
            .unwrap();
        if malformed {
            assert_eq!(
                bounded(peer.ask_network_version("not-hex", 0, 1)).await,
                Err("the computer did not answer")
            );
        }
        assert_eq!(
            bounded(peer.ask_network_version(&network, 0, original.body.version)).await,
            Ok(Some(radio_link::link::NewerNetwork {
                recovery: None,
                record: newer.clone(),
            }))
        );
        assert_eq!(
            bounded(peer.ask_network_version(&network, 0, original.body.version)).await,
            Err(radio_link::wire::BUSY)
        );
        // The catch-up of signed records is the personal link's alone.
        assert_eq!(
            bounded(peer.ask_catch_up(&radio_link::catch_up::Digest::of(&[]))).await,
            Err("the computer did not answer")
        );
        tokio::time::sleep(window + Duration::from_millis(200)).await;
        assert_eq!(
            bounded(peer.ask_network_version(&network, 0, newer.body.version)).await,
            Ok(None)
        );
        tokio::time::sleep(window + Duration::from_millis(200)).await;
        assert_eq!(
            bounded(peer.ask_network_version(&"a".repeat(64), 0, 0)).await,
            Ok(None)
        );
        assert_eq!(
            bounded(peer.ask_network_version(&network, 0, original.body.version)).await,
            Err(radio_link::wire::BUSY)
        );
        member_link.close().await;
    });
    drop(founder_node);
    runtime.block_on(bounded(relay_server.shutdown())).unwrap();
}

#[test]
fn a_member_catches_up_on_a_record_the_founder_never_pushed() {
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let relay_server = runtime.block_on(common::test_relay());
    let relay = common::test_relay_url(&relay_server);
    let founder_store = Store::new();
    let member_store = Store::new();
    let founder = SecretKey::generate();
    let member = SecretKey::generate();
    let (network, original) = found_with_member(&founder_store, &member_store, &founder, &member);
    let limits = Limits {
        catch_up: Duration::from_secs(1),
        ..Limits::default()
    };
    let start = |key: &SecretKey, store: &Store, hook| {
        Node::start_network(
            key.clone(),
            radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
            None,
            store.db.clone(),
            SHA.into(),
            limits.clone(),
            Arc::new(radio_link::link::Together::new(network.clone(), true)),
            Arc::new(radio_link::handler::NoHandlers),
            None,
            None,
            Arc::default(),
            hook,
            None,
            None,
            None,
        )
        .unwrap()
    };
    let founder_node = start(&founder, &founder_store, None);
    let calls = Arc::new(AtomicUsize::new(0));
    let hook_calls = calls.clone();
    let hook_store = member_store.db.clone();
    let hook: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        // The store lock must be released before invoking the hook. The wait below may hold it for
        // a moment; the caller's own would never come free.
        let free = (0..100).any(|_| {
            let free = hook_store.try_lock().is_ok();
            if !free {
                std::thread::sleep(Duration::from_millis(10));
            }
            free
        });
        assert!(free);
        hook_calls.fetch_add(1, Ordering::SeqCst);
    });
    let member_node = start(&member, &member_store, Some(hook));
    runtime.block_on(async {
        bounded(founder_node.link().endpoint().online()).await;
        bounded(member_node.link().endpoint().online()).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let newer = {
            let mut db = founder_store.db.lock().unwrap();
            let record = db
                .relay_record(&founder, original.body.relays.clone(), vec![7])
                .unwrap();
            db.store_record(&record).unwrap();
            record
        };
        tokio::time::timeout(Duration::from_secs(10), async {
            while member_store.db.lock().unwrap().fleet().unwrap().as_ref() != Some(&newer)
                || calls.load(Ordering::SeqCst) == 0
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the member caught up within 10 seconds");
        // Later rounds find the member up to date and store nothing more.
        tokio::time::sleep(Duration::from_millis(2500)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    });
    drop(member_node);
    drop(founder_node);
    runtime.block_on(bounded(relay_server.shutdown())).unwrap();
}

#[test]
fn a_choice_signed_while_the_node_was_stopped_reaches_the_member_when_it_starts() {
    use std::time::Duration;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let relay_server = runtime.block_on(common::test_relay());
    let relay = common::test_relay_url(&relay_server);
    let founder_store = Store::new();
    let member_store = Store::new();
    let founder = SecretKey::generate();
    let member = SecretKey::generate();
    let (network, _) = found_with_member(&founder_store, &member_store, &founder, &member);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    member_store
        .db
        .lock()
        .unwrap()
        .set_work_together(&member, true, now)
        .unwrap();
    founder_store
        .db
        .lock()
        .unwrap()
        .set_work_together(&founder, true, now)
        .unwrap();
    let start = |key: &SecretKey, store: &Store| {
        Node::start_network(
            key.clone(),
            radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
            None,
            store.db.clone(),
            SHA.into(),
            Limits::default(),
            Arc::new(radio_link::link::Together::new(network.clone(), true)),
            Arc::new(radio_link::handler::NoHandlers),
            None,
            None,
            Arc::default(),
            None,
            None,
            None,
            None,
        )
        .unwrap()
    };
    let founder_node = start(&founder, &founder_store);
    runtime.block_on(bounded(founder_node.link().endpoint().online()));
    assert!(!founder_store.db.lock().unwrap().works_together().unwrap());
    let member_node = start(&member, &member_store);
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(20), async {
            while !(founder_store.db.lock().unwrap().works_together().unwrap()
                && founder_node.together_allowed())
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the member's stored choice never reached the founder");
    });
    drop(member_node);
    drop(founder_node);
    runtime.block_on(bounded(relay_server.shutdown())).unwrap();
}

#[test]
fn a_personal_link_answers_a_network_version_ask_once_a_window() {
    use radio_link::admit::Standing;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let left_book = common::Book::new();
        let right_book = common::Book::new();
        let (left, _left_events) = common::bind(left_book.clone(), Limits::default()).await;
        let (right, mut right_events) = common::bind(right_book.clone(), Limits::default()).await;
        left_book.set(right.id(), Standing::Accepted);
        right_book.set(left.id(), Standing::Accepted);
        let peer = bounded(left.peer(right.id(), &right.addrs()))
            .await
            .unwrap();
        while right_events.try_recv().is_ok() {}
        assert_eq!(
            bounded(peer.ask_network_version("not an id", 0, 0)).await,
            Err("the computer did not answer")
        );
        // The other computer has no record to give, and says so once in a window.
        assert_eq!(
            bounded(peer.ask_network_version(common::FLEET, 0, 0)).await,
            Ok(None)
        );
        assert_eq!(
            bounded(peer.ask_network_version(common::FLEET, 0, 0)).await,
            Err("busy")
        );
        // Each ask reads the other's link minor first, and tells it nothing else.
        while let Ok(event) = right_events.try_recv() {
            assert!(matches!(event, radio_link::link::Event::Hello { .. }));
        }
        common::empty(&mut right_events).await;
        left.close().await;
        right.close().await;
    });
}

/// A computer of a test network, with the store its link uses.
struct Computer {
    name: &'static str,
    key: SecretKey,
    store: Store,
}

impl Computer {
    fn new(name: &'static str) -> Self {
        Self {
            name,
            key: SecretKey::generate(),
            store: Store::new(),
        }
    }

    fn db(&self) -> std::sync::MutexGuard<'_, FleetDb> {
        self.store.db.lock().unwrap()
    }

    fn holds(&self) -> Vec<ModerationRecord> {
        self.db().moderation().unwrap()
    }

    fn hears_of(&self, introduction: &radio_link::membership::SignedRecord) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        let own = self.key.public();
        self.db().apply(&own, self.name, introduction, now).unwrap();
    }

    /// The name of a room this computer is the home of.
    fn room(&self) -> String {
        let network = self.db().fleet().unwrap().unwrap().body.id;
        radio_link::moderation::room_name("", &network, &self.key.public().to_string(), "garden-1")
    }

    /// Mutes a new key in that room.
    fn mutes_someone(&self) -> ModerationRecord {
        let act = Act::Mute {
            room: self.room(),
            subject: SecretKey::generate().public().to_string(),
            after: 0,
        };
        self.db().moderate(&self.key, act).unwrap()
    }

    fn names_itself(&self, name: &str) -> Record {
        let (record, _) = self
            .db()
            .set_participant_name(&self.key, name, 10.0)
            .unwrap();
        Record::Name(record)
    }

    /// Vouches for the name another computer shows here, or takes that back.
    fn vouches(&self, subject: &Computer, name: Option<&str>) -> Record {
        let subject = subject.key.public().to_string();
        let (record, _) = self.db().vouch(&self.key, &subject, name, 10.0).unwrap();
        Record::Vouch(record)
    }

    fn takes(&self, record: &Record, from: &Computer) {
        let taken = self.db().apply_participant(record, &from.key.public());
        assert_eq!(taken, Ok(true));
    }

    fn names(&self) -> Vec<Record> {
        self.db().participant_page(0).unwrap().records
    }

    /// Mutes somebody of a linked network, whom `nth` stands for.
    fn mutes_linked(&self, nth: u64) -> ModerationRecord {
        let act = Act::MuteLinked {
            room: self.room(),
            subject: format!("{nth:064x}"),
            after: 0,
        };
        self.db().moderate(&self.key, act).unwrap()
    }

    /// Hides a message of that room.
    fn hides(&self, seq: u64) -> ModerationRecord {
        let act = Act::Hide {
            room: self.room(),
            seq,
            message: "c".repeat(64),
        };
        self.db().moderate(&self.key, act).unwrap()
    }
}

/// A network that garden founded and let cedar and then maple into, cedar as a moderator: maple
/// knows cedar, and cedar has not heard of maple.
struct Moderated {
    /// Runs the links with no driver, and only while a test waits on one.
    runtime: tokio::runtime::Runtime,
    relay_server: Option<(
        tokio::sync::oneshot::Sender<()>,
        std::thread::JoinHandle<()>,
    )>,
    relay: String,
    network: String,
    garden: Computer,
    cedar: Computer,
    maple: Computer,
    /// What tells cedar about maple.
    introduction: Option<radio_link::membership::SignedRecord>,
}

impl Moderated {
    fn new() -> Self {
        Self::with_access(Arc::new(iroh_relay::server::AllowAll))
    }

    fn with_access(access: Arc<dyn iroh_relay::server::DynAccessControl>) -> Self {
        let runtime = || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
        };
        // On a thread of its own, so it carries what the nodes send while a test blocks.
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let (started, relay) = std::sync::mpsc::channel();
        let server_runtime = runtime();
        let server = std::thread::spawn(move || {
            server_runtime.block_on(async {
                let server = common::test_relay_with_access(access).await;
                started.send(common::test_relay_url(&server)).unwrap();
                let _ = stopped.await;
                let _ = bounded(server.shutdown()).await;
            });
        });
        let relay = relay.recv().unwrap().to_string();
        let [garden, cedar, maple] = ["garden", "cedar", "maple"].map(Computer::new);
        let network = radio_link::fleet::new_network_id().unwrap();
        let recovery = garden.store.dir.join("recovery.key");
        garden
            .db()
            .found_network(&garden.key, &network, "garden", &recovery)
            .unwrap();
        let_in(
            &mut garden.db(),
            &garden.key,
            &cedar.store,
            &cedar.key,
            "cedar",
        );
        let mut moderated = Self {
            runtime: runtime(),
            relay_server: Some((stop, server)),
            relay,
            network,
            garden,
            cedar,
            maple,
            introduction: None,
        };
        moderated.changes(Role::Moderator, &moderated.cedar, true, &[&moderated.cedar]);
        let (garden, maple) = (&moderated.garden, &moderated.maple);
        let introduction = let_in(
            &mut garden.db(),
            &garden.key,
            &maple.store,
            &maple.key,
            "maple",
        );
        moderated.introduction = Some(introduction);
        moderated
    }

    fn registered_relay(&mut self) -> radio_link::relay::Registry {
        const URL: &str = "https://relay.example";
        let record = self
            .garden
            .db()
            .relay_record(&self.garden.key, vec![URL.into()], vec![])
            .unwrap();
        self.garden.db().store_record(&record).unwrap();
        self.maple.db().store_record(&record).unwrap();
        self.cedar.db().store_record(&record).unwrap();
        let registry =
            radio_link::relay::Registry::open(&self.garden.store.dir.join("relay")).unwrap();
        let token = registry
            .mint_token(60, 100, radio_link::relay::Limits::DEFAULT)
            .unwrap();
        registry
            .register(
                URL,
                &token,
                &record,
                &self.garden.db().relay_history().unwrap(),
                &radio_link::network_rule::registration_proof(
                    &self.garden.key,
                    URL,
                    &self.network,
                    &token,
                ),
                100,
            )
            .unwrap();
        if let Some((stop, server)) = self.relay_server.take() {
            let _ = stop.send(());
            server.join().unwrap();
        }
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let (started, relay) = std::sync::mpsc::channel();
        let server_registry = registry.clone();
        let server = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let server = bounded(radio_link::relay::serve(
                    radio_link::relay::RelayOptions {
                        per_ip: radio_link::relay::PER_IP_DEFAULT,
                        url: Some(URL.into()),
                        http: "127.0.0.1:0".parse().unwrap(),
                        tls: None,
                    },
                    server_registry,
                ))
                .await
                .unwrap();
                started
                    .send(format!("http://{}", server.http_addr().unwrap()))
                    .unwrap();
                let _ = stopped.await;
                bounded(server.shutdown()).await.unwrap();
            });
        });
        self.relay = relay.recv().unwrap();
        self.relay_server = Some((stop, server));
        registry
    }

    fn relay_list(&self, version: u64, out: Vec<String>) -> radio_link::relay_out::OutList {
        let record = self.garden.db().fleet().unwrap().unwrap();
        radio_link::relay_out::sign(
            &self.network,
            "https://relay.example",
            version,
            out,
            record.body.epoch,
            record.body.version,
            &self.garden.key,
        )
    }

    fn sends_list(&self, list: &radio_link::relay_out::OutList) {
        self.waits(async {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let address = self.relay.strip_prefix("http://").unwrap();
            let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
            let body = serde_json::to_vec(list).unwrap();
            let headers = format!("PUT /radio/v1/networks/{}/out HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", self.network, body.len());
            stream.write_all(headers.as_bytes()).await.unwrap();
            stream.write_all(&body).await.unwrap();
            let mut answer = Vec::new();
            stream.read_to_end(&mut answer).await.unwrap();
            assert!(answer.starts_with(b"HTTP/1.1 200"));
        });
    }

    fn cedar_hears_of_maple(&self) {
        self.cedar.hears_of(self.introduction.as_ref().unwrap());
    }

    /// The founder changes a computer's role, and only `told` learn of it.
    fn changes(&self, role: Role, computer: &Computer, add: bool, told: &[&Computer]) {
        let key = computer.key.public().to_string();
        let founder = &self.garden.key;
        let record = self
            .garden
            .db()
            .change_role(founder, &key, role, add)
            .unwrap();
        for computer in told {
            learns(&mut computer.db(), &record);
        }
    }

    fn together(&self) -> Arc<radio_link::link::Together> {
        Arc::new(radio_link::link::Together::new(self.network.clone(), true))
    }

    fn relays(&self) -> radio_link::endpoint::NetworkRelays {
        radio_link::endpoint::NetworkRelays::new(std::slice::from_ref(&self.relay), &[]).unwrap()
    }

    /// Starts a computer's link; its catch-up runs at once, then every `catch_up`.
    fn starts(&self, computer: &Computer, catch_up: Duration) -> Node {
        self.starts_with_handlers(
            computer,
            catch_up,
            Arc::new(radio_link::handler::NoHandlers),
        )
    }

    fn starts_with_handlers(
        &self,
        computer: &Computer,
        catch_up: Duration,
        handlers: Arc<dyn radio_link::handler::Handlers>,
    ) -> Node {
        let node = self.starts_without_waiting(computer, catch_up, handlers, self.relays());
        self.waits(node.link().endpoint().online());
        node
    }

    fn starts_without_waiting(
        &self,
        computer: &Computer,
        catch_up: Duration,
        handlers: Arc<dyn radio_link::handler::Handlers>,
        relays: radio_link::endpoint::NetworkRelays,
    ) -> Node {
        Node::start_network(
            computer.key.clone(),
            relays,
            None,
            computer.store.db.clone(),
            SHA.into(),
            Limits {
                catch_up,
                ..Limits::default()
            },
            self.together(),
            handlers,
            None,
            None,
            Arc::default(),
            None,
            None,
            None,
            None,
        )
        .unwrap()
    }

    /// A computer's link with no driver: it asks and hands over only what the test has it do.
    fn dials(&self, computer: &Computer) -> radio_link::link::Link {
        let link = self.waits(radio_link::link::Link::bind_network(
            computer.key.clone(),
            self.relays(),
            None,
            computer.store.db.clone(),
            Limits::default(),
            radio_link::link::Local {
                rooms: None,
                room_cache: None,
                rooms_only: false,
                shared: Arc::default(),
                deliveries: None,
                name: computer.name.into(),
                sha: SHA.into(),
                clients: None,
            },
            Arc::new(radio_link::handler::NoHandlers),
            self.together(),
        ));
        let link = link.unwrap();
        self.waits(link.endpoint().online());
        link
    }

    fn waits<T>(&self, future: impl Future<Output = T>) -> T {
        self.runtime.block_on(bounded(future))
    }

    /// Waits until `computer` holds exactly these names and vouches, in any order.
    fn until_names(&self, computer: &Computer, records: &[&Record]) {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            let names = computer.names();
            if names.len() == records.len() && records.iter().all(|record| names.contains(record)) {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{} holds {names:?}",
                computer.name
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Waits until the round in which a node reads the others' moderation records as it starts is
    /// over, answered or not. Until then a record may reach it that way too, from whoever holds it.
    fn until_read(&self, node: &Node) {
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while node.link().moderation_rounds() == 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "the node's first round never ended"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Waits until `computer` holds exactly `records`, in any order.
    fn until_holds(&self, computer: &Computer, records: &[&ModerationRecord]) {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            let holds = computer.holds();
            if holds.len() == records.len() && records.iter().all(|record| holds.contains(record)) {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{} holds {holds:?}",
                computer.name
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Moderated {
    fn drop(&mut self) {
        if let Some((stop, server)) = self.relay_server.take() {
            let _ = stop.send(());
            let _ = server.join();
        }
    }
}

/// Stores the network's newest record, unless the computer has it: one whose node runs may have
/// caught up on it first.
fn learns(db: &mut FleetDb, newest: &radio_link::fleet::FleetRecord) {
    if db.fleet().unwrap().as_ref() != Some(newest) {
        db.store_record(newest).unwrap();
    }
}

/// Longer than any test: a node with it catches up once, as it starts.
const ONCE: Duration = Duration::from_secs(600);

/// The recovery key of a test network, which its first founder keeps.
fn recovery_key(network: &Moderated) -> SecretKey {
    let text = fs::read_to_string(network.garden.store.dir.join("recovery.key")).unwrap();
    let bytes = data_encoding::HEXLOWER.decode(text.trim().as_bytes());
    SecretKey::from_bytes(&bytes.unwrap().try_into().unwrap())
}

/// Cedar has a recovery that maple missed, and the first record of the founder it names.
fn recovered(network: &Moderated) -> radio_link::fleet::FleetRecord {
    use radio_link::fleet::{Signer, sign};
    let cedar = &network.cedar;
    let mut body = cedar.db().fleet().unwrap().unwrap().body;
    body.epoch += 1;
    body.founder = cedar.key.public().to_string();
    body.admitters.clear();
    body.moderators.clear();
    let recovery = sign(body.clone(), Signer::Recovery, &recovery_key(network));
    body.version += 1;
    let newest = sign(body, Signer::Founder, &cedar.key);
    for record in [&recovery, &newest] {
        cedar.db().store_record(record).unwrap();
    }
    newest
}

fn until_maple_has(network: &Moderated, newest: &radio_link::fleet::FleetRecord) {
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while network.maple.db().fleet().unwrap().as_ref() != Some(newest) {
        assert!(
            std::time::Instant::now() < deadline,
            "the recovery never came"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The founder is the only one it knows to ask, and that computer is gone for good.
#[test]
fn a_member_that_missed_a_recovery_hears_of_it_from_any_other() {
    let network = Moderated::new();
    network.cedar_hears_of_maple();
    let newest = recovered(&network);
    let _cedar = network.starts(&network.cedar, ONCE);
    let _maple = network.starts(&network.maple, Duration::from_secs(1));
    until_maple_has(&network, &newest);
}

/// One with an older Radio would refuse an ask with a field it does not know.
#[test]
fn only_a_member_that_knows_of_epochs_is_asked_with_one() {
    for (minor, said) in [(23, None), (24, Some(0))] {
        let network = Moderated::new();
        let asked = answers_at(&network, &network.garden, minor, Duration::ZERO);
        let _node = network.starts(&network.cedar, ONCE);
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        let ask = loop {
            let asked = asked.lock().unwrap().clone();
            let mut asked = asked.into_iter();
            if let Some(ask) = asked.find(|asked| asked["type"] == "network_version") {
                break ask;
            }
            assert!(std::time::Instant::now() < deadline, "minor {minor}");
            std::thread::sleep(Duration::from_millis(20));
        };
        let epoch = ask.get("epoch").map(|epoch| epoch.as_u64().unwrap());
        assert_eq!(epoch, said, "minor {minor}");
    }
}

/// A thief with the replaced founder's key answers so.
#[test]
fn a_founder_that_says_nothing_is_newer_hides_no_recovery_an_admitter_has() {
    let network = Moderated::new();
    network.cedar_hears_of_maple();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    network.changes(Role::Admitter, cedar, true, &[cedar, maple]);
    let newest = recovered(&network);
    let minor = radio_link::wire::LINK_MINOR;
    let asked = answers_at(&network, founder, minor, Duration::ZERO);
    let _cedar = network.starts(cedar, ONCE);
    let _maple = network.starts(maple, Duration::from_secs(1));
    until_maple_has(&network, &newest);
    let asked = asked.lock().unwrap();
    assert!(
        asked
            .iter()
            .any(|asked| asked["answered"] == "network_version")
    );
}

#[test]
fn a_told_computer_stops_working_together() {
    let network = Moderated::new();
    network.cedar_hears_of_maple();
    let computers = [&network.garden, &network.cedar, &network.maple];
    for computer in computers {
        let (record, _) = computer
            .db()
            .set_work_together(&computer.key, true, 10.0)
            .unwrap();
        for other in computers {
            if other.key.public() != computer.key.public() {
                other
                    .db()
                    .apply_work_together(&record, &computer.key.public())
                    .unwrap();
            }
        }
    }
    let (founder, cedar, maple) = (computers[0], computers[1], computers[2]);
    let audit = Arc::new(Recording::default());
    let maple_node = network.starts_with_handlers(maple, ONCE, audit.clone());
    let cedar_node = network.starts(cedar, ONCE);
    let founder_link = network.dials(founder);
    assert!(maple_node.together_allowed());
    network.waits(async {
        let source = founder_link.dial(maple.key.public(), &[]).await.unwrap();
        assert!(matches!(
            app_answer(&source).await,
            radio_link::wire::Answer::Reply { .. }
        ));
        let peer = maple_node
            .link()
            .dial(cedar.key.public(), &[])
            .await
            .unwrap();
        let removal = cedar
            .db()
            .moderate(
                &cedar.key,
                Act::Remove {
                    subject: maple.key.public().to_string(),
                },
            )
            .unwrap();
        cedar_node.refresh_membership();
        bounded(peer.connection().closed()).await;
        network.until_holds(maple, &[&removal]);
        let _ = tokio::time::timeout(Duration::from_secs(1), async {
            while maple_node.together_allowed() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(!maple_node.together_allowed());
        assert_eq!(
            app_answer(&source).await,
            radio_link::wire::Answer::Refused {
                reason: "not_together".into(),
            }
        );
        assert_eq!(audit.runs.lock().unwrap().len(), 1);
        founder_link.close().await;
    });
    drop((maple_node, cedar_node));
}

#[test]
fn a_connected_removed_computer_keeps_the_refusals_record() {
    let network = Moderated::new();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    network.cedar_hears_of_maple();
    let founder_node = network.starts(founder, ONCE);
    let maple_node = network.starts(maple, ONCE);
    let cedar_link = network.dials(cedar);
    let removal = cedar
        .db()
        .moderate(
            &cedar.key,
            Act::Remove {
                subject: maple.key.public().to_string(),
            },
        )
        .unwrap();
    network.waits(async {
        let maple_peer = maple_node
            .link()
            .dial(founder.key.public(), &[])
            .await
            .unwrap();
        let cedar_peer = cedar_link.dial(founder.key.public(), &[]).await.unwrap();
        assert_eq!(cedar_peer.send_moderation(&removal).await, Ok(()));
        bounded(maple_peer.connection().closed()).await;
        let _ = tokio::time::timeout(Duration::from_secs(1), async {
            while maple.holds().as_slice() != std::slice::from_ref(&removal) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert_eq!(maple.holds().as_slice(), std::slice::from_ref(&removal));
        cedar_link.close().await;
    });
    assert_eq!(maple.holds(), [removal]);
    assert!(maple.db().removed_here().unwrap());
    drop((maple_node, founder_node));
}

#[test]
fn a_removed_computer_with_no_open_connection_is_told_without_a_push_wait() {
    let network = Moderated::new();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    network.cedar_hears_of_maple();
    let hide = cedar.hides(1);
    founder
        .db()
        .apply_moderation(&hide, &cedar.key.public())
        .unwrap();
    let newer = founder
        .db()
        .change_role(
            &founder.key,
            &cedar.key.public().to_string(),
            Role::Admitter,
            true,
        )
        .unwrap();
    let founder_node = network.starts(founder, ONCE);
    let maple_node = network.starts(maple, ONCE);
    let audit = Arc::new(Recording::default());
    let cedar_node = network.starts_with_handlers(cedar, ONCE, audit.clone());
    network.until_holds(maple, &[&hide]);
    network.waits(async {
        bounded(async {
            while maple.db().fleet().unwrap() != Some(newer.clone())
                || maple_node.link().live_connections() != 0
                || cedar_node.link().live_connections() != 0
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
    });
    let removal = cedar
        .db()
        .moderate(
            &cedar.key,
            Act::Remove {
                subject: maple.key.public().to_string(),
            },
        )
        .unwrap();
    let pending = cedar_node.push_moderation(vec![removal.clone()]).unwrap();
    network.until_holds(maple, &[&hide, &removal]);
    assert!(maple.db().removed_here().unwrap());
    assert!(!cedar_node.link().connected_to(&maple.key.public()));
    assert_eq!(cedar.holds(), [hide, removal]);
    assert!(audit.runs.lock().unwrap().is_empty());
    assert!(audit.scopes.lock().unwrap().is_empty());
    assert!(
        audit
            .refusals
            .lock()
            .unwrap()
            .iter()
            .all(|reason| reason == "not_member")
    );
    drop((pending, maple_node, cedar_node, founder_node));
}

#[test]
fn an_off_removed_computer_is_told_on_its_next_catch_up() {
    let network = Moderated::new();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    network.cedar_hears_of_maple();
    let removal = cedar
        .db()
        .moderate(
            &cedar.key,
            Act::Remove {
                subject: maple.key.public().to_string(),
            },
        )
        .unwrap();
    founder
        .db()
        .apply_moderation(&removal, &cedar.key.public())
        .unwrap();
    let audit = Arc::new(Recording::default());
    let founder_node = network.starts_with_handlers(founder, ONCE, audit.clone());
    let maple_node = network.starts(maple, Duration::from_millis(100));
    network.until_holds(maple, &[&removal]);
    assert!(maple.db().removed_here().unwrap());
    assert!(maple_node.running());
    drop(maple_node);
    let maple_link = network.dials(maple);
    network.waits(async {
        let mut refused = 0;
        for request in 0..3 {
            let answer = if let Ok(peer) = maple_link.dial(founder.key.public(), &[]).await {
                match request {
                    0 => peer
                        .ask_network_version(&network.network, 0, 0)
                        .await
                        .map(|_| ()),
                    1 => peer.moderation_after(0).await.map(|_| ()),
                    _ => {
                        let post = radio_link::wire::RoomPost {
                            room: "garden".into(),
                            id: "a".repeat(32),
                            author_kind: "human".into(),
                            author: "wren".into(),
                            body: "hello".into(),
                            sent: 1,
                            at: 1,
                            quote: None,
                        };
                        peer.send_room_post(&post).await.map(|_| ())
                    }
                }
            } else {
                Err("the dial was refused")
            };
            assert!(answer.is_err(), "request {request} was answered");
            refused += 1;
        }
        assert_eq!(refused, 3);
        maple_link.close().await;
    });
    assert_eq!(founder.holds(), [removal]);
    assert!(audit.runs.lock().unwrap().is_empty());
    assert!(audit.scopes.lock().unwrap().is_empty());
    assert_eq!(*audit.refusals.lock().unwrap(), ["not_member"]);
    drop(founder_node);
}

#[test]
fn a_told_computer_hears_it_was_named_a_moderator_by_push_and_catch_up() {
    for catch_up in [false, true] {
        let network = Moderated::new();
        let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
        network.cedar_hears_of_maple();
        let removal = cedar
            .db()
            .moderate(
                &cedar.key,
                Act::Remove {
                    subject: maple.key.public().to_string(),
                },
            )
            .unwrap();
        founder
            .db()
            .apply_moderation(&removal, &cedar.key.public())
            .unwrap();
        let founder_node = network.starts(founder, ONCE);
        let interval = if catch_up {
            Duration::from_millis(100)
        } else {
            ONCE
        };
        let mut maple_node = Some(network.starts(maple, interval));
        network.until_holds(maple, &[&removal]);
        assert!(maple.db().removed_here().unwrap());
        if catch_up {
            drop(maple_node.take());
        }
        let named = founder
            .db()
            .change_role(
                &founder.key,
                &maple.key.public().to_string(),
                Role::Moderator,
                true,
            )
            .unwrap();
        if catch_up {
            maple_node = Some(network.starts(maple, Duration::from_millis(100)));
        } else {
            assert_eq!(
                founder_node
                    .linking()
                    .push_network_record(named.clone())
                    .unwrap()
                    .wait(),
                Ok(1)
            );
        }
        let maple_node = maple_node.unwrap();
        network.waits(async {
            bounded(async {
                while maple.db().fleet().unwrap() != Some(named.clone()) {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await;
            let peer = maple_node
                .link()
                .dial(founder.key.public(), &[])
                .await
                .unwrap();
            let mut hello = common::hello();
            hello.fleet = network.network.clone();
            hello.name = "maple".into();
            assert!(peer.hello(&hello).await.is_ok());
        });
        assert_eq!(maple.holds(), [removal]);
        assert!(!maple.db().removed_here().unwrap());
        drop((maple_node, founder_node));
    }
}

#[test]
fn a_members_bad_refusal_reasons_change_nothing() {
    let network = Moderated::new();
    let (cedar, maple) = (&network.cedar, &network.maple);
    network.cedar_hears_of_maple();
    let maple_node = network.starts(maple, ONCE);
    let cedar_link = network.dials(cedar);
    let unrelated = cedar
        .db()
        .moderate(
            &cedar.key,
            Act::Remove {
                subject: SecretKey::generate().public().to_string(),
            },
        )
        .unwrap();
    let untrusted = radio_link::moderation::sign(
        radio_link::moderation::ModerationBody {
            network: network.network.clone(),
            signer: maple.key.public().to_string(),
            nonce: "a".repeat(32),
            act: Act::Remove {
                subject: maple.key.public().to_string(),
            },
        },
        &maple.key,
    );
    network.waits(async {
        for reason in [
            b"not json".to_vec(),
            serde_json::to_vec(&unrelated).unwrap(),
            serde_json::to_vec(&untrusted).unwrap(),
        ] {
            let peer = cedar_link.dial(maple.key.public(), &[]).await.unwrap();
            assert!(peer.moderation_after(0).await.unwrap().records.is_empty());
            peer.connection()
                .close(radio_link::link::REFUSED.into(), &reason);
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(maple.holds().is_empty());
            assert!(!maple.db().removed_here().unwrap());
        }
        cedar_link.close().await;
    });
    drop(maple_node);
}

#[test]
fn other_refusals_and_a_removed_computers_join_carry_no_record() {
    use radio_link::admit::{Gate, Standing};
    use radio_link::endpoint::{Alpns, NET_ALPN, NET_JOIN_ALPN};
    for case in 0..4 {
        let network = Moderated::new();
        let (founder, maple) = (&network.garden, &network.maple);
        let key = if case == 2 {
            SecretKey::generate()
        } else {
            maple.key.clone()
        };
        match case {
            0 => {
                founder.db().block(&maple.key.public().to_string()).unwrap();
            }
            1 => {
                founder
                    .db()
                    .remove(&founder.key, &maple.key.public().to_string(), 10.0)
                    .unwrap();
            }
            3 => {
                founder
                    .db()
                    .moderate(
                        &founder.key,
                        Act::Remove {
                            subject: maple.key.public().to_string(),
                        },
                    )
                    .unwrap();
            }
            _ => {}
        }
        let founder_node = network.starts(founder, ONCE);
        network.waits(async {
            let book = common::Book::new();
            book.set(founder.key.public(), Standing::Accepted);
            let client = radio_link::endpoint::bind_network(
                key,
                network.relays(),
                None,
                Arc::new(Gate::new(book, Limits::default()).with_alpns(Alpns::NETWORK)),
            )
            .await
            .unwrap();
            bounded(client.online()).await;
            let addr = iroh::EndpointAddr::from(founder.key.public())
                .with_relay_url(network.relay.parse().unwrap());
            let alpn = if case == 3 { NET_JOIN_ALPN } else { NET_ALPN };
            let closed = match bounded(client.connect(addr, alpn)).await {
                Ok(connection) => bounded(connection.closed()).await,
                Err(iroh::endpoint::ConnectError::Connecting {
                    source: iroh::endpoint::ConnectingError::ConnectionError { source, .. },
                    ..
                })
                | Err(iroh::endpoint::ConnectError::Connection { source, .. }) => source,
                Err(error) => panic!("unexpected refusal: {error:?}"),
            };
            if let iroh::endpoint::ConnectionError::ApplicationClosed(close) = closed {
                assert_eq!(close.error_code, radio_link::link::REFUSED.into());
                assert!(close.reason.is_empty());
            } else {
                let iroh::endpoint::ConnectionError::TransportError(close) = closed else {
                    panic!("unexpected refusal: {closed:?}");
                };
                assert_eq!(
                    close.code,
                    iroh::endpoint::TransportErrorCode::APPLICATION_ERROR
                );
                assert!(close.reason.is_empty());
            }
            client.close().await;
        });
        drop(founder_node);
    }
}

#[test]
fn a_removal_from_another_member_closes_only_the_removed_members_connections() {
    let network = Moderated::new();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    network.cedar_hears_of_maple();
    let node = network.starts(founder, ONCE);
    let [cedar_link, maple_link] = [cedar, maple].map(|computer| network.dials(computer));
    network.waits(async {
        let cedar_peer = cedar_link.dial(founder.key.public(), &[]).await.unwrap();
        let maple_peer = maple_link.dial(founder.key.public(), &[]).await.unwrap();
        let maple_other = maple_link.dial(founder.key.public(), &[]).await.unwrap();
        let hide = cedar.hides(1);
        assert_eq!(cedar_peer.send_moderation(&hide).await, Ok(()));
        assert!(
            tokio::time::timeout(Duration::from_millis(100), maple_peer.connection().closed())
                .await
                .is_err(),
            "a hide closed another member's connection"
        );
        assert!(cedar_peer.connection().close_reason().is_none());
        assert!(maple_peer.connection().close_reason().is_none());
        let removal = cedar
            .db()
            .moderate(
                &cedar.key,
                Act::Remove {
                    subject: maple.key.public().to_string(),
                },
            )
            .unwrap();
        assert_eq!(cedar_peer.send_moderation(&removal).await, Ok(()));
        assert!(
            tokio::time::timeout(Duration::from_secs(1), maple_peer.connection().closed())
                .await
                .is_ok(),
            "the removed member's open connection stayed open"
        );
        assert!(
            tokio::time::timeout(Duration::from_secs(1), maple_other.connection().closed())
                .await
                .is_ok(),
            "the removed member's second connection stayed open"
        );
        assert!(cedar_peer.connection().close_reason().is_none());
        cedar_link.close().await;
        maple_link.close().await;
    });
    drop(node);
}

#[test]
fn a_catch_up_removal_closes_the_removed_members_open_connection() {
    let network = Moderated::new();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    network.cedar_hears_of_maple();
    let node = network.starts(founder, Duration::from_secs(1));
    let maple_link = network.dials(maple);
    let peer = network
        .waits(maple_link.dial(founder.key.public(), &[]))
        .unwrap();
    let removal = cedar
        .db()
        .moderate(
            &cedar.key,
            Act::Remove {
                subject: maple.key.public().to_string(),
            },
        )
        .unwrap();
    let cedar_node = network.starts(cedar, ONCE);
    network.until_holds(founder, &[&removal]);
    network.waits(async {
        assert!(
            tokio::time::timeout(Duration::from_secs(1), peer.connection().closed())
                .await
                .is_ok(),
            "the catch-up kept the removal but left its connection open"
        );
        assert!(
            cedar_node
                .link()
                .dial(founder.key.public(), &[])
                .await
                .is_ok()
        );
        maple_link.close().await;
    });
    drop((cedar_node, node));
}

#[test]
fn a_catch_up_closes_a_removed_member_before_a_later_record_fails() {
    let network = Moderated::new();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    network.cedar_hears_of_maple();
    rusqlite::Connection::open(founder.store.dir.join("fleet.db"))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse_hides BEFORE INSERT ON moderation
             WHEN NEW.kind = 'hide' BEGIN SELECT RAISE(ABORT, 'refused'); END;",
        )
        .unwrap();
    let node = network.starts(founder, Duration::from_secs(1));
    let maple_link = network.dials(maple);
    let peer = network
        .waits(maple_link.dial(founder.key.public(), &[]))
        .unwrap();
    let removal = cedar
        .db()
        .moderate(
            &cedar.key,
            Act::Remove {
                subject: maple.key.public().to_string(),
            },
        )
        .unwrap();
    cedar.hides(1);
    let cedar_node = network.starts(cedar, ONCE);
    network.until_holds(founder, &[&removal]);
    network.waits(async {
        assert!(
            tokio::time::timeout(Duration::from_secs(1), peer.connection().closed())
                .await
                .is_ok(),
            "a later store error left the removed member's connection open"
        );
        maple_link.close().await;
    });
    drop((cedar_node, node));
}

#[test]
fn unnaming_a_moderator_closes_a_connection_under_an_older_removal() {
    let network = Moderated::new();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    network.cedar_hears_of_maple();
    let removal = cedar
        .db()
        .moderate(
            &cedar.key,
            Act::Remove {
                subject: maple.key.public().to_string(),
            },
        )
        .unwrap();
    network.changes(Role::Moderator, maple, true, &[cedar, maple]);
    founder
        .db()
        .apply_moderation(&removal, &founder.key.public())
        .unwrap();
    let mut unnamed = founder.db().fleet().unwrap().unwrap().body;
    unnamed.version += 1;
    unnamed
        .moderators
        .retain(|key| key != &maple.key.public().to_string());
    let unnamed =
        radio_link::fleet::sign(unnamed, radio_link::fleet::Signer::Founder, &founder.key);
    let node = network.starts(founder, ONCE);
    let [cedar_link, maple_link] = [cedar, maple].map(|computer| network.dials(computer));
    network.waits(async {
        let cedar_peer = cedar_link.dial(founder.key.public(), &[]).await.unwrap();
        let maple_peer = maple_link.dial(founder.key.public(), &[]).await.unwrap();
        assert_eq!(cedar_peer.send_network(&unnamed).await, Ok(()));
        assert!(
            tokio::time::timeout(Duration::from_secs(1), maple_peer.connection().closed())
                .await
                .is_ok(),
            "the network record made the removal count but left its connection open"
        );
        assert!(cedar_peer.connection().close_reason().is_none());
        cedar_link.close().await;
        maple_link.close().await;
    });
    drop(node);
}

#[test]
fn a_network_catch_up_closes_a_connection_under_an_older_removal() {
    let network = Moderated::new();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    network.cedar_hears_of_maple();
    cedar
        .db()
        .moderate(
            &cedar.key,
            Act::Remove {
                subject: maple.key.public().to_string(),
            },
        )
        .unwrap();
    network.changes(Role::Moderator, maple, true, &[cedar, maple]);
    let node = network.starts(cedar, Duration::from_secs(1));
    let maple_link = network.dials(maple);
    let peer = network
        .waits(maple_link.dial(cedar.key.public(), &[]))
        .unwrap();
    network.changes(Role::Moderator, maple, false, &[]);
    let founder_node = network.starts(founder, ONCE);
    network.waits(async {
        assert!(
            tokio::time::timeout(Duration::from_secs(4), peer.connection().closed())
                .await
                .is_ok(),
            "the network catch-up made the removal count but left its connection open"
        );
        assert!(
            founder_node
                .link()
                .dial(cedar.key.public(), &[])
                .await
                .is_ok()
        );
        maple_link.close().await;
    });
    drop((founder_node, node));
}

#[test]
fn a_member_that_was_off_gets_a_hide_signed_meanwhile() {
    let network = Moderated::new();
    let garden = network.starts(&network.garden, ONCE);
    let cedar = network.starts(&network.cedar, ONCE);
    network.until_read(&garden);
    let hides = [network.cedar.hides(1), network.cedar.hides(2)];
    assert!(network.garden.holds().is_empty());
    let pending = cedar.push_moderation(hides.to_vec()).unwrap();
    assert_eq!(
        pending.wait(),
        Ok(1),
        "the founder, the one member cedar knows"
    );
    assert_eq!(network.garden.holds(), hides);
    // The founder has them, so it is asked first and cedar need not be on.
    drop(cedar);
    let maple = network.starts(&network.maple, ONCE);
    network.until_holds(&network.maple, &[&hides[0], &hides[1]]);
    // Known records are held already, so handing them over again counts as well.
    let pending = garden.push_moderation(hides.to_vec()).unwrap();
    assert_eq!(pending.wait(), Ok(1), "maple; cedar is off");
    assert_eq!(network.maple.holds(), hides);
    // A member that refused one record does not count, but still takes the next.
    let later = network.garden.hides(3);
    let mut broken = network.garden.hides(4);
    broken.signature = later.signature.clone();
    let pending = garden.push_moderation(vec![broken, later.clone()]).unwrap();
    assert_eq!(pending.wait(), Ok(0));
    assert_eq!(network.maple.holds()[2..], [later]);
    drop((maple, garden));
}

#[test]
fn a_push_hands_over_what_is_against_a_participant_before_the_hides() {
    let network = Moderated::new();
    let garden = network.starts(&network.garden, ONCE);
    let cedar = network.starts(&network.cedar, ONCE);
    network.until_read(&cedar);
    let hides = [network.garden.hides(1), network.garden.hides(2)];
    let mutes = [
        network.garden.mutes_someone(),
        network.garden.mutes_linked(1),
    ];
    let signed = [&hides[0], &mutes[0], &hides[1], &mutes[1]].map(Clone::clone);
    let pending = garden.push_moderation(signed.to_vec()).unwrap();
    assert_eq!(pending.wait(), Ok(1));
    assert_eq!(network.cedar.holds(), [mutes, hides].concat());
    drop((cedar, garden));
}

#[test]
fn a_former_moderators_record_is_taken_from_the_founder_and_from_no_one_else() {
    let network = Moderated::new();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    network.cedar_hears_of_maple();
    let hide = cedar.hides(1);
    network.changes(Role::Moderator, cedar, false, &[maple]);
    let node = network.starts(maple, ONCE);
    let [cedar_link, founder_link] = [cedar, founder].map(|computer| network.dials(computer));
    let hands = |link: &radio_link::link::Link| {
        let peer = network.waits(link.peer(maple.key.public(), &[])).unwrap();
        network.waits(peer.send_moderation(&hide))
    };
    assert_eq!(hands(&cedar_link), Err(radio_link::wire::NOT_KEPT));
    assert!(maple.holds().is_empty());
    assert_eq!(hands(&founder_link), Ok(()));
    assert_eq!(maple.holds(), std::slice::from_ref(&hide));
    // Held now, so whoever hands it over is told so.
    assert_eq!(hands(&cedar_link), Ok(()));
    network.waits(async {
        cedar_link.close().await;
        founder_link.close().await;
    });
    drop(node);
}

#[test]
fn a_computer_outside_the_network_is_sent_no_record_and_answered_none() {
    let network = Moderated::new();
    let (founder, maple) = (&network.garden, &network.maple);
    network.cedar_hears_of_maple();
    let node = network.starts(founder, ONCE);
    let cedar = network.starts(&network.cedar, ONCE);
    let hide = founder.hides(1);
    let link = network.dials(maple);
    network.waits(async {
        // Connections maple opened while it was in: a refusal closes the one it came on.
        let asks = link.dial(founder.key.public(), &[]).await.unwrap();
        let sends = link.dial(founder.key.public(), &[]).await.unwrap();
        assert!(asks.moderation_after(0).await.is_ok());
        assert_eq!(sends.send_moderation(&hide).await, Ok(()));
        founder.db().block(&maple.key.public().to_string()).unwrap();
        assert!(asks.moderation_after(0).await.is_err());
        assert!(sends.send_moderation(&hide).await.is_err());
        link.close().await;
    });
    // A block stays on the computer that made it, so cedar would still answer maple with the hide.
    let blocked = maple.key.public().to_string();
    network.cedar.db().block(&blocked).unwrap();
    // Maple's own link would take the record if one came, and it asks for them as it starts.
    let outside = network.starts(maple, ONCE);
    let pending = node.push_moderation(vec![hide.clone()]).unwrap();
    assert_eq!(pending.wait(), Ok(1), "cedar alone");
    assert_eq!(network.cedar.holds(), std::slice::from_ref(&hide));
    network.until_read(&outside);
    assert!(maple.holds().is_empty());
    drop((outside, cedar, node));
}

#[test]
fn a_round_reads_every_page() {
    use radio_link::moderation::PAGE_MAX;
    let network = Moderated::new();
    let founder = &network.garden;
    // Hides and mutes, as one signer may not leave a page of either.
    let hides = PAGE_MAX as u64 / 2;
    for seq in 1..=hides {
        founder.hides(seq);
    }
    for _ in hides..=PAGE_MAX as u64 {
        founder.mutes_someone();
    }
    let node = network.starts(founder, ONCE);
    let maple = network.starts(&network.maple, ONCE);
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while network.maple.holds().len() <= PAGE_MAX && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(network.maple.holds().len(), PAGE_MAX + 1);
    assert_eq!(network.maple.holds(), founder.holds());
    drop((maple, node));
}

#[test]
fn the_founder_reads_from_every_moderator() {
    let network = Moderated::new();
    let (cedar, maple) = (&network.cedar, &network.maple);
    network.changes(Role::Moderator, maple, true, &[maple]);
    let nodes = [cedar, maple].map(|computer| network.starts(computer, ONCE));
    // Signed while the founder was off, and neither has the other's.
    let hides = [cedar.hides(1), maple.hides(2)];
    let founder = network.starts(&network.garden, ONCE);
    network.until_holds(&network.garden, &[&hides[0], &hides[1]]);
    drop((founder, nodes));
}

#[test]
fn a_record_refused_before_its_signer_was_known_is_read_again() {
    let network = Moderated::new();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    // Birch joins and is named a moderator, and maple does not hear of the second.
    let birch = Computer::new("birch");
    let introduction = let_in(
        &mut founder.db(),
        &founder.key,
        &birch.store,
        &birch.key,
        "birch",
    );
    network.cedar_hears_of_maple();
    cedar.hears_of(&introduction);
    maple.hears_of(&introduction);
    // Maple has its one answer of cedar's before cedar has a newer record, so it hears of none.
    let cedar_node = network.starts(cedar, ONCE);
    let maple_link = network.dials(maple);
    network.waits(async {
        let peer = maple_link.dial(cedar.key.public(), &[]).await.unwrap();
        let asked = peer.ask_network_version(&network.network, 0, u64::MAX);
        assert_eq!(asked.await, Ok(None));
        maple_link.close().await;
    });
    network.changes(Role::Moderator, &birch, true, &[&birch, cedar]);
    // Cedar's own comes first in its list, so maple holding it shows that maple read the list.
    let known = cedar.hides(1);
    let hide = birch.hides(1);
    let taken = cedar.db().apply_moderation(&hide, &birch.key.public());
    assert_eq!(taken, Ok(true));
    // The founder is off. Maple's store counts it out, so that maple asks cedar at once.
    maple
        .db()
        .block(&network.garden.key.public().to_string())
        .unwrap();
    let every = Duration::from_secs(1);
    let nodes = [cedar_node, network.starts(maple, every)];
    network.until_holds(maple, &[&known]);
    std::thread::sleep(every * 3);
    assert_eq!(
        maple.holds(),
        std::slice::from_ref(&known),
        "maple knows no moderator birch"
    );
    let named = founder.db().fleet().unwrap().unwrap();
    maple.db().store_record(&named).unwrap();
    network.until_holds(maple, &[&known, &hide]);
    drop(nodes);
}

#[test]
fn a_member_hands_over_and_asks_only_so_often() {
    use radio_link::{
        moderation_link::{PAGES, PUSHES},
        wire::{BUSY, NOT_KEPT},
    };
    let network = Moderated::new();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    let hide = founder.hides(1);
    let refused = {
        // Cedar's own store takes it; the founder has un-named cedar since.
        let hide = cedar.hides(2);
        network.changes(Role::Moderator, cedar, false, &[]);
        hide
    };
    let subject = SecretKey::generate().public().to_string();
    let act = Act::Remove { subject };
    let removal = founder.db().moderate(&founder.key, act).unwrap();
    let node = network.starts(founder, ONCE);
    let [cedar_link, maple_link] = [cedar, maple].map(|computer| network.dials(computer));
    // Too many requests for `waits` on a loaded machine; each has its own deadline.
    network.runtime.block_on(async {
        let [cedar, maple] =
            [&cedar_link, &maple_link].map(|link| link.peer(founder.key.public(), &[]));
        let (cedar, maple) = (cedar.await.unwrap(), maple.await.unwrap());
        for sent in 0..PUSHES {
            // Refused ones count, and known ones.
            let (record, answer) = if sent % 2 == 0 {
                (&refused, Err(NOT_KEPT))
            } else {
                (&hide, Ok(()))
            };
            assert_eq!(cedar.send_moderation(record).await, answer, "{sent}");
        }
        assert_eq!(cedar.send_moderation(&hide).await, Err(BUSY));
        let apart = cedar.send_moderation(&removal).await;
        assert_eq!(apart, Ok(()), "removals are counted apart");
        assert_eq!(maple.send_moderation(&hide).await, Ok(()), "maple's own");
        for asked in 0..PAGES {
            let page = maple.moderation_after(0).await.unwrap();
            assert_eq!(page.records, [hide.clone(), removal.clone()], "{asked}");
        }
        assert_eq!(maple.moderation_after(0).await, Err(BUSY));
        assert!(cedar.moderation_after(0).await.is_ok(), "cedar's own");
    });
    network.waits(async {
        cedar_link.close().await;
        maple_link.close().await;
    });
    drop(node);
}

#[test]
fn personal_links_reset_both_moderation_requests() {
    use radio_link::admit::Standing;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let hide = Moderated::new().cedar.hides(1);
    runtime.block_on(async {
        let left_book = common::Book::new();
        let right_book = common::Book::new();
        let (left, _left_events) = common::bind(left_book.clone(), Limits::default()).await;
        let (right, mut right_events) = common::bind(right_book.clone(), Limits::default()).await;
        left_book.set(right.id(), Standing::Accepted);
        right_book.set(left.id(), Standing::Accepted);
        let peer = bounded(left.peer(right.id(), &right.addrs()))
            .await
            .unwrap();
        while right_events.try_recv().is_ok() {}
        let reset = "the computer did not answer";
        assert_eq!(bounded(peer.send_moderation(&hide)).await, Err(reset));
        assert_eq!(bounded(peer.moderation_after(0)).await, Err(reset));
        // It said hello first, to hear which link minor the other speaks.
        let hello = bounded(right_events.recv()).await;
        assert!(matches!(hello, Some(radio_link::link::Event::Hello { .. })));
        common::empty(&mut right_events).await;
        left.close().await;
        right.close().await;
    });
}

/// A network that cedar founded and birch is a member of, each with a store and a node of its own.
/// It meets the garden's network only on cedar's computer.
struct Orchard {
    founder: SecretKey,
    store: Store,
    member: Store,
    /// The founder's, then birch's.
    nodes: [Node; 2],
}

impl Orchard {
    fn new(network: &Moderated) -> Self {
        let (founder, birch) = (SecretKey::generate(), SecretKey::generate());
        let (store, member) = (Store::new(), Store::new());
        let (id, _) = found_with_member(&store, &member, &founder, &birch);
        let starts = |key: &SecretKey, store: &Store| {
            let node = Node::start_network(
                key.clone(),
                network.relays(),
                None,
                store.db.clone(),
                SHA.into(),
                Limits {
                    catch_up: ONCE,
                    ..Limits::default()
                },
                Arc::new(radio_link::link::Together::new(id.clone(), true)),
                Arc::new(radio_link::handler::NoHandlers),
                None,
                None,
                Arc::default(),
                None,
                None,
                None,
                None,
            )
            .unwrap();
            network.waits(node.link().endpoint().online());
            node
        };
        let nodes = [starts(&founder, &store), starts(&birch, &member)];
        Self {
            founder,
            store,
            member,
            nodes,
        }
    }

    fn db(&self) -> std::sync::MutexGuard<'_, FleetDb> {
        self.store.db.lock().unwrap()
    }
}

fn record(db: &FleetDb) -> radio_link::fleet::FleetRecord {
    db.fleet().unwrap().unwrap()
}

/// Whether the one link in this store stands, as its computer knows it.
fn stands(db: &FleetDb) -> bool {
    let linked = db.linked_networks().unwrap();
    assert_eq!(linked.len(), 1);
    linked[0].agreed
}

/// Waits until this store holds `copy`'s newest record.
fn until_shown(computer: &Computer, copy: &radio_link::link_ask::LinkedCopy) {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while computer.db().linked_copy(&copy.entry()).unwrap().as_ref() != Some(copy) {
        assert!(
            std::time::Instant::now() < deadline,
            "{} was never shown it",
            computer.name
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn an_ask_agreed_to_links_two_networks_for_every_member_until_one_side_ends_it() {
    let network = Moderated::new();
    network.cedar_hears_of_maple();
    let (garden, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    let [garden_node, cedar_node, _maple_node] =
        [garden, cedar, maple].map(|computer| network.starts(computer, ONCE));
    let orchard = Orchard::new(&network);
    let [orchard_node, _birch_node] = &orchard.nodes;

    let asks = |garden: &Computer| garden.db().link_asks().unwrap();
    let theirs = record(&cedar.db());
    let own = cedar.key.public();
    let ask = orchard.db().ask_to_link(&orchard.founder, &own, &theirs);
    let ask = ask.unwrap();
    assert_eq!(
        cedar_node.linking().ask_to_link(&ask).unwrap().wait(),
        Ok(())
    );
    assert_eq!(asks(garden), std::slice::from_ref(&ask));
    // Taken back and asked again: what waits is the last word.
    let id = ask.body.record.body.id.clone();
    assert_eq!(
        cedar_node.linking().take_back_link_ask(&id).unwrap().wait(),
        Ok(())
    );
    assert_eq!(asks(garden), []);
    assert_eq!(
        cedar_node.linking().ask_to_link(&ask).unwrap().wait(),
        Ok(())
    );

    let theirs = ask.body.record.body.link_entry();
    let agreed = garden
        .db()
        .agree_to_link(&garden.key, &own.to_string(), &theirs)
        .unwrap();
    let told = garden_node
        .linking()
        .push_network_record(agreed.clone())
        .unwrap();
    assert_eq!(told.wait(), Ok(2));
    // Cedar's computer is in both: what the garden agreed to is in its store of the garden.
    let brought = record(&cedar.db());
    assert_eq!(brought, agreed);
    let signed = orchard.db().settle_link_ask(&orchard.founder, &brought);
    let signed = signed.unwrap().unwrap();
    let told = orchard_node.linking().push_network_record(signed).unwrap();
    assert_eq!(told.wait(), Ok(1));

    let shown = cedar_node
        .linking()
        .bring_linked(&orchard.store.db)
        .unwrap()
        .unwrap();
    assert_eq!(shown.wait(), Ok(2));
    let shown = orchard_node
        .linking()
        .bring_linked(&cedar.store.db)
        .unwrap();
    assert!(shown.is_none(), "it signed for that record, so it has it");
    for computer in [garden, cedar, maple] {
        assert!(stands(&computer.db()), "{}", computer.name);
    }
    assert!(stands(&orchard.db()));
    assert!(
        cedar_node
            .linking()
            .bring_linked(&orchard.store.db)
            .unwrap()
            .is_none()
    );

    // The garden ends it, and birch, who is in the orchard alone, hears that too.
    let entry = &agreed.body.links[0];
    let ended = garden.db().unlink_network(&garden.key, entry).unwrap();
    let told = garden_node.linking().push_network_record(ended).unwrap();
    assert_eq!(told.wait(), Ok(2));
    let shown = orchard_node
        .linking()
        .bring_linked(&cedar.store.db)
        .unwrap()
        .unwrap();
    assert_eq!(shown.wait(), Ok(1));
    assert!(!stands(&orchard.db()));
    assert!(!stands(&orchard.member.db.lock().unwrap()));
}

/// The garden's network, linked with the orchard's, whose founder is on `network`'s cedar computer
/// too: cedar's is the only computer in both. Birch is in the orchard alone.
fn linked_with_an_orchard() -> (Moderated, Orchard, [Node; 3]) {
    let network = Moderated::new();
    network.cedar_hears_of_maple();
    let orchard = Orchard::new(&network);
    let garden = &network.garden;
    let first = record(&orchard.db());
    let linked = garden.db().link_network(&garden.key, &first).unwrap();
    let signed = orchard
        .db()
        .link_network(&orchard.founder, &linked)
        .unwrap();
    learns(&mut orchard.member.db.lock().unwrap(), &signed);
    for member in [&network.cedar, &network.maple] {
        member.db().store_record(&linked).unwrap();
        member.db().apply_linked_record(&signed).unwrap();
    }
    garden.db().apply_linked_record(&signed).unwrap();
    let nodes =
        [garden, &network.cedar, &network.maple].map(|computer| network.starts(computer, ONCE));
    let shown = orchard.nodes[0]
        .linking()
        .bring_linked(&network.cedar.store.db);
    // Its founder signed for that record, so only birch had to be shown it.
    assert!(shown.unwrap().is_none());
    let other = orchard.db().other_side().unwrap();
    let copy = garden.db().copy_for(&other).unwrap().unwrap();
    let told = orchard.nodes[0].linking().pass_linked(copy).unwrap();
    assert_eq!(told.wait(), Ok(1));
    (network, orchard, nodes)
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

#[test]
fn a_computer_in_both_networks_shows_one_the_members_of_the_other() {
    let (network, orchard, [garden_node, cedar_node, _maple_node]) = linked_with_an_orchard();
    let (garden, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    let entry = record(&garden.db()).body.link_entry();
    let [garden_key, cedar_key, maple_key] =
        [garden, cedar, maple].map(|computer| computer.key.public().to_string());
    let stranger = SecretKey::generate().public().to_string();
    let asked = vec![
        cedar_key.clone(),
        maple_key.clone(),
        maple_key.clone(),
        garden_key.clone(),
        stranger.clone(),
    ];

    // Cedar signs none itself: the garden's founder does.
    let cards = cedar_node
        .member_cards(asked.clone(), now())
        .unwrap()
        .wait()
        .unwrap();
    let mut subjects: Vec<_> = cards.iter().map(|card| &card.body.subject).collect();
    subjects.sort();
    let mut members = vec![&cedar_key, &maple_key];
    members.sort();
    assert_eq!(subjects, members);
    assert!(cards.iter().all(|card| card.body.signer == garden_key));
    let own = garden_node.member_cards(asked, now()).unwrap().wait();
    assert_eq!(own.unwrap().len(), 2, "the founder signs them on its own");

    let birch_knows = |key: &str| {
        let db = orchard.member.db.lock().unwrap();
        db.linked_member(&entry, key, now()).unwrap()
    };
    assert!(!birch_knows(&maple_key));
    let [_, birch] = orchard.nodes.each_ref().map(|node| node.link().id());
    let to = [birch.to_string(), stranger.clone()];
    let nobody = orchard.nodes[0].pass_member_cards(cards.clone(), &[]);
    assert_eq!(nobody.unwrap().wait(), Ok(0));
    assert!(!birch_knows(&maple_key));
    let passed = orchard.nodes[0].pass_member_cards(cards, &to).unwrap();
    assert_eq!(passed.wait(), Ok(1));
    assert!(birch_knows(&maple_key) && birch_knows(&cedar_key));
    assert!(birch_knows(&garden_key), "the record names the founder");
    assert!(!birch_knows(&stranger));
}

#[test]
fn a_signer_whose_own_marks_say_no_signs_for_nobody_who_asks() {
    let (network, _orchard, [garden_node, cedar_node, _maple_node]) = linked_with_an_orchard();
    let keys = [network.maple.key.public().to_string()];
    drop(garden_node);
    let counts = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let signs = {
        let counts = counts.clone();
        Arc::new(move || counts.load(std::sync::atomic::Ordering::Relaxed))
    };
    let node = Node::start_network(
        network.garden.key.clone(),
        network.relays(),
        None,
        network.garden.store.db.clone(),
        SHA.into(),
        Limits::default(),
        network.together(),
        Arc::new(radio_link::handler::NoHandlers),
        None,
        None,
        Arc::default(),
        None,
        None,
        None,
        Some(signs),
    )
    .unwrap();
    network.waits(node.link().endpoint().online());
    let asked = || {
        let cards = cedar_node.member_cards(keys.to_vec(), now()).unwrap();
        cards.wait().unwrap().len()
    };
    assert_eq!(asked(), 0);
    counts.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(asked(), 1);
}

#[test]
fn an_admitter_signs_while_the_founder_is_off() {
    let (network, _orchard, nodes) = linked_with_an_orchard();
    let (cedar, maple) = (&network.cedar, &network.maple);
    let keys = [cedar, maple].map(|computer| computer.key.public().to_string());
    let [garden_node, cedar_node, maple_node] = nodes;
    network.changes(Role::Admitter, maple, true, &[cedar, maple]);
    drop(garden_node);
    let cards = cedar_node.member_cards(keys.to_vec(), now()).unwrap();
    let cards = cards.wait().unwrap();
    assert_eq!(cards.len(), 2);
    assert!(cards.iter().all(|card| card.body.signer == keys[1]));
    drop(maple_node);
    let none = cedar_node.member_cards(keys.to_vec(), now()).unwrap();
    assert_eq!(none.wait(), Ok(vec![]));
}

#[test]
fn a_plain_member_signs_no_card_and_keeps_none_of_a_network_that_is_not_linked() {
    use radio_link::{member_card::sign_card, wire::NOT_KEPT};
    let (network, copy) = linked_garden();
    network.cedar_hears_of_maple();
    let (cedar, maple) = (&network.cedar, &network.maple);
    maple.db().apply_linked(&copy).unwrap();
    assert!(stands(&maple.db()));
    let _node = network.starts(maple, ONCE);
    let link = network.dials(cedar);
    network.waits(async {
        let peer = link.peer(maple.key.public(), &[]).await.unwrap();
        let key = cedar.key.public().to_string();
        let asked = [key.clone()];
        let signed = peer.member_cards_for(&asked).await;
        assert_eq!(signed, Err("the computer did not answer"));
        let strange = sign_card("a".repeat(64), key, now(), &cedar.key);
        assert_eq!(peer.send_member_cards(&[strange]).await, Err(NOT_KEPT));
        // Refused ones count: the first was above.
        for _ in 1..radio_link::linked_link::CARD_ASKS {
            assert_eq!(peer.member_cards_for(&asked).await, signed);
        }
        let more = peer.member_cards_for(&asked).await;
        assert_eq!(more, Err(radio_link::wire::BUSY));
        link.close().await;
    });
}

/// The garden's network, linked with one it has no record of yet anywhere, and that one's copy.
fn linked_garden() -> (Moderated, radio_link::link_ask::LinkedCopy) {
    linked_with(&SecretKey::generate())
}

/// The same, with this founder of the other network.
fn linked_with(founder: &SecretKey) -> (Moderated, radio_link::link_ask::LinkedCopy) {
    let (network, other) = (Moderated::new(), Store::new());
    let mut db = other.db.lock().unwrap();
    let id = radio_link::fleet::new_network_id().unwrap();
    db.found_network(founder, &id, "orchard", &other.dir.join("recovery.key"))
        .unwrap();
    let first = record(&db);
    let garden = &network.garden;
    let linked = garden.db().link_network(&garden.key, &first).unwrap();
    for member in [&network.cedar, &network.maple] {
        member.db().store_record(&linked).unwrap();
    }
    db.link_network(founder, &linked).unwrap();
    let other = garden.db().other_side().unwrap();
    let copy = db.copy_for(&other).unwrap().unwrap();
    drop(db);
    (network, copy)
}

#[test]
fn the_names_of_a_linked_networks_members_reach_a_member_of_this_one() {
    use radio_link::participant::{Record, own_name};
    let founder = SecretKey::generate();
    let (network, copy) = linked_with(&founder);
    let (garden, maple) = (&network.garden, &network.maple);
    maple.db().apply_linked(&copy).unwrap();
    let node = network.starts(garden, ONCE);
    let _member = network.starts(maple, ONCE);
    let named = own_name(&founder, &copy.record.body.id, "Fern", now()).unwrap();
    let mut forged = named.clone();
    forged.body.name = "Someone".into();
    let (pusher, to) = (node.room_pusher(), maple.key.public());
    let hand = |record| pusher.names(to, &[Record::Name(record)]);
    assert_eq!(hand(forged), Ok(false));
    let keys = [founder.public().to_string()];
    let shown = || {
        let db = maple.db();
        let shown = db.linked_participants(&copy.entry(), &keys, now());
        shown.unwrap().remove(0).name
    };
    assert_eq!(shown(), None);
    assert_eq!(hand(named.clone()), Ok(true));
    assert_eq!(shown().as_deref(), Some("Fern"));
    for _ in 2..radio_link::linked_link::NAME_PUSHES {
        assert_eq!(hand(named.clone()), Ok(true));
    }
    assert_eq!(hand(named), Ok(false), "too many in a minute");
}

#[test]
fn an_older_radio_is_handed_no_names() {
    for (minor, sent) in [(27, false), (28, true)] {
        let network = Moderated::new();
        let (founder, cedar) = (&network.garden, &network.cedar);
        let asked = answers_at(&network, founder, minor, Duration::ZERO);
        let node = network.starts(cedar, ONCE);
        let named =
            radio_link::participant::own_name(&cedar.key, &"a".repeat(64), "Cedar", now()).unwrap();
        let names = [radio_link::participant::Record::Name(named)];
        let handed = node.room_pusher().names(founder.key.public(), &names);
        assert_eq!(handed, Ok(sent), "minor {minor}");
        let asked = asked.lock().unwrap();
        let got = asked
            .iter()
            .any(|request| request["type"] == "linked_names");
        assert_eq!(got, sent, "minor {minor}");
    }
}

#[test]
fn a_member_that_was_off_reads_a_linked_networks_record_from_the_founder() {
    let (network, copy) = linked_garden();
    let (garden, maple) = (&network.garden, &network.maple);
    garden.db().apply_linked(&copy).unwrap();
    let _founder = network.starts(garden, ONCE);
    let _member = network.starts(maple, ONCE);
    until_shown(maple, &copy);
    assert!(stands(&maple.db()));
}

#[test]
fn a_member_reads_a_linked_networks_record_from_a_moderator_while_the_founder_is_off() {
    let (network, copy) = linked_garden();
    let (cedar, maple) = (&network.cedar, &network.maple);
    network.cedar_hears_of_maple();
    cedar.db().apply_linked(&copy).unwrap();
    let _moderator = network.starts(cedar, ONCE);
    let _member = network.starts(maple, ONCE);
    until_shown(maple, &copy);
}

#[test]
fn the_founder_reads_what_was_brought_while_it_was_off_and_a_member_hands_it_what_it_lacks() {
    let (network, copy) = linked_garden();
    let (garden, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    network.changes(Role::Moderator, maple, true, &[cedar, maple]);
    maple.db().apply_linked(&copy).unwrap();
    // Cedar has nothing until one of the two rounds that found no founder passes it on.
    let nodes = [cedar, maple].map(|computer| network.starts(computer, ONCE));
    let founder_node = network.starts(garden, ONCE);
    until_shown(garden, &copy);
    drop((nodes, founder_node));

    // Maple has no role, so the founder never asks it: maple hands over what the founder lacks.
    let (network, copy) = linked_garden();
    let (garden, maple) = (&network.garden, &network.maple);
    maple.db().apply_linked(&copy).unwrap();
    let _founder = network.starts(garden, ONCE);
    let _member = network.starts(maple, ONCE);
    until_shown(garden, &copy);
}

#[test]
fn an_ask_reaches_only_the_founder_and_a_copy_only_a_network_that_links_with_it() {
    use radio_link::{linked_link::Held, wire::NOT_KEPT};
    let (network, copy) = linked_garden();
    let (garden, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    network.cedar_hears_of_maple();
    let orchard = Store::new();
    let founder = SecretKey::generate();
    let ask = {
        let mut db = orchard.db.lock().unwrap();
        let id = radio_link::fleet::new_network_id().unwrap();
        db.found_network(&founder, &id, "library", &orchard.dir.join("recovery.key"))
            .unwrap();
        db.ask_to_link(&founder, &maple.key.public(), &record(&garden.db()))
            .unwrap()
    };
    let _nodes = [garden, cedar].map(|computer| network.starts(computer, ONCE));
    let link = network.dials(maple);
    network.waits(async {
        let peer = link.peer(cedar.key.public(), &[]).await.unwrap();
        assert_eq!(peer.send_link_ask(&ask).await, Err(NOT_KEPT));
        let peer = link.peer(garden.key.public(), &[]).await.unwrap();
        assert_eq!(peer.send_link_ask(&ask).await, Ok(()));
        let unlinked = radio_link::link_ask::LinkedCopy {
            record: ask.body.record.clone(),
            ended: None,
        };
        assert_eq!(peer.send_linked(&unlinked).await, Err(NOT_KEPT));
        let held = peer
            .ask_linked(&unlinked.entry(), Some(unlinked.place()))
            .await;
        assert_eq!(held, Ok(Held::Same), "and it says nothing of it");

        let entry = copy.entry();
        let before = garden.db().linked_copy(&entry).unwrap().unwrap();
        assert!(before.place() < copy.place());
        let newer = peer.ask_linked(&entry, Some(copy.place())).await;
        assert_eq!(newer, Ok(Held::Older));
        assert_eq!(peer.send_linked(&copy).await, Ok(()));
        assert_eq!(
            peer.send_linked(&before).await,
            Ok(()),
            "it has that or newer"
        );
        let newer = Ok(Held::Newer(Box::new(copy.clone())));
        assert_eq!(peer.ask_linked(&entry, None).await, newer);
        assert_eq!(peer.ask_linked(&entry, Some(before.place())).await, newer);
        let same = peer.ask_linked(&entry, Some(copy.place())).await;
        assert_eq!(same, Ok(Held::Same));
        link.close().await;
    });
    assert_eq!(garden.db().link_asks().unwrap(), [ask]);
}

#[test]
fn personal_links_take_what_links_two_networks_and_a_shared_computer_takes_none_of_it() {
    use radio_link::admit::Standing;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let store = Store::new();
    let founder = SecretKey::generate();
    let mut db = store.db.lock().unwrap();
    let network = radio_link::fleet::new_network_id().unwrap();
    db.found_network(
        &founder,
        &network,
        "garden",
        &store.dir.join("recovery.key"),
    )
    .unwrap();
    let own = record(&db);
    let other = radio_link::fleet::found(&SecretKey::generate(), "orchard").unwrap();
    let ask = db
        .ask_to_link(&founder, &founder.public(), &other.0)
        .unwrap();
    let copy = radio_link::link_ask::LinkedCopy {
        record: own,
        ended: None,
    };
    let key = founder.public().to_string();
    runtime.block_on(async {
        let left_book = common::Book::new();
        let (left, _left_events) = common::bind(left_book.clone(), Limits::default()).await;
        let card = radio_link::member_card::sign_card(copy.entry(), key.clone(), 1.0, &founder);
        let reset = "the computer did not answer";
        let not_kept = Err(radio_link::wire::NOT_KEPT);
        for shared_computer in [false, true] {
            let right_book = common::Book::new();
            let signer = SecretKey::generate();
            let (right, mut asked) = common::bind_key_rooms_only(
                signer.clone(),
                right_book.clone(),
                Limits::default(),
                shared_computer,
            )
            .await;
            left_book.set(right.id(), Standing::Accepted);
            right_book.set(left.id(), Standing::Accepted);
            let peer = bounded(left.peer(right.id(), &right.addrs()))
                .await
                .unwrap();
            let refused = if shared_computer {
                Err(reset)
            } else {
                not_kept
            };
            assert_eq!(bounded(peer.send_link_ask(&ask)).await, refused);
            assert_eq!(bounded(peer.send_link_ask_back(&network)).await, refused);
            assert_eq!(bounded(peer.send_linked(&copy)).await, refused);
            let cards = [card.clone()];
            assert_eq!(bounded(peer.send_member_cards(&cards)).await, refused);
            let named =
                radio_link::participant::own_name(&founder, &network, "Fern", now()).unwrap();
            let names = [radio_link::participant::Record::Name(named)];
            assert_eq!(bounded(peer.send_linked_names(&names)).await, refused);
            let signed =
                radio_link::member_card::sign_card(copy.entry(), key.clone(), 1.0, &signer);
            let signs = async {
                while let Some(event) = asked.recv().await {
                    if let radio_link::link::Event::MemberCardsFor {
                        keys,
                        signed: answer,
                    } = event
                    {
                        assert_eq!(keys, std::slice::from_ref(&key));
                        let _ = answer.send(Some(vec![signed.clone()]));
                    }
                }
            };
            let keys = [key.clone()];
            let answered = tokio::select! {
                answered = bounded(peer.member_cards_for(&keys)) => answered,
                () = signs => panic!("the link stopped"),
            };
            let shown = if shared_computer {
                Err(reset)
            } else {
                Ok(vec![signed])
            };
            assert_eq!(answered, shown);
            right.close().await;
        }
        left.close().await;
    });
}

#[test]
fn a_refused_open_stream_is_closed_with_the_record_and_no_answer() {
    let network = Moderated::new();
    network.cedar_hears_of_maple();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    let founder_link = network.dials(founder);
    let maple_link = network.dials(maple);
    let (sender, mut events) = tokio::sync::mpsc::channel(8);
    network.waits(async {
        founder_link.serve(sender);
        let peer = maple_link.dial(founder.key.public(), &[]).await.unwrap();
        assert!(
            peer.ask_network_version(&network.network, 0, 0)
                .await
                .is_ok()
        );
        while events.try_recv().is_ok() {}
        let removal = cedar
            .db()
            .moderate(
                &cedar.key,
                Act::Remove {
                    subject: maple.key.public().to_string(),
                },
            )
            .unwrap();
        founder
            .db()
            .apply_moderation(&removal, &cedar.key.public())
            .unwrap();
        assert!(
            peer.ask_network_version(&network.network, 0, 0)
                .await
                .is_err()
        );
        let closed = bounded(peer.connection().closed()).await;
        let iroh::endpoint::ConnectionError::ApplicationClosed(close) = closed else {
            panic!("{closed:?}");
        };
        assert_eq!(close.error_code, radio_link::link::REFUSED.into());
        assert_eq!(
            serde_json::from_slice::<ModerationRecord>(&close.reason).ok(),
            Some(removal)
        );
        assert!(events.try_recv().is_err());
        maple_link.close().await;
        founder_link.close().await;
    });
}

#[test]
fn a_relay_tells_an_off_removed_computer_with_no_member_on_and_lets_it_back_in() {
    let mut network = Moderated::new();
    let registry = network.registered_relay();
    network.cedar_hears_of_maple();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    let removal = cedar
        .db()
        .moderate(
            &cedar.key,
            Act::Remove {
                subject: maple.key.public().to_string(),
            },
        )
        .unwrap();
    founder
        .db()
        .apply_moderation(&removal, &cedar.key.public())
        .unwrap();
    network.sends_list(&network.relay_list(1, vec![maple.key.public().to_string()]));
    let maple_node = network.starts_without_waiting(
        maple,
        Duration::from_millis(100),
        Arc::new(radio_link::handler::NoHandlers),
        radio_link::endpoint::NetworkRelays::unpinned(std::slice::from_ref(&network.relay))
            .unwrap(),
    );
    network.waits(async {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while !maple.db().removed_here().unwrap() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            maple.db().removed_here().unwrap(),
            "the relay's refusal did not reach the store"
        );
    });
    assert!(maple.holds().is_empty());
    assert!(maple_node.running());
    let record = founder
        .db()
        .change_role(
            &founder.key,
            &maple.key.public().to_string(),
            Role::Moderator,
            true,
        )
        .unwrap();
    registry
        .update_record("https://relay.example", &network.network, &record, 101)
        .unwrap();
    network.sends_list(&network.relay_list(2, vec![]));
    let founder_node = network.starts(founder, ONCE);
    network.waits(async {
        bounded(async {
            while maple.db().fleet().unwrap() != Some(record.clone()) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(!maple.db().removed_here().unwrap());
        let peer = bounded(maple_node.link().dial(founder.key.public(), &[]))
            .await
            .unwrap();
        let mut hello = common::hello();
        hello.fleet = network.network.clone();
        hello.name = "maple".into();
        let answer = bounded(peer.hello(&hello)).await.unwrap();
        assert_eq!(answer.sha, "0".repeat(64), "a network learns no build");
        assert_eq!(answer.arch, "any");
    });
    assert!(
        maple
            .db()
            .removal_notice(&maple.key.public().to_string())
            .unwrap()
            .is_none()
    );
    drop((maple_node, founder_node));
}

#[test]
fn a_relay_cuts_off_a_connected_removed_computer_and_tells_it_on_retry() {
    use iroh::Watcher;
    let mut network = Moderated::new();
    let _registry = network.registered_relay();
    network.cedar_hears_of_maple();
    let computers = [&network.garden, &network.cedar, &network.maple];
    for computer in computers {
        let (record, _) = computer
            .db()
            .set_work_together(&computer.key, true, 10.0)
            .unwrap();
        for other in computers {
            if other.key.public() != computer.key.public() {
                other
                    .db()
                    .apply_work_together(&record, &computer.key.public())
                    .unwrap();
            }
        }
    }
    let maple = &network.maple;
    let node = network.starts(maple, ONCE);
    assert!(node.together_allowed());
    network
        .garden
        .db()
        .moderate(
            &network.garden.key,
            Act::Remove {
                subject: maple.key.public().to_string(),
            },
        )
        .unwrap();
    network.sends_list(&network.relay_list(1, vec![maple.key.public().to_string()]));
    network.waits(async {
        let mut status = node.link().endpoint().home_relay_status();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while (!maple.db().removed_here().unwrap() || node.together_allowed())
            && tokio::time::Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            maple.db().removed_here().unwrap(),
            "the connected computer never heard its relay notice"
        );
        assert!(
            !node.together_allowed(),
            "the node did not refresh its membership"
        );
        bounded(async {
            while status
                .get()
                .iter()
                .all(|relay| relay.auth_denied_reason().is_none())
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
    });
    assert!(maple.holds().is_empty());
    drop(node);
}

#[derive(Debug, Default)]
struct RefusingRelay {
    denial: Mutex<Option<(iroh::EndpointId, String)>>,
    attempts: std::sync::atomic::AtomicUsize,
}

impl iroh_relay::server::AccessControl for RefusingRelay {
    async fn on_connect(
        &self,
        request: &iroh_relay::server::ClientRequest,
    ) -> iroh_relay::server::Access {
        if let Some((key, reason)) = &*self.denial.lock().unwrap()
            && *key == request.endpoint_id()
        {
            self.attempts
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            iroh_relay::server::Access::Deny {
                reason: Some(reason.clone()),
            }
        } else {
            iroh_relay::server::Access::Allow
        }
    }
}

#[test]
fn a_relay_repeats_the_same_notice_after_the_new_founders_record_arrives() {
    use iroh::Watcher;
    use radio_link::fleet;
    use std::sync::atomic::Ordering;

    let access = Arc::new(RefusingRelay::default());
    let network = Moderated::with_access(access.clone());
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    let recovery = fs::read_to_string(founder.store.dir.join("recovery.key")).unwrap();
    let bytes: [u8; 32] = data_encoding::HEXLOWER
        .decode(recovery.trim().as_bytes())
        .unwrap()
        .try_into()
        .unwrap();
    let mut body = maple.db().fleet().unwrap().unwrap().body;
    body.epoch += 1;
    body.founder = cedar.key.public().to_string();
    let record = fleet::sign(
        body,
        fleet::Signer::Recovery,
        &SecretKey::from_bytes(&bytes),
    );
    let signed = radio_link::relay_out::sign(
        &network.network,
        "https://relay.example",
        1,
        vec![maple.key.public().to_string()],
        record.body.epoch,
        record.body.version,
        &cedar.key,
    );
    let notice = radio_link::relay_out::Notice {
        network: network.network.clone(),
        epoch: record.body.epoch,
        record: record.body.version,
        signature: signed.body.notices[0].clone(),
    };
    *access.denial.lock().unwrap() =
        Some((maple.key.public(), serde_json::to_string(&notice).unwrap()));
    let node = network.starts_without_waiting(
        maple,
        Duration::from_millis(100),
        Arc::new(radio_link::handler::NoHandlers),
        network.relays(),
    );
    network.waits(async {
        let mut status = node.link().endpoint().home_relay_status();
        bounded(async {
            while access.attempts.load(Ordering::SeqCst) == 0
                || status
                    .get()
                    .iter()
                    .all(|relay| relay.auth_denied_reason().is_none())
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    });
    assert!(!maple.db().removed_here().unwrap());
    let conn = rusqlite::Connection::open(maple.store.dir.join("fleet.db")).unwrap();
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM out_notice", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    maple.db().store_record(&record).unwrap();
    network.waits(async {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while !maple.db().removed_here().unwrap() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            maple.db().removed_here().unwrap(),
            "the same relay notice was not reconsidered after the new founder's record arrived"
        );
    });
    drop(node);
}

#[test]
fn a_relays_bad_refusals_keep_nothing_and_do_not_prevent_a_later_connection() {
    use iroh::Watcher;
    for case in 0..7 {
        let access = Arc::new(RefusingRelay::default());
        let network = Moderated::with_access(access.clone());
        let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
        let record = founder.db().fleet().unwrap().unwrap();
        let signed = network.relay_list(1, vec![maple.key.public().to_string()]);
        let mut notice = radio_link::relay_out::Notice {
            network: network.network.clone(),
            epoch: record.body.epoch,
            record: record.body.version,
            signature: signed.body.notices[0].clone(),
        };
        let reason = match case {
            0 => "not authorized".into(),
            1 => "rubbish".into(),
            2 => "x".repeat(100_000),
            3 => {
                let relay_key = SecretKey::generate();
                notice.signature = radio_link::relay_out::sign(
                    &network.network,
                    "https://relay.example",
                    1,
                    vec![maple.key.public().to_string()],
                    record.body.epoch,
                    record.body.version,
                    &relay_key,
                )
                .body
                .notices[0]
                    .clone();
                serde_json::to_string(&notice).unwrap()
            }
            4 => {
                notice.signature = network
                    .relay_list(1, vec![cedar.key.public().to_string()])
                    .body
                    .notices[0]
                    .clone();
                serde_json::to_string(&notice).unwrap()
            }
            5 => {
                notice.network = radio_link::fleet::new_network_id().unwrap();
                notice.signature = radio_link::relay_out::sign(
                    &notice.network,
                    "https://relay.example",
                    1,
                    vec![maple.key.public().to_string()],
                    notice.epoch,
                    notice.record,
                    &founder.key,
                )
                .body
                .notices[0]
                    .clone();
                serde_json::to_string(&notice).unwrap()
            }
            _ => {
                network.changes(Role::Moderator, maple, true, &[maple]);
                serde_json::to_string(&notice).unwrap()
            }
        };
        *access.denial.lock().unwrap() = Some((maple.key.public(), reason));
        let node = network.starts_without_waiting(
            maple,
            Duration::from_millis(100),
            Arc::new(radio_link::handler::NoHandlers),
            network.relays(),
        );
        network.waits(async {
            let mut status = node.link().endpoint().home_relay_status();
            bounded(async {
                while access.attempts.load(std::sync::atomic::Ordering::SeqCst) == 0
                    || status
                        .get()
                        .iter()
                        .all(|relay| relay.last_error().is_none())
                {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        });
        assert!(!maple.db().removed_here().unwrap(), "case {case}");
        assert!(maple.holds().is_empty(), "case {case}");
        let conn = rusqlite::Connection::open(maple.store.dir.join("fleet.db")).unwrap();
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM out_notice", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0,
            "case {case}"
        );
        *access.denial.lock().unwrap() = None;
        let founder_node = network.starts(founder, ONCE);
        network.waits(async {
            bounded(node.link().endpoint().online()).await;
            let peer = bounded(node.link().dial(founder.key.public(), &[]))
                .await
                .unwrap();
            let mut hello = common::hello();
            hello.fleet = network.network.clone();
            hello.name = "maple".into();
            assert!(bounded(peer.hello(&hello)).await.is_ok(), "case {case}");
        });
        drop((node, founder_node));
    }
}

#[test]
fn a_new_name_and_vouch_reach_who_is_on_and_a_member_that_was_off_reads_them() {
    let network = Moderated::new();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    let garden = network.starts(founder, ONCE);
    let node = network.starts(cedar, ONCE);
    let name = cedar.names_itself("Sam");
    let pending = node.push_participants(vec![name.clone()]).unwrap();
    assert_eq!(pending.wait(), Ok(1), "the founder, whom alone cedar knows");
    assert_eq!(founder.names(), std::slice::from_ref(&name));
    let vouch = founder.vouches(cedar, Some("Sam"));
    let pending = garden.push_participants(vec![vouch.clone()]).unwrap();
    assert_eq!(pending.wait(), Ok(1), "cedar; maple is off");
    assert_eq!(cedar.names(), [name.clone(), vouch.clone()]);
    // The founder has both, so cedar need not be on.
    drop(node);
    let off = network.starts(maple, ONCE);
    network.until_names(maple, &[&name, &vouch]);
    // A member that refused one record does not count, but still takes the next.
    let later = founder.names_itself("Kit");
    let mut broken = founder.vouches(cedar, None);
    if let Record::Vouch(record) = &mut broken {
        record.signature = "a".repeat(128);
    }
    let pending = garden
        .push_participants(vec![broken, later.clone()])
        .unwrap();
    assert_eq!(pending.wait(), Ok(0));
    assert_eq!(maple.names(), [name, vouch, later]);
    drop((off, garden));
}

#[test]
fn a_name_signed_while_the_founder_was_off_reaches_the_founder() {
    let network = Moderated::new();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    network.cedar_hears_of_maple();
    // Cedar is a moderator, maple neither that nor an admitter: nobody would read from maple.
    let node = network.starts(cedar, ONCE);
    let name = maple.names_itself("Lee Park");
    let maples = network.starts(maple, ONCE);
    network.until_names(cedar, &[&name]);
    drop(maples);
    let garden = network.starts(founder, ONCE);
    network.until_names(founder, &[&name]);
    drop((node, garden));
    // With the founder alone on, it is handed over there.
    let garden = network.starts(founder, ONCE);
    let next = maple.names_itself("Lee Q");
    let maples = network.starts(maple, ONCE);
    network.until_names(founder, &[&next]);
    drop((maples, garden));
}

#[test]
fn a_name_refused_before_its_member_was_known_is_read_again() {
    let network = Moderated::new();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    let maples = maple.names_itself("Lee Park");
    founder.takes(&maples, maple);
    // It comes after in the founder's list, so cedar holding it shows that cedar read the list.
    let known = founder.names_itself("Kit");
    let every = Duration::from_secs(3);
    let nodes = [founder, cedar].map(|computer| network.starts(computer, every));
    network.until_names(cedar, &[&known]);
    std::thread::sleep(every * 2);
    assert_eq!(cedar.names(), std::slice::from_ref(&known));
    network.cedar_hears_of_maple();
    network.until_names(cedar, &[&known, &maples]);
    drop(nodes);
}

#[test]
fn with_the_founder_off_a_second_computer_is_read_too() {
    let network = Moderated::new();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    network.cedar_hears_of_maple();
    let birch = Computer::new("birch");
    let (key, store) = (&birch.key, &birch.store);
    let introduction = let_in(&mut founder.db(), &founder.key, store, key, "birch");
    // Cedar doesn't know birch, so it can't read from birch what maple is to find there.
    maple.hears_of(&introduction);
    let told = [cedar, maple, &birch];
    network.changes(Role::Moderator, &birch, true, &told);
    // Cedar comes before birch in the record, and says nothing of what birch knows.
    let name = cedar.names_itself("Sam");
    founder.takes(&name, cedar);
    let vouch = founder.vouches(cedar, Some("Sam"));
    let back = founder.vouches(cedar, None);
    birch.takes(&back, founder);
    cedar.takes(&vouch, founder);
    let nodes = [cedar, &birch].map(|computer| network.starts(computer, ONCE));
    let node = network.starts(maple, ONCE);
    network.until_names(maple, &[&name, &back]);
    drop((node, nodes));
}

#[test]
fn the_founder_reads_names_from_every_admitter_and_moderator() {
    let network = Moderated::new();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    let birch = Computer::new("birch");
    let (key, store) = (&birch.key, &birch.store);
    let_in(&mut founder.db(), &founder.key, store, key, "birch");
    network.changes(Role::Moderator, maple, true, &[maple]);
    network.changes(Role::Admitter, &birch, true, &[&birch]);
    // Each only answers and hands nothing over, so what it is asked is the founder's own round.
    let others =
        [cedar, maple, &birch].map(|computer| answers_at(&network, computer, 17, Duration::ZERO));
    let node = network.starts(founder, ONCE);
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    for asked in &others {
        while !(asked.lock().unwrap().iter()).any(|request| request["type"] == "participants_after")
        {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    drop(node);
}

#[test]
fn a_member_hands_over_and_asks_for_names_only_so_often() {
    use radio_link::{
        participant_link::{PAGES, PUSHES},
        wire::{BUSY, NOT_KEPT},
    };
    let network = Moderated::new();
    let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
    let name = cedar.names_itself("Sam");
    let maples = maple.names_itself("Lee Park");
    let hide = cedar.hides(1);
    let node = network.starts(founder, ONCE);
    let [cedar_link, maple_link] = [cedar, maple].map(|computer| network.dials(computer));
    let mut refused = maples.clone();
    if let Record::Name(record) = &mut refused {
        record.body.name = "Lee Z".into();
    }
    // Too many requests for `waits` on a loaded machine; each has its own deadline.
    network.runtime.block_on(async {
        let [cedar, maple] =
            [&cedar_link, &maple_link].map(|link| link.peer(founder.key.public(), &[]));
        let (cedar, maple) = (cedar.await.unwrap(), maple.await.unwrap());
        for sent in 0..PUSHES {
            // Refused ones count, and known ones.
            let (record, answer) = if sent % 2 == 0 {
                (&refused, Err(NOT_KEPT))
            } else {
                (&name, Ok(()))
            };
            assert_eq!(cedar.send_participant(record).await, answer, "{sent}");
        }
        assert_eq!(cedar.send_participant(&name).await, Err(BUSY));
        assert_eq!(cedar.send_moderation(&hide).await, Ok(()), "counted apart");
        assert_eq!(maple.send_participant(&maples).await, Ok(()), "maple's own");
        for asked in 0..PAGES {
            let page = maple.participants_after(0).await.unwrap();
            assert_eq!(page.records, [name.clone(), maples.clone()], "{asked}");
        }
        assert_eq!(maple.participants_after(0).await, Err(BUSY));
        assert!(cedar.participants_after(0).await.is_ok(), "cedar's own");
        assert!(maple.moderation_after(0).await.is_ok(), "counted apart");
        cedar_link.close().await;
        maple_link.close().await;
    });
    drop(node);
}

#[test]
fn a_computer_outside_the_network_is_sent_no_name_and_answered_none() {
    let network = Moderated::new();
    let (founder, maple) = (&network.garden, &network.maple);
    let node = network.starts(founder, ONCE);
    let name = founder.names_itself("Kit");
    let maples = maple.names_itself("Lee Park");
    let link = network.dials(maple);
    network.waits(async {
        // Connections maple opened while it was in: a refusal closes the one it came on.
        let asks = link.dial(founder.key.public(), &[]).await.unwrap();
        let sends = link.dial(founder.key.public(), &[]).await.unwrap();
        assert!(asks.participants_after(0).await.is_ok());
        assert_eq!(sends.send_participant(&maples).await, Ok(()));
        founder.db().block(&maple.key.public().to_string()).unwrap();
        assert!(asks.participants_after(0).await.is_err());
        assert!(sends.send_participant(&maples).await.is_err());
        link.close().await;
    });
    // Maple's own link would take the record if one came.
    let outside = network.starts(maple, ONCE);
    let pending = node.push_participants(vec![name]).unwrap();
    assert_eq!(pending.wait(), Ok(0), "cedar is off");
    assert_eq!(maple.names(), [maples]);
    drop((outside, node));
}

#[test]
fn personal_links_reset_both_requests_about_names() {
    use radio_link::admit::Standing;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let name = Moderated::new().cedar.names_itself("Sam");
    runtime.block_on(async {
        let left_book = common::Book::new();
        let right_book = common::Book::new();
        let (left, _left_events) = common::bind(left_book.clone(), Limits::default()).await;
        let (right, mut right_events) = common::bind(right_book.clone(), Limits::default()).await;
        left_book.set(right.id(), Standing::Accepted);
        right_book.set(left.id(), Standing::Accepted);
        let peer = bounded(left.peer(right.id(), &right.addrs()))
            .await
            .unwrap();
        while right_events.try_recv().is_ok() {}
        let reset = "the computer did not answer";
        assert_eq!(bounded(peer.send_participant(&name)).await, Err(reset));
        assert_eq!(bounded(peer.participants_after(0)).await, Err(reset));
        common::empty(&mut right_events).await;
        left.close().await;
        right.close().await;
    });
}

/// Answers as a member's Radio at link minor `minor` would, each time after `wait`, and notes what it
/// was asked, with the number of the connection, and, as `answered`, what it is about to answer.
fn answers_at(
    network: &Moderated,
    computer: &Computer,
    minor: u32,
    wait: Duration,
) -> Arc<Mutex<Vec<serde_json::Value>>> {
    use radio_link::{
        admit::Gate,
        frame,
        wire::{Answer, Hello, Protocol},
    };
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (relays, gate) = (
        network.relays(),
        Gate::new(computer.store.db.clone(), Limits::default()),
    );
    let (key, noted, fleet) = (computer.key.clone(), asked.clone(), network.network.clone());
    let (started, online) = std::sync::mpsc::channel();
    let serve = async move {
        let serving = radio_link::endpoint::bind_network(key, relays, None, Arc::new(gate))
            .await
            .unwrap();
        serving.online().await;
        started.send(()).unwrap();
        let mut dialed = 0;
        while let Some(incoming) = serving.accept().await {
            let Ok(connection) = incoming.await else {
                continue;
            };
            dialed += 1;
            let (noted, fleet) = (noted.clone(), fleet.clone());
            tokio::spawn(async move {
                while let Ok((mut send, mut recv)) = connection.accept_bi().await {
                    let Ok(mut request) =
                        frame::read::<serde_json::Value, _>(&mut recv, frame::CONTROL_CAP).await
                    else {
                        continue;
                    };
                    request["connection"] = dialed.into();
                    let answer = match request["type"].as_str() {
                        Some("hello") => Answer::Hello {
                            hello: Hello {
                                protocol: Protocol { major: 1, minor },
                                fleet: fleet.clone(),
                                sha: SHA.into(),
                                arch: "arm64".into(),
                                name: "birch".into(),
                            },
                        },
                        Some("participants_after") => Answer::Participants {
                            page: Default::default(),
                        },
                        Some("moderation_after") => Answer::Moderation {
                            page: Default::default(),
                        },
                        _ => Answer::Ok,
                    };
                    let answered = serde_json::json!({ "answered": request["type"] });
                    noted.lock().unwrap().push(request);
                    tokio::time::sleep(wait).await;
                    noted.lock().unwrap().push(answered);
                    let _ = frame::write(&mut send, &answer, frame::CONTROL_CAP).await;
                    let _ = send.finish();
                }
            });
        }
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    // On a thread of its own, so it answers while a test blocks, until the tests end: closing the
    // endpoint would end the runtime that has to finish the close.
    std::thread::spawn(move || runtime.block_on(serve));
    online.recv().unwrap();
    asked
}

/// It would refuse a line that says which computer set it, and with it the whole push.
#[test]
fn an_older_radio_is_sent_a_status_line_without_the_computer_that_set_it() {
    let line = |set_by_key: Option<String>| radio_link::wire::PushedStatus {
        key: "work".into(),
        line: "ready".into(),
        set_by_kind: "helper".into(),
        set_by: "wren".into(),
        set_at: 1,
        expires_at: None,
        set_by_key,
    };
    for (minor, told) in [(17, false), (18, true)] {
        let network = Moderated::new();
        let (founder, cedar) = (&network.garden, &network.cedar);
        let asked = answers_at(&network, cedar, minor, Duration::ZERO);
        let node = network.starts(founder, ONCE);
        let pusher = node.room_pusher();
        let own = founder.key.public().to_string();
        let push = |status| radio_link::wire::RoomPush {
            room: "garden".into(),
            title: "Garden".into(),
            created: 1,
            after: 0,
            from_start: true,
            at: 1,
            participants: Some(radio_link::wire::PushedParticipants {
                after: 0,
                keys: vec![own.clone()],
            }),
            messages: vec![],
            status,
            shared: None,
        };
        // What it answers is no push's answer; what it was sent is the matter here.
        let _ = pusher.push(cedar.key.public(), &push(vec![line(Some(own.clone()))]));
        let _ = pusher.push(cedar.key.public(), &push(vec![line(None)]));
        let asked = asked.lock().unwrap();
        let pushes: Vec<_> = asked
            .iter()
            .filter(|request| request["type"] == "room_push")
            .map(|request| &request["push"]["status"][0])
            .collect();
        assert_eq!(pushes.len(), 2, "minor {minor}");
        assert_eq!(pushes[0]["line"], "ready");
        let named = pushes[0].get("set_by_key").and_then(|key| key.as_str());
        assert_eq!(named, told.then_some(own.as_str()), "minor {minor}");
        assert!(pushes[1].get("set_by_key").is_none());
    }
}

/// It has no word for them, and goes on showing what it was sent before a hide.
#[test]
fn an_older_radio_is_not_handed_a_shared_rooms_records() {
    use radio_link::{
        moderation::Act,
        wire::{NOT_KEPT, SharedModeration},
    };
    for (minor, sent) in [(26, false), (27, true)] {
        let network = Moderated::new();
        let (founder, cedar) = (&network.garden, &network.cedar);
        let hide = Act::Hide {
            room: "d".repeat(64),
            seq: 1,
            message: "e".repeat(64),
        };
        let record = founder.db().moderate(&founder.key, hide).unwrap();
        let asked = answers_at(&network, cedar, minor, Duration::ZERO);
        let node = network.starts(founder, ONCE);
        let moderation = SharedModeration {
            room: "porch".into(),
            records: vec![record],
            undone: vec![],
        };
        let answer = node
            .room_pusher()
            .moderation(cedar.key.public(), &moderation);
        assert_eq!(answer == Err(NOT_KEPT), !sent, "minor {minor}");
        let asked = asked.lock().unwrap();
        let handed = asked
            .iter()
            .any(|request| request["type"] == "shared_moderation");
        assert_eq!(handed, sent, "minor {minor}");
    }
}

/// One record it can't read would cost it the whole message, a page, or the connection.
#[test]
fn an_older_radio_is_sent_no_mute_of_a_linked_networks_member() {
    use radio_link::wire::{NOT_KEPT, SharedModeration};
    let since = radio_link::wire::LINKED_MUTES_SINCE;
    for minor in [since - 1, since] {
        let network = Moderated::new();
        let (founder, cedar) = (&network.garden, &network.cedar);
        let (hide, mute) = (founder.hides(1), founder.mutes_linked(1));
        let asked = answers_at(&network, cedar, minor, Duration::ZERO);
        let node = network.starts(founder, ONCE);
        let hands = |records: Vec<ModerationRecord>| {
            let moderation = SharedModeration {
                room: "porch".into(),
                records,
                undone: vec![],
            };
            let pusher = node.room_pusher();
            pusher.moderation(cedar.key.public(), &moderation)
        };
        let whole = if minor < since { Err(NOT_KEPT) } else { Ok(()) };
        assert_eq!(hands(vec![hide.clone(), mute.clone()]), whole, "{minor}");
        assert_eq!(hands(vec![mute.clone()]), whole, "{minor}");
        assert_eq!(hands(vec![hide.clone()]), Ok(()), "{minor}");
        let pending = node.push_moderation(vec![mute.clone(), hide.clone()]);
        assert_eq!(pending.unwrap().wait(), Ok(usize::from(minor >= since)));
        let asked = asked.lock().unwrap();
        let of = |kind: &str, record: &ModerationRecord| {
            let record = serde_json::to_value(record).unwrap();
            let sent = asked.iter().filter(|request| request["type"] == kind);
            sent.filter(|request| request.to_string().contains(&record.to_string()))
                .count()
        };
        let mutes = |sent| if minor < since { 0 } else { sent };
        assert_eq!(of("shared_moderation", &hide), 2, "{minor}");
        assert_eq!(of("shared_moderation", &mute), mutes(2), "{minor}");
        assert_eq!(of("moderation", &hide), 1, "{minor}");
        assert_eq!(of("moderation", &mute), mutes(1), "{minor}");
    }
}

/// An older founder holds no such mute, and says nothing of what it lacks.
#[test]
fn a_member_reads_the_mutes_an_older_founder_lacks_from_a_moderator() {
    let since = radio_link::wire::LINKED_MUTES_SINCE;
    for minor in [since - 1, since] {
        let network = Moderated::new();
        let (founder, cedar, maple) = (&network.garden, &network.cedar, &network.maple);
        network.cedar_hears_of_maple();
        let mute = cedar.mutes_linked(1);
        let asked = answers_at(&network, founder, minor, Duration::ZERO);
        let nodes = [cedar, maple].map(|computer| network.starts(computer, ONCE));
        if minor < since {
            network.until_holds(maple, &[&mute]);
        } else {
            let answered = || {
                let asked = asked.lock().unwrap();
                asked.iter().any(|it| it["answered"] == "moderation_after")
            };
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            while !answered() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(100));
            }
            assert!(answered());
            std::thread::sleep(Duration::from_secs(2));
            assert_eq!(maple.holds(), [], "the founder's list is enough");
        }
        drop(nodes);
    }
}

/// An older computer drops a page it can't read, and would ask for the same one again and again.
#[test]
fn a_page_has_a_mute_of_a_linked_networks_member_only_for_one_that_reads_it() {
    use radio_link::{
        frame,
        moderation::PAGE_MAX,
        wire::{Answer, LINKED_MUTES_SINCE},
    };
    let network = Moderated::new();
    let (founder, cedar) = (&network.garden, &network.cedar);
    // More than one page of what is left out for an older one, and a hide after it.
    let mutes: Vec<_> = (0..=PAGE_MAX as u64)
        .map(|nth| {
            let by = if nth % 2 == 0 { founder } else { cedar };
            let act = Act::MuteLinked {
                room: founder.room(),
                subject: format!("{nth:064x}"),
                after: 0,
            };
            let record = by.db().moderate(&by.key, act).unwrap();
            if nth % 2 == 1 {
                let kept = founder.db().apply_moderation(&record, &cedar.key.public());
                assert_eq!(kept, Ok(true));
            }
            record
        })
        .collect();
    let hide = founder.hides(1);
    let node = network.starts(founder, ONCE);
    let link = network.dials(cedar);
    network.waits(async {
        let peer = link.peer(founder.key.public(), &[]).await.unwrap();
        let first = peer.moderation_after(0).await.unwrap();
        assert_eq!(first.records, mutes[..PAGE_MAX]);
        let rest = peer.moderation_after(first.through).await.unwrap();
        assert_eq!(rest.records, [mutes[PAGE_MAX].clone(), hide.clone()]);

        let (mut send, mut recv) = peer.connection().open_bi().await.unwrap();
        let ask = serde_json::json!({"type":"moderation_after","after":0});
        frame::write(&mut send, &ask, frame::CONTROL_CAP)
            .await
            .unwrap();
        send.finish().unwrap();
        let answer: Answer = frame::read(&mut recv, frame::RECORD_CAP).await.unwrap();
        let Answer::Moderation { page } = answer else {
            panic!("no page: {answer:?}")
        };
        assert_eq!((page.records, page.more), (vec![hide.clone()], false));
        assert_eq!(page.through, rest.through);
    });
    network.waits(link.close());
    drop(node);

    for minor in [LINKED_MUTES_SINCE - 1, LINKED_MUTES_SINCE] {
        let network = Moderated::new();
        let asked = answers_at(&network, &network.garden, minor, Duration::ZERO);
        let link = network.dials(&network.cedar);
        network.waits(async {
            let peer = link.peer(network.garden.key.public(), &[]).await.unwrap();
            let _ = peer.moderation_after(0).await;
        });
        let asked = asked.lock().unwrap();
        let ask = asked.iter().find(|ask| ask["type"] == "moderation_after");
        let said = ask.unwrap().get("linked_mutes").is_some();
        assert_eq!(said, minor == LINKED_MUTES_SINCE, "{minor}");
        drop(link);
    }
}

/// It has no word for the other network, so it would refuse each push as one it can't read.
#[test]
fn an_older_radio_is_sent_nothing_of_a_shared_room() {
    use radio_link::wire::{BAD_POST, PushedParticipants, PushedShare, RoomPush};
    for (minor, sent) in [(24, false), (25, true)] {
        let network = Moderated::new();
        let (founder, cedar) = (&network.garden, &network.cedar);
        let asked = answers_at(&network, cedar, minor, Duration::ZERO);
        let node = network.starts(founder, ONCE);
        let shared = Some(PushedShare {
            network: "ab".repeat(32),
            theirs: false,
            ended: vec![],
        });
        let push = |room: &str, shared| RoomPush {
            room: room.into(),
            title: "Porch".into(),
            created: 1,
            after: 0,
            from_start: true,
            at: 1,
            participants: Some(PushedParticipants {
                after: 0,
                keys: vec![founder.key.public().to_string()],
            }),
            messages: vec![],
            status: vec![],
            shared,
        };
        let pusher = node.room_pusher();
        let answer = pusher.push(cedar.key.public(), &push("porch", shared));
        assert_eq!(answer == Err(BAD_POST), !sent, "minor {minor}");
        // Nor is it asked to keep the cards that go before one.
        assert_eq!(pusher.cards(cedar.key.public(), &[]), Ok(sent));
        let _ = pusher.push(cedar.key.public(), &push("shed", None));
        let asked = asked.lock().unwrap();
        let rooms: Vec<_> = asked
            .iter()
            .filter(|request| request["type"] == "room_push")
            .map(|request| request["push"]["room"].as_str().unwrap())
            .collect();
        let expected: &[&str] = if sent { &["porch", "shed"] } else { &["shed"] };
        assert_eq!(rooms, expected, "minor {minor}");
    }
}

/// It would refuse any of the three, and with a push the whole room.
#[test]
fn an_older_radio_is_sent_every_message_without_what_it_quotes() {
    use radio_link::wire;
    for (minor, taken) in [(17, false), (19, false), (20, true)] {
        let network = Moderated::new();
        let (founder, cedar) = (&network.garden, &network.cedar);
        let asked = answers_at(&network, cedar, minor, Duration::ZERO);
        let own = founder.key.public().to_string();
        let quote = |given: bool| given.then(|| "{\"v\":1}".to_owned());
        let message = |seq, given| wire::PushedMessage {
            seq,
            kind: "post".into(),
            author_host: "garden".into(),
            author_kind: "person".into(),
            author: "Sam".into(),
            body: "the sentence".into(),
            sent_at: 1,
            delivered_at: None,
            quote: quote(given),
        };
        let push = |given| wire::RoomPush {
            room: "garden".into(),
            title: "Garden".into(),
            created: 1,
            after: 0,
            from_start: true,
            at: 1,
            participants: Some(wire::PushedParticipants {
                after: 0,
                keys: vec![own.clone()],
            }),
            messages: vec![message(1, false), message(2, given)],
            status: vec![wire::PushedStatus {
                key: "work".into(),
                line: "ready".into(),
                set_by_kind: "helper".into(),
                set_by: "wren".into(),
                set_at: 1,
                expires_at: None,
                set_by_key: Some(own.clone()),
            }],
            shared: None,
        };
        let post = |given| wire::RoomPost {
            room: "garden".into(),
            id: "a".repeat(32),
            author_kind: "person".into(),
            author: "Sam".into(),
            body: "the sentence".into(),
            sent: 1,
            at: 1,
            quote: quote(given),
        };
        let lifted = |given| wire::LiftedMessage {
            room: "garden".into(),
            seq: 2,
            author_kind: "person".into(),
            author: "Sam".into(),
            body: "the sentence".into(),
            quote: quote(given),
        };
        let link = network.dials(founder);
        // What it answers is no answer to a push or a post; what it was sent is the matter here.
        network.runtime.block_on(async {
            let peer = link.peer(cedar.key.public(), &[]).await.unwrap();
            for given in [true, false] {
                let _ = peer.send_room_push(&push(given)).await;
                let _ = peer.send_room_post(&post(given)).await;
                let _ = peer.send_lifted(&lifted(given)).await;
            }
        });
        let asked = asked.lock().unwrap();
        for (kind, at) in [
            ("room_push", "/push/messages/1"),
            ("room", "/post"),
            ("lifted", "/message"),
        ] {
            let sent: Vec<_> = (asked.iter())
                .filter(|request| request["type"] == kind)
                .map(|request| request.pointer(at).unwrap())
                .collect();
            assert_eq!(sent.len(), 2, "{kind} at minor {minor}");
            assert_eq!(sent[0]["body"], "the sentence");
            let quoted = sent[0].get("quote").and_then(|quote| quote.as_str());
            assert_eq!(quoted, taken.then_some("{\"v\":1}"), "{kind} at {minor}");
            assert!(sent[1].get("quote").is_none(), "{kind} at {minor}");
        }
        let lines: Vec<_> = (asked.iter())
            .filter(|request| request["type"] == "room_push")
            .map(|request| request["push"]["status"][0].get("set_by_key").is_some())
            .collect();
        assert_eq!(lines, [minor >= 18; 2], "minor {minor}");
        // One question each for what an older link may refuse, and none for a message without.
        let hellos = (asked.iter()).filter(|request| request["type"] == "hello");
        assert_eq!(hellos.count(), 4, "minor {minor}");
    }
}

#[test]
fn an_older_radio_is_sent_no_name_and_asked_for_none() {
    for (minor, sent) in [(16, false), (17, true)] {
        let network = Moderated::new();
        let (founder, cedar) = (&network.garden, &network.cedar);
        let asked = answers_at(&network, founder, minor, Duration::ZERO);
        let node = network.starts(cedar, ONCE);
        let name = cedar.names_itself("Sam");
        let pending = node.push_participants(vec![name]).unwrap();
        assert_eq!(pending.wait(), Ok(usize::from(sent)), "minor {minor}");
        let of = |kind: &str| {
            let asked = asked.lock().unwrap();
            let of_kind = asked.iter().filter(|request| request["type"] == kind);
            of_kind.cloned().collect::<Vec<_>>()
        };
        // The push asked once, and two rounds that ran as the link started once each.
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while of("hello").len() < 3 || (sent && of("participants_after").is_empty()) {
            assert!(std::time::Instant::now() < deadline, "minor {minor}");
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(300));
        for kind in ["participant", "participants_after"] {
            assert_eq!(!of(kind).is_empty(), sent, "{kind} at minor {minor}");
        }
        // The question names neither the computer nor its build.
        for hello in of("hello") {
            assert_eq!(hello["hello"]["name"], "member");
            assert_eq!(hello["hello"]["sha"], "0".repeat(64));
        }
        drop(node);
    }
}

#[test]
fn an_older_radio_is_asked_for_no_card_and_handed_none() {
    for (minor, sent) in [(20, false), (21, true)] {
        let network = Moderated::new();
        let (founder, cedar) = (&network.garden, &network.cedar);
        let asked = answers_at(&network, founder, minor, Duration::ZERO);
        let node = network.starts(cedar, ONCE);
        let key = cedar.key.public().to_string();
        let card = radio_link::member_card::sign_card("a".repeat(64), key.clone(), 1.0, &cedar.key);
        let signed = node.member_cards(vec![key], now()).unwrap().wait();
        assert_eq!(signed, Ok(vec![]), "it answers with none");
        let to = [founder.key.public().to_string()];
        let handed = node.pass_member_cards(vec![card], &to).unwrap().wait();
        assert_eq!(handed, Ok(usize::from(sent)), "minor {minor}");
        let asked = asked.lock().unwrap();
        for kind in ["member_cards_for", "member_cards"] {
            let got = asked.iter().any(|request| request["type"] == kind);
            assert_eq!(got, sent, "{kind} at minor {minor}");
        }
        drop(node);
    }
}

/// A member takes only four connections from one computer at a time, so a round that dials its own
/// waits for the one it shares a turn with, however slow the member is.
#[test]
fn rounds_that_share_a_turn_never_ask_one_member_at_once() {
    let (network, _) = linked_garden();
    let slow = Duration::from_secs(1);
    let asked = answers_at(&network, &network.garden, 17, slow);
    let _node = network.starts(&network.cedar, ONCE);
    let turns = [
        ("network_version", "linked"),
        ("moderation_after", "participants_after"),
    ];
    let at = |field: &str, kind: &str| {
        let asked = asked.lock().unwrap();
        asked.iter().position(|request| request[field] == kind)
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    for (first, second) in turns {
        while at("type", second).is_none() {
            assert!(std::time::Instant::now() < deadline, "no {second}");
            std::thread::sleep(Duration::from_millis(20));
        }
        let answered = at("answered", first).unwrap_or(usize::MAX);
        let asked = asked.lock().unwrap();
        let of = |kind: &str| asked.iter().find(|request| request["type"] == kind);
        let connection = &of(second).unwrap()["connection"];
        // Its connection asks for a hello before anything else.
        let began = asked
            .iter()
            .position(|request| &request["connection"] == connection);
        assert!(
            answered < began.unwrap(),
            "the round of {second} began before {first} was answered"
        );
    }
}
