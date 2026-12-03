#![cfg(feature = "relay")]
mod common;

use common::{SHA, bounded};
use radio_link::{
    SecretKey,
    admit::Limits,
    fleet_db::{FleetDb, State},
    node::Node,
};
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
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
    let store = Store::new();
    assert_eq!(
        Node::start_network(
            SecretKey::generate(),
            &[],
            store.db.clone(),
            "garden".into(),
            SHA.into(),
            Limits::default(),
        )
        .err(),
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
                "garden",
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
        db.admit_accept(&founder, "orchard", now).unwrap();
        let NetworkJoinAnswer::Admitted { view } = db
            .admit_network(
                &founder,
                "garden",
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
        std::slice::from_ref(&relay),
        member_store.db.clone(),
        "orchard".into(),
        SHA.into(),
        Limits::default(),
    )
    .unwrap();
    runtime.block_on(async {
        let link = bounded(Link::bind_network(
            founder.clone(),
            &[relay],
            None,
            founder_store.db.clone(),
            Limits::default(),
            Local {
                name: "garden".into(),
                sha: SHA.into(),
                clients: None,
            },
            Arc::new(NoHandlers),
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
        std::slice::from_ref(&relay),
        store.db.clone(),
        "garden".into(),
        SHA.into(),
        Limits::default(),
    )
    .unwrap();
    assert!(node.running());
    assert!(node.addrs().is_empty());
    assert!(node.link().endpoint().bound_sockets().is_empty());
    let newcomer = SecretKey::generate();
    runtime.block_on(async {
        let link = bounded(Link::bind_network(
            newcomer.clone(),
            &[relay],
            None,
            common::Book::new(),
            Limits::default(),
            Local {
                name: "orchard".into(),
                sha: SHA.into(),
                clients: None,
            },
            Arc::new(NoHandlers),
        ))
        .await
        .unwrap();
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
        assert_eq!(waiting.name.as_deref(), Some("orchard"));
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
            "orchard".into(),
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
        std::slice::from_ref(&relay),
        store.db.clone(),
        "garden".into(),
        SHA.into(),
        Limits::default(),
    )
    .unwrap();
    let newcomer = SecretKey::generate();
    runtime.block_on(async {
        bounded(node.link().endpoint().online()).await;
        for accepted in [false, true] {
            if accepted {
                store
                    .db
                    .lock()
                    .unwrap()
                    .admit_accept(&founder, "orchard", now)
                    .unwrap();
            }
            let key = newcomer.clone();
            let relay = relay.clone();
            let code = code.clone();
            let answer = bounded(tokio::task::spawn_blocking(move || {
                radio_link::node::ask_network(
                    key,
                    &[relay],
                    &code,
                    "orchard".into(),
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
                }
                (true, NetworkAsk::Admitted(view)) => assert_eq!(view.fleet, record),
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
        &["https://relay.example".parse().unwrap()],
        store.db.clone(),
        "garden".into(),
        SHA.into(),
        Limits::default(),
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
                "garden",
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
        db.admit_accept(&founder, "orchard", now).unwrap();
        let NetworkJoinAnswer::Admitted { view } = db
            .admit_network(
                &founder,
                "garden",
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
        std::slice::from_ref(&relay),
        founder_store.db.clone(),
        "garden".into(),
        SHA.into(),
        Limits::default(),
    )
    .unwrap();
    let member_node = Node::start_network(
        member,
        std::slice::from_ref(&relay),
        member_store.db.clone(),
        "orchard".into(),
        SHA.into(),
        Limits::default(),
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
                "cedar".into(),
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
                "cedar".into(),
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
fn a_work_together_record_reaches_the_other_member_over_the_relay() {
    use radio_link::membership::{self, NetworkJoinAnswer};
    use std::time::Duration;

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
                "garden",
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
        db.admit_accept(&founder, "orchard", now).unwrap();
        let NetworkJoinAnswer::Admitted { view } = db
            .admit_network(
                &founder,
                "garden",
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
    let founder_node = Node::start_network(
        founder,
        std::slice::from_ref(&relay),
        founder_store.db.clone(),
        "garden".into(),
        SHA.into(),
        Limits::default(),
    )
    .unwrap();
    let member_node = Node::start_network(
        member,
        std::slice::from_ref(&relay),
        member_store.db.clone(),
        "orchard".into(),
        SHA.into(),
        Limits::default(),
    )
    .unwrap();
    runtime.block_on(async {
        bounded(founder_node.link().endpoint().online()).await;
        bounded(member_node.link().endpoint().online()).await;
        assert!(!founder_store.db.lock().unwrap().works_together().unwrap());
        assert!(!member_store.db.lock().unwrap().works_together().unwrap());
        for node in [&founder_node, &member_node] {
            let pending = node.set_work_together(true, now).unwrap();
            let delivered = bounded(tokio::task::spawn_blocking(move || pending.wait()))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(delivered, 1);
        }
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if founder_store.db.lock().unwrap().works_together().unwrap()
                    && member_store.db.lock().unwrap().works_together().unwrap()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the members did not receive each other's work together records");
    });
    drop(member_node);
    drop(founder_node);
    runtime.block_on(async { bounded(server.shutdown()).await.unwrap() });
}
