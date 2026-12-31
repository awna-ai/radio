mod common;

use common::{SHA, bounded};
use radio_link::{
    SecretKey,
    admit::{Gate, Limits, Standing},
    code::{Hints, JoinCode},
    fleet_db::{FleetDb, State},
    link::{Local, REFUSED},
    node::Node,
};
use std::{
    fs,
    net::UdpSocket,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Computer {
    node: Node,
    key: SecretKey,
    db: Arc<Mutex<FleetDb>>,
    dir: Temp,
    /// How often its node said that a newer record of the network was kept.
    heard: Arc<AtomicU64>,
}

impl Computer {
    fn new(name: &str) -> Self {
        Self::with_handlers(name, Arc::new(radio_link::handler::NoHandlers))
    }

    fn with_handlers(name: &str, handlers: Arc<dyn radio_link::handler::Handlers>) -> Self {
        Self::with_limits(name, handlers, Limits::default())
    }

    fn with_limits(
        name: &str,
        handlers: Arc<dyn radio_link::handler::Handlers>,
        limits: Limits,
    ) -> Self {
        Self::start(name, handlers, limits, false)
    }

    fn start(
        name: &str,
        handlers: Arc<dyn radio_link::handler::Handlers>,
        limits: Limits,
        rooms_only: bool,
    ) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "radio-node-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let db = Arc::new(Mutex::new(FleetDb::open(&dir.join("fleet.db")).unwrap()));
        let key = SecretKey::generate();
        let heard = Arc::new(AtomicU64::new(0));
        let node = Node::start(
            key.clone(),
            &["127.0.0.1:0".parse().unwrap()],
            db.clone(),
            Local {
                rooms: None,
                room_cache: None,
                rooms_only,
                shared: Arc::default(),
                deliveries: None,
                name: name.into(),
                sha: SHA.into(),
                clients: None,
            },
            limits,
            handlers,
            counting(&heard),
            None,
        )
        .unwrap();
        Self {
            node,
            key,
            db,
            dir: Temp(dir),
            heard,
        }
    }

    /// Stops this computer's Radio and starts it again on the same key, address and store.
    fn restart(self, name: &str, handlers: Arc<dyn radio_link::handler::Handlers>) -> Self {
        self.sleep().wake(name, handlers, Limits::default())
    }

    /// Stops this computer's Radio and keeps its key, address and store.
    fn sleep(self) -> Asleep {
        let Self {
            node, key, db, dir, ..
        } = self;
        let addrs = node.addrs();
        drop(node);
        Asleep {
            addrs,
            key,
            db,
            dir,
        }
    }

    fn status(&self) -> serde_json::Value {
        let path = self.dir.0.join("status.json");
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    fn found(&self) {
        self.db
            .lock()
            .unwrap()
            .found(&self.key, "harbor", &self.dir.0.join("link"))
            .unwrap();
    }

    fn code(&self) -> JoinCode {
        self.db
            .lock()
            .unwrap()
            .create_code(
                &self.key,
                None,
                None,
                Hints {
                    direct: self.node.addrs(),
                },
                now(),
            )
            .unwrap()
            .0
    }

    fn state(&self, other: &Self) -> Option<State> {
        self.db
            .lock()
            .unwrap()
            .computers()
            .unwrap()
            .into_iter()
            .find(|row| row.key == other.node.id().to_string())
            .map(|row| row.state)
    }
}

fn counting(heard: &Arc<AtomicU64>) -> Option<Arc<dyn Fn() + Send + Sync>> {
    let heard = heard.clone();
    Some(Arc::new(move || {
        heard.fetch_add(1, Ordering::Relaxed);
    }))
}

struct Asleep {
    addrs: Vec<std::net::SocketAddr>,
    key: SecretKey,
    db: Arc<Mutex<FleetDb>>,
    dir: Temp,
}

impl Asleep {
    fn wake(
        self,
        name: &str,
        handlers: Arc<dyn radio_link::handler::Handlers>,
        limits: Limits,
    ) -> Computer {
        self.start(name, handlers, limits, false)
    }

    fn wake_shared(self, name: &str) -> Computer {
        let handlers = Arc::new(radio_link::handler::NoHandlers);
        self.start(name, handlers, Limits::default(), true)
    }

    fn start(
        self,
        name: &str,
        handlers: Arc<dyn radio_link::handler::Handlers>,
        limits: Limits,
        rooms_only: bool,
    ) -> Computer {
        let Self {
            addrs,
            key,
            db,
            dir,
        } = self;
        let heard = Arc::new(AtomicU64::new(0));
        let node = Node::start(
            key.clone(),
            &addrs,
            db.clone(),
            Local {
                rooms: None,
                room_cache: None,
                rooms_only,
                shared: Arc::default(),
                deliveries: None,
                name: name.into(),
                sha: SHA.into(),
                clients: None,
            },
            limits,
            handlers,
            counting(&heard),
            None,
        )
        .unwrap();
        Computer {
            node,
            key,
            db,
            dir,
            heard,
        }
    }
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

fn wait(mut ready: impl FnMut() -> bool) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(bounded(async {
            while !ready() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }));
}

fn joined() -> (Computer, Computer) {
    joined_with(Limits::default())
}

fn joined_with(limits: Limits) -> (Computer, Computer) {
    let a = Computer::with_limits("garden", Arc::new(radio_link::handler::NoHandlers), limits);
    let b = Computer::new("birch");
    a.found();
    assert_eq!(b.node.join(a.code(), now()), Ok(()));
    wait(|| a.state(&b) == Some(State::Accepted));
    wait(|| {
        a.node.link().topic_neighbors().contains(&b.node.id())
            && b.node.link().topic_neighbors().contains(&a.node.id())
    });
    (a, b)
}

#[test]
fn a_daemon_joins_through_a_code() {
    let (a, b) = joined();
    assert_eq!(a.state(&b), Some(State::Accepted));
    assert_eq!(
        b.db.lock().unwrap().fleet().unwrap(),
        a.db.lock().unwrap().fleet().unwrap()
    );
}

#[test]
fn a_configured_address_with_another_key_is_refused() {
    let a = Computer::new("garden");
    let b = Computer::new("birch");
    let c = Computer::new("cedar");
    a.found();
    let mut code = a.code();
    code.hints.direct = c.node.addrs();
    assert_eq!(
        b.node.join(code, now()),
        Err("the computer could not be reached")
    );
    assert!(b.db.lock().unwrap().fleet().unwrap().is_none());
    assert_eq!(a.db.lock().unwrap().codes(now()).unwrap()[0].uses, 1);
    assert!(c.state(&b).is_none());
}

#[test]
fn a_code_without_hints_fails_fast() {
    let a = Computer::new("garden");
    let b = Computer::new("birch");
    a.found();
    let mut code = a.code();
    code.hints.direct.clear();
    let start = Instant::now();
    assert_eq!(
        b.node.join(code, now()),
        Err("the join code has no address to dial")
    );
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn remove_reaches_its_subject() {
    let (a, b) = joined();
    assert!(a.node.remove(&b.node.id().to_string(), now()).unwrap() >= 1);
    wait(|| b.db.lock().unwrap().fleet().unwrap().is_none());
    assert_eq!(a.state(&b), Some(State::Removed));
}

#[test]
fn leave_reaches_the_others() {
    let (a, b) = joined();
    assert_eq!(b.node.leave(now()), Ok(1));
    wait(|| a.state(&b) == Some(State::Left));
    assert!(b.db.lock().unwrap().fleet().unwrap().is_none());
}

#[test]
fn block_closes_the_keys_connections() {
    let (a, b) = joined();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let peer = runtime
        .block_on(bounded(b.node.link().dial(a.node.id(), &a.node.addrs())))
        .unwrap();
    assert_eq!(
        runtime.block_on(bounded(peer.send_app("lantern", "ready"))),
        Err("that app takes no messages on that computer")
    );
    a.node.block(&b.node.id().to_string()).unwrap();
    runtime.block_on(common::cut_off(peer.connection()));
}

#[test]
fn blocking_a_computer_closes_its_topic_connection() {
    let (a, b) = joined();
    assert!(b.node.link().topic_accepted().contains(&a.node.id()));
    b.node.block(&a.node.id().to_string()).unwrap();
    assert!(!b.node.link().topic_accepted().contains(&a.node.id()));
    wait(|| {
        !a.node.link().topic_neighbors().contains(&b.node.id())
            && !b.node.link().topic_neighbors().contains(&a.node.id())
    });
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _ = runtime.block_on(bounded(a.node.link().sync_topic()));
    std::thread::sleep(Duration::from_secs(3));
    assert!(!b.node.link().topic_neighbors().contains(&a.node.id()));
}

#[test]
fn publish_is_applied_by_the_others() {
    let (a, b) = joined();
    let record =
        b.db.lock()
            .unwrap()
            .resign(
                &b.key,
                "birch",
                &b.node.addrs(),
                "lantern",
                Some("ready"),
                None,
                now(),
            )
            .unwrap();
    let start = Instant::now();
    b.node.publish(record.clone());
    assert!(start.elapsed() < Duration::from_secs(1));
    wait(|| {
        a.db.lock()
            .unwrap()
            .announcement(&b.node.id())
            .unwrap()
            .is_some()
    });
    assert_ne!(
        a.db.lock().unwrap().computer_record(&b.node.id()).unwrap(),
        Some(record.clone())
    );
    a.node.fetch_records();
    wait(|| {
        a.db.lock()
            .unwrap()
            .computer_records()
            .unwrap()
            .contains(&record)
    });
}

#[test]
fn drop_stops_the_link() {
    let a = Computer::new("garden");
    let addr = a.node.addrs()[0];
    drop(a);
    let socket = UdpSocket::bind(addr).unwrap();
    drop(socket);
}

#[test]
fn operations_finish_after_the_endpoint_closes() {
    let a = Computer::new("garden");
    a.found();
    let mut code = a.code();
    code.hints.direct.clear();
    let b = Computer::new("birch");
    let (sender, receiver) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(bounded(b.node.link().close()));
        wait(|| !b.node.running());
        for _ in 0..10 {
            let results = (
                b.node.join(code.clone(), now()),
                b.node.remove("cedar", now()),
                b.node.leave(now()),
            );
            sender.send(results).unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    for _ in 0..10 {
        let (join, remove, leave) = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(join, Err("the link stopped"));
        assert!(remove.is_err());
        assert!(leave.is_err());
    }
    worker.join().unwrap();
}

#[test]
fn a_closed_endpoint_reads_as_stopped() {
    let a = Computer::new("garden");
    a.found();
    let code = a.code();
    let b = Computer::new("birch");
    assert!(b.node.running());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(bounded(b.node.link().close()));
    wait(|| !b.node.running());
    let start = Instant::now();
    assert_eq!(b.node.join(code, now()), Err("the link stopped"));
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn an_introduction_reaches_the_other_computers() {
    let (a, b) = joined();
    let c = Computer::new("cedar");
    assert_eq!(c.node.join(a.code(), now()), Ok(()));
    wait(|| b.state(&c).is_some());
    assert_eq!(b.state(&c), Some(State::Pending));
}

#[test]
fn quick_publishes_share_one_announcer() {
    let (a, b) = joined();
    let resign = |section| {
        b.db.lock()
            .unwrap()
            .resign(
                &b.key,
                "birch",
                &b.node.addrs(),
                "lantern",
                Some(section),
                None,
                now(),
            )
            .unwrap()
    };
    let first = resign("ready");
    b.node.publish(first.clone());
    wait(|| {
        a.db.lock()
            .unwrap()
            .announcement(&b.node.id())
            .unwrap()
            .is_some()
    });
    let held =
        a.db.lock()
            .unwrap()
            .announcement(&b.node.id())
            .unwrap()
            .unwrap();
    assert!(held.matches(&first));
    let latest = resign("finished");
    b.node.publish(latest);
    wait(|| b.node.published() == 2);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        a.db.lock().unwrap().announcement(&b.node.id()).unwrap(),
        Some(held)
    );
    assert_eq!(b.node.published(), 2);
}

/// `outer` waits at `gate`, which must never let it in. Gossip still dials `gate` from `outer` now and
/// then, and `outer` counts that connection until the refusal reaches it, so only one that lasts fails.
fn apart(gate: &Computer, outer: &Computer) {
    assert!(!gate.node.link().connected_to(&outer.node.id()));
    wait(|| !outer.node.link().connected_to(&gate.node.id()));
}

fn gossip_trio() -> (Computer, Computer, Computer) {
    let (a, b) = joined();
    let c = Computer::new("cedar");
    c.node.join(b.code(), now()).unwrap();
    wait(|| a.state(&c).is_some());
    // C stays pending at A, so the gate forbids A–C connections in either direction.
    assert_eq!(a.state(&c), Some(State::Pending));
    for (computer, other) in [(&a, &c), (&c, &a)] {
        // The outer computers bootstrap only through the middle computer.
        let db = rusqlite::Connection::open(computer.dir.0.join("fleet.db")).unwrap();
        db.execute(
            "UPDATE computers SET addrs = '[]', last_addr = NULL WHERE key = ?1",
            [other.node.id().to_string()],
        )
        .unwrap();
    }
    let a = a.restart("garden", Arc::new(radio_link::handler::NoHandlers));
    let c = c.restart("cedar", Arc::new(radio_link::handler::NoHandlers));
    assert!(
        a.db.lock()
            .unwrap()
            .computer(&c.node.id().to_string())
            .unwrap()
            .addrs
            .is_empty()
    );
    assert!(
        c.db.lock()
            .unwrap()
            .computer(&a.node.id().to_string())
            .unwrap()
            .addrs
            .is_empty()
    );
    wait(|| {
        a.node.link().topic_neighbors().contains(&b.node.id())
            && c.node.link().topic_neighbors().contains(&b.node.id())
    });
    apart(&a, &c);
    (a, b, c)
}

fn broadcast(computer: &Computer, message: radio_link::topic::TopicMessage) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(bounded(computer.node.link().broadcast(&message)))
        .unwrap();
}

#[test]
fn a_removal_crosses_the_fleet_topic_without_a_stored_outer_address() {
    let (a, b, c) = gossip_trio();
    let d = Computer::new("aspen");
    d.node.join(a.code(), now()).unwrap();
    wait(|| b.state(&d).is_some() && c.state(&d).is_some());
    a.node.remove(&d.node.id().to_string(), now()).unwrap();
    wait(|| c.state(&d) == Some(State::Removed));
    apart(&a, &c);
}

#[test]
fn an_announcement_crosses_the_topic_and_is_fetched_only_on_demand() {
    let (a, b, c) = gossip_trio();
    // First prove that the middle computer can forward to the last one.
    let d = Computer::new("aspen");
    d.node.join(a.code(), now()).unwrap();
    wait(|| c.state(&d).is_some());
    let record =
        a.db.lock()
            .unwrap()
            .resign(
                &a.key,
                "garden",
                &a.node.addrs(),
                "lantern",
                Some("ready"),
                None,
                now(),
            )
            .unwrap();
    a.node.publish(record.clone());
    wait(|| {
        c.db.lock()
            .unwrap()
            .announcement(&a.node.id())
            .unwrap()
            .is_some()
    });
    let held =
        c.db.lock()
            .unwrap()
            .announcement(&a.node.id())
            .unwrap()
            .unwrap();
    assert!(held.matches(&record));
    assert_ne!(
        c.db.lock().unwrap().computer_record(&a.node.id()).unwrap(),
        Some(record.clone())
    );
    b.node.fetch_records();
    wait(|| b.db.lock().unwrap().computer_record(&a.node.id()).unwrap() == Some(record.clone()));
    c.node.fetch_records();
    wait(|| c.db.lock().unwrap().computer_record(&a.node.id()).unwrap() == Some(record.clone()));
    apart(&a, &c);
}

#[test]
fn a_forged_topic_announcement_does_not_change_the_held_one() {
    let (a, _b, c) = gossip_trio();
    let d = Computer::new("aspen");
    d.node.join(a.code(), now()).unwrap();
    wait(|| c.state(&d).is_some());
    let record =
        a.db.lock()
            .unwrap()
            .resign(
                &a.key,
                "garden",
                &a.node.addrs(),
                "lantern",
                Some("ready"),
                None,
                now(),
            )
            .unwrap();
    let before = c.db.lock().unwrap().announcement(&a.node.id()).unwrap();
    assert!(before.is_none());
    let forged = radio_link::topic::announce(&record, &SecretKey::generate());
    broadcast(&a, radio_link::topic::TopicMessage::Announcement(forged));
    // The removal is a barrier through the same topic; no receive window masks the forgery.
    a.node.remove(&d.node.id().to_string(), now()).unwrap();
    wait(|| c.state(&d) == Some(State::Removed));
    assert_eq!(
        c.db.lock().unwrap().announcement(&a.node.id()).unwrap(),
        before
    );
    a.node.publish(record.clone());
    wait(|| {
        c.db.lock()
            .unwrap()
            .announcement(&a.node.id())
            .unwrap()
            .is_some()
    });
    assert!(
        c.db.lock()
            .unwrap()
            .announcement(&a.node.id())
            .unwrap()
            .unwrap()
            .matches(&record)
    );
}

#[test]
fn an_on_demand_fetch_drops_a_record_that_does_not_match_its_announcement() {
    let (a, b) = joined();
    let actual =
        a.db.lock()
            .unwrap()
            .resign(
                &a.key,
                "garden",
                &a.node.addrs(),
                "lantern",
                Some("stored"),
                None,
                now(),
            )
            .unwrap();
    let mut body = actual.body.clone();
    body.apps.insert("lantern".into(), "announced".into());
    let announced = radio_link::computer_record::sign(body, &a.key);
    let before = b.db.lock().unwrap().computer_record(&a.node.id()).unwrap();
    a.node.publish(announced.clone());
    wait(|| {
        b.db.lock()
            .unwrap()
            .announcement(&a.node.id())
            .unwrap()
            .is_some()
    });
    let (_, finished) = b.node.link().fetch_counts();
    b.node.fetch_records();
    wait(|| b.node.link().fetch_counts().1 > finished);
    assert_eq!(
        b.db.lock().unwrap().computer_record(&a.node.id()).unwrap(),
        before
    );
    assert!(
        b.db.lock()
            .unwrap()
            .announcement(&a.node.id())
            .unwrap()
            .unwrap()
            .matches(&announced)
    );
}

#[test]
fn dialing_a_member_fetches_its_newly_announced_record() {
    let (a, b) = joined();
    let record =
        a.db.lock()
            .unwrap()
            .resign(
                &a.key,
                "garden",
                &a.node.addrs(),
                "lantern",
                Some("ready"),
                None,
                now(),
            )
            .unwrap();
    a.node.publish(record.clone());
    wait(|| {
        b.db.lock()
            .unwrap()
            .announcement(&a.node.id())
            .unwrap()
            .is_some()
    });
    // Use the daemon's runtime through a normal message, which calls Link::peer.
    let _ = b.node.message(&a.node.id().to_string(), "lantern", "ready");
    wait(|| b.db.lock().unwrap().computer_record(&a.node.id()).unwrap() == Some(record.clone()));
}

#[test]
fn an_outsider_cannot_connect_to_the_fleet_topic() {
    let (a, _b) = joined();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(bounded(async {
        let book = common::Book::new();
        book.set(a.node.id(), radio_link::admit::Standing::Accepted);
        let outsider = common::raw_bind(book, Limits::default()).await;
        let connection = outsider
            .connect(a.node.link(), radio_link::endpoint::GOSSIP_ALPN)
            .await;
        common::closed(&connection, REFUSED).await;
        outsider.close().await;
    }));
}

#[test]
fn a_message_reaches_the_recorded_name_and_returns_a_reply() {
    struct Echo;
    impl radio_link::handler::Handlers for Echo {
        fn has_handler(&self, app: &str) -> bool {
            app == "notes"
        }
        fn run(&self, envelope: &radio_link::handler::Envelope<'_>) -> radio_link::handler::Ran {
            radio_link::handler::Ran::Reply {
                reply: format!(
                    "{}:{}",
                    envelope.from_name.unwrap_or("missing"),
                    envelope.body
                ),
                exit: 3,
            }
        }
        fn refused(
            &self,
            _from: &radio_link::EndpointId,
            _name: Option<&str>,
            _app: &str,
            _reason: &str,
        ) {
        }
    }
    let target = Computer::with_handlers("garden", Arc::new(Echo));
    let sender = Computer::new("birch");
    target.found();
    assert_eq!(sender.node.join(target.code(), now()), Ok(()));
    wait(|| target.state(&sender) == Some(State::Accepted));
    assert_eq!(
        sender.node.message("garden", "notes", "opaque"),
        Ok(radio_link::handler::Reply {
            reply: "birch:opaque".into(),
            exit: 3
        })
    );
}

struct Notes;
impl radio_link::handler::Handlers for Notes {
    fn has_handler(&self, app: &str) -> bool {
        app == "notes"
    }
    fn run(&self, envelope: &radio_link::handler::Envelope<'_>) -> radio_link::handler::Ran {
        radio_link::handler::Ran::Reply {
            reply: envelope.body.to_owned(),
            exit: 0,
        }
    }
    fn refused(&self, _: &radio_link::EndpointId, _: Option<&str>, _: &str, _: &str) {}
}

fn listed(status: &serde_json::Value, key: &str) -> Option<serde_json::Value> {
    status["computers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["key"] == key)
        .cloned()
}

#[test]
fn restarted_radios_reconnect_from_the_stored_address_without_a_code() {
    let target = Computer::with_handlers("garden", Arc::new(Notes));
    let sender = Computer::new("birch");
    target.found();
    assert_eq!(sender.node.join(target.code(), now()), Ok(()));
    wait(|| target.state(&sender) == Some(State::Accepted));
    // A Radio dials its fleet as it starts, so each one's list is read while the other is asleep.
    let nobody = serde_json::json!([]);
    let asleep = target.sleep();
    let sender = sender.restart("birch", Arc::new(radio_link::handler::NoHandlers));
    assert_eq!(sender.status()["computers"], nobody);
    let sender = sender.sleep();
    let target = asleep.wake("garden", Arc::new(Notes), Limits::default());
    assert_eq!(target.status()["computers"], nobody);
    let handlers = Arc::new(radio_link::handler::NoHandlers);
    let sender = sender.wake("birch", handlers, Limits::default());
    assert_eq!(
        sender.node.message("garden", "notes", "again"),
        Ok(radio_link::handler::Reply {
            reply: "again".into(),
            exit: 0
        })
    );
    let key = target.node.id().to_string();
    assert_eq!(
        sender.db.lock().unwrap().last_addr(&key).unwrap(),
        Some(target.node.addrs()[0])
    );
}

#[test]
fn last_seen_records_both_ends_and_the_connection_close() {
    let (a, b) = joined();
    let a_key = a.node.id();
    let b_key = b.node.id();
    let observed = |db: &Arc<Mutex<FleetDb>>, key: radio_link::EndpointId| {
        db.lock()
            .unwrap()
            .computers()
            .unwrap()
            .into_iter()
            .find(|row| row.key == key.to_string())
            .unwrap()
            .last_seen
    };
    wait(|| observed(&a.db, b_key).is_some() && observed(&b.db, a_key).is_some());
    let before_a = observed(&a.db, b_key).unwrap();
    let before_b = observed(&b.db, a_key).unwrap();
    let current = now() as u64;
    for at in [before_a, before_b] {
        assert!((current.saturating_sub(5)..=current).contains(&at));
    }
    std::thread::sleep(Duration::from_secs(1));
    let closed_at = now() as u64;
    let Computer {
        node,
        db,
        dir: _dir,
        ..
    } = a;
    drop(node);
    wait(|| {
        !b.node.link().connected_to(&a_key)
            && observed(&b.db, a_key).is_some_and(|at| at >= closed_at)
    });
    // The side that stops is not asserted past its start: its close may not be stored before it stops.
    assert!(observed(&db, b_key).unwrap() >= before_a);
    assert!(observed(&b.db, a_key).unwrap() >= before_b);
}

#[test]
fn status_lists_a_connected_computer_until_its_connection_closes() {
    let (a, b) = joined();
    let a = a.restart("garden", Arc::new(Notes));
    let b_key = b.node.id().to_string();
    let a_key = a.node.id().to_string();
    assert_eq!(
        b.node
            .message("garden", "notes", "ready")
            .map(|reply| reply.reply),
        Ok("ready".into())
    );
    wait(|| listed(&b.status(), &a_key).is_some());
    let entry = listed(&b.status(), &a_key).unwrap();
    assert_eq!(entry["name"], "garden");
    assert_eq!(entry["path"], "direct");
    assert_eq!(entry["addr"], a.node.addrs()[0].to_string());
    assert!(entry["rtt_ms"].is_u64());
    assert!(entry["last_seen"].as_u64().unwrap() >= now() as u64 - 60);
    assert_eq!(b.status()["relay"], "none");
    wait(|| listed(&a.status(), &b_key).is_some());
    assert_eq!(listed(&a.status(), &b_key).unwrap()["name"], "birch");
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(b.dir.0.join("status.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    a.node.block(&b_key).unwrap();
    wait(|| listed(&a.status(), &b_key).is_none());
    wait(|| listed(&b.status(), &a_key).is_none());
}

/// Adds an accepted computer to a store, as a join answer or an accept would.
fn seat(to: &Computer, other: &Computer, name: &str, addrs: &[std::net::SocketAddr]) {
    rusqlite::Connection::open(to.dir.0.join("fleet.db"))
        .unwrap()
        .execute(
            "INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added)
             VALUES (?1, ?2, 'accepted', NULL, 0, ?3, 10.0)",
            rusqlite::params![
                other.node.id().to_string(),
                name,
                serde_json::to_string(addrs).unwrap()
            ],
        )
        .unwrap();
}

#[test]
fn a_computer_with_a_neighbor_still_finds_the_ones_outside_its_group() {
    let (a, b) = joined_with(Limits {
        topic_refill: Duration::from_millis(1500),
        ..Limits::default()
    });
    let c = Computer::new("cedar");
    let fleet = a.db.lock().unwrap().fleet().unwrap().unwrap();
    rusqlite::Connection::open(c.dir.0.join("fleet.db"))
        .unwrap()
        .execute(
            "INSERT INTO fleet VALUES (1, ?1)",
            [serde_json::to_string(&fleet).unwrap()],
        )
        .unwrap();
    // `c` has no address for `a`, and `a` has a neighbor already, so only a refill joins them.
    seat(&c, &a, "garden", &[]);
    seat(&a, &c, "cedar", &c.node.addrs());
    let deadline = Instant::now() + Duration::from_secs(30);
    while !a.node.link().topic_neighbors().contains(&c.node.id())
        || !c.node.link().topic_neighbors().contains(&a.node.id())
    {
        assert!(Instant::now() < deadline, "the two groups never met");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(a.node.link().topic_neighbors().contains(&b.node.id()));
}

#[test]
fn the_topic_is_joined_again_after_its_connections_close() {
    let (a, b) = joined();
    a.node.link().close_connections();
    b.node.link().close_connections();
    wait(|| {
        a.node.link().topic_neighbors().is_empty() && b.node.link().topic_neighbors().is_empty()
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !a.node.link().topic_neighbors().contains(&b.node.id())
        || !b.node.link().topic_neighbors().contains(&a.node.id())
    {
        assert!(
            Instant::now() < deadline,
            "the topic neighbours did not return"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let record =
        a.db.lock()
            .unwrap()
            .resign(
                &a.key,
                "garden",
                &a.node.addrs(),
                "lantern",
                Some("ready"),
                None,
                now(),
            )
            .unwrap();
    a.node.publish(record.clone());
    wait(|| {
        b.db.lock()
            .unwrap()
            .announcement(&a.node.id())
            .unwrap()
            .is_some_and(|held| held.matches(&record))
    });
}

/// The topic dials this computer has started, once no new one starts for a moment.
fn settled_dials(computer: &Computer) -> u64 {
    let mut dials = computer.node.link().topic_dials();
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let now = computer.node.link().topic_dials();
        if now == dials {
            return dials;
        }
        dials = now;
    }
}

#[test]
fn an_accepted_computer_is_dialed_though_an_earlier_dial_to_it_failed() {
    let (a, b) = joined();
    // birch's own dial to garden can still be starting, and it must not count as the one to cedar.
    let dials = settled_dials(&b);
    let c = Computer::new("cedar");
    c.node.join(a.code(), now()).unwrap();
    wait(|| b.state(&c) == Some(State::Pending));
    // The topic names cedar to birch, whose own gate refuses the dial while cedar waits there.
    wait(|| b.node.link().topic_dials() > dials);
    // cedar would dial birch too, and gossip tells her birch's address whatever her store holds.
    // So a bare endpoint that never dials takes her key and address: birch must open this one.
    let c = c.sleep();
    let book = common::Book::new();
    book.set(b.node.id(), Standing::Accepted);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let listener = runtime
        .block_on(bounded(radio_link::endpoint::bind(
            c.key.clone(),
            &c.addrs,
            Arc::new(Gate::new(book, Limits::default())),
        )))
        .unwrap();
    b.node.accept("cedar").unwrap();
    runtime.block_on(async {
        let dialed = async {
            loop {
                let incoming = listener.accept().await.unwrap();
                // garden still knows cedar and may dial her; the listener's gate refuses it.
                if let Ok(accepting) = incoming.accept()
                    && let Ok(connection) = accepting.await
                {
                    break connection;
                }
            }
        };
        let connection = tokio::time::timeout(Duration::from_secs(20), dialed)
            .await
            .expect("the accepted computer was never dialed");
        assert_eq!(connection.remote_id(), b.node.id());
        assert_eq!(connection.alpn(), radio_link::endpoint::GOSSIP_ALPN);
        listener.close().await;
    });
}

#[test]
fn a_topic_dial_that_failed_is_tried_again() {
    let (a, b) = joined();
    // birch keeps no address for garden, so only garden's own dial can join them again.
    rusqlite::Connection::open(b.dir.0.join("fleet.db"))
        .unwrap()
        .execute(
            "UPDATE computers SET addrs = '[]', last_addr = NULL WHERE key = ?1",
            [a.node.id().to_string()],
        )
        .unwrap();
    let dials = a.node.link().topic_dials();
    let b = b.sleep();
    // Another key at birch's address fails garden's dial at once.
    let mut stranger = Computer::new("cedar").sleep();
    stranger.addrs = b.addrs.clone();
    let stranger = stranger.wake(
        "cedar",
        Arc::new(radio_link::handler::NoHandlers),
        Limits::default(),
    );
    within(
        Duration::from_secs(20),
        "the topic dialed only once",
        || a.node.link().topic_dials() >= dials + 2,
    );
    drop(stranger);
    let b = b.wake(
        "birch",
        Arc::new(radio_link::handler::NoHandlers),
        Limits::default(),
    );
    within(
        Duration::from_secs(60),
        "the topic was never joined again",
        || {
            a.node.link().topic_neighbors().contains(&b.node.id())
                && b.node.link().topic_neighbors().contains(&a.node.id())
        },
    );
}

#[test]
fn fetching_records_never_waits_for_an_offline_computer() {
    let (a, b) = joined();
    let id = b.node.id();
    let before =
        b.db.lock()
            .unwrap()
            .resign(
                &b.key,
                "birch",
                &b.node.addrs(),
                "lantern",
                Some("stored"),
                None,
                now(),
            )
            .unwrap();
    a.db.lock()
        .unwrap()
        .apply_computer(&a.node.id(), &before)
        .unwrap();
    let record =
        b.db.lock()
            .unwrap()
            .resign(
                &b.key,
                "birch",
                &b.node.addrs(),
                "lantern",
                Some("ready"),
                None,
                now(),
            )
            .unwrap();
    a.db.lock()
        .unwrap()
        .apply_announcement(&a.node.id(), &radio_link::topic::announce(&record, &b.key))
        .unwrap();
    drop(b);
    let start = Instant::now();
    a.node.fetch_records();
    let held = a.db.lock().unwrap().computer_record(&id).unwrap();
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "fetching records waited for the network"
    );
    assert_eq!(held, Some(before));
}

#[test]
fn leaving_without_a_topic_neighbour_does_not_drain() {
    let a = Computer::new("garden");
    a.found();
    assert!(a.node.link().topic_neighbors().is_empty());
    let start = Instant::now();
    assert_eq!(a.node.leave(now()), Ok(0));
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn repeated_peer_calls_share_a_fetch_and_its_failure_back_off() {
    let (a, b) = joined();
    let stored =
        a.db.lock()
            .unwrap()
            .resign(
                &a.key,
                "garden",
                &a.node.addrs(),
                "lantern",
                Some("stored"),
                None,
                now(),
            )
            .unwrap();
    let mut body = stored.body.clone();
    body.apps.insert("lantern".into(), "announced".into());
    let announced = radio_link::computer_record::sign(body, &a.key);
    b.db.lock()
        .unwrap()
        .apply_announcement(
            &b.node.id(),
            &radio_link::topic::announce(&announced, &a.key),
        )
        .unwrap();
    assert!(
        b.db.lock()
            .unwrap()
            .fetch_wanted(&a.node.id())
            .unwrap()
            .is_some()
    );
    let (started, finished) = b.node.link().fetch_counts();
    for _ in 0..2 {
        let _ = b.node.message(&a.node.id().to_string(), "lantern", "ready");
    }
    assert_eq!(b.node.link().fetch_counts().0, started + 1);
    wait(|| b.node.link().fetch_counts().1 == finished + 1);
    assert_ne!(
        b.db.lock().unwrap().computer_record(&a.node.id()).unwrap(),
        Some(announced)
    );
    let _ = b.node.message(&a.node.id().to_string(), "lantern", "ready");
    assert_eq!(b.node.link().fetch_counts().0, started + 1);
}

#[test]
fn personal_node_refuses_an_accepted_computer_without_addresses() {
    let (computer, remote) = joined();
    let db = rusqlite::Connection::open(computer.dir.0.join("fleet.db")).unwrap();
    db.execute(
        "UPDATE computers SET addrs = '[]', last_addr = NULL WHERE key = ?1",
        [remote.node.id().to_string()],
    )
    .unwrap();
    let target = computer.db.lock().unwrap().computer("birch").unwrap();
    assert_eq!(target.state, State::Accepted);
    assert!(target.addrs.is_empty());
    let source = computer.dir.0.join("letter");
    fs::write(&source, b"hello").unwrap();
    assert_eq!(
        computer.node.start_message("birch", "notes", "hi").err(),
        Some(radio_link::endpoint::NO_ADDRESS)
    );
    assert_eq!(
        computer
            .node
            .start_send("birch", "notes", "letter", &source)
            .err(),
        Some(radio_link::endpoint::NO_ADDRESS)
    );
}

/// Limits that compare what two computers hold every second or so.
fn catching_up() -> Limits {
    Limits {
        topic_catch_up: Duration::from_secs(1),
        ..Limits::default()
    }
}

/// Accepted, trusted computers with no address, in every store given.
fn inviters(stores: &[&Arc<Mutex<FleetDb>>], dirs: &[&Temp], count: usize) -> Vec<SecretKey> {
    let keys: Vec<_> = (0..count).map(|_| SecretKey::generate()).collect();
    assert_eq!(stores.len(), dirs.len());
    for (store, dir) in stores.iter().zip(dirs) {
        let _held = store.lock().unwrap();
        let mut db = rusqlite::Connection::open(dir.0.join("fleet.db")).unwrap();
        let tx = db.transaction().unwrap();
        for (i, key) in keys.iter().enumerate() {
            tx.execute(
                "INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added)
                 VALUES (?1, ?2, 'accepted', NULL, 1, '[]', 10.0)",
                rusqlite::params![key.public().to_string(), format!("inviter-{i}")],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    keys
}

fn introduction(
    fleet: &str,
    inviter: &SecretKey,
    counter: u64,
    newcomer: &SecretKey,
    name: &str,
) -> radio_link::membership::SignedRecord {
    use radio_link::membership::{self, RecordBody};
    let addrs: [std::net::SocketAddr; 1] = ["127.0.0.1:9".parse().unwrap()];
    membership::sign(
        RecordBody::Introduction {
            fleet: fleet.into(),
            inviter: inviter.public().to_string(),
            counter,
            newcomer: newcomer.public().to_string(),
            name: name.into(),
            addrs: addrs.to_vec(),
            consent: membership::consent(
                newcomer,
                fleet,
                &inviter.public().to_string(),
                name,
                &addrs,
            ),
        },
        inviter,
    )
}

fn digest(computer: &Computer) -> radio_link::catch_up::Digest {
    computer
        .db
        .lock()
        .unwrap()
        .catch_up_digest(&computer.node.id())
        .unwrap()
}

/// Polls until `ready`, for longer than one bounded step takes.
fn within(limit: Duration, what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + limit;
    while !ready() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_computer_that_slept_through_a_thousand_changes_catches_up_within_two_rounds() {
    use radio_link::{
        computer_record::{self, ComputerBody},
        fleet_db::Applied,
        membership::{self, RecordBody},
    };
    let (a, b) = joined_with(catching_up());
    let b = b.sleep();
    let inviters = inviters(&[&a.db, &b.db], &[&a.dir, &b.dir], 200);
    let fleet = a.db.lock().unwrap().fleet().unwrap().unwrap().body.id;
    let own = a.node.id();
    let (mut stay, mut gone, mut changes) = (Vec::new(), Vec::new(), 0);
    for (i, inviter) in inviters.iter().enumerate() {
        let newcomers = [(); 3].map(|()| SecretKey::generate());
        let mut db = a.db.lock().unwrap();
        for (counter, newcomer) in (1..).zip(&newcomers) {
            let name = format!("cedar-{i}-{counter}");
            let record = introduction(&fleet, inviter, counter, newcomer, &name);
            assert_eq!(
                db.apply(&own, "garden", &record, now()),
                Ok(Applied::Added { pending: false })
            );
        }
        let leave = membership::sign(
            RecordBody::Removal {
                fleet: fleet.clone(),
                signer: newcomers[0].public().to_string(),
                counter: 1,
                subject: newcomers[0].public().to_string(),
            },
            &newcomers[0],
        );
        assert_eq!(
            db.apply(&own, "garden", &leave, now()),
            Ok(Applied::Removed(newcomers[0].public()))
        );
        let record = computer_record::sign(
            ComputerBody {
                fleet: fleet.clone(),
                key: newcomers[1].public().to_string(),
                version: 7,
                name: format!("cedar-{i}-2"),
                roles: vec![],
                addrs: vec![],
                apps: Default::default(),
            },
            &newcomers[1],
        );
        db.apply_computer(&own, &record).unwrap();
        changes += 5;
        gone.push(newcomers[0].public());
        stay.push(newcomers[1].public());
        stay.push(newcomers[2].public());
    }
    assert_eq!(changes, 1000);

    let b = b.wake(
        "birch",
        Arc::new(radio_link::handler::NoHandlers),
        catching_up(),
    );
    // The records are committed one by one, so a busy disk decides how long a round takes.
    within(Duration::from_secs(240), "never caught up", || {
        b.node.link().catch_up_rounds() >= 2
    });
    assert_eq!(digest(&a), digest(&b));
    let db = b.db.lock().unwrap();
    for key in &stay {
        assert_eq!(
            db.computer(&key.to_string()).unwrap().state,
            State::Accepted
        );
    }
    for key in &gone {
        assert_eq!(
            db.computer(&key.to_string()).unwrap_err(),
            "the computer was removed"
        );
    }
    for key in stay.iter().step_by(2) {
        assert_eq!(db.computer_record(key).unwrap().unwrap().body.version, 7);
    }
}

#[test]
fn a_removal_signed_by_a_computer_let_in_meanwhile_is_learned_in_the_same_round() {
    use radio_link::membership::{self, RecordBody};
    let (a, b) = joined_with(catching_up());
    let b = b.sleep();
    let inviter = &inviters(&[&a.db, &b.db], &[&a.dir, &b.dir], 1)[0];
    let fleet = a.db.lock().unwrap().fleet().unwrap().unwrap().body.id;
    let [member, gone] = [(); 2].map(|()| SecretKey::generate());
    let removal = membership::sign(
        RecordBody::Removal {
            fleet: fleet.clone(),
            signer: member.public().to_string(),
            counter: 2,
            subject: gone.public().to_string(),
        },
        &member,
    );
    for record in [
        introduction(&fleet, inviter, 1, &member, "cedar"),
        introduction(&fleet, &member, 1, &gone, "aspen"),
        removal,
    ] {
        a.db.lock()
            .unwrap()
            .apply(&a.node.id(), "garden", &record, now())
            .unwrap();
    }
    let b = b.wake(
        "birch",
        Arc::new(radio_link::handler::NoHandlers),
        catching_up(),
    );
    within(Duration::from_secs(30), "never caught up", || {
        b.node.link().catch_up_rounds() >= 1
    });
    let db = b.db.lock().unwrap();
    assert!(db.computer(&member.public().to_string()).is_ok());
    assert_eq!(
        db.computer(&gone.public().to_string()).unwrap_err(),
        "the computer was removed"
    );
}

#[test]
fn a_forged_record_in_a_catch_up_reply_is_dropped_and_the_rest_apply() {
    let (a, b) = joined_with(catching_up());
    let b = b.sleep();
    let inviter = &inviters(&[&a.db, &b.db], &[&a.dir, &b.dir], 1)[0];
    let fleet = a.db.lock().unwrap().fleet().unwrap().unwrap().body.id;
    let [forged, good] = [(); 2].map(|()| SecretKey::generate());
    for (counter, newcomer, name) in [(1, &forged, "cedar"), (2, &good, "aspen")] {
        let record = introduction(&fleet, inviter, counter, newcomer, name);
        a.db.lock()
            .unwrap()
            .apply(&a.node.id(), "garden", &record, now())
            .unwrap();
    }
    // What this computer serves is the stored text, so the peer now offers a signature the
    // inviter never made.
    let changed = rusqlite::Connection::open(a.dir.0.join("fleet.db"))
        .unwrap()
        .execute(
            "UPDATE membership_records SET record = json_set(record, '$.signature', ?2) WHERE subject = ?1",
            [forged.public().to_string(), "0".repeat(128)],
        )
        .unwrap();
    assert_eq!(changed, 1);
    let b = b.wake(
        "birch",
        Arc::new(radio_link::handler::NoHandlers),
        catching_up(),
    );
    within(Duration::from_secs(30), "never caught up", || {
        b.node.link().catch_up_rounds() >= 2
    });
    let db = b.db.lock().unwrap();
    assert_eq!(
        db.computer(&good.public().to_string()).unwrap().state,
        State::Accepted
    );
    assert!(db.computer(&forged.public().to_string()).is_err());
}

#[test]
fn a_removal_learned_by_catch_up_closes_the_removed_computers_connections() {
    let (a, b) = joined_with(catching_up());
    let c = Computer::new("cedar");
    c.node.join(a.code(), now()).unwrap();
    wait(|| b.state(&c) == Some(State::Pending));
    b.node.accept("cedar").unwrap();
    let b = {
        let b = b.sleep();
        b.wake(
            "birch",
            Arc::new(radio_link::handler::NoHandlers),
            catching_up(),
        )
    };
    within(Duration::from_secs(20), "never reconnected", || {
        b.node.link().connected_to(&c.node.id())
    });
    // Only this store hears of it: neither the removed computer nor the other one is told.
    a.db.lock().unwrap().remove(&a.key, "cedar", now()).unwrap();
    within(
        Duration::from_secs(30),
        "the removal was never learned",
        || b.state(&c) == Some(State::Removed),
    );
    within(Duration::from_secs(5), "the connection stayed open", || {
        !b.node.link().connected_to(&c.node.id())
    });
}

#[test]
fn a_computer_answers_one_digest_a_window_and_only_that_rounds_requests() {
    use radio_link::catch_up::{Digest, Wanted};
    let (a, b) = joined();
    let own = b.node.id().to_string();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let peer = bounded(b.node.link().dial(a.node.id(), &a.node.addrs()))
                .await
                .unwrap();
            let bucket = [u8::from_str_radix(&own[..1], 16).unwrap()];
            assert_eq!(
                bounded(peer.catch_up_entries(&bucket, None)).await,
                Err("busy")
            );
            let differing = bounded(peer.ask_catch_up(&Digest::of(&[]))).await.unwrap();
            assert_eq!(differing.len(), 1);
            assert_eq!(differing[0].bucket, bucket[0]);
            let entries = bounded(peer.catch_up_entries(&bucket, None)).await.unwrap();
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].key, own);
            let wanted = Wanted {
                key: own.clone(),
                introduction: true,
                removal: false,
                record: false,
            };
            let reply = bounded(peer.catch_up_records(&[wanted])).await.unwrap();
            assert_eq!(reply.membership.len(), 1);
            assert_eq!(reply.membership[0].verify(), Ok(()));
            assert_eq!(
                bounded(peer.ask_catch_up(&Digest::of(&[]))).await,
                Err("busy")
            );
            // Being removed ends it at once, whatever is left of the turn.
            a.db.lock().unwrap().remove(&a.key, "birch", now()).unwrap();
            assert!(bounded(peer.catch_up_entries(&bucket, None)).await.is_err());
            common::closed(peer.connection(), REFUSED).await;
        });
}

/// Signs the personal record's next version with `links`, as its founder, and stores it in `db`.
fn next_record(
    db: &Mutex<FleetDb>,
    founder: &SecretKey,
    links: &[String],
) -> radio_link::fleet::FleetRecord {
    use radio_link::fleet::{Signer, sign};
    let mut db = db.lock().unwrap();
    let mut body = db.fleet().unwrap().unwrap().body;
    body.version += 1;
    body.links = links.to_vec();
    let record = sign(body, Signer::Founder, founder);
    db.store_record(&record).unwrap();
    record
}

fn holds(computer: &Computer, record: &radio_link::fleet::FleetRecord) -> bool {
    computer.db.lock().unwrap().fleet().unwrap().as_ref() == Some(record)
}

#[test]
fn a_changed_personal_record_is_handed_to_the_computers_that_are_on() {
    let (a, b) = joined();
    let record = next_record(&a.db, &a.key, &["e".repeat(64)]);
    let told = a
        .node
        .linking()
        .push_network_record(record.clone())
        .unwrap()
        .wait();
    assert_eq!(told, Ok(1));
    assert!(holds(&b, &record));
}

#[test]
fn a_changed_personal_record_reaches_every_computer_while_its_founder_is_off() {
    let start = |name| {
        let handlers = Arc::new(radio_link::handler::NoHandlers);
        Computer::with_limits(name, handlers, catching_up())
    };
    let (a, b, c) = (start("garden"), start("birch"), start("cedar"));
    a.found();
    assert_eq!(b.node.join(a.code(), now()), Ok(()));
    let founder = a.sleep();
    let first = b.db.lock().unwrap().fleet().unwrap().unwrap();
    // As if it had come from the founder just before that one went off.
    let linked = next_record(&b.db, &founder.key, &["e".repeat(64)]);
    // A newcomer is given the record from before the link, then hears the newest from its neighbour.
    let code = b.code();
    assert_eq!(c.node.join(code, now()), Ok(()));
    let wait = Duration::from_secs(60);
    within(wait, "the link never came", || holds(&c, &linked));
    // And the next one soon after.
    let unlinked = next_record(&b.db, &founder.key, &[]);
    within(wait, "the end of the link never came", || {
        holds(&c, &unlinked)
    });
    assert_eq!(unlinked.body.version, first.body.version + 2);
    // The first is among those it kept, so that is the one it joined with.
    let kept = rusqlite::Connection::open(c.dir.0.join("fleet.db")).unwrap();
    let count = "SELECT count(*) FROM fleet_records";
    let kept: i64 = kept.query_row(count, [], |row| row.get(0)).unwrap();
    assert_eq!(kept, 3);
}

/// Names `founder` with the recovery key `a` was founded with, starting from the record in `db`, and
/// stores that in `db`. Its version is 1, lower than any `a` holds by then.
fn recovery(
    a: &Computer,
    db: &Mutex<FleetDb>,
    founder: &SecretKey,
) -> radio_link::fleet::FleetRecord {
    use radio_link::fleet::{Signer, sign};
    let text = fs::read_to_string(a.dir.0.join("link/recovery.key")).unwrap();
    let bytes = data_encoding::HEXLOWER.decode(text.trim().as_bytes());
    let key = SecretKey::from_bytes(&bytes.unwrap().try_into().unwrap());
    let mut db = db.lock().unwrap();
    let mut body = db.fleet().unwrap().unwrap().body;
    body.epoch += 1;
    body.version = 1;
    body.founder = founder.public().to_string();
    let record = sign(body, Signer::Recovery, &key);
    db.store_record(&record).unwrap();
    record
}

#[test]
fn a_recovery_reaches_a_computer_that_missed_it_and_heard_of_a_change_no_other_did() {
    let (a, b) = joined_with(catching_up());
    let b = b.sleep();
    // With the old founder's key a thief signs far ahead, for `a` alone.
    for _ in 0..3 {
        next_record(&a.db, &a.key, &["d".repeat(64)]);
    }
    let recovered = recovery(&a, &b.db, &b.key);
    let newest = next_record(&b.db, &b.key, &["e".repeat(64)]);
    assert!(newest.body.version < record(&a).body.version);
    let heard = a.heard.load(Ordering::Relaxed);
    let handlers = Arc::new(radio_link::handler::NoHandlers);
    let b = b.wake("birch", handlers, catching_up());
    within(
        Duration::from_secs(60),
        "the new founder never came",
        || holds(&a, &newest),
    );
    assert!(holds(&b, &newest));
    within(Duration::from_secs(5), "the daemon never heard", || {
        a.heard.load(Ordering::Relaxed) > heard
    });
    // It keeps the recovery as well, for a computer that lacks it.
    let kept = rusqlite::Connection::open(a.dir.0.join("fleet.db")).unwrap();
    let first = "SELECT record FROM fleet_records WHERE epoch = 1 ORDER BY seq";
    let text: String = kept.query_row(first, [], |row| row.get(0)).unwrap();
    assert_eq!(text, serde_json::to_string(&recovered).unwrap());
}

/// Neither computer's own round comes within the test, so what arrives was handed over.
#[test]
fn a_new_founders_record_is_handed_over_with_the_recovery_it_follows() {
    let (a, b) = joined();
    recovery(&a, &b.db, &b.key);
    let newest = next_record(&b.db, &b.key, &[]);
    let told = b
        .node
        .linking()
        .push_network_record(newest.clone())
        .unwrap()
        .wait();
    assert_eq!(told, Ok(1));
    assert!(holds(&a, &newest));
}

#[test]
fn a_room_home_hands_a_new_founders_record_over_with_the_recovery_it_follows() {
    let (a, b) = joined();
    recovery(&a, &b.db, &b.key);
    let newest = next_record(&b.db, &b.key, &[]);
    let told = b.node.room_pusher().record(a.node.id(), &newest);
    assert_eq!(told, Ok(()));
    assert!(holds(&a, &newest));
}

/// A busy one here. One with an older Radio resets the ask, which fails it the same way.
#[test]
fn a_neighbour_that_gives_no_newer_record_still_hands_over_the_rest() {
    let (a, b) = joined();
    let b = b.sleep();
    let inviter = &inviters(&[&a.db, &b.db], &[&a.dir, &b.dir], 1)[0];
    let fleet = a.db.lock().unwrap().fleet().unwrap().unwrap().body.id;
    let member = SecretKey::generate();
    let record = introduction(&fleet, inviter, 1, &member, "cedar");
    let mut held = a.db.lock().unwrap();
    held.apply(&a.node.id(), "garden", &record, now()).unwrap();
    drop(held);
    let handlers = Arc::new(radio_link::handler::NoHandlers);
    // This spends the one ask that `a` answers in half a minute, while `b`'s own rounds are still
    // most of a minute away.
    let b = b.wake("birch", handlers.clone(), Limits::default());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let asked = runtime.block_on(async {
        let addrs = a.node.addrs();
        let peer = bounded(b.node.link().dial(a.node.id(), &addrs)).await?;
        bounded(peer.ask_network_version(&fleet, 0, 0)).await
    });
    assert!(matches!(asked, Ok(Some(_))), "{asked:?}");
    // What it ran for the dial still holds the port `b` wakes on.
    drop(runtime);
    let b = b.sleep().wake("birch", handlers, catching_up());
    within(Duration::from_secs(20), "never caught up", || {
        let db = b.db.lock().unwrap();
        db.computer(&member.public().to_string()).is_ok()
    });
}

/// Another network, `library`, and the key that founded it, in a store of its own.
fn library(home: &Computer) -> (FleetDb, SecretKey) {
    let dir = home.dir.0.join("library");
    fs::create_dir(&dir).unwrap();
    let mut db = FleetDb::open(&dir.join("fleet.db")).unwrap();
    let founder = SecretKey::generate();
    db.found_network(
        &founder,
        &"b".repeat(64),
        "library",
        &dir.join("network-recovery.key"),
    )
    .unwrap();
    (db, founder)
}

fn record(computer: &Computer) -> radio_link::fleet::FleetRecord {
    computer.db.lock().unwrap().fleet().unwrap().unwrap()
}

fn agreed(computer: &Computer) -> bool {
    let links = computer.db.lock().unwrap().linked_networks().unwrap();
    links.iter().any(|link| link.agreed)
}

#[test]
fn the_personal_link_carries_an_ask_to_the_founder_and_the_linked_record_to_the_rest() {
    let (alpha, beta) = joined();
    let (mut library, founder) = library(&beta);
    let asked = library.ask_to_link(&founder, &beta.node.id(), &record(&alpha));
    let ask = asked.unwrap();
    let waiting = || alpha.db.lock().unwrap().link_asks().unwrap();
    assert_eq!(
        beta.node.linking().ask_to_link(&ask).unwrap().wait(),
        Ok(())
    );
    assert_eq!(waiting(), std::slice::from_ref(&ask));
    let back = beta
        .node
        .linking()
        .take_back_link_ask(&"b".repeat(64))
        .unwrap();
    assert_eq!(back.wait(), Ok(()));
    assert_eq!(waiting(), []);

    beta.node
        .linking()
        .ask_to_link(&ask)
        .unwrap()
        .wait()
        .unwrap();
    let from = beta.node.id().to_string();
    let entry = ask.body.record.body.link_entry();
    let signed = alpha
        .db
        .lock()
        .unwrap()
        .agree_to_link(&alpha.key, &from, &entry)
        .unwrap();
    let pushed = alpha
        .node
        .linking()
        .push_network_record(signed.clone())
        .unwrap();
    assert_eq!(pushed.wait(), Ok(1));
    assert_eq!(record(&beta), signed);
    assert_eq!(beta.heard.load(Ordering::Relaxed), 1);
    assert!(
        library
            .settle_link_ask(&founder, &signed)
            .unwrap()
            .is_some()
    );
    let shown = beta
        .node
        .linking()
        .bring_linked(&Mutex::new(library))
        .unwrap();
    assert_eq!(shown.unwrap().wait(), Ok(1));
    assert!(agreed(&alpha) && agreed(&beta));
}

/// A computer whose catch-up rounds come quickly. A shared one is `rooms_only`.
fn quick(name: &str, rooms_only: bool) -> Computer {
    let limits = Limits {
        topic_catch_up: Duration::from_millis(200),
        ..Limits::default()
    };
    let handlers = Arc::new(radio_link::handler::NoHandlers);
    Computer::start(name, handlers, limits, rooms_only)
}

#[test]
fn a_computer_that_was_off_learns_of_the_linked_record_in_its_catch_up_and_is_told_of_its_own() {
    let (alpha, beta) = (quick("garden", false), quick("birch", false));
    alpha.found();
    beta.node.join(alpha.code(), now()).unwrap();
    assert_eq!(beta.heard.load(Ordering::Relaxed), 0);
    let (mut library, founder) = library(&alpha);
    let mine = {
        let mut db = alpha.db.lock().unwrap();
        db.link_network(&alpha.key, &library.fleet().unwrap().unwrap())
            .unwrap()
    };
    library.link_network(&founder, &mine).unwrap();
    // Nobody is handed anything: each round asks.
    let new = radio_link::linked_link::bring(&Mutex::new(library), &alpha.db).unwrap();
    assert!(new.is_some());
    wait(|| record(&beta) == mine && agreed(&beta));
    assert_eq!(beta.heard.load(Ordering::Relaxed), 1);
}

#[test]
fn what_passes_links_on_keeps_no_stopped_link_open() {
    let computer = Computer::new("garden");
    computer.found();
    let id = record(&computer).body.id;
    let linking = computer.node.linking();
    assert!(linking.runs(&id));
    assert!(!linking.runs(&"b".repeat(64)));
    let addrs = computer.node.addrs();
    let again = computer.restart("garden", Arc::new(radio_link::handler::NoHandlers));
    assert_eq!(again.node.addrs(), addrs);
    assert!(!linking.runs(&id));
    let told = linking.take_back_link_ask(&"b".repeat(64));
    assert_eq!(told.err(), Some("the link stopped"));
}

/// Which of the others `computer` knows to be shared ones.
fn shared(computer: &Computer) -> Vec<String> {
    let shared = computer.db.lock().unwrap().shared_computers().unwrap();
    shared.into_iter().collect()
}

#[test]
fn a_shared_computer_tells_the_one_that_let_it_in_which_tells_whoever_it_lets_in_next() {
    // Each hears of it at once: their rounds are a minute apart.
    let handlers = Arc::new(radio_link::handler::NoHandlers);
    let (alpha, beta, cedar) = (
        Computer::new("garden"),
        Computer::start("birch", handlers, Limits::default(), true),
        Computer::new("cedar"),
    );
    alpha.found();
    beta.node.join(alpha.code(), now()).unwrap();
    let only = vec![beta.node.id().to_string()];
    wait(|| shared(&alpha) == only);
    cedar.node.join(alpha.code(), now()).unwrap();
    assert_eq!(shared(&cedar), only);
    assert_eq!(cedar.node.link().catch_up_rounds(), 0);

    // One that says nothing of itself is not marked.
    wait(|| alpha.state(&cedar) == Some(State::Accepted));
    assert_eq!(shared(&alpha), only);
    assert_eq!(shared(&beta), Vec::<String>::new());
    let own = cedar.db.lock().unwrap().computer_record(&cedar.node.id());
    assert_eq!(own, Ok(None));
}

#[test]
fn a_computer_that_was_there_before_a_shared_one_hears_of_it_in_its_catch_up() {
    let (alpha, beta, cedar) = (
        quick("garden", false),
        quick("birch", true),
        quick("cedar", false),
    );
    alpha.found();
    cedar.node.join(alpha.code(), now()).unwrap();
    beta.node.join(alpha.code(), now()).unwrap();
    wait(|| cedar.state(&beta) == Some(State::Pending));
    assert_eq!(shared(&cedar), Vec::<String>::new());
    // A round asks for the record once the person here has let that computer in.
    let id = beta.node.id().to_string();
    cedar.node.accept(&id).unwrap();
    wait(|| shared(&cedar) == [id.clone()]);
}

#[test]
fn a_shared_computer_that_joined_before_it_could_say_so_does_once_its_radio_starts() {
    let (alpha, beta) = (quick("garden", false), Computer::new("birch"));
    alpha.found();
    beta.node.join(alpha.code(), now()).unwrap();
    wait(|| alpha.state(&beta) == Some(State::Accepted));
    assert_eq!(shared(&alpha), Vec::<String>::new());
    let beta = beta.sleep().wake_shared("birch");
    wait(|| shared(&alpha) == [beta.node.id().to_string()]);
}

#[test]
fn a_shared_computer_of_the_personal_network_takes_nothing_of_a_linked_one() {
    let (alpha, beta, cedar) = (
        quick("garden", false),
        quick("birch", true),
        quick("cedar", false),
    );
    alpha.found();
    beta.node.join(alpha.code(), now()).unwrap();
    cedar.node.join(alpha.code(), now()).unwrap();
    wait(|| alpha.state(&beta) == Some(State::Accepted));
    wait(|| alpha.state(&cedar) == Some(State::Accepted));
    let (mut library, founder) = library(&alpha);
    let mine = {
        let mut db = alpha.db.lock().unwrap();
        db.link_network(&alpha.key, &library.fleet().unwrap().unwrap())
            .unwrap()
    };
    library.link_network(&founder, &mine).unwrap();
    // Both have the network's own record, which names the link.
    let pushed = alpha.node.linking().push_network_record(mine.clone());
    pushed.unwrap().wait().unwrap();
    wait(|| record(&beta) == mine && record(&cedar) == mine);
    let shown = alpha.node.linking().bring_linked(&Mutex::new(library));
    assert_eq!(shown.unwrap().unwrap().wait(), Ok(1));
    assert!(agreed(&cedar));

    // The shared one's rounds go on, and leave it as it was. On a loaded machine one round alone
    // can take longer than `wait` allows.
    let rounds = beta.node.link().catch_up_rounds();
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while beta.node.link().catch_up_rounds() <= rounds + 2 {
        assert!(std::time::Instant::now() < deadline, "the rounds stopped");
        std::thread::sleep(Duration::from_millis(20));
    }
    let entry = &mine.body.links[0];
    assert_eq!(beta.db.lock().unwrap().linked_copy(entry), Ok(None));
}
