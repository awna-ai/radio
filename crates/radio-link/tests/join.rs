mod common;

use common::{Book, SHA, WAIT, bounded, closed, raw_bind};
use radio_link::{
    EndpointId, SecretKey,
    admit::{Admission, Limits, Standing},
    code::{Hints, JoinCode},
    computer_record::{self, ComputerRecord},
    endpoint::{ALPN, JOIN_ALPN},
    fleet_db::{Computer as Row, FleetDb, State},
    frame::{self, CONTROL_CAP, RECORD_CAP},
    handler::{Envelope, Handlers, Ran},
    join,
    link::{BAD_FRAME, Event, Link, Local, REFUSED},
    membership::{self, JoinAnswer, RecordBody, SignedRecord},
    participant,
    wire::{Hello, JoinRequest, Protocol, Request},
};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::mpsc, task::JoinHandle, time::timeout};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(std::env::temp_dir().join(format!(
            "radio-join-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )))
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct Computer {
    link: Arc<Link>,
    key: SecretKey,
    db: Arc<Mutex<FleetDb>>,
    applied: Arc<AtomicU64>,
    /// How many of the next joins it refuses unread, as a Radio does that doesn't know a field.
    refuses: Arc<AtomicU64>,
    driver: JoinHandle<()>,
    server: JoinHandle<()>,
    _dir: Temp,
}
impl Drop for Computer {
    fn drop(&mut self) {
        self.driver.abort();
        self.server.abort();
    }
}
fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}
async fn computer(name: &str, limits: Limits) -> Computer {
    computer_key(name, limits, SecretKey::generate()).await
}
async fn computer_key(name: &str, limits: Limits, key: SecretKey) -> Computer {
    with_handlers(name, limits, key, Arc::new(radio_link::handler::NoHandlers)).await
}
async fn with_handlers(
    name: &str,
    limits: Limits,
    key: SecretKey,
    handlers: Arc<dyn Handlers>,
) -> Computer {
    with_handlers_rooms_only(name, limits, key, handlers, false).await
}
async fn with_handlers_rooms_only(
    name: &str,
    limits: Limits,
    key: SecretKey,
    handlers: Arc<dyn Handlers>,
    rooms_only: bool,
) -> Computer {
    let dir = Temp::new();
    let db = Arc::new(Mutex::new(FleetDb::open(&dir.0.join("fleet.db")).unwrap()));
    let link = Arc::new(
        bounded(Link::bind(
            key.clone(),
            &["127.0.0.1:0".parse().unwrap()],
            db.clone() as Arc<dyn Admission>,
            limits,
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
            handlers,
        ))
        .await
        .unwrap(),
    );
    link.configure_fleet(db.clone());
    let (sender, mut events) = mpsc::channel(64);
    let server = link.serve(sender);
    let (receiver_link, receiver_db, receiver_key) = (link.clone(), db.clone(), key.clone());
    let applied = Arc::new(AtomicU64::new(0));
    let applied_events = applied.clone();
    let refuses = Arc::new(AtomicU64::new(0));
    let refusing = refuses.clone();
    let driver = tokio::spawn(async move {
        let mut joins = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                event = events.recv() => match event {
                    Some(Event::Join { connection, .. })
                        if refusing
                            .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| left.checked_sub(1))
                            .is_ok() =>
                    {
                        connection.close(REFUSED.into(), &[]);
                    }
                    Some(Event::Join { connection, .. }) => {
                        let (link, db, key) = (receiver_link.clone(), receiver_db.clone(), receiver_key.clone());
                        joins.spawn(async move {
                            if let Ok(Some(record)) = join::answer(&link, &key, &db, connection, now()).await {
                                let _ = link.broadcast(&radio_link::topic::TopicMessage::Record(record)).await;
                            }
                        });
                    }
                    Some(Event::Record { record, connection, .. }) => {
                        let _ = join::apply_arrived(&receiver_link, &receiver_db, &record, now(), &connection);
                        applied_events.fetch_add(1, Ordering::SeqCst);
                    }
                    Some(Event::Computer { record, .. }) => {
                        let _ = join::apply_computer(&receiver_link, &receiver_db, &record);
                        applied_events.fetch_add(1, Ordering::SeqCst);
                    }
                    Some(_) => {},
                    None => break,
                },
                _ = joins.join_next(), if !joins.is_empty() => {},
            }
        }
    });
    Computer {
        link,
        key,
        db,
        applied,
        refuses,
        driver,
        server,
        _dir: dir,
    }
}
fn found(computer: &Computer) {
    computer
        .db
        .lock()
        .unwrap()
        .found(&computer.key, "harbor", &computer._dir.0.join("link"))
        .unwrap();
}
fn code(inviter: &Computer) -> JoinCode {
    inviter
        .db
        .lock()
        .unwrap()
        .create_code(
            &inviter.key,
            None,
            None,
            Hints {
                direct: inviter.link.addrs(),
            },
            now(),
        )
        .unwrap()
        .0
}
fn membership(db: &Mutex<FleetDb>) -> Vec<Row> {
    let mut rows = db.lock().unwrap().computers().unwrap();
    for row in &mut rows {
        row.last_seen = None;
    }
    rows
}
fn row(computer: &Computer, key: EndpointId) -> Option<Row> {
    computer
        .db
        .lock()
        .unwrap()
        .computers()
        .unwrap()
        .into_iter()
        .find(|r| r.key == key.to_string())
}
async fn state(computer: &Computer, key: EndpointId, expected: State) {
    bounded(async {
        loop {
            if row(computer, key).is_some_and(|r| r.state == expected) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
}
async fn enter(inviter: &Computer, newcomer: &Computer) {
    bounded(join::join(
        &newcomer.link,
        &newcomer.key,
        &newcomer.db,
        &code(inviter),
        now(),
    ))
    .await
    .unwrap();
    bounded(async {
        while !inviter.link.topic_neighbors().contains(&newcomer.link.id())
            || !newcomer.link.topic_neighbors().contains(&inviter.link.id())
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}
async fn trio() -> (Computer, Computer, Computer) {
    let a = computer("garden", Limits::default()).await;
    let b = computer("birch", Limits::default()).await;
    let c = computer("cedar", Limits::default()).await;
    found(&a);
    enter(&a, &b).await;
    enter(&a, &c).await;
    state(&b, c.link.id(), State::Pending).await;
    (a, b, c)
}
fn accept(computer: &Computer, other: &Computer) {
    computer
        .db
        .lock()
        .unwrap()
        .accept(&other.link.id().to_string())
        .unwrap();
    computer.link.refresh_addresses(&computer.db);
}
fn hello(computer: &Computer) -> Hello {
    Hello {
        protocol: Protocol { major: 1, minor: 1 },
        fleet: computer
            .db
            .lock()
            .unwrap()
            .fleet()
            .unwrap()
            .unwrap()
            .body
            .id,
        sha: SHA.into(),
        arch: "aarch64".into(),
        name: computer.link.name().into(),
    }
}
async fn stop(computers: &[&Computer]) {
    for computer in computers {
        bounded(computer.link.close()).await;
    }
}
fn join_request(key: &SecretKey, code: &JoinCode, name: &str) -> JoinRequest {
    JoinRequest {
        code: code.encode(),
        consent: membership::consent(
            key,
            &code.fleet,
            &code.inviter.to_string(),
            name,
            &["127.0.0.1:7000".parse().unwrap()],
        ),
        name: name.into(),
        addrs: vec!["127.0.0.1:7000".parse().unwrap()],
        chosen: None,
    }
}
async fn raw_request(
    connection: &iroh::endpoint::Connection,
    request: &JoinRequest,
) -> Result<JoinAnswer, &'static str> {
    let (mut send, mut recv) = bounded(connection.open_bi()).await.map_err(|_| "closed")?;
    bounded(frame::write(&mut send, request, CONTROL_CAP)).await?;
    send.finish().map_err(|_| "closed")?;
    bounded(frame::read(&mut recv, RECORD_CAP)).await
}
fn raw_book(inviter: &Computer) -> Arc<Book> {
    let book = Book::new();
    book.set(inviter.link.id(), Standing::Accepted);
    book
}

#[tokio::test]
async fn a_newcomer_joins_through_the_code_and_takes_the_inviters_view() {
    let a = computer("garden", Limits::default()).await;
    let b = computer("birch", Limits::default()).await;
    found(&a);
    enter(&a, &b).await;
    assert_eq!(
        a.db.lock().unwrap().fleet().unwrap(),
        b.db.lock().unwrap().fleet().unwrap()
    );
    assert_eq!(row(&b, a.link.id()).unwrap().state, State::Accepted);
    let newcomer = row(&a, b.link.id()).unwrap();
    assert_eq!(newcomer.state, State::Accepted);
    assert_eq!(newcomer.invited_by, Some(a.link.id().to_string()));
    assert!(a.db.lock().unwrap().codes(now()).unwrap().is_empty());
    stop(&[&a, &b]).await;
}
#[tokio::test]
async fn a_join_whose_newcomer_closes_at_once_is_still_introduced() {
    let a = computer("garden", Limits::default()).await;
    let b = computer("birch", Limits::default()).await;
    found(&a);
    enter(&a, &b).await;
    assert!(!row(&b, a.link.id()).unwrap().trusted);
    let invitation = code(&a);
    let raw = raw_bind(raw_book(&a), Limits::default()).await;
    let connection = raw.connect(&a.link, JOIN_ALPN).await;
    raw_request(&connection, &join_request(&raw.key, &invitation, "cedar"))
        .await
        .unwrap();
    connection.close(0u32.into(), &[]);
    assert_eq!(row(&a, raw.id()).unwrap().state, State::Accepted);
    state(&b, raw.id(), State::Pending).await;
    bounded(raw.close()).await;
    stop(&[&a, &b]).await;
}
#[tokio::test]
async fn an_untrusted_introduction_stays_pending_until_accepted() {
    let (a, b, c) = trio().await;
    let peer = bounded(c.link.dial(b.link.id(), &b.link.addrs()))
        .await
        .unwrap();
    closed(peer.connection(), REFUSED).await;
    accept(&b, &c);
    let peer = bounded(c.link.dial(b.link.id(), &b.link.addrs()))
        .await
        .unwrap();
    assert_eq!(bounded(peer.hello(&hello(&c))).await.unwrap().name, "birch");
    stop(&[&a, &b, &c]).await;
}
#[tokio::test]
async fn a_trusted_inviter_s_introduction_is_accepted_at_once() {
    let a = computer("garden", Limits::default()).await;
    let b = computer("birch", Limits::default()).await;
    let d = computer("dune", Limits::default()).await;
    found(&a);
    enter(&a, &b).await;
    b.db.lock()
        .unwrap()
        .trust(&a.link.id().to_string())
        .unwrap();
    enter(&a, &d).await;
    state(&b, d.link.id(), State::Accepted).await;
    stop(&[&a, &b, &d]).await;
}
#[tokio::test]
async fn a_blocked_computer_is_cut_off_and_never_dialed() {
    let (a, b, c) = trio().await;
    accept(&b, &c);
    let peer = bounded(c.link.dial(b.link.id(), &b.link.addrs()))
        .await
        .unwrap();
    bounded(peer.hello(&hello(&c))).await.unwrap();
    join::block(&b.link, &b.db, &c.link.id().to_string()).unwrap();
    common::cut_off(peer.connection()).await;
    let next = bounded(c.link.dial(b.link.id(), &b.link.addrs()))
        .await
        .unwrap();
    closed(next.connection(), REFUSED).await;
    assert_eq!(
        b.link.dial(c.link.id(), &c.link.addrs()).await.err(),
        Some("the computer is not let in")
    );
    stop(&[&a, &b, &c]).await;
}
#[tokio::test]
async fn a_removal_reaches_the_others_and_shuts_the_key_out() {
    let (a, b, c) = trio().await;
    accept(&b, &c);
    let peer = bounded(c.link.dial(b.link.id(), &b.link.addrs()))
        .await
        .unwrap();
    bounded(peer.hello(&hello(&c))).await.unwrap();
    bounded(join::remove(
        &a.link,
        &a.key,
        &a.db,
        &c.link.id().to_string(),
        now(),
    ))
    .await
    .unwrap();
    state(&b, c.link.id(), State::Removed).await;
    bounded(peer.connection().closed()).await;
    assert_eq!(
        c.link.dial(b.link.id(), &b.link.addrs()).await.err(),
        Some("the computer is not let in")
    );
    let d = computer("dune", Limits::default()).await;
    enter(&a, &d).await;
    state(&b, d.link.id(), State::Pending).await;
    assert_eq!(
        join::remove(&b.link, &b.key, &b.db, &d.link.id().to_string(), now()).await,
        Err("only its inviter or the founding member removes a computer")
    );
    stop(&[&a, &b, &c, &d]).await;
}
#[tokio::test]
async fn a_leave_reaches_the_others() {
    let (a, b, c) = trio().await;
    accept(&b, &c);
    let first = bounded(c.link.dial(a.link.id(), &a.link.addrs()))
        .await
        .unwrap();
    let second = bounded(c.link.dial(b.link.id(), &b.link.addrs()))
        .await
        .unwrap();
    bounded(first.hello(&hello(&c))).await.unwrap();
    bounded(second.hello(&hello(&c))).await.unwrap();
    bounded(join::leave(&c.link, &c.key, &c.db, now()))
        .await
        .unwrap();
    state(&a, c.link.id(), State::Left).await;
    state(&b, c.link.id(), State::Left).await;
    assert!(c.db.lock().unwrap().fleet().unwrap().is_none());
    bounded(first.connection().closed()).await;
    bounded(second.connection().closed()).await;
    stop(&[&a, &b, &c]).await;
}
#[tokio::test]
async fn a_tombstoned_key_with_a_valid_code_is_refused_and_the_code_still_works() {
    let (a, b, c) = trio().await;
    bounded(join::remove(
        &a.link,
        &a.key,
        &a.db,
        &c.link.id().to_string(),
        now(),
    ))
    .await
    .unwrap();
    let invitation = code(&a);
    let fresh = computer_key("cedar", Limits::default(), c.key.clone()).await;
    assert_eq!(
        bounded(join::join(
            &fresh.link,
            &fresh.key,
            &fresh.db,
            &invitation,
            now()
        ))
        .await,
        Err("the join was refused")
    );
    let e = computer("elm", Limits::default()).await;
    bounded(join::join(&e.link, &e.key, &e.db, &invitation, now()))
        .await
        .unwrap();
    stop(&[&a, &b, &c, &fresh, &e]).await;
}
#[tokio::test]
async fn a_known_name_with_a_new_key_is_refused() {
    let a = computer("garden", Limits::default()).await;
    let b = computer("birch", Limits::default()).await;
    found(&a);
    enter(&a, &b).await;
    let fresh = computer("birch", Limits::default()).await;
    let invitation = code(&a);
    assert_eq!(
        bounded(join::join(
            &fresh.link,
            &fresh.key,
            &fresh.db,
            &invitation,
            now()
        ))
        .await,
        Err("the join was refused")
    );
    assert_eq!(a.db.lock().unwrap().codes(now()).unwrap().len(), 1);
    stop(&[&a, &b, &fresh]).await;
}
#[tokio::test]
async fn a_code_whose_addresses_answer_with_another_key_fails() {
    let a = computer("garden", Limits::default()).await;
    let b = computer("birch", Limits::default()).await;
    let c = computer(
        "cedar",
        Limits {
            dial: Duration::from_secs(1),
            ..Limits::default()
        },
    )
    .await;
    found(&a);
    found(&b);
    let mut invitation = code(&a);
    let _ = code(&b);
    invitation.hints.direct = b.link.addrs();
    assert!(
        bounded(join::join(&c.link, &c.key, &c.db, &invitation, now()))
            .await
            .is_err()
    );
    assert!(c.db.lock().unwrap().fleet().unwrap().is_none());
    assert_eq!(a.db.lock().unwrap().codes(now()).unwrap().len(), 1);
    stop(&[&a, &b, &c]).await;
}
#[tokio::test]
async fn an_unknown_key_needs_a_live_code_and_only_on_the_join_alpn() {
    let a = computer("garden", Limits::default()).await;
    found(&a);
    let raw = raw_bind(raw_book(&a), Limits::default()).await;
    closed(&raw.connect(&a.link, JOIN_ALPN).await, REFUSED).await;
    let _ = code(&a);
    closed(&raw.connect(&a.link, ALPN).await, REFUSED).await;
    bounded(raw.close()).await;
    stop(&[&a]).await;
}
#[tokio::test]
async fn a_second_stream_on_a_join_connection_is_never_served() {
    let a = computer("garden", Limits::default()).await;
    found(&a);
    let invitation = code(&a);
    let raw = raw_bind(raw_book(&a), Limits::default()).await;
    let connection = raw.connect(&a.link, JOIN_ALPN).await;
    let request = join_request(&raw.key, &invitation, "birch");
    assert!(raw_request(&connection, &request).await.is_ok());
    // Keep another live code open so that this checks the single-stream rule.
    let request = join_request(&raw.key, &code(&a), "birch");
    assert!(raw_request(&connection, &request).await.is_err());
    bounded(connection.closed()).await;
    assert_eq!(a.db.lock().unwrap().codes(now()).unwrap().len(), 1);
    bounded(raw.close()).await;
    stop(&[&a]).await;
}
#[tokio::test]
async fn a_join_frame_that_stalls_is_closed_and_the_code_stays_open() {
    let a = computer(
        "garden",
        Limits {
            frame: Duration::from_secs(1),
            ..Limits::default()
        },
    )
    .await;
    found(&a);
    let _ = code(&a);
    let raw = raw_bind(raw_book(&a), Limits::default()).await;
    let connection = raw.connect(&a.link, JOIN_ALPN).await;
    let (_send, _recv) = bounded(connection.open_bi()).await.unwrap();
    timeout(Duration::from_secs(3), connection.closed())
        .await
        .unwrap();
    assert_eq!(a.db.lock().unwrap().codes(now()).unwrap().len(), 1);
    bounded(raw.close()).await;
    stop(&[&a]).await;
}
#[tokio::test]
async fn a_bad_name_or_address_in_a_join_request_is_refused() {
    let a = computer("garden", Limits::default()).await;
    found(&a);
    let invitation = code(&a);
    let raw = raw_bind(raw_book(&a), Limits::default()).await;
    let mut bad_address = join_request(&raw.key, &invitation, "birch");
    bad_address.addrs = vec!["0.0.0.0:7000".parse().unwrap()];
    for request in [join_request(&raw.key, &invitation, "Bad"), bad_address] {
        let connection = raw.connect(&a.link, JOIN_ALPN).await;
        assert!(raw_request(&connection, &request).await.is_err());
        closed(&connection, REFUSED).await;
        assert_eq!(a.db.lock().unwrap().codes(now()).unwrap().len(), 1);
    }
    bounded(raw.close()).await;
    stop(&[&a]).await;
}
#[tokio::test]
async fn a_forged_record_is_reset_without_an_event() {
    let a = computer("garden", Limits::default()).await;
    found(&a);
    let raw = raw_bind(raw_book(&a), Limits::default()).await;
    let invitation = code(&a);
    a.db.lock()
        .unwrap()
        .admit(
            &a.key,
            a.link.name(),
            &a.link.addrs(),
            &invitation,
            &raw.id(),
            "birch",
            &["127.0.0.1:7000".parse().unwrap()],
            &membership::consent(
                &raw.key,
                &invitation.fleet,
                &a.link.id().to_string(),
                "birch",
                &["127.0.0.1:7000".parse().unwrap()],
            ),
            now(),
        )
        .unwrap();
    let receiver = bounded(Link::bind(
        a.key.clone(),
        &["127.0.0.1:0".parse().unwrap()],
        a.db.clone(),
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
        std::sync::Arc::new(radio_link::handler::NoHandlers),
    ))
    .await
    .unwrap();
    let (sender, mut events) = mpsc::channel(64);
    let server = receiver.serve(sender);
    let before = membership(&a.db);
    let other = SecretKey::generate();
    let mut record = membership::sign(
        RecordBody::Removal {
            fleet: invitation.fleet,
            signer: other.public().to_string(),
            counter: 1,
            subject: a.link.id().to_string(),
        },
        &other,
    );
    record.signature = "00".repeat(64);
    let connection = raw.connect(&receiver, ALPN).await;
    let (mut send, mut recv) = bounded(connection.open_bi()).await.unwrap();
    bounded(frame::write(
        &mut send,
        &Request::Record { record },
        CONTROL_CAP,
    ))
    .await
    .unwrap();
    send.finish().unwrap();
    match bounded(recv.read_to_end(CONTROL_CAP)).await {
        Err(iroh::endpoint::ReadToEndError::Read(iroh::endpoint::ReadError::Reset(code))) => {
            assert_eq!(code, BAD_FRAME.into())
        }
        other => panic!("expected bad-frame reset, got {other:?}"),
    }
    assert_eq!(membership(&a.db), before);
    common::empty(&mut events).await;
    bounded(receiver.close()).await;
    server.abort();
    bounded(raw.close()).await;
    stop(&[&a]).await;
}
#[tokio::test]
async fn a_replayed_introduction_changes_nothing() {
    let (a, b, c) = trio().await;
    let fleet = a.db.lock().unwrap().fleet().unwrap().unwrap().body.id;
    let replay: SignedRecord = membership::sign(
        RecordBody::Introduction {
            fleet: fleet.clone(),
            inviter: a.link.id().to_string(),
            counter: 2,
            newcomer: c.link.id().to_string(),
            name: "cedar".into(),
            addrs: c.link.addrs(),
            consent: membership::consent(
                &c.key,
                &fleet,
                &a.link.id().to_string(),
                "cedar",
                &c.link.addrs(),
            ),
        },
        &a.key,
    );
    join::block(&b.link, &b.db, &c.link.id().to_string()).unwrap();
    let before = membership(&b.db);
    assert_eq!(
        join::apply(&b.link, &b.db, &replay, now()),
        Err("the record was already seen")
    );
    let processed = b.applied.load(Ordering::SeqCst);
    assert_eq!(
        bounded(join::deliver(
            &a.link,
            &replay,
            &[(b.link.id(), b.link.addrs())]
        ))
        .await,
        1
    );
    bounded(async {
        while b.applied.load(Ordering::SeqCst) == processed {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert_eq!(row(&b, c.link.id()).unwrap().state, State::Blocked);
    assert_eq!(membership(&b.db), before);
    stop(&[&a, &b, &c]).await;
}

#[tokio::test]
async fn close_all_closes_every_live_key_and_frees_the_connection_slots() {
    let book = Book::new();
    book.set_join(true);
    let (server, mut events) = common::bind(
        book,
        Limits {
            connections: 2,
            ..Limits::default()
        },
    )
    .await;
    let first = raw_bind(Book::new(), Limits::default()).await;
    let second = raw_bind(Book::new(), Limits::default()).await;
    let mut held = Vec::new();
    let a = first.connect(&server, JOIN_ALPN).await;
    match bounded(events.recv()).await {
        Some(Event::Join { connection, .. }) => held.push(connection),
        other => panic!("expected join, got {other:?}"),
    }
    let b = second.connect(&server, JOIN_ALPN).await;
    match bounded(events.recv()).await {
        Some(Event::Join { connection, .. }) => held.push(connection),
        other => panic!("expected join, got {other:?}"),
    }
    server.close_all();
    closed(&a, REFUSED).await;
    closed(&b, REFUSED).await;
    // Both new admissions must fit after clearing all live entries.
    let c = first.connect(&server, JOIN_ALPN).await;
    match bounded(events.recv()).await {
        Some(Event::Join { connection, .. }) => held.push(connection),
        other => panic!("expected join, got {other:?}"),
    }
    let d = second.connect(&server, JOIN_ALPN).await;
    match bounded(events.recv()).await {
        Some(Event::Join { connection, .. }) => held.push(connection),
        other => panic!("expected join, got {other:?}"),
    }
    assert!(c.close_reason().is_none());
    assert!(d.close_reason().is_none());
    bounded(server.close()).await;
    bounded(first.close()).await;
    bounded(second.close()).await;
}

#[tokio::test]
async fn a_removed_computer_learns_it_and_forgets_its_fleet() {
    let (a, b, c) = trio().await;
    bounded(join::remove(
        &a.link,
        &a.key,
        &a.db,
        &c.link.id().to_string(),
        now(),
    ))
    .await
    .unwrap();
    bounded(async {
        while c.db.lock().unwrap().fleet().unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    stop(&[&a, &b, &c]).await;
}

/// C's connection to a B that learns of no removal or leave: its driver stops, and it is off the
/// topic. On the topic it may apply one before C does, and then B is the side that closes.
async fn connection_to_an_unaware(b: &Computer, c: &Computer) -> radio_link::link::Peer {
    b.link.close_all();
    accept(b, c);
    let peer = bounded(c.link.dial(b.link.id(), &b.link.addrs()))
        .await
        .unwrap();
    bounded(peer.hello(&hello(c))).await.unwrap();
    b.driver.abort();
    bounded(async {
        while !b.driver.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert!(peer.connection().close_reason().is_none());
    peer
}

#[tokio::test]
async fn leaving_closes_every_connection_even_where_the_leave_was_not_applied() {
    let (a, b, c) = trio().await;
    let peer = connection_to_an_unaware(&b, &c).await;
    bounded(join::leave(&c.link, &c.key, &c.db, now()))
        .await
        .unwrap();
    assert_eq!(
        bounded(peer.connection().closed()).await,
        iroh::endpoint::ConnectionError::LocallyClosed
    );
    assert_eq!(row(&b, c.link.id()).unwrap().state, State::Accepted);
    stop(&[&a, &b, &c]).await;
}

#[tokio::test]
async fn being_removed_closes_every_connection() {
    let (a, b, c) = trio().await;
    let peer = connection_to_an_unaware(&b, &c).await;
    bounded(join::remove(
        &a.link,
        &a.key,
        &a.db,
        &c.link.id().to_string(),
        now(),
    ))
    .await
    .unwrap();
    assert_eq!(
        bounded(peer.connection().closed()).await,
        iroh::endpoint::ConnectionError::LocallyClosed
    );
    assert_eq!(row(&b, c.link.id()).unwrap().state, State::Accepted);
    stop(&[&a, &b, &c]).await;
}

#[tokio::test]
async fn joining_with_another_links_key_is_refused() {
    let a = computer("garden", Limits::default()).await;
    let b = computer("birch", Limits::default()).await;
    found(&a);
    let invitation = code(&a);
    assert_eq!(
        bounded(join::join(&b.link, &a.key, &b.db, &invitation, now())).await,
        Err("the key is not this link's")
    );
    assert!(b.db.lock().unwrap().fleet().unwrap().is_none());
    assert_eq!(a.db.lock().unwrap().codes(now()).unwrap().len(), 1);
    stop(&[&a, &b]).await;
}

fn resign(computer: &Computer, section: &str) -> ComputerRecord {
    computer
        .db
        .lock()
        .unwrap()
        .resign(
            &computer.key,
            computer.link.name(),
            &computer.link.addrs(),
            "lantern",
            Some(section),
            Some(&["hub".into()]),
            now(),
        )
        .unwrap()
}
async fn push_computer(link: &Link, db: &Mutex<FleetDb>, record: &ComputerRecord) -> usize {
    let recipients = db.lock().unwrap().recipients(&link.id()).unwrap();
    let mut delivered = 0;
    for (id, addrs) in recipients {
        if let Ok(peer) = link.peer(id, &addrs).await
            && peer.send_computer(record).await.is_ok()
        {
            delivered += 1;
        }
    }
    delivered
}

async fn holds(computer: &Computer, record: &ComputerRecord) {
    bounded(async {
        loop {
            if computer
                .db
                .lock()
                .unwrap()
                .computer_records()
                .unwrap()
                .contains(record)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}
async fn accepted_trio() -> (Computer, Computer, Computer) {
    let (a, b, c) = trio().await;
    for (computer, other) in [(&a, &b), (&a, &c), (&b, &a), (&b, &c), (&c, &a), (&c, &b)] {
        accept(computer, other);
    }
    (a, b, c)
}
#[tokio::test]
async fn a_resigned_record_reaches_the_others() {
    let (a, b, c) = accepted_trio().await;
    let first = resign(&a, "{\"x\":1}");
    assert_eq!(bounded(push_computer(&a.link, &a.db, &first)).await, 2);
    holds(&b, &first).await;
    holds(&c, &first).await;
    let second = resign(&a, "{\"x\":2}");
    assert!(second.body.version > first.body.version);
    assert_eq!(bounded(push_computer(&a.link, &a.db, &second)).await, 2);
    holds(&b, &second).await;
    holds(&c, &second).await;
    stop(&[&a, &b, &c]).await;
}
#[tokio::test]
async fn an_older_computer_record_changes_nothing() {
    let (a, b, c) = accepted_trio().await;
    let first = resign(&a, "first");
    assert_eq!(bounded(push_computer(&a.link, &a.db, &first)).await, 2);
    holds(&b, &first).await;
    holds(&c, &first).await;
    let second = resign(&a, "second");
    assert_eq!(bounded(push_computer(&a.link, &a.db, &second)).await, 2);
    holds(&b, &second).await;
    holds(&c, &second).await;
    // Introductions in trio() reach B on the topic, unseen by the event counter, so only direct pushes count.
    bounded(async {
        while b.applied.load(Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    let before = b.applied.load(Ordering::SeqCst);
    let peer = bounded(c.link.dial(b.link.id(), &b.link.addrs()))
        .await
        .unwrap();
    assert_eq!(bounded(peer.send_computer(&first)).await, Ok(()));
    bounded(async {
        while b.applied.load(Ordering::SeqCst) == before {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert_eq!(
        b.db.lock().unwrap().computer_record(&a.link.id()).unwrap(),
        Some(second)
    );
    stop(&[&a, &b, &c]).await;
}
#[tokio::test]
async fn a_forged_computer_record_is_never_served() {
    let (a, b, c) = accepted_trio().await;
    let first = resign(&a, "first");
    assert_eq!(bounded(push_computer(&a.link, &a.db, &first)).await, 2);
    holds(&b, &first).await;
    let mut body = first.body.clone();
    body.version += 1;
    body.apps.insert("lantern".into(), "forged".into());
    let forged = computer_record::sign(body, &c.key);
    // Introductions in trio() reach B on the topic, unseen by the event counter, so only direct pushes count.
    bounded(async {
        while b.applied.load(Ordering::SeqCst) < 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    let before = b.applied.load(Ordering::SeqCst);
    let peer = bounded(c.link.dial(b.link.id(), &b.link.addrs()))
        .await
        .unwrap();
    assert!(bounded(peer.send_computer(&forged)).await.is_err());
    assert_eq!(b.applied.load(Ordering::SeqCst), before);
    assert_eq!(
        b.db.lock().unwrap().computer_record(&a.link.id()).unwrap(),
        Some(first)
    );
    stop(&[&a, &b, &c]).await;
}
#[tokio::test]
async fn rooms_only_join_keeps_addresses_but_refuses_sectioned_records() {
    for rooms_only in [false, true] {
        let a = computer("garden", Limits::default()).await;
        let b = with_handlers_rooms_only(
            "birch",
            Limits::default(),
            SecretKey::generate(),
            Arc::new(radio_link::handler::NoHandlers),
            rooms_only,
        )
        .await;
        found(&a);
        let record = resign(&a, "opaque");
        enter(&a, &b).await;
        assert_eq!(row(&b, a.link.id()).unwrap().addrs, a.link.addrs());
        assert_eq!(
            b.db.lock().unwrap().computer_record(&a.link.id()).unwrap(),
            if rooms_only {
                None
            } else {
                Some(record.clone())
            }
        );
        assert_eq!(
            join::apply_computer(&b.link, &b.db, &record),
            if rooms_only {
                Err("rooms_only")
            } else {
                Err("the computer record is not newer")
            }
        );
        stop(&[&a, &b]).await;
    }
}

#[tokio::test]
async fn a_newcomer_takes_the_records_its_inviter_holds() {
    let a = computer("garden", Limits::default()).await;
    let b = computer("birch", Limits::default()).await;
    found(&a);
    let record = resign(&a, "opaque");
    enter(&a, &b).await;
    assert_eq!(
        b.db.lock().unwrap().computer_record(&a.link.id()).unwrap(),
        Some(record)
    );
    stop(&[&a, &b]).await;
}
#[tokio::test]
async fn a_computer_record_from_a_stranger_is_refused() {
    let a = computer("garden", Limits::default()).await;
    let b = computer("birch", Limits::default()).await;
    found(&a);
    enter(&a, &b).await;
    let record = resign(&b, "opaque");
    let raw = raw_bind(raw_book(&a), Limits::default()).await;
    let before = a.applied.load(Ordering::SeqCst);
    let connection = raw.connect(&a.link, ALPN).await;
    if let Ok((mut send, _)) = bounded(connection.open_bi()).await {
        let _ = bounded(frame::write(
            &mut send,
            &Request::Computer { record },
            CONTROL_CAP,
        ))
        .await;
        let _ = send.finish();
    }
    closed(&connection, REFUSED).await;
    assert_eq!(a.applied.load(Ordering::SeqCst), before);
    bounded(raw.close()).await;
    stop(&[&a, &b]).await;
}

fn announce_to(computer: &Computer, record: &ComputerRecord, key: &SecretKey) {
    computer
        .db
        .lock()
        .unwrap()
        .apply_announcement(
            &computer.link.id(),
            &radio_link::topic::announce(record, key),
        )
        .unwrap();
}

#[tokio::test]
async fn fetch_for_a_pending_computer_returns_false_and_stores_nothing() {
    let (a, b, c) = trio().await;
    assert_eq!(row(&b, c.link.id()).unwrap().state, State::Pending);
    let record = resign(&c, "newer");
    join::apply_computer(&a.link, &a.db, &record).unwrap();
    announce_to(&b, &record, &c.key);
    assert!(!bounded(join::fetch(&b.link, &b.db, &c.link.id())).await);
    assert_ne!(
        b.db.lock().unwrap().computer_record(&c.link.id()).unwrap(),
        Some(record)
    );
    stop(&[&a, &b, &c]).await;
}

#[tokio::test]
async fn fetch_for_a_blocked_computer_returns_false_and_stores_nothing() {
    let (a, b, c) = accepted_trio().await;
    let record = resign(&c, "newer");
    join::apply_computer(&a.link, &a.db, &record).unwrap();
    announce_to(&b, &record, &c.key);
    join::block(&b.link, &b.db, &c.link.id().to_string()).unwrap();
    assert!(!bounded(join::fetch(&b.link, &b.db, &c.link.id())).await);
    assert_ne!(
        b.db.lock().unwrap().computer_record(&c.link.id()).unwrap(),
        Some(record)
    );
    stop(&[&a, &b, &c]).await;
}

#[tokio::test]
async fn fetch_uses_another_computer_when_the_owner_is_unreachable() {
    let (a, b, c) = accepted_trio().await;
    let record = resign(&a, "newer");
    join::apply_computer(&b.link, &b.db, &record).unwrap();
    announce_to(&c, &record, &a.key);
    bounded(a.link.close()).await;
    assert!(
        timeout(
            // The owner's dial uses its whole time first.
            WAIT + Limits::default().dial,
            join::fetch(&c.link, &c.db, &a.link.id())
        )
        .await
        .unwrap()
    );
    assert_eq!(
        c.db.lock().unwrap().computer_record(&a.link.id()).unwrap(),
        Some(record)
    );
    stop(&[&b, &c]).await;
}

#[tokio::test]
async fn rooms_only_fetch_refuses_a_sectioned_record() {
    for rooms_only in [false, true] {
        let a = computer("garden", Limits::default()).await;
        let b = with_handlers_rooms_only(
            "birch",
            Limits::default(),
            SecretKey::generate(),
            Arc::new(radio_link::handler::NoHandlers),
            rooms_only,
        )
        .await;
        found(&a);
        enter(&a, &b).await;
        let record = resign(&a, "opaque");
        announce_to(&b, &record, &a.key);
        assert_eq!(
            bounded(join::fetch(&b.link, &b.db, &a.link.id())).await,
            !rooms_only
        );
        let stored = b.db.lock().unwrap().computer_record(&a.link.id()).unwrap();
        if rooms_only {
            assert_ne!(stored, Some(record));
        } else {
            assert_eq!(stored, Some(record));
        }
        stop(&[&a, &b]).await;
    }
}

#[tokio::test]
async fn fetch_skips_an_older_record_and_uses_the_next_source() {
    let (a, b, c) = accepted_trio().await;
    let first = resign(&a, "older");
    let mut body = first.body.clone();
    body.version += 1;
    let newer = computer_record::sign(body, &a.key);
    join::apply_computer(&b.link, &b.db, &newer).unwrap();
    announce_to(&c, &newer, &a.key);
    assert!(bounded(join::fetch(&c.link, &c.db, &a.link.id())).await);
    assert_eq!(
        c.db.lock().unwrap().computer_record(&a.link.id()).unwrap(),
        Some(newer)
    );
    stop(&[&a, &b, &c]).await;
}

#[tokio::test]
async fn fetch_with_no_matching_source_keeps_the_stored_record() {
    let (a, b, c) = accepted_trio().await;
    let first = resign(&a, "original");
    join::apply_computer(&c.link, &c.db, &first).unwrap();
    let older = resign(&a, "older");
    join::apply_computer(&b.link, &b.db, &older).unwrap();
    let mut body = older.body.clone();
    body.version += 1;
    let newer = computer_record::sign(body, &a.key);
    announce_to(&c, &newer, &a.key);
    assert!(!bounded(join::fetch(&c.link, &c.db, &a.link.id())).await);
    assert_eq!(
        c.db.lock().unwrap().computer_record(&a.link.id()).unwrap(),
        Some(first)
    );
    stop(&[&a, &b, &c]).await;
}

#[tokio::test]
async fn fetch_of_a_missing_record_is_refused() {
    let (a, b, c) = accepted_trio().await;
    let peer = bounded(c.link.peer(b.link.id(), &b.link.addrs()))
        .await
        .unwrap();
    assert_eq!(
        bounded(peer.fetch(&SecretKey::generate().public())).await,
        Err("no such record")
    );
    stop(&[&a, &b, &c]).await;
}

#[tokio::test]
async fn a_stranger_s_fetch_is_closed_at_the_hook() {
    let (a, b, c) = trio().await;
    let raw = raw_bind(raw_book(&b), Limits::default()).await;
    let connection = raw.connect(&b.link, ALPN).await;
    if let Ok((mut send, mut recv)) = bounded(connection.open_bi()).await {
        let _ = bounded(frame::write(
            &mut send,
            &Request::Fetch {
                key: a.link.id().to_string(),
            },
            CONTROL_CAP,
        ))
        .await;
        let _ = send.finish();
        assert!(
            bounded(frame::read::<radio_link::wire::Answer, _>(
                &mut recv,
                CONTROL_CAP
            ))
            .await
            .is_err()
        );
    }
    closed(&connection, REFUSED).await;
    bounded(raw.close()).await;
    stop(&[&a, &b, &c]).await;
}

#[tokio::test]
async fn fetch_gets_the_announced_record_from_its_owner() {
    let (a, b, c) = accepted_trio().await;
    let record = resign(&a, "newer");
    for computer in [&b, &c] {
        assert_ne!(
            computer
                .db
                .lock()
                .unwrap()
                .computer_record(&a.link.id())
                .unwrap(),
            Some(record.clone())
        );
    }
    announce_to(&c, &record, &a.key);
    assert!(bounded(join::fetch(&c.link, &c.db, &a.link.id())).await);
    assert_eq!(
        c.db.lock().unwrap().computer_record(&a.link.id()).unwrap(),
        Some(record)
    );
    stop(&[&a, &b, &c]).await;
}

#[tokio::test]
async fn fetch_without_an_announcement_returns_false() {
    let (a, b, c) = accepted_trio().await;
    assert!(!bounded(join::fetch(&c.link, &c.db, &a.link.id())).await);
    stop(&[&a, &b, &c]).await;
}

#[tokio::test]
async fn fetch_of_a_held_record_needs_no_running_source() {
    let (a, b, c) = accepted_trio().await;
    let record = resign(&a, "newer");
    announce_to(&c, &record, &a.key);
    join::apply_computer(&c.link, &c.db, &record).unwrap();
    bounded(a.link.close()).await;
    bounded(b.link.close()).await;
    assert!(bounded(join::fetch(&c.link, &c.db, &a.link.id())).await);
    stop(&[&c]).await;
}

#[tokio::test]
async fn fetch_with_a_newer_held_record_returns_false_without_a_dial() {
    let (a, b, c) = accepted_trio().await;
    let record = resign(&a, "newer");
    announce_to(&c, &record, &a.key);
    let mut body = record.body.clone();
    body.version += 1;
    let newer = computer_record::sign(body, &a.key);
    join::apply_computer(&c.link, &c.db, &newer).unwrap();
    bounded(a.link.close()).await;
    bounded(b.link.close()).await;
    assert!(!bounded(join::fetch(&c.link, &c.db, &a.link.id())).await);
    stop(&[&c]).await;
}

#[tokio::test]
async fn a_pending_computers_record_is_not_served_to_a_member() {
    let (a, b, c) = trio().await;
    let record = resign(&c, "newer");
    assert_eq!(row(&b, c.link.id()).unwrap().state, State::Pending);
    join::apply_computer(&b.link, &b.db, &record).unwrap();
    let peer = bounded(a.link.peer(b.link.id(), &b.link.addrs()))
        .await
        .unwrap();
    assert_eq!(
        bounded(peer.fetch(&c.link.id())).await,
        Err("no such record")
    );
    stop(&[&a, &b, &c]).await;
}

fn found_scoped(computer: &Computer) {
    computer
        .db
        .lock()
        .unwrap()
        .found_network(
            &computer.key,
            &"a".repeat(64),
            "garden",
            &computer._dir.0.join("network-recovery.key"),
        )
        .unwrap();
}
fn network_code(computer: &Computer) -> radio_link::code::NetworkCode {
    computer
        .db
        .lock()
        .unwrap()
        .create_network_code(&computer.key, None, None, None, now())
        .unwrap()
        .0
}
async fn network_enter(inviter: &Computer, newcomer: &Computer) -> SignedRecord {
    let code = network_code(inviter);
    assert_eq!(
        bounded(join::join_network(
            &newcomer.link,
            &newcomer.key,
            &newcomer.db,
            &code,
            &inviter.link.addrs(),
            None,
            now()
        ))
        .await,
        Ok(join::NetworkJoin::Waiting)
    );
    let (_, introduction) = join::admit_accept(
        &inviter.link,
        &inviter.key,
        &inviter.db,
        &newcomer.link.id().to_string(),
        now(),
    )
    .unwrap();
    assert_eq!(
        bounded(join::join_network(
            &newcomer.link,
            &newcomer.key,
            &newcomer.db,
            &code,
            &inviter.link.addrs(),
            None,
            now()
        ))
        .await,
        Ok(join::NetworkJoin::Joined)
    );
    introduction
}

#[tokio::test]
async fn a_network_newcomer_waits_then_takes_the_view_once_an_admitter_accepts() {
    let a = computer("birch", Limits::default()).await;
    let b = computer("cedar", Limits::default()).await;
    found_scoped(&a);
    network_enter(&a, &b).await;
    assert_eq!(
        b.db.lock().unwrap().fleet().unwrap(),
        a.db.lock().unwrap().fleet().unwrap()
    );
    assert_eq!(row(&b, a.link.id()).unwrap().state, State::Accepted);
    assert!(b.db.lock().unwrap().networks().unwrap().is_empty());
    assert!(b.link.topic_neighbors().is_empty());
    stop(&[&a, &b]).await;
}

#[tokio::test]
async fn an_ordinary_computers_accept_is_refused() {
    let a = computer("birch", Limits::default()).await;
    let b = computer("maple", Limits::default()).await;
    let c = computer("cedar", Limits::default()).await;
    found_scoped(&a);
    network_enter(&a, &b).await;
    let code = network_code(&b);
    assert_eq!(
        bounded(join::join_network(
            &c.link,
            &c.key,
            &c.db,
            &code,
            &b.link.addrs(),
            None,
            now()
        ))
        .await,
        Ok(join::NetworkJoin::Waiting)
    );
    assert_eq!(
        join::admit_accept(&b.link, &b.key, &b.db, &c.link.id().to_string(), now()).err(),
        Some("only the founder or an admitter lets a computer into a network")
    );
    assert_eq!(
        bounded(join::join_network(
            &c.link,
            &c.key,
            &c.db,
            &code,
            &b.link.addrs(),
            None,
            now()
        ))
        .await,
        Ok(join::NetworkJoin::Waiting)
    );
    assert!(c.db.lock().unwrap().fleet().unwrap().is_none());
    stop(&[&a, &b, &c]).await;
}

#[tokio::test]
async fn an_admitters_introduction_reaches_the_others_as_accepted() {
    let a = computer("birch", Limits::default()).await;
    let b = computer("maple", Limits::default()).await;
    let c = computer("cedar", Limits::default()).await;
    let d = computer("garden", Limits::default()).await;
    found_scoped(&a);
    a.db.lock()
        .unwrap()
        .add_admitter(&a.key, &b.link.id().to_string())
        .unwrap();
    network_enter(&a, &b).await;
    let introduction = network_enter(&a, &c).await;
    join::apply(&b.link, &b.db, &introduction, now()).unwrap();
    let code = network_code(&b);
    assert_eq!(
        bounded(join::join_network(
            &d.link,
            &d.key,
            &d.db,
            &code,
            &b.link.addrs(),
            None,
            now()
        ))
        .await,
        Ok(join::NetworkJoin::Waiting)
    );
    let (_, record) =
        join::admit_accept(&b.link, &b.key, &b.db, &d.link.id().to_string(), now()).unwrap();
    assert_eq!(record.verify(), Ok(()));
    assert_eq!(
        bounded(join::deliver(
            &b.link,
            &record,
            &[(c.link.id(), c.link.addrs())]
        ))
        .await,
        1
    );
    state(&c, d.link.id(), State::Accepted).await;
    stop(&[&a, &b, &c, &d]).await;
}

#[tokio::test]
async fn a_network_join_request_never_carries_an_address() {
    let a = computer("birch", Limits::default()).await;
    let b = computer("cedar", Limits::default()).await;
    found_scoped(&a);
    let code = network_code(&a);
    let before = a.db.lock().unwrap().codes(now()).unwrap();
    let connection = bounded(b.link.dial_join(a.link.id(), &a.link.addrs()))
        .await
        .unwrap();
    let (mut send, mut recv) = connection.open_bi().await.unwrap();
    let addrs = b.link.addrs();
    frame::write(
        &mut send,
        &JoinRequest {
            code: code.encode(),
            name: "cedar".into(),
            addrs: addrs.clone(),
            chosen: None,
            consent: membership::consent(
                &b.key,
                &code.network,
                &a.link.id().to_string(),
                "cedar",
                &addrs,
            ),
        },
        CONTROL_CAP,
    )
    .await
    .unwrap();
    send.finish().unwrap();
    assert!(
        bounded(frame::read::<membership::NetworkJoinAnswer, _>(
            &mut recv, RECORD_CAP
        ))
        .await
        .is_err()
    );
    assert_eq!(a.db.lock().unwrap().codes(now()).unwrap(), before);
    assert!(row(&a, b.link.id()).is_none());
    stop(&[&a, &b]).await;
}

#[tokio::test]
async fn an_app_reply_in_flight_is_dropped_when_its_sender_leaves() {
    struct Held(tokio::sync::Notify, Mutex<std::sync::mpsc::Receiver<()>>);
    impl Handlers for Held {
        fn has_handler(&self, app: &str) -> bool {
            app == "notes"
        }
        fn run(&self, _: &Envelope<'_>) -> Ran {
            self.0.notify_one();
            self.1.lock().unwrap().recv_timeout(common::WAIT).unwrap();
            Ran::Reply {
                reply: "opaque".into(),
                exit: 0,
            }
        }
        fn refused(&self, _: &EndpointId, _: Option<&str>, _: &str, _: &str) {}
    }
    let (release, held) = std::sync::mpsc::channel();
    let handler = Arc::new(Held(tokio::sync::Notify::new(), Mutex::new(held)));
    let key = SecretKey::generate();
    let founder = with_handlers("birch", Limits::default(), key, handler.clone()).await;
    let member = computer("cedar", Limits::default()).await;
    found_scoped(&founder);
    network_enter(&founder, &member).await;
    let peer = bounded(member.link.dial(founder.link.id(), &founder.link.addrs()))
        .await
        .unwrap();
    let message = peer.send_app("notes", "opaque");
    tokio::pin!(message);
    tokio::select! {
        _ = bounded(handler.0.notified()) => {},
        result = &mut message => panic!("the held handler answered: {result:?}"),
    }
    let db = &member.db;
    let leave = db.lock().unwrap().leave(&member.key, now()).unwrap().0;
    bounded(peer.send_record(&leave)).await.unwrap();
    state(&founder, member.link.id(), State::Left).await;
    release.send(()).unwrap();
    assert!(bounded(message).await.is_err());
    stop(&[&founder, &member]).await;
}

#[tokio::test]
async fn a_leave_leaves_its_own_connection_open_until_the_leaver_closes_it() {
    let founder = computer("birch", Limits::default()).await;
    let member = computer("cedar", Limits::default()).await;
    found_scoped(&founder);
    network_enter(&founder, &member).await;
    let leave = member
        .db
        .lock()
        .unwrap()
        .leave(&member.key, now())
        .unwrap()
        .0;
    let before = founder.link.live_connections();
    let peer = bounded(member.link.dial(founder.link.id(), &founder.link.addrs()))
        .await
        .unwrap();
    bounded(peer.send_record(&leave)).await.unwrap();
    state(&founder, member.link.id(), State::Left).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(peer.connection().close_reason().is_none());
    assert!(bounded(peer.send_record(&leave)).await.is_err());
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(peer.connection().close_reason().is_none());
    peer.connection().close(0u32.into(), &[]);
    timeout(Duration::from_secs(3), async {
        while founder.link.connected_to(&member.link.id())
            || founder.link.live_connections() != before
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the closed connection still counted");
    stop(&[&founder, &member]).await;
}

#[tokio::test]
async fn a_leavers_silent_connection_closes_after_the_frame_limit() {
    let founder = computer(
        "birch",
        Limits {
            frame: Duration::from_millis(500),
            ..Limits::default()
        },
    )
    .await;
    let member = computer("cedar", Limits::default()).await;
    found_scoped(&founder);
    network_enter(&founder, &member).await;
    let leave = member
        .db
        .lock()
        .unwrap()
        .leave(&member.key, now())
        .unwrap()
        .0;
    let peer = bounded(member.link.dial(founder.link.id(), &founder.link.addrs()))
        .await
        .unwrap();
    bounded(peer.send_record(&leave)).await.unwrap();
    state(&founder, member.link.id(), State::Left).await;
    timeout(Duration::from_secs(3), closed(peer.connection(), REFUSED))
        .await
        .expect("the silent connection stayed open");
    stop(&[&founder, &member]).await;
}

#[tokio::test]
async fn a_leave_closes_the_leavers_other_connections_at_once() {
    let founder = computer("birch", Limits::default()).await;
    let member = computer("cedar", Limits::default()).await;
    found_scoped(&founder);
    network_enter(&founder, &member).await;
    let leave = member
        .db
        .lock()
        .unwrap()
        .leave(&member.key, now())
        .unwrap()
        .0;
    let first = bounded(member.link.dial(founder.link.id(), &founder.link.addrs()))
        .await
        .unwrap();
    let second = bounded(member.link.dial(founder.link.id(), &founder.link.addrs()))
        .await
        .unwrap();
    bounded(first.send_record(&leave)).await.unwrap();
    state(&founder, member.link.id(), State::Left).await;
    timeout(Duration::from_secs(1), closed(second.connection(), REFUSED))
        .await
        .expect("the other connection stayed open");
    assert!(first.connection().close_reason().is_none());
    stop(&[&founder, &member]).await;
}

#[tokio::test]
async fn a_removal_leaves_its_own_connection_open_on_the_removed_computer() {
    let founder = computer("birch", Limits::default()).await;
    let member = computer("cedar", Limits::default()).await;
    found_scoped(&founder);
    network_enter(&founder, &member).await;
    let peer = bounded(founder.link.dial(member.link.id(), &member.link.addrs()))
        .await
        .unwrap();
    let subject = row(&founder, member.link.id()).unwrap().key;
    let removal = founder
        .db
        .lock()
        .unwrap()
        .remove(&founder.key, &subject, now())
        .unwrap()
        .0;
    bounded(peer.send_record(&removal)).await.unwrap();
    bounded(async {
        while member.db.lock().unwrap().fleet().unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(peer.connection().close_reason().is_none());
    stop(&[&founder, &member]).await;
}

#[tokio::test]
async fn a_kept_connection_counts_until_it_closes() {
    let founder = computer("birch", Limits::default()).await;
    let member = computer("cedar", Limits::default()).await;
    found_scoped(&founder);
    network_enter(&founder, &member).await;
    let leave = member
        .db
        .lock()
        .unwrap()
        .leave(&member.key, now())
        .unwrap()
        .0;
    let peer = bounded(member.link.dial(founder.link.id(), &founder.link.addrs()))
        .await
        .unwrap();
    bounded(peer.hello(&hello(&member))).await.unwrap();
    let before = founder.link.live_connections();
    bounded(peer.send_record(&leave)).await.unwrap();
    state(&founder, member.link.id(), State::Left).await;
    assert!(peer.connection().close_reason().is_none());
    assert_eq!(founder.link.live_connections(), before);
    assert!(!founder.link.connected_to(&member.link.id()));
    stop(&[&founder, &member]).await;
}

#[tokio::test]
async fn a_removal_kept_connection_refuses_and_then_closes() {
    let founder = computer("birch", Limits::default()).await;
    let member = computer(
        "cedar",
        Limits {
            frame: Duration::from_secs(2),
            ..Limits::default()
        },
    )
    .await;
    found_scoped(&founder);
    network_enter(&founder, &member).await;
    let peer = bounded(founder.link.dial(member.link.id(), &member.link.addrs()))
        .await
        .unwrap();
    let subject = row(&founder, member.link.id()).unwrap().key;
    let removal = founder
        .db
        .lock()
        .unwrap()
        .remove(&founder.key, &subject, now())
        .unwrap()
        .0;
    bounded(peer.send_record(&removal)).await.unwrap();
    bounded(async {
        while member.db.lock().unwrap().fleet().unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    let removed = Instant::now();
    assert!(bounded(peer.send_record(&removal)).await.is_err());
    assert!(peer.connection().close_reason().is_none());
    timeout(Duration::from_secs(4), closed(peer.connection(), REFUSED))
        .await
        .expect("the refused connection stayed open");
    assert!(
        removed.elapsed() < Duration::from_secs(4),
        "the refused connection closed late"
    );
    stop(&[&founder, &member]).await;
}

#[tokio::test]
async fn a_scoped_members_signed_leave_reaches_its_founder_and_cannot_replay() {
    let founder = computer("birch", Limits::default()).await;
    let member = computer("cedar", Limits::default()).await;
    found_scoped(&founder);
    network_enter(&founder, &member).await;
    let leave = member
        .db
        .lock()
        .unwrap()
        .leave(&member.key, now())
        .unwrap()
        .0;
    let peer = bounded(member.link.dial(founder.link.id(), &founder.link.addrs()))
        .await
        .unwrap();
    bounded(peer.send_record(&leave)).await.unwrap();
    state(&founder, member.link.id(), State::Left).await;
    {
        let mut db = founder.db.lock().unwrap();
        assert_eq!(
            db.computer(&member.link.id().to_string()).err(),
            Some("the computer was removed")
        );
        assert_eq!(
            db.apply(&founder.key.public(), "birch", &leave, now()),
            Err("the record was already seen")
        );
    }
    stop(&[&founder, &member]).await;
}

#[tokio::test]
async fn a_newcomer_joins_a_fleet_past_the_old_bounds_and_gets_every_member() {
    // On a busy computer an unoptimized build can need more than the default frame
    // deadline to carry this many members.
    const LARGE: Duration = Duration::from_secs(120);
    let limits = || Limits {
        frame: LARGE,
        ..Limits::default()
    };
    let a = computer("garden", limits()).await;
    let b = computer("birch", limits()).await;
    found(&a);
    let signer = a.key.public().to_string();
    let mut expected = std::collections::HashSet::from([signer.clone()]);
    {
        let mut conn = rusqlite::Connection::open(a._dir.0.join("fleet.db")).unwrap();
        let tx = conn.transaction().unwrap();
        for n in 0..3000 {
            let key = SecretKey::generate().public().to_string();
            tx.execute(
                "INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added)
                 VALUES (?1, ?2, 'accepted', NULL, 0, '[]', 10.0)",
                rusqlite::params![key, format!("computer-{n}")],
            )
            .unwrap();
            expected.insert(key);
        }
        for n in 0..5000 {
            tx.execute(
                "INSERT INTO tombstones VALUES (?1, NULL, ?2, 10.0)",
                rusqlite::params![format!("{n:064x}"), signer],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    // Not `enter`: its shared wait is too short for a join this large.
    timeout(LARGE, join::join(&b.link, &b.key, &b.db, &code(&a), now()))
        .await
        .expect("the join timed out")
        .unwrap();
    let rows = b.db.lock().unwrap().computers().unwrap();
    let accepted = rows.iter().filter(|row| row.state == State::Accepted);
    assert_eq!(accepted.clone().count(), 3001);
    for row in accepted {
        assert!(expected.remove(&row.key));
    }
    assert!(expected.is_empty());
    let removed = rows.iter().filter(|row| row.state == State::Removed);
    assert_eq!(removed.count(), 5000);
    let conn = rusqlite::Connection::open(b._dir.0.join("fleet.db")).unwrap();
    let removed: i64 = conn
        .query_row("SELECT COUNT(*) FROM tombstones", [], |r| r.get(0))
        .unwrap();
    assert_eq!(removed, 5000);
    drop(conn);
    stop(&[&a, &b]).await;
}

/// Adds `n` accepted computers to a store, each with these addresses, and returns their keys.
fn add_accepted(computer: &Computer, n: usize, addrs: &[std::net::SocketAddr]) -> Vec<EndpointId> {
    let mut conn = rusqlite::Connection::open(computer._dir.0.join("fleet.db")).unwrap();
    let tx = conn.transaction().unwrap();
    let addrs = serde_json::to_string(addrs).unwrap();
    let keys = (0..n)
        .map(|_| {
            let key = SecretKey::generate().public();
            seat(&tx, key, &addrs);
            key
        })
        .collect();
    tx.commit().unwrap();
    keys
}
/// Takes these computers' addresses out of a store.
fn forget_addresses(computer: &Computer, keys: &[EndpointId]) {
    let conn = rusqlite::Connection::open(computer._dir.0.join("fleet.db")).unwrap();
    for key in keys {
        let changed = conn
            .execute(
                "UPDATE computers SET addrs = '[]' WHERE key = ?1",
                [key.to_string()],
            )
            .unwrap();
        assert_eq!(changed, 1);
    }
}
fn seat(conn: &rusqlite::Connection, key: EndpointId, addrs: &str) {
    conn.execute(
        "INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added)
         VALUES (?1, ?2, 'accepted', NULL, 0, ?3, 10.0)",
        rusqlite::params![
            key.to_string(),
            format!("computer-{}", &key.to_string()[..16]),
            addrs
        ],
    )
    .unwrap();
}

/// The most first contacts one try gives the topic.
const FIRST_CONTACTS: u64 = 5;

/// Waits until the topic, which started after `since`, has started the fewest of these dials, and
/// checks it starts no more than the most.
async fn dials(computer: &Computer, expected: std::ops::RangeInclusive<u64>, since: Instant) {
    bounded(async {
        while computer.link.topic_dials() < *expected.start() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let started = computer.link.topic_dials();
    // While nobody answers, gossip dials again every 5 seconds, at most two tries' worth at a time.
    // The time is read after the count, so it covers every dial counted.
    let again = since.elapsed().as_secs() / 5 * 2 * FIRST_CONTACTS;
    assert!(
        started <= expected.end() + again,
        "{started} dials, more than {} and {again} again",
        expected.end()
    );
}

#[tokio::test]
async fn a_newcomer_to_a_large_fleet_dials_a_few_computers_and_the_inviter_is_one() {
    let limits = Limits {
        frame: Duration::from_secs(60),
        ..Limits::default()
    };
    let a = computer("garden", limits.clone()).await;
    let b = computer("birch", limits).await;
    found(&a);
    add_accepted(&a, 3000, &[]);
    let since = Instant::now();
    timeout(
        Duration::from_secs(120),
        join::join(&b.link, &b.key, &b.db, &code(&a), now()),
    )
    .await
    .unwrap()
    .unwrap();
    // Counted before the wait below, since gossip dials again from 5 seconds on while nobody answers.
    dials(&b, FIRST_CONTACTS..=FIRST_CONTACTS, since).await;
    // The newcomer may reach the inviter first, which leaves the inviter one dial fewer.
    dials(&a, FIRST_CONTACTS - 1..=FIRST_CONTACTS, since).await;
    let joined = Instant::now();
    while !a.link.topic_neighbors().contains(&b.link.id())
        || !b.link.topic_neighbors().contains(&a.link.id())
    {
        assert!(
            joined.elapsed() < Duration::from_secs(60),
            "the newcomer never became the inviter's neighbor"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    stop(&[&a, &b]).await;
}

#[tokio::test]
async fn the_topic_reaches_the_one_computer_awake_after_a_first_pick_that_is_all_asleep() {
    let a = computer("garden", Limits::default()).await;
    let b = computer("birch", Limits::default()).await;
    found(&a);
    // A bound socket nobody reads: a dial to it gets no answer, as with a sleeping computer.
    let asleep = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    add_accepted(&a, 20, &[asleep.local_addr().unwrap()]);
    let since = Instant::now();
    bounded(a.link.sync_topic()).await.unwrap();
    dials(&a, FIRST_CONTACTS..=FIRST_CONTACTS, since).await;
    // `b` holds the same fleet but no address for `a`, so only `a` can start the connection.
    let fleet = a.db.lock().unwrap().fleet().unwrap().unwrap();
    let conn = rusqlite::Connection::open(b._dir.0.join("fleet.db")).unwrap();
    conn.execute(
        "INSERT INTO fleet VALUES (1, ?1)",
        [serde_json::to_string(&fleet).unwrap()],
    )
    .unwrap();
    seat(&conn, a.link.id(), "[]");
    drop(conn);
    bounded(b.link.sync_topic()).await.unwrap();
    let conn = rusqlite::Connection::open(a._dir.0.join("fleet.db")).unwrap();
    seat(
        &conn,
        b.link.id(),
        &serde_json::to_string(&b.link.addrs()).unwrap(),
    );
    drop(conn);
    // The first pick took 5 of the 20 asleep. Four more reach all 16 computers left, in any order.
    for _ in 0..4 {
        bounded(a.link.sync_topic()).await.unwrap();
        if timeout(Duration::from_millis(500), async {
            while !a.link.topic_neighbors().contains(&b.link.id()) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .is_ok()
        {
            break;
        }
    }
    bounded(async {
        while !a.link.topic_neighbors().contains(&b.link.id()) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}

#[tokio::test]
async fn a_neighbor_counts_toward_the_first_contacts() {
    let a = computer("garden", Limits::default()).await;
    let b = computer("birch", Limits::default()).await;
    found(&a);
    let since = Instant::now();
    enter(&a, &b).await;
    add_accepted(&a, 20, &[]);
    let before = a.link.topic_dials();
    bounded(a.link.sync_topic()).await.unwrap();
    // The neighbor is one of the five.
    let expected = before + FIRST_CONTACTS - 1;
    dials(&a, expected..=expected, since).await;
    stop(&[&a, &b]).await;
}

#[tokio::test]
async fn the_inviter_comes_first_again_in_the_next_fleet() {
    let a = computer("garden", Limits::default()).await;
    let b = computer("birch", Limits::default()).await;
    let asleep = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let asleep = [asleep.local_addr().unwrap()];
    found(&a);
    // More than one pick's worth, so the first pick leaves the inviter marked as tried.
    let sleeping = add_accepted(&a, FIRST_CONTACTS as usize, &asleep);
    enter(&a, &b).await;
    for computer in [&b, &a] {
        // A leave dials every computer it has an address for, one after the other.
        forget_addresses(computer, &sleeping);
        bounded(join::leave(
            &computer.link,
            &computer.key,
            &computer.db,
            now(),
        ))
        .await
        .unwrap();
    }
    // The first fleet's recovery key is still in its folder, so this one gets another.
    a.db.lock()
        .unwrap()
        .found(&a.key, "harbor", &a._dir.0.join("next"))
        .unwrap();
    // Enough of them that `a` is unlikely to pick `b`: `b` has to dial `a`.
    add_accepted(&a, 200, &asleep);
    enter(&a, &b).await;
}

/// Asks `inviter` to be let in, under a name the newcomer signs at `at`.
async fn ask_as(
    inviter: &Computer,
    newcomer: &Computer,
    code: &radio_link::code::NetworkCode,
    name: &str,
    at: f64,
) -> Result<join::NetworkJoin, &'static str> {
    let chosen = participant::own_name(&newcomer.key, &code.network, name, at).unwrap();
    bounded(join::join_network(
        &newcomer.link,
        &newcomer.key,
        &newcomer.db,
        code,
        &inviter.link.addrs(),
        Some(&chosen),
        now(),
    ))
    .await
}

/// What `computer` shows the one that waits to be let in under.
fn waiting_name(computer: &Computer, newcomer: &Computer) -> Option<String> {
    let waiting = computer.db.lock().unwrap().waiting_participants().unwrap();
    waiting[&newcomer.link.id().to_string()].name.clone()
}

fn member_name(computer: &Computer, member: &Computer) -> Option<String> {
    let members = computer.db.lock().unwrap().participants().unwrap();
    let key = member.link.id().to_string();
    members.into_iter().find(|one| one.key == key).unwrap().name
}

fn let_in(inviter: &Computer, newcomer: &Computer) {
    let newcomer = newcomer.link.id().to_string();
    join::admit_accept(&inviter.link, &inviter.key, &inviter.db, &newcomer, now()).unwrap();
}

#[tokio::test]
async fn a_join_carries_the_name_it_was_asked_with_to_both_sides() {
    let a = computer("birch", Limits::default()).await;
    let b = computer("cedar", Limits::default()).await;
    found_scoped(&a);
    let code = network_code(&a);
    let waits = Ok(join::NetworkJoin::Waiting);
    assert_eq!(ask_as(&a, &b, &code, "Lee Park", 1.0).await, waits);
    assert_eq!(waiting_name(&a, &b).as_deref(), Some("Lee Park"));
    assert_eq!(ask_as(&a, &b, &code, "Maple", 2.0).await, waits);
    assert_eq!(waiting_name(&a, &b).as_deref(), Some("Lee Park"));
    let_in(&a, &b);
    assert_eq!(member_name(&a, &b).as_deref(), Some("Lee Park"));
    let joined = ask_as(&a, &b, &code, "Maple", 2.0).await;
    assert_eq!(joined, Ok(join::NetworkJoin::Joined));
    assert_eq!(member_name(&b, &b).as_deref(), Some("Maple"));
    stop(&[&a, &b]).await;
}

#[tokio::test]
async fn an_admitter_that_refuses_the_name_is_asked_again_without_it() {
    let a = computer("birch", Limits::default()).await;
    let b = computer("cedar", Limits::default()).await;
    found_scoped(&a);
    let code = network_code(&a);
    a.refuses.store(1, Ordering::SeqCst);
    let waits = Ok(join::NetworkJoin::Waiting);
    assert_eq!(ask_as(&a, &b, &code, "Lee Park", 1.0).await, waits);
    assert_eq!(waiting_name(&a, &b), None);
    let_in(&a, &b);
    a.refuses.store(1, Ordering::SeqCst);
    let joined = ask_as(&a, &b, &code, "Lee Park", 1.0).await;
    assert_eq!(joined, Ok(join::NetworkJoin::Joined));
    assert_eq!(member_name(&a, &b), None);
    assert_eq!(member_name(&b, &b).as_deref(), Some("Lee Park"));

    a.refuses.store(2, Ordering::SeqCst);
    let c = computer("maple", Limits::default()).await;
    let refused = ask_as(&a, &c, &network_code(&a), "Lee Park", 1.0).await;
    assert_eq!(refused, Err("the join was refused"));
    assert_eq!(a.refuses.load(Ordering::SeqCst), 0, "asked twice, not more");
    stop(&[&a, &b, &c]).await;
}

#[tokio::test]
async fn a_join_without_a_name_is_asked_once() {
    let a = computer("birch", Limits::default()).await;
    let b = computer("cedar", Limits::default()).await;
    found_scoped(&a);
    a.refuses.store(2, Ordering::SeqCst);
    let (code, addrs) = (network_code(&a), a.link.addrs());
    let asked = join::join_network(&b.link, &b.key, &b.db, &code, &addrs, None, now());
    assert_eq!(bounded(asked).await, Err("the join was refused"));
    assert_eq!(a.refuses.load(Ordering::SeqCst), 1);
    stop(&[&a, &b]).await;
}

#[tokio::test]
async fn a_personal_join_with_a_name_is_refused() {
    let a = computer("birch", Limits::default()).await;
    let b = computer("cedar", Limits::default()).await;
    found(&a);
    let code = code(&a);
    let chosen = participant::own_name(&b.key, &code.fleet, "Lee Park", 1.0).unwrap();
    let named = JoinRequest {
        chosen: Some(chosen),
        ..join_request(&b.key, &code, "cedar")
    };
    let addrs = a.link.addrs();
    let dial = || b.link.dial_join(a.link.id(), &addrs);
    let connection = bounded(dial()).await.unwrap();
    assert!(raw_request(&connection, &named).await.is_err());
    assert!(row(&a, b.link.id()).is_none());
    let connection = bounded(dial()).await.unwrap();
    let plain = join_request(&b.key, &code, "cedar");
    assert!(raw_request(&connection, &plain).await.is_ok());
    stop(&[&a, &b]).await;
}

#[tokio::test]
async fn a_computer_another_admitter_lets_in_keeps_the_name_it_asked_with() {
    let a = computer("birch", Limits::default()).await;
    let b = computer("maple", Limits::default()).await;
    let c = computer("cedar", Limits::default()).await;
    found_scoped(&a);
    let helper = b.link.id().to_string();
    a.db.lock().unwrap().add_admitter(&a.key, &helper).unwrap();
    network_enter(&a, &b).await;
    let waits = Ok(join::NetworkJoin::Waiting);
    let (here, there) = (network_code(&a), network_code(&b));
    assert_eq!(ask_as(&a, &c, &here, "Lee Park", 1.0).await, waits);
    assert_eq!(ask_as(&b, &c, &there, "Lee Park", 1.0).await, waits);
    let newcomer = c.link.id().to_string();
    let (_, introduction) = join::admit_accept(&b.link, &b.key, &b.db, &newcomer, now()).unwrap();
    join::apply(&a.link, &a.db, &introduction, now()).unwrap();
    assert_eq!(row(&a, c.link.id()).unwrap().state, State::Accepted);
    assert_eq!(member_name(&a, &c).as_deref(), Some("Lee Park"));
    stop(&[&a, &b, &c]).await;
}

#[tokio::test]
async fn a_refused_newcomer_hears_no_and_joins_once_it_is_let_in_after_all() {
    let a = computer("birch", Limits::default()).await;
    let b = computer("cedar", Limits::default()).await;
    found_scoped(&a);
    let code = network_code(&a);
    let waits = Ok(join::NetworkJoin::Waiting);
    assert_eq!(ask_as(&a, &b, &code, "Lee Park", 1.0).await, waits);
    let newcomer = b.link.id().to_string();
    let refused = join::refuse_join(&a.link, &a.db, &newcomer).unwrap();
    assert_eq!(refused.state, State::Blocked);
    // Not that the computer could not be reached: whoever asked would go on asking.
    let no = Err("the join was refused");
    assert_eq!(ask_as(&a, &b, &code, "Lee Park", 1.0).await, no);
    assert_eq!(ask_as(&a, &b, &network_code(&a), "Lee Park", 1.0).await, no);
    let_in(&a, &b);
    let joined = ask_as(&a, &b, &code, "Lee Park", 1.0).await;
    assert_eq!(joined, Ok(join::NetworkJoin::Joined));
    stop(&[&a, &b]).await;
}
