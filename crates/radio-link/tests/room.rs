mod common;

use common::{Book, SHA, bounded};
use radio_link::{
    SecretKey,
    admit::{Limits, Standing},
    frame::{self, CONTROL_CAP},
    handler::NoHandlers,
    link::{Link, Local},
    room::{Incoming, RoomHome},
    wire::{self, RoomPost},
};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}
fn post() -> serde_json::Value {
    serde_json::json!({"type":"room", "post": {
        "room":"garden", "id":"a".repeat(32), "author_kind":"human",
        "author":"a member", "body":"hello", "sent":now(), "at":now()
    }})
}
async fn request(
    connection: &iroh::endpoint::Connection,
    value: &serde_json::Value,
) -> Result<serde_json::Value, &'static str> {
    bounded(async {
        let (mut send, mut recv) = connection.open_bi().await.map_err(|_| "open failed")?;
        frame::write(&mut send, value, CONTROL_CAP).await?;
        send.finish().map_err(|_| "finish failed")?;
        frame::read(&mut recv, CONTROL_CAP).await
    })
    .await
}
type Fixture = (
    Link,
    Link,
    iroh::endpoint::Connection,
    Arc<Book>,
    tokio::sync::mpsc::Receiver<radio_link::link::Event>,
);
async fn fixture() -> Fixture {
    fixture_home(None, true, false, Limits::default()).await
}
async fn fixture_home(
    home: Option<Arc<Fake>>,
    named: bool,
    network: bool,
    limits: Limits,
) -> Fixture {
    async fn bind(
        book: Arc<dyn radio_link::admit::Admission>,
        local: Local,
        network: bool,
        limits: Limits,
    ) -> Link {
        let key = SecretKey::generate();
        let addrs = vec!["127.0.0.1:0".parse().unwrap()];
        if network {
            bounded(Link::bind_network(
                key,
                radio_link::endpoint::NetworkRelays::new(&["http://127.0.0.1:1".into()], &[])
                    .unwrap(),
                Some(addrs),
                book,
                limits,
                local,
                Arc::new(NoHandlers),
                Arc::new(radio_link::link::Together::new(common::FLEET.into(), true)),
            ))
            .await
            .unwrap()
        } else {
            bounded(Link::bind(
                key,
                &addrs,
                book,
                limits,
                local,
                Arc::new(NoHandlers),
            ))
            .await
            .unwrap()
        }
    }
    let book = Book::new();
    let local = Local {
        rooms: home.map(|home| home as Arc<dyn RoomHome>),
        rooms_only: false,
        shared: Arc::default(),
        deliveries: None,
        name: "garden".into(),
        sha: SHA.into(),
        clients: None,
    };
    let target = bind(
        Arc::new(NamedBook {
            book: book.clone(),
            named,
        }),
        local.clone(),
        network,
        limits,
    )
    .await;
    let (events, receiver) = tokio::sync::mpsc::channel(64);
    target.serve(events);
    let sender_book = Book::new();
    let sender = bind(
        sender_book.clone(),
        Local {
            rooms: None,
            ..local
        },
        network,
        Limits::default(),
    )
    .await;
    book.set(sender.id(), Standing::Accepted);
    sender_book.set(target.id(), Standing::Accepted);
    let peer = bounded(sender.dial(target.id(), &target.addrs()))
        .await
        .unwrap();
    let connection = peer.connection().clone();
    (target, sender, connection, book, receiver)
}

#[tokio::test]
async fn a_personal_link_without_a_room_home_refuses() {
    let (target, sender, connection, _, _) = fixture().await;
    assert_eq!(
        request(&connection, &post()).await,
        Ok(serde_json::json!({"type":"refused", "reason":"no_room"}))
    );
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn room_clock_and_sent_windows_are_checked_before_the_home() {
    let fake = Arc::new(Fake::default());
    let (target, sender, connection, _, _) =
        fixture_home(Some(fake.clone()), true, false, Limits::default()).await;
    for (field, value, reason) in [
        ("at", now() - 121_000, "clock"),
        ("at", now() + 121_000, "clock"),
        ("sent", now() + 121_000, "too_old"),
        ("sent", now() - 25 * 60 * 60 * 1000 - 1000, "too_old"),
    ] {
        let mut value_post = post();
        value_post["post"][field] = value.into();
        assert_eq!(
            request(&connection, &value_post).await,
            Ok(serde_json::json!({"type":"refused", "reason":reason}))
        );
    }
    assert!(fake.calls.lock().unwrap().is_empty());
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

type Call = (radio_link::EndpointId, String, String, RoomPost);

#[derive(Default)]
struct Fake {
    calls: std::sync::Mutex<Vec<Call>>,
    refusal: std::sync::Mutex<Option<&'static str>>,
    pause: std::sync::atomic::AtomicBool,
    panic: std::sync::atomic::AtomicBool,
}
impl RoomHome for Fake {
    fn post(&self, incoming: &Incoming<'_>) -> Result<u64, &'static str> {
        self.calls.lock().unwrap().push((
            incoming.from,
            incoming.from_name.into(),
            incoming.network.into(),
            incoming.post.clone(),
        ));
        if self.panic.load(std::sync::atomic::Ordering::SeqCst) {
            panic!("a failed store");
        }
        if self.pause.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
        self.refusal.lock().unwrap().map_or(Ok(17), Err)
    }
}
struct NamedBook {
    book: Arc<Book>,
    named: bool,
}
impl radio_link::admit::Admission for NamedBook {
    fn standing(&self, key: &radio_link::EndpointId) -> Standing {
        self.book.standing(key)
    }
    fn join_open(&self) -> bool {
        false
    }
    fn fleet(&self) -> Option<String> {
        self.book.fleet()
    }
    fn name(&self, _: &radio_link::EndpointId) -> Option<String> {
        self.named.then(|| "orchard".into())
    }
}

#[tokio::test]
async fn an_accepted_room_post_uses_admission_and_emits_no_event() {
    let fake = Arc::new(Fake::default());
    let (target, sender, connection, _, mut events) =
        fixture_home(Some(fake.clone()), true, false, Limits::default()).await;
    assert_eq!(
        request(&connection, &post()).await,
        Ok(serde_json::json!({"type":"posted", "seq":17}))
    );
    {
        let calls = fake.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, sender.id());
        assert_eq!(calls[0].1, "orchard");
        assert_eq!(calls[0].2, common::FLEET);
        assert_eq!(calls[0].3.author, "a member");
    }
    common::empty(&mut events).await;
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn a_revoked_member_never_reaches_the_room_home() {
    let fake = Arc::new(Fake::default());
    let (target, sender, connection, book, _) =
        fixture_home(Some(fake.clone()), true, false, Limits::default()).await;
    book.set(sender.id(), Standing::Refused);
    assert!(request(&connection, &post()).await.is_err());
    common::closed(&connection, radio_link::link::REFUSED).await;
    assert!(fake.calls.lock().unwrap().is_empty());
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn a_network_link_resets_room_posts() {
    let fake = Arc::new(Fake::default());
    let (target, sender, connection, _, _) =
        fixture_home(Some(fake.clone()), true, true, Limits::default()).await;
    assert_reset(&connection, &post()).await;
    assert!(fake.calls.lock().unwrap().is_empty());
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn malformed_room_posts_reset_without_reaching_the_home() {
    let fake = Arc::new(Fake::default());
    let (target, sender, connection, _, _) =
        fixture_home(Some(fake.clone()), true, false, Limits::default()).await;
    for (field, value) in [
        ("id", "a".repeat(31)),
        ("id", "A".repeat(32)),
        ("body", String::new()),
        ("body", "x".repeat(4097)),
        ("room", "x".repeat(65)),
        ("room", "room/path".into()),
        ("author_kind", String::new()),
        ("author_kind", "x".repeat(41)),
        ("author", String::new()),
        ("author", "x".repeat(65)),
    ] {
        let mut invalid = post();
        invalid["post"][field] = value.into();
        assert_reset(&connection, &invalid).await;
    }
    for field in ["extra", "author_host"] {
        let mut invalid = post();
        invalid["post"][field] = "invented".into();
        assert_reset(&connection, &invalid).await;
    }
    for field in ["room", "id", "author_kind", "author", "body", "sent", "at"] {
        let mut invalid = post();
        invalid["post"].as_object_mut().unwrap().remove(field);
        assert_reset(&connection, &invalid).await;
    }
    assert!(fake.calls.lock().unwrap().is_empty());
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn an_unnamed_member_has_no_room() {
    let fake = Arc::new(Fake::default());
    let (target, sender, connection, _, _) =
        fixture_home(Some(fake.clone()), false, false, Limits::default()).await;
    assert_eq!(
        request(&connection, &post()).await,
        Ok(serde_json::json!({"type":"refused", "reason":"no_room"}))
    );
    assert!(fake.calls.lock().unwrap().is_empty());
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn the_room_client_maps_posted_and_refusal_phrases() {
    let fake = Arc::new(Fake::default());
    let (target, sender, _, _, _) =
        fixture_home(Some(fake.clone()), true, false, Limits::default()).await;
    let peer = bounded(sender.dial(target.id(), &target.addrs()))
        .await
        .unwrap();
    let value: RoomPost = serde_json::from_value(post()["post"].clone()).unwrap();
    assert_eq!(bounded(peer.send_room_post(&value)).await, Ok(17));
    for reason in [
        wire::NO_ROOM,
        wire::BAD_POST,
        wire::ROOM_STORE,
        wire::TOO_OLD,
        wire::CLOCK,
        wire::NO_HANDLER,
        wire::REPLAY,
        wire::TOO_BIG,
        wire::HANDLER_TIMEOUT,
        wire::BAD_REPLY,
        wire::NOT_TOGETHER,
        wire::NO_FOLDER,
        wire::EXISTS,
        wire::BUSY,
        wire::FOLDER,
        wire::WRITE,
        wire::FULL,
        wire::SPACE,
    ] {
        *fake.refusal.lock().unwrap() = Some(reason);
        assert_eq!(bounded(peer.send_room_post(&value)).await, Err(reason));
    }
    *fake.refusal.lock().unwrap() = Some("unknown");
    assert_eq!(
        bounded(peer.send_room_post(&value)).await,
        Err(wire::BAD_REPLY)
    );
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn a_slow_or_failed_room_home_answers_room_store() {
    for panics in [false, true] {
        let fake = Arc::new(Fake::default());
        fake.pause
            .store(!panics, std::sync::atomic::Ordering::SeqCst);
        fake.panic
            .store(panics, std::sync::atomic::Ordering::SeqCst);
        let limits = Limits {
            frame: std::time::Duration::from_millis(200),
            ..Limits::default()
        };
        let (target, sender, connection, _, _) =
            fixture_home(Some(fake), true, false, limits).await;
        assert_eq!(
            request(&connection, &post()).await,
            Ok(serde_json::json!({"type":"refused", "reason":"room_store"}))
        );
        bounded(target.close()).await;
        bounded(sender.close()).await;
    }
}

async fn assert_reset(connection: &iroh::endpoint::Connection, value: &serde_json::Value) {
    let (mut send, mut recv) = bounded(connection.open_bi()).await.unwrap();
    frame::write(&mut send, value, CONTROL_CAP).await.unwrap();
    send.finish().unwrap();
    assert!(matches!(bounded(recv.read_to_end(CONTROL_CAP)).await,
        Err(iroh::endpoint::ReadToEndError::Read(iroh::endpoint::ReadError::Reset(code))) if code == radio_link::link::BAD_FRAME.into()));
}

#[tokio::test]
async fn room_shape_byte_limits_are_inclusive() {
    let fake = Arc::new(Fake::default());
    let (target, sender, connection, _, _) =
        fixture_home(Some(fake.clone()), true, false, Limits::default()).await;
    let mut value = post();
    value["post"]["room"] = format!("A.{}_", "a".repeat(61)).into();
    value["post"]["author_kind"] = "x".repeat(40).into();
    value["post"]["author"] = "x".repeat(64).into();
    value["post"]["body"] = "x".repeat(4096).into();
    assert_eq!(
        request(&connection, &value).await,
        Ok(serde_json::json!({"type":"posted", "seq":17}))
    );
    assert_eq!(fake.calls.lock().unwrap().len(), 1);
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn a_member_revoked_while_the_home_runs_gets_no_answer() {
    let fake = Arc::new(Fake::default());
    fake.pause.store(true, std::sync::atomic::Ordering::SeqCst);
    let (target, sender, connection, book, _) =
        fixture_home(Some(fake.clone()), true, false, Limits::default()).await;
    let attempt_connection = connection.clone();
    let attempt = tokio::spawn(async move { request(&attempt_connection, &post()).await });
    bounded(async {
        loop {
            if !fake.calls.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await;
    book.set(sender.id(), Standing::Refused);
    assert!(bounded(attempt).await.unwrap().is_err());
    common::closed(&connection, radio_link::link::REFUSED).await;
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[test]
fn posted_answers_round_trip_and_refuse_unknown_fields() {
    let value = serde_json::json!({"type":"posted", "seq":17});
    let answer: radio_link::wire::Answer =
        serde_json::from_value(value.clone()).expect("a posted answer is part of the wire");
    assert_eq!(serde_json::to_value(answer).unwrap(), value);
    for value in [
        serde_json::json!({"type":"posted", "seq":17, "extra":true}),
        serde_json::json!({"type":"posted"}),
        serde_json::json!({"type":"posted", "seq":-1}),
    ] {
        assert!(serde_json::from_value::<radio_link::wire::Answer>(value).is_err());
    }
    assert_eq!((wire::LINK_MAJOR, wire::LINK_MINOR), (1, 10));
}

#[tokio::test]
async fn the_room_client_rejects_other_answer_kinds() {
    let target_book = Book::new();
    let target = bounded(Link::bind(
        SecretKey::generate(),
        &["127.0.0.1:0".parse().unwrap()],
        target_book.clone(),
        Limits::default(),
        Local {
            rooms: None,
            rooms_only: false,
            shared: Arc::default(),
            deliveries: None,
            name: "garden".into(),
            sha: SHA.into(),
            clients: None,
        },
        Arc::new(NoHandlers),
    ))
    .await
    .unwrap();
    let sender_book = Book::new();
    let (sender, _) = common::bind(sender_book.clone(), Limits::default()).await;
    target_book.set(sender.id(), Standing::Accepted);
    sender_book.set(target.id(), Standing::Accepted);
    let endpoint = target.endpoint().clone();
    let responder = tokio::spawn(async move {
        let connection = bounded(endpoint.accept()).await.unwrap().await.unwrap();
        for answer in [
            serde_json::json!({"type":"ok"}),
            serde_json::json!({"type":"reply", "reply":"opaque", "exit":0}),
        ] {
            let (mut send, mut recv) = bounded(connection.accept_bi()).await.unwrap();
            let value: serde_json::Value = frame::read(&mut recv, CONTROL_CAP).await.unwrap();
            assert_eq!(value["type"], "room");
            frame::write(&mut send, &answer, CONTROL_CAP).await.unwrap();
            send.finish().unwrap();
        }
        // Dropping the connection closes it and can discard the last answer before it is read.
        connection
    });
    let peer = bounded(sender.dial(target.id(), &target.addrs()))
        .await
        .unwrap();
    let value: RoomPost = serde_json::from_value(post()["post"].clone()).unwrap();
    for _ in 0..2 {
        assert_eq!(
            bounded(peer.send_room_post(&value)).await,
            Err(wire::BAD_REPLY)
        );
    }
    let _connection = bounded(responder).await.unwrap();
    bounded(target.close()).await;
    bounded(sender.close()).await;
}
