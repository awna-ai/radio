mod common;

use common::{Book, SHA, bounded};
use radio_link::{
    SecretKey,
    admit::{Limits, Standing},
    frame::{self, CONTROL_CAP},
    handler::NoHandlers,
    link::{Link, Local},
    room::{Incoming, IncomingStatus, RoomHome},
    wire::{self, RoomPost, RoomStatusEdit},
};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}
fn status_edit(line: Option<&str>) -> serde_json::Value {
    serde_json::json!({"type":"room_status", "edit": {
        "room":"garden", "id":"b".repeat(32), "author_kind":"helper",
        "author":"a member", "key":"work", "line":line, "expires":null,
        "sent":now(), "at":now()
    }})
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
    fixture_rooms(home, None, named, network, limits).await
}
async fn fixture_cache(
    cache: Option<Arc<dyn radio_link::room::RoomCache>>,
    named: bool,
    network: bool,
) -> Fixture {
    fixture_rooms(None, cache, named, network, Limits::default()).await
}
async fn fixture_rooms(
    home: Option<Arc<Fake>>,
    cache: Option<Arc<dyn radio_link::room::RoomCache>>,
    named: bool,
    network: bool,
    limits: Limits,
) -> Fixture {
    fixture_rooms_observed(home, cache, named, network, limits, None, false).await
}
/// Over the personal link of a computer that is marked as shared, or not.
async fn fixture_personal(cache: Arc<FakeCache>, shared_computer: bool) -> Fixture {
    let limits = Limits::default();
    fixture_rooms_observed(
        None,
        Some(cache),
        true,
        false,
        limits,
        None,
        shared_computer,
    )
    .await
}
async fn fixture_rooms_observed(
    home: Option<Arc<Fake>>,
    cache: Option<Arc<dyn radio_link::room::RoomCache>>,
    named: bool,
    network: bool,
    limits: Limits,
    observed: Option<Arc<std::sync::atomic::AtomicUsize>>,
    rooms_only: bool,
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
        room_cache: cache,
        rooms_only,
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
            observed,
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
            room_cache: None,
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

type StatusCall = (radio_link::EndpointId, String, String, RoomStatusEdit);

#[derive(Default)]
struct Fake {
    calls: std::sync::Mutex<Vec<Call>>,
    status_calls: std::sync::Mutex<Vec<StatusCall>>,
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

    fn status(&self, incoming: &IncomingStatus<'_>) -> Result<Option<u64>, &'static str> {
        self.status_calls.lock().unwrap().push((
            incoming.from,
            incoming.from_name.into(),
            incoming.network.into(),
            incoming.edit.clone(),
        ));
        match *self.refusal.lock().unwrap() {
            Some(reason) => Err(reason),
            // A clear stands for one that found no line; a set is numbered.
            None => Ok(incoming.edit.line.as_ref().map(|_| 18)),
        }
    }
}
struct NamedBook {
    book: Arc<Book>,
    named: bool,
    observed: Option<Arc<std::sync::atomic::AtomicUsize>>,
}
impl radio_link::admit::Admission for NamedBook {
    fn standing(&self, key: &radio_link::EndpointId) -> Standing {
        let standing = self.book.standing(key);
        if let Some(observed) = &self.observed {
            observed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        standing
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
async fn a_network_link_takes_room_posts_and_status_edits() {
    let fake = Arc::new(Fake::default());
    let (target, sender, connection, _, _) =
        fixture_home(Some(fake.clone()), true, true, Limits::default()).await;
    assert_reset(&connection, &push()).await;
    assert_eq!(
        request(&connection, &post()).await,
        Ok(serde_json::json!({"type":"posted", "seq":17}))
    );
    let mut malformed = status_edit(Some("busy"));
    malformed["edit"]["key"] = "".into();
    assert_reset(&connection, &malformed).await;
    assert_eq!(
        request(&connection, &status_edit(Some("busy"))).await,
        Ok(serde_json::json!({"type":"posted", "seq":18}))
    );
    {
        let calls = fake.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, sender.id());
        assert_eq!(calls[0].2, common::FLEET);
        let edits = fake.status_calls.lock().unwrap();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].0, sender.id());
        assert_eq!(edits[0].2, common::FLEET);
    }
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
    assert_eq!((wire::LINK_MAJOR, wire::LINK_MINOR), (1, 30));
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
            room_cache: None,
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

#[test]
fn cached_answers_round_trip_and_refuse_unknown_fields() {
    let value = serde_json::json!({"type":"cached", "through":17});
    let answer = serde_json::from_value::<radio_link::wire::Answer>(value.clone());
    assert!(answer.is_ok(), "a cached answer is part of the wire");
    assert_eq!(serde_json::to_value(answer.unwrap()).unwrap(), value);
    for value in [
        serde_json::json!({"type":"cached", "through":17, "extra":true}),
        serde_json::json!({"type":"cached"}),
        serde_json::json!({"type":"cached", "through":-1}),
    ] {
        assert!(serde_json::from_value::<radio_link::wire::Answer>(value).is_err());
    }
}

fn push() -> serde_json::Value {
    serde_json::json!({"type":"room_push", "push": {
        "room":"garden", "title":"A shared room", "created":1000,
        "after":0, "from_start":true,
        "messages":[{"seq":1,"kind":"post","author_host":"garden",
            "author_kind":"human","author":"a member","body":"hello",
            "sent_at":now(),"delivered_at":null}],
        "status":[], "at":now()
    }})
}

#[tokio::test]
async fn a_personal_link_without_a_room_cache_refuses() {
    let (target, sender, connection, _, _) = fixture().await;
    assert_eq!(
        request(&connection, &push()).await,
        Ok(serde_json::json!({"type":"refused", "reason":"no_room"})),
        "a valid push without a cache answers no_room"
    );
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[test]
fn push_frames_round_trip_and_hide_message_and_status_text() {
    let mut value = push();
    value["push"]["messages"][0]["body"] = "private message text".into();
    value["push"]["status"] = serde_json::json!([{
        "key":"progress", "line":"private status text", "set_by_kind":"human",
        "set_by":"a member", "set_at":1000,"expires_at":null
    }]);
    let request = serde_json::from_value::<wire::Request>(value.clone());
    assert!(request.is_ok(), "a room push is part of the wire");
    let request = request.unwrap();
    let debug = format!("{request:?}");
    assert!(!debug.contains("private message text"));
    assert!(!debug.contains("private status text"));
    assert_eq!(serde_json::to_value(request).unwrap(), value);
    for level in 0..3 {
        let mut invalid = value.clone();
        match level {
            0 => invalid["push"]["extra"] = true.into(),
            1 => invalid["push"]["messages"][0]["extra"] = true.into(),
            _ => invalid["push"]["status"][0]["extra"] = true.into(),
        }
        assert!(serde_json::from_value::<wire::Request>(invalid).is_err());
    }
}

type PushCall = (radio_link::EndpointId, String, String, wire::RoomPush);
type LiftedCall = (radio_link::EndpointId, String, wire::LiftedMessage);
type CheckCall = (radio_link::EndpointId, String, wire::RoomCheck);
type ModerationCall = (radio_link::EndpointId, String, wire::SharedModeration);
type SecretCall = (radio_link::EndpointId, String, wire::RoomSecret);
#[derive(Default)]
struct FakeCache {
    calls: std::sync::Mutex<Vec<PushCall>>,
    secrets: std::sync::Mutex<Vec<SecretCall>>,
    moderation: std::sync::Mutex<Vec<ModerationCall>>,
    checks: std::sync::Mutex<Vec<CheckCall>>,
    check_answer: std::sync::Mutex<Option<String>>,
    lifted: std::sync::Mutex<Vec<LiftedCall>>,
    refusal: std::sync::Mutex<Option<&'static str>>,
    pause: std::sync::atomic::AtomicBool,
}
impl radio_link::room::RoomCache for FakeCache {
    fn check(
        &self,
        incoming: &radio_link::room::IncomingCheck<'_>,
    ) -> Result<wire::Proof, &'static str> {
        self.checks.lock().unwrap().push((
            incoming.from,
            incoming.network.into(),
            incoming.check.clone(),
        ));
        if self.pause.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
        if let Some(reason) = *self.refusal.lock().unwrap() {
            return Err(reason);
        }
        Ok(wire::Proof(
            self.check_answer
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| "c".repeat(64)),
        ))
    }

    fn lifted(&self, incoming: &radio_link::room::IncomingLifted<'_>) -> Result<(), &'static str> {
        self.lifted.lock().unwrap().push((
            incoming.from,
            incoming.network.into(),
            incoming.message.clone(),
        ));
        if self.pause.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
        self.refusal.lock().unwrap().map_or(Ok(()), Err)
    }

    fn moderation(
        &self,
        incoming: &radio_link::room::IncomingModeration<'_>,
    ) -> Result<(), &'static str> {
        self.moderation.lock().unwrap().push((
            incoming.from,
            incoming.network.into(),
            incoming.moderation.clone(),
        ));
        self.refusal.lock().unwrap().map_or(Ok(()), Err)
    }

    fn secret(&self, incoming: &radio_link::room::IncomingSecret<'_>) -> Result<(), &'static str> {
        self.secrets.lock().unwrap().push((
            incoming.from,
            incoming.network.into(),
            incoming.secret.clone(),
        ));
        self.refusal.lock().unwrap().map_or(Ok(()), Err)
    }

    fn push(
        &self,
        incoming: &radio_link::room::IncomingPush<'_>,
    ) -> Result<radio_link::room::Cached, &'static str> {
        self.calls.lock().unwrap().push((
            incoming.from,
            incoming.from_name.into(),
            incoming.network.into(),
            incoming.push.clone(),
        ));
        if self.pause.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
        let held = radio_link::room::Cached {
            through: 17,
            participants: incoming.push.participants.as_ref().map(|_| 2),
        };
        self.refusal.lock().unwrap().map_or(Ok(held), Err)
    }
}

/// A push as a home sends it to a room's participant: keys, never a computer's name.
fn network_push() -> serde_json::Value {
    let mut value = push();
    value["push"]["messages"][0]["author_host"] = "a".repeat(64).into();
    value["push"]["participants"] =
        serde_json::json!({"after": 0, "keys": ["a".repeat(64), "b".repeat(64)]});
    value
}

#[tokio::test]
async fn a_network_link_takes_a_push_that_names_the_rooms_participants() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, connection, _, mut events) =
        fixture_cache(Some(fake.clone()), true, true).await;
    assert_eq!(
        request(&connection, &network_push()).await,
        Ok(serde_json::json!({"type":"cached", "through":17, "participants":2}))
    );
    {
        let calls = fake.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, sender.id());
        assert_eq!(calls[0].1, "orchard");
        assert_eq!(calls[0].2, common::FLEET);
    }
    common::empty(&mut events).await;
    bounded(target.close()).await;
    bounded(sender.close()).await;

    let (target, sender, connection, _, _) = fixture_cache(None, true, true).await;
    assert_eq!(
        request(&connection, &network_push()).await,
        Ok(serde_json::json!({"type":"refused", "reason":"no_room"})),
        "a computer that caches no network's rooms says so"
    );
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[test]
fn a_personal_push_names_no_participants_and_a_network_push_must() {
    let read = |value: &serde_json::Value| -> wire::RoomPush {
        serde_json::from_value(value["push"].clone()).unwrap()
    };
    let written = push();
    let personal = read(&written);
    assert!(wire::valid_room_push(&personal));
    assert!(!wire::valid_network_push(&personal));
    assert_eq!(
        serde_json::to_value(&personal).unwrap(),
        written["push"],
        "a personal push is written as it was before network pushes"
    );
    let network = read(&network_push());
    assert!(wire::valid_network_push(&network));
    assert!(!wire::valid_room_push(&network));

    let changed = |change: &dyn Fn(&mut wire::RoomPush, &mut wire::PushedParticipants)| {
        let mut push = network.clone();
        let mut people = push.participants.take().unwrap();
        change(&mut push, &mut people);
        push.participants = Some(people);
        wire::valid_network_push(&push)
    };
    let key = |i: usize| format!("{i:064x}");
    // A status line's own computer: a membership key on a network link, and nothing on a personal one.
    let set_by = |push: &wire::RoomPush, by: Option<String>| {
        let mut push = push.clone();
        push.status = vec![wire::PushedStatus {
            key: "work".into(),
            line: "ready".into(),
            set_by_kind: "helper".into(),
            set_by: "wren".into(),
            set_at: 1,
            expires_at: None,
            set_by_key: by,
        }];
        push
    };
    assert!(wire::valid_network_push(&set_by(&network, Some(key(7)))));
    assert!(wire::valid_network_push(&set_by(&network, None)));
    for by in [
        String::new(),
        "orchard".into(),
        key(7) + "0",
        "A".repeat(64),
    ] {
        assert!(
            !wire::valid_network_push(&set_by(&network, Some(by.clone()))),
            "{by}"
        );
    }
    // The other network of a shared room: only on a network link too.
    let shared = |push: &wire::RoomPush, network: &str, ended: Vec<String>| {
        let mut push = push.clone();
        push.shared = Some(wire::PushedShare {
            network: network.into(),
            theirs: true,
            ended,
        });
        push
    };
    for ended in [vec![], vec![key(7)], (0..180).map(key).collect()] {
        let push = shared(&network, &key(1), ended);
        assert!(wire::valid_network_push(&push));
    }
    for (other, ended) in [
        ("orchard".to_owned(), vec![]),
        ("A".repeat(64), vec![]),
        (key(1), vec!["cedar".to_owned()]),
        (key(1), (0..181).map(key).collect()),
    ] {
        let push = shared(&network, &other, ended);
        assert!(!wire::valid_network_push(&push), "{other}");
    }
    assert!(!wire::valid_room_push(&shared(&personal, &key(1), vec![])));
    // The personal link takes that one as well as the person's own rooms, and no other network's.
    let shared_room = shared(&network, &key(1), vec![key(7)]);
    assert!(wire::valid_personal_push(&shared_room));
    assert!(wire::valid_personal_push(&personal));
    assert!(!wire::valid_personal_push(&network));
    assert!(!wire::valid_personal_push(&shared(
        &personal,
        &key(1),
        vec![]
    )));
    let malformed = shared(&network, "orchard", vec![]);
    assert!(!wire::valid_personal_push(&malformed));
    assert!(wire::valid_room_push(&set_by(&personal, None)));
    assert!(!wire::valid_room_push(&set_by(&personal, Some(key(7)))));
    assert!(changed(&|push, _| push.messages.clear()), "people alone");
    assert!(changed(&|_, people| people.keys.clear()), "messages alone");
    assert!(changed(
        &|_, people| people.keys = (0..128).map(key).collect()
    ));
    assert!(
        changed(&|_, people| people.after = 998),
        "up to the room's cap"
    );
    for (what, taken) in [
        (
            "nothing",
            changed(&|push, people| {
                push.messages.clear();
                people.keys.clear();
            }),
        ),
        (
            "129 people",
            changed(&|_, people| people.keys = (0..129).map(key).collect()),
        ),
        ("past the cap", changed(&|_, people| people.after = 999)),
        ("an overflow", changed(&|_, people| people.after = u64::MAX)),
        (
            "a name for a key",
            changed(&|_, people| people.keys[0] = "garden".into()),
        ),
        (
            "an uppercase key",
            changed(&|_, people| people.keys[0] = "A".repeat(64)),
        ),
        (
            "a computer's name as author",
            changed(&|push, _| push.messages[0].author_host = "garden".into()),
        ),
        ("a gap", changed(&|push, _| push.messages[0].seq = 2)),
    ] {
        assert!(!taken, "{what}");
    }
}

#[tokio::test]
async fn accepted_room_push_uses_admission_and_emits_no_event() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, connection, _, mut events) =
        fixture_cache(Some(fake.clone()), true, false).await;
    assert_eq!(
        request(&connection, &push()).await,
        Ok(serde_json::json!({"type":"cached", "through":17})),
        "an accepted push reaches the cache and answers its contiguous position"
    );
    {
        let calls = fake.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, sender.id());
        assert_eq!(calls[0].1, "orchard");
        assert_eq!(calls[0].2, common::FLEET);
        assert_eq!(calls[0].3.messages[0].body, "hello");
    }
    common::empty(&mut events).await;
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn room_push_client_maps_cached_and_refusal_phrases() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, _, _, _) = fixture_cache(Some(fake.clone()), true, false).await;
    let peer = bounded(sender.dial(target.id(), &target.addrs()))
        .await
        .unwrap();
    let value: wire::RoomPush = serde_json::from_value(push()["push"].clone()).unwrap();
    assert_eq!(
        bounded(peer.send_room_push(&value)).await,
        Ok(radio_link::room::Cached {
            through: 17,
            participants: None,
        }),
        "the push client returns the member's cached position"
    );
    for reason in [
        wire::NO_ROOM,
        wire::ROOM_HELD,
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
        assert_eq!(bounded(peer.send_room_push(&value)).await, Err(reason));
    }
    *fake.refusal.lock().unwrap() = Some("unknown");
    assert_eq!(
        bounded(peer.send_room_push(&value)).await,
        Err(wire::BAD_REPLY)
    );
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

/// A push of a room shared with a linked network, whose one participant wrote its message.
fn shared_push(room: &str) -> wire::RoomPush {
    let mut push: wire::RoomPush = serde_json::from_value(push()["push"].clone()).unwrap();
    let author = "7".repeat(64);
    push.room = room.into();
    push.messages[0].author_host = author.clone();
    push.messages[0].author_kind = "helper".into();
    push.participants = Some(wire::PushedParticipants {
        after: 0,
        keys: vec![author],
    });
    push.shared = Some(wire::PushedShare {
        network: "ab".repeat(32),
        theirs: true,
        ended: vec![],
    });
    push
}

#[tokio::test]
async fn the_personal_link_takes_a_shared_rooms_push_and_no_other_with_participants() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, _, _, _events) = fixture_cache(Some(fake.clone()), true, false).await;
    let peer = bounded(sender.dial(target.id(), &target.addrs()))
        .await
        .unwrap();
    let mut push = shared_push("garden");
    let taken = bounded(peer.send_room_push(&push)).await;
    assert_eq!(taken.map(|cached| cached.through), Ok(17));
    let reached = || {
        let calls = fake.calls.lock().unwrap();
        calls
            .iter()
            .map(|call| call.3.shared.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(reached(), [push.shared.take()]);
    let reset = "the computer did not answer";
    assert_eq!(bounded(peer.send_room_push(&push)).await, Err(reset));
    assert_eq!(reached().len(), 1);
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

/// A computer of the person's whose Radio is at this link minor and says yes to everything, with what it
/// is asked.
async fn answers_at(
    sender: &Link,
    own_book: &Book,
    minor: u32,
) -> (
    radio_link::link::Peer,
    tokio::sync::mpsc::UnboundedReceiver<serde_json::Value>,
    tokio::task::JoinHandle<()>,
) {
    let book = Book::new();
    book.set(sender.id(), Standing::Accepted);
    let older = bounded(radio_link::endpoint::bind(
        SecretKey::generate(),
        &["127.0.0.1:0".parse().unwrap()],
        Arc::new(radio_link::admit::Gate::new(book, Limits::default())),
    ))
    .await
    .unwrap();
    let (id, addrs) = (older.id(), older.bound_sockets());
    own_book.set(id, Standing::Accepted);
    let (noted, asked) = tokio::sync::mpsc::unbounded_channel();
    let serving = tokio::spawn(async move {
        let connection = older.accept().await.unwrap().await.unwrap();
        while let Ok((mut send, mut recv)) = connection.accept_bi().await {
            let request: serde_json::Value = frame::read(&mut recv, CONTROL_CAP).await.unwrap();
            let answer = match request["type"].as_str().unwrap() {
                "hello" => {
                    let mut hello = common::hello();
                    hello.protocol.minor = minor;
                    wire::Answer::Hello { hello }
                }
                _ => wire::Answer::Ok,
            };
            noted.send(request["type"].clone()).unwrap();
            frame::write(&mut send, &answer, CONTROL_CAP).await.unwrap();
            send.finish().unwrap();
        }
    });
    let peer = bounded(sender.dial(id, &addrs)).await.unwrap();
    (peer, asked, serving)
}

/// It would reset such a push, and with it hold up the rooms after it.
#[tokio::test]
async fn an_older_radio_on_the_personal_link_is_sent_nothing_of_a_shared_room() {
    for (minor, takes) in [(25, false), (26, true)] {
        let own_book = Book::new();
        let (sender, _events) = common::bind(own_book.clone(), Limits::default()).await;
        let (peer, mut asked, serving) = answers_at(&sender, &own_book, minor).await;
        let pushed = bounded(peer.send_room_push(&shared_push("garden"))).await;
        assert_eq!(pushed == Err(wire::BAD_POST), !takes, "minor {minor}");
        let founder = SecretKey::generate();
        let subject = founder.public().to_string();
        let card = radio_link::member_card::sign_card("ab".repeat(32), subject, 1.0, &founder);
        let handed = bounded(peer.send_member_cards(&[card])).await;
        assert_eq!(handed.is_ok(), takes, "minor {minor}");
        let mut sent = vec![];
        while let Ok(request) = asked.try_recv() {
            sent.push(request.as_str().unwrap().to_owned());
        }
        sent.retain(|request| request != "hello");
        let expected: &[&str] = if takes {
            &["room_push", "member_cards"]
        } else {
            &[]
        };
        assert_eq!(sent, expected, "minor {minor}");
        serving.abort();
        bounded(sender.close()).await;
    }
}

#[tokio::test]
async fn room_push_clock_and_missing_name_are_checked_before_the_cache() {
    for named in [true, false] {
        let fake = Arc::new(FakeCache::default());
        let (target, sender, connection, _, _) =
            fixture_cache(Some(fake.clone()), named, false).await;
        let mut old = push();
        old["push"]["at"] = (now() - 121_000).into();
        assert_eq!(
            request(&connection, &old).await,
            Ok(serde_json::json!({"type":"refused","reason":"clock"})),
            "an old push answers clock before consulting the cache"
        );
        let mut future = push();
        future["push"]["at"] = (now() + 121_000).into();
        assert_eq!(
            request(&connection, &future).await,
            Ok(serde_json::json!({"type":"refused","reason":"clock"}))
        );
        if !named {
            assert_eq!(
                request(&connection, &push()).await,
                Ok(serde_json::json!({"type":"refused","reason":"no_room"}))
            );
        }
        assert!(fake.calls.lock().unwrap().is_empty());
        bounded(target.close()).await;
        bounded(sender.close()).await;
    }
}

#[test]
fn malformed_room_push_shapes_are_rejected() {
    let valid: wire::RoomPush = serde_json::from_value(push()["push"].clone()).unwrap();
    assert!(wire::valid_room_push(&valid));
    let mut cases = Vec::new();
    let mut bad = valid.clone();
    bad.messages[0].seq = 2;
    cases.push(bad);
    let mut bad = valid.clone();
    bad.messages = (1..=33)
        .map(|seq| wire::PushedMessage {
            seq,
            ..valid.messages[0].clone()
        })
        .collect();
    cases.push(bad);
    let mut bad = valid.clone();
    bad.messages[0].body = "x".repeat(4097);
    cases.push(bad);
    let mut bad = valid.clone();
    bad.status = (0..21)
        .map(|index| wire::PushedStatus {
            key: format!("key-{index}"),
            line: "busy".into(),
            set_by_kind: "human".into(),
            set_by: "a member".into(),
            set_at: 1,
            expires_at: None,
            set_by_key: None,
        })
        .collect();
    cases.push(bad);
    let mut bad = valid.clone();
    bad.room = "x".repeat(65);
    cases.push(bad);
    let mut bad = valid.clone();
    bad.after = u64::MAX;
    bad.messages[0].seq = 0;
    cases.push(bad);
    let mut bad = valid.clone();
    bad.messages.clear();
    cases.push(bad);
    for (field, text) in [
        ("kind", "unknown".into()),
        ("author_host", String::new()),
        ("author_host", "x".repeat(65)),
        ("author_kind", String::new()),
        ("author_kind", "x".repeat(41)),
        ("author", String::new()),
        ("author", "x".repeat(65)),
        ("body", String::new()),
        ("body", "😀".repeat(1025)),
    ] {
        let mut value = push()["push"].clone();
        value["messages"][0][field] = text.into();
        cases.push(serde_json::from_value(value).unwrap());
    }
    for (field, text) in [
        ("key", String::new()),
        ("key", "x".repeat(41)),
        ("key", "a/b".into()),
        ("line", String::new()),
        ("line", "x".repeat(801)),
        ("set_by_kind", String::new()),
        ("set_by_kind", "x".repeat(41)),
        ("set_by", String::new()),
        ("set_by", "x".repeat(65)),
    ] {
        let mut value = push()["push"].clone();
        value["status"] = serde_json::json!([{
            "key":"progress","line":"busy","set_by_kind":"human",
            "set_by":"a member","set_at":1,"expires_at":null
        }]);
        value["status"][0][field] = text.into();
        cases.push(serde_json::from_value(value).unwrap());
    }
    for (field, text) in [
        ("room", "a/b".into()),
        ("room", String::new()),
        ("title", String::new()),
        ("title", "x".repeat(484)),
    ] {
        let mut value = push()["push"].clone();
        value[field] = text.into();
        cases.push(serde_json::from_value(value).unwrap());
    }
    let actual: Vec<_> = cases.iter().map(wire::valid_room_push).collect();
    assert_eq!(
        actual,
        vec![false; cases.len()],
        "gap, count, body, status, room, overflow and empty pushes must be rejected"
    );
}

#[tokio::test]
async fn revoked_members_and_pushes_for_the_other_kind_of_link_never_reach_the_room_cache() {
    for network in [false, true] {
        let fake = Arc::new(FakeCache::default());
        let (target, sender, connection, book, _) =
            fixture_cache(Some(fake.clone()), true, network).await;
        let (own, other) = if network {
            (network_push(), push())
        } else {
            (push(), network_push())
        };
        assert_reset(&connection, &other).await;
        book.set(sender.id(), Standing::Refused);
        assert!(request(&connection, &own).await.is_err());
        common::closed(&connection, radio_link::link::REFUSED).await;
        assert!(fake.calls.lock().unwrap().is_empty());
        bounded(target.close()).await;
        bounded(sender.close()).await;
    }
}

#[tokio::test]
async fn malformed_room_pushes_reset_without_reaching_the_cache() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, connection, _, _) = fixture_cache(Some(fake.clone()), true, false).await;
    let mut cases = Vec::new();
    let mut bad = push();
    bad["push"]["messages"][0]["seq"] = 2.into();
    cases.push(bad);
    let mut bad = push();
    bad["push"]["messages"] = serde_json::json!(
        (1..=33)
            .map(|seq| {
                let mut value = push()["push"]["messages"][0].clone();
                value["seq"] = seq.into();
                value
            })
            .collect::<Vec<_>>()
    );
    cases.push(bad);
    let mut bad = push();
    bad["push"]["messages"][0]["body"] = "x".repeat(4097).into();
    cases.push(bad);
    let mut bad = push();
    bad["push"]["status"] = serde_json::json!(
        (0..21)
            .map(|index| serde_json::json!({
                "key":format!("key-{index}"),"line":"busy","set_by_kind":"human",
                "set_by":"a member","set_at":1,"expires_at":null
            }))
            .collect::<Vec<_>>()
    );
    cases.push(bad);
    let mut bad = push();
    bad["push"]["room"] = "x".repeat(65).into();
    cases.push(bad);
    for nested in [false, true] {
        let mut bad = push();
        if nested {
            bad["push"]["messages"][0]["extra"] = true.into();
        } else {
            bad["push"]["extra"] = true.into();
        }
        cases.push(bad);
    }
    let mut bad = push();
    bad["push"]["status"] = serde_json::json!([{
        "key":"progress","line":"busy","set_by_kind":"human","set_by":"a member",
        "set_at":1,"expires_at":null,"extra":true
    }]);
    cases.push(bad);
    for bad in cases {
        assert_reset(&connection, &bad).await;
    }
    assert!(fake.calls.lock().unwrap().is_empty());
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn a_member_revoked_while_the_cache_runs_gets_no_answer() {
    let fake = Arc::new(FakeCache::default());
    fake.pause.store(true, std::sync::atomic::Ordering::SeqCst);
    let (target, sender, connection, book, _) =
        fixture_cache(Some(fake.clone()), true, false).await;
    let attempt_connection = connection.clone();
    let attempt = tokio::spawn(async move { request(&attempt_connection, &push()).await });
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
fn room_push_shape_limits_are_inclusive() {
    let mut valid: wire::RoomPush = serde_json::from_value(push()["push"].clone()).unwrap();
    valid.room = "x".repeat(64);
    valid.title = format!("{}…", "😀".repeat(120));
    valid.messages[0].author_host = "x".repeat(64);
    valid.messages[0].author_kind = "x".repeat(40);
    valid.messages[0].author = "x".repeat(64);
    valid.messages[0].body = "😀".repeat(1024);
    valid.messages = (1..=32)
        .map(|seq| wire::PushedMessage {
            seq,
            ..valid.messages[0].clone()
        })
        .collect();
    valid.status = (0..20)
        .map(|_| wire::PushedStatus {
            key: "x".repeat(40),
            line: "😀".repeat(200),
            set_by_kind: "x".repeat(40),
            set_by: "x".repeat(64),
            set_at: 1,
            expires_at: None,
            set_by_key: None,
        })
        .collect();
    assert!(wire::valid_room_push(&valid));
}

#[test]
fn room_push_names_are_capped_in_characters_like_the_store() {
    let mut valid: wire::RoomPush = serde_json::from_value(push()["push"].clone()).unwrap();
    valid.messages[0].author = "😀".repeat(64);
    valid.status = vec![wire::PushedStatus {
        key: "work".into(),
        line: "Ready".into(),
        set_by_kind: "human".into(),
        set_by: "😀".repeat(64),
        set_at: 1,
        expires_at: None,
        set_by_key: None,
    }];
    assert!(
        wire::valid_room_push(&valid),
        "a name the home's store accepts must reach its members"
    );
    let mut long_author = valid.clone();
    long_author.messages[0].author = "😀".repeat(65);
    let mut long_setter = valid.clone();
    long_setter.status[0].set_by = "😀".repeat(65);
    assert!(!wire::valid_room_push(&long_author));
    assert!(!wire::valid_room_push(&long_setter));
}

#[tokio::test]
async fn an_accepted_room_status_edit_uses_admission_and_answers_its_event() {
    let fake = Arc::new(Fake::default());
    let (target, sender, connection, _, mut events) =
        fixture_home(Some(fake.clone()), true, false, Limits::default()).await;
    assert_eq!(
        request(&connection, &status_edit(Some("Ready"))).await,
        Ok(serde_json::json!({"type":"posted", "seq":18}))
    );
    assert_eq!(
        request(&connection, &status_edit(None)).await,
        Ok(serde_json::json!({"type":"ok"}))
    );
    {
        let calls = fake.status_calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].0, sender.id());
        assert_eq!(calls[0].1, "orchard");
        assert_eq!(calls[0].2, common::FLEET);
        assert_eq!(calls[0].3.line.as_deref(), Some("Ready"));
        assert_eq!(calls[1].3.line, None);
    }
    assert!(fake.calls.lock().unwrap().is_empty());
    common::empty(&mut events).await;
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn malformed_room_status_edits_never_reach_the_home_on_either_link() {
    for network in [false, true] {
        let fake = Arc::new(Fake::default());
        let (target, sender, connection, _, _) =
            fixture_home(Some(fake.clone()), true, network, Limits::default()).await;
        for (field, value) in [
            ("key", serde_json::json!("")),
            ("key", serde_json::json!("k".repeat(161))),
            ("line", serde_json::json!("")),
            ("line", serde_json::json!("x".repeat(801))),
            ("id", serde_json::json!("a".repeat(31))),
            ("author", serde_json::json!("x".repeat(65))),
            ("extra", serde_json::json!(true)),
        ] {
            let mut invalid = status_edit(Some("Ready"));
            invalid["edit"][field] = value;
            assert_reset(&connection, &invalid).await;
        }
        let mut expiring_clear = status_edit(None);
        expiring_clear["edit"]["expires"] = (now() + 60_000).into();
        assert_reset(&connection, &expiring_clear).await;
        for (field, value, reason) in [
            ("at", now() - 121_000, "clock"),
            ("sent", now() - 25 * 60 * 60 * 1000 - 1000, "too_old"),
        ] {
            let mut late = status_edit(Some("Ready"));
            late["edit"][field] = value.into();
            assert_eq!(
                request(&connection, &late).await,
                Ok(serde_json::json!({"type":"refused", "reason":reason}))
            );
        }
        assert!(fake.status_calls.lock().unwrap().is_empty());
        bounded(target.close()).await;
        bounded(sender.close()).await;
    }
}

#[tokio::test]
async fn the_room_client_maps_status_answers() {
    let fake = Arc::new(Fake::default());
    let (target, sender, _, _, _) =
        fixture_home(Some(fake.clone()), true, false, Limits::default()).await;
    let peer = bounded(sender.dial(target.id(), &target.addrs()))
        .await
        .unwrap();
    let set: RoomStatusEdit =
        serde_json::from_value(status_edit(Some("Ready"))["edit"].clone()).unwrap();
    let clear: RoomStatusEdit = serde_json::from_value(status_edit(None)["edit"].clone()).unwrap();
    assert_eq!(bounded(peer.send_room_status(&set)).await, Ok(Some(18)));
    assert_eq!(bounded(peer.send_room_status(&clear)).await, Ok(None));
    for reason in [wire::NO_ROOM, wire::BAD_POST, wire::ROOM_STORE] {
        *fake.refusal.lock().unwrap() = Some(reason);
        assert_eq!(bounded(peer.send_room_status(&set)).await, Err(reason));
    }
    *fake.refusal.lock().unwrap() = Some("unknown");
    assert_eq!(
        bounded(peer.send_room_status(&set)).await,
        Err(wire::BAD_REPLY)
    );
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

fn secret_frame() -> serde_json::Value {
    serde_json::json!({"type":"room_secret", "secret":{"room":"garden-1", "secret":"b".repeat(64), "removed":[1]}})
}

#[tokio::test]
async fn a_network_room_secret_uses_the_authenticated_sender_and_network() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, connection, _, mut events) =
        fixture_cache(Some(fake.clone()), true, true).await;
    assert_eq!(
        request(&connection, &secret_frame()).await,
        Ok(serde_json::json!({"type":"ok"}))
    );
    {
        let calls = fake.secrets.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, sender.id());
        assert_eq!(calls[0].1, common::FLEET);
        assert_eq!(calls[0].2.room, "garden-1");
        assert_eq!(calls[0].2.secret, "b".repeat(64));
        assert_eq!(calls[0].2.removed, vec![1]);
    }
    common::empty(&mut events).await;
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn room_secrets_without_a_cache_or_admission_name_are_refused() {
    for (cache, named) in [(false, true), (true, false)] {
        let fake = Arc::new(FakeCache::default());
        let (target, sender, connection, _, _) = fixture_cache(
            cache.then(|| fake.clone() as Arc<dyn radio_link::room::RoomCache>),
            named,
            true,
        )
        .await;
        assert_eq!(
            request(&connection, &secret_frame()).await,
            Ok(serde_json::json!({"type":"refused", "reason":"no_room"}))
        );
        assert!(fake.secrets.lock().unwrap().is_empty());
        bounded(target.close()).await;
        bounded(sender.close()).await;
    }
}

#[tokio::test]
async fn malformed_room_secrets_reset_without_calling_the_cache() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, connection, _, _) = fixture_cache(Some(fake.clone()), true, true).await;
    for (field, value) in [
        ("secret", "B".repeat(64)),
        ("secret", "b".repeat(63)),
        ("room", "garden/1".into()),
    ] {
        let mut invalid = secret_frame();
        invalid["secret"][field] = value.into();
        assert_reset(&connection, &invalid).await;
    }
    for removed in [
        vec![0],
        vec![1, 1],
        vec![2, 1],
        vec![wire::ROOM_PARTICIPANTS],
    ] {
        let mut invalid = secret_frame();
        invalid["secret"]["removed"] = serde_json::json!(removed);
        assert_reset(&connection, &invalid).await;
    }
    let mut missing = secret_frame();
    missing["secret"].as_object_mut().unwrap().remove("removed");
    assert_reset(&connection, &missing).await;
    assert!(fake.secrets.lock().unwrap().is_empty());
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn the_room_secret_client_maps_success_and_refusals() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, _, _, _) = fixture_cache(Some(fake.clone()), true, true).await;
    let peer = bounded(sender.dial(target.id(), &target.addrs()))
        .await
        .unwrap();
    let secret: wire::RoomSecret =
        serde_json::from_value(secret_frame()["secret"].clone()).unwrap();
    assert_eq!(bounded(peer.send_room_secret(&secret)).await, Ok(()));
    for reason in [wire::NO_ROOM, wire::BAD_POST, wire::ROOM_STORE] {
        *fake.refusal.lock().unwrap() = Some(reason);
        assert_eq!(bounded(peer.send_room_secret(&secret)).await, Err(reason));
    }
    *fake.refusal.lock().unwrap() = Some("unknown");
    assert_eq!(
        bounded(peer.send_room_secret(&secret)).await,
        Err(wire::BAD_REPLY)
    );
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

/// A hide in a shared room, as its home hands it over; whether the signature is good is the cache's to say.
fn moderation_frame() -> serde_json::Value {
    serde_json::json!({"type":"shared_moderation", "moderation":{"room":"garden-1", "records":[{
        "body":{"network":"a".repeat(64), "signer":"b".repeat(64), "nonce":"c".repeat(32),
            "act":{"kind":"hide", "room":"d".repeat(64), "seq":7, "message":"e".repeat(64)}},
        "signature":"f".repeat(128)
    }], "undone":["1".repeat(64)]}})
}

#[tokio::test]
async fn a_shared_rooms_records_reach_the_cache_with_the_authenticated_sender_and_network() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, connection, _, mut events) =
        fixture_cache(Some(fake.clone()), true, true).await;
    assert_eq!(
        request(&connection, &moderation_frame()).await,
        Ok(serde_json::json!({"type":"ok"}))
    );
    {
        let calls = fake.moderation.lock().unwrap();
        let [(from, network, moderation)] = &calls[..] else {
            panic!("not one call: {}", calls.len())
        };
        assert_eq!((*from, network.as_str()), (sender.id(), common::FLEET));
        let sent = serde_json::to_value(moderation).unwrap();
        assert_eq!(sent, moderation_frame()["moderation"]);
    }
    common::empty(&mut events).await;
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn shared_records_are_refused_when_malformed_and_without_a_cache() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, connection, _, _) = fixture_cache(Some(fake.clone()), true, true).await;
    let mut room = moderation_frame();
    room["moderation"]["room"] = "garden/1".into();
    let mut none = moderation_frame();
    none["moderation"]["records"] = serde_json::json!([]);
    none["moderation"]["undone"] = serde_json::json!([]);
    let mut id = moderation_frame();
    id["moderation"]["undone"] = serde_json::json!(["1".repeat(63)]);
    let mut many = moderation_frame();
    let record = many["moderation"]["records"][0].clone();
    many["moderation"]["records"] = serde_json::json!(vec![record; wire::SHARED_RECORDS_MAX + 1]);
    for invalid in [room, none, id, many] {
        assert_reset(&connection, &invalid).await;
    }
    bounded(target.close()).await;
    bounded(sender.close()).await;

    for (cache, named) in [(false, true), (true, false)] {
        let (target, sender, connection, _, _) = fixture_cache(
            cache.then(|| fake.clone() as Arc<dyn radio_link::room::RoomCache>),
            named,
            true,
        )
        .await;
        assert_eq!(
            request(&connection, &moderation_frame()).await,
            Ok(serde_json::json!({"type":"refused", "reason":"no_room"}))
        );
        bounded(target.close()).await;
        bounded(sender.close()).await;
    }
    assert!(fake.moderation.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_shared_records_client_maps_success_and_refusals() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, _, _, _events) = fixture_cache(Some(fake.clone()), true, true).await;
    let peer = bounded(sender.dial(target.id(), &target.addrs()))
        .await
        .unwrap();
    let records: wire::SharedModeration =
        serde_json::from_value(moderation_frame()["moderation"].clone()).unwrap();
    assert_eq!(bounded(peer.send_shared_moderation(&records)).await, Ok(()));
    for reason in [
        wire::NOT_KEPT,
        wire::NO_ROOM,
        wire::BAD_POST,
        wire::ROOM_STORE,
    ] {
        *fake.refusal.lock().unwrap() = Some(reason);
        let answer = bounded(peer.send_shared_moderation(&records)).await;
        assert_eq!(answer, Err(reason));
    }
    *fake.refusal.lock().unwrap() = Some("unknown");
    let answer = bounded(peer.send_shared_moderation(&records)).await;
    assert_eq!(answer, Err(wire::BAD_REPLY));
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

fn lifted_frame() -> serde_json::Value {
    serde_json::json!({"type":"lifted", "message":{
        "room":"garden-1", "seq":7, "author_kind":"helper", "author":"wren", "body":"hello"
    }})
}

#[tokio::test]
async fn a_lifted_message_uses_the_authenticated_sender_and_network() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, connection, _, mut events) =
        fixture_cache(Some(fake.clone()), true, true).await;
    assert_eq!(
        request(&connection, &lifted_frame()).await,
        Ok(serde_json::json!({"type":"ok"}))
    );
    {
        let calls = fake.lifted.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, sender.id());
        assert_eq!(calls[0].1, common::FLEET);
        assert_eq!(calls[0].2.room, "garden-1");
        assert_eq!(calls[0].2.body, "hello");
    }
    common::empty(&mut events).await;
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn lifted_messages_without_a_cache_or_admission_name_are_refused() {
    for (cache, named) in [(false, true), (true, false)] {
        let fake = Arc::new(FakeCache::default());
        let (target, sender, connection, _, _) = fixture_cache(
            cache.then(|| fake.clone() as Arc<dyn radio_link::room::RoomCache>),
            named,
            true,
        )
        .await;
        assert_eq!(
            request(&connection, &lifted_frame()).await,
            Ok(serde_json::json!({"type":"refused", "reason":"no_room"}))
        );
        assert!(fake.lifted.lock().unwrap().is_empty());
        bounded(target.close()).await;
        bounded(sender.close()).await;
    }
}

#[tokio::test]
async fn malformed_lifted_messages_reset_without_calling_the_cache() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, connection, _, _) = fixture_cache(Some(fake.clone()), true, true).await;
    for (field, value) in [
        ("room", serde_json::json!("garden/1")),
        ("seq", serde_json::json!(0)),
        ("author_kind", serde_json::json!("human")),
        ("author", serde_json::json!("")),
        ("body", serde_json::json!("x".repeat(4097))),
    ] {
        let mut invalid = lifted_frame();
        invalid["message"][field] = value;
        assert_reset(&connection, &invalid).await;
    }
    assert!(fake.lifted.lock().unwrap().is_empty());
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn the_lifted_client_maps_success_and_refusals() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, _, _, _) = fixture_cache(Some(fake.clone()), true, true).await;
    let peer = bounded(sender.dial(target.id(), &target.addrs()))
        .await
        .unwrap();
    let message: wire::LiftedMessage =
        serde_json::from_value(lifted_frame()["message"].clone()).unwrap();
    assert_eq!(bounded(peer.send_lifted(&message)).await, Ok(()));
    for reason in [wire::NO_ROOM, wire::BAD_POST, wire::ROOM_STORE] {
        *fake.refusal.lock().unwrap() = Some(reason);
        assert_eq!(bounded(peer.send_lifted(&message)).await, Err(reason));
    }
    *fake.refusal.lock().unwrap() = Some("unknown");
    assert_eq!(
        bounded(peer.send_lifted(&message)).await,
        Err(wire::BAD_REPLY)
    );
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn the_default_room_cache_refuses_lifted_messages() {
    struct DefaultCache;
    impl radio_link::room::RoomCache for DefaultCache {
        fn push(
            &self,
            _incoming: &radio_link::room::IncomingPush<'_>,
        ) -> Result<radio_link::room::Cached, &'static str> {
            Err(wire::NO_ROOM)
        }
    }
    let (target, sender, connection, _, _) =
        fixture_cache(Some(Arc::new(DefaultCache)), true, true).await;
    assert_eq!(
        request(&connection, &lifted_frame()).await,
        Ok(serde_json::json!({"type":"refused", "reason":"no_room"}))
    );
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn a_member_revoked_before_a_lifted_message_never_reaches_the_cache() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, connection, book, _) = fixture_cache(Some(fake.clone()), true, true).await;
    book.set(sender.id(), Standing::Refused);
    assert!(request(&connection, &lifted_frame()).await.is_err());
    common::closed(&connection, radio_link::link::REFUSED).await;
    assert!(fake.lifted.lock().unwrap().is_empty());
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn a_member_revoked_while_the_lifted_cache_runs_gets_no_answer() {
    let fake = Arc::new(FakeCache::default());
    fake.pause.store(true, std::sync::atomic::Ordering::SeqCst);
    let (target, sender, connection, book, _) = fixture_cache(Some(fake.clone()), true, true).await;
    let attempt_connection = connection.clone();
    let attempt = tokio::spawn(async move { request(&attempt_connection, &lifted_frame()).await });
    bounded(async {
        while fake.lifted.lock().unwrap().is_empty() {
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

fn check_frame() -> serde_json::Value {
    serde_json::json!({"type":"room_check", "check":{"room":"garden-1", "home":"a".repeat(64), "proof":"b".repeat(64)}})
}

#[tokio::test]
async fn a_network_room_check_uses_the_authenticated_sender_and_network() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, connection, _, mut events) =
        fixture_cache(Some(fake.clone()), true, true).await;
    assert!(
        request(&connection, &check_frame()).await
            == Ok(serde_json::json!({"type":"room_check", "proof":"c".repeat(64)}))
    );
    {
        let calls = fake.checks.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, sender.id());
        assert_eq!(calls[0].1, common::FLEET);
        assert!(calls[0].2 == serde_json::from_value(check_frame()["check"].clone()).unwrap());
    }
    common::empty(&mut events).await;
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

/// What the personal link takes of a room shared with a linked network, besides its pushes.
fn of_a_shared_room() -> [serde_json::Value; 4] {
    [
        secret_frame(),
        lifted_frame(),
        moderation_frame(),
        check_frame(),
    ]
}

impl FakeCache {
    /// How many of each of [`of_a_shared_room`] came, and over which network's link.
    fn took(&self) -> (Vec<usize>, Vec<String>) {
        let secrets = self.secrets.lock().unwrap();
        let lifted = self.lifted.lock().unwrap();
        let moderation = self.moderation.lock().unwrap();
        let checks = self.checks.lock().unwrap();
        let counts = [secrets.len(), lifted.len(), moderation.len(), checks.len()];
        let over = (secrets.iter().map(|call| &call.1))
            .chain(lifted.iter().map(|call| &call.1))
            .chain(moderation.iter().map(|call| &call.1))
            .chain(checks.iter().map(|call| &call.1));
        (counts.into(), over.cloned().collect())
    }
}

/// Which room it is for is asked by the cache. A shared computer takes none of them, whatever its cache.
#[tokio::test]
async fn a_personal_link_takes_what_a_shared_room_needs_but_a_shared_computers() {
    for shared_computer in [false, true] {
        let fake = Arc::new(FakeCache::default());
        let (target, sender, connection, _, _) =
            fixture_personal(fake.clone(), shared_computer).await;
        for frame in of_a_shared_room() {
            if shared_computer {
                assert_reset(&connection, &frame).await;
                continue;
            }
            let answer = request(&connection, &frame).await.unwrap();
            let expected = match frame["type"].as_str().unwrap() {
                "room_check" => "room_check",
                _ => "ok",
            };
            assert_eq!(answer["type"], expected, "{}", frame["type"]);
        }
        let nth = usize::from(!shared_computer);
        let over = vec![common::FLEET.to_owned(); 4 * nth];
        assert_eq!(fake.took(), (vec![nth; 4], over));
        bounded(target.close()).await;
        bounded(sender.close()).await;
    }
}

/// It would reset each of them.
#[tokio::test]
async fn an_older_radio_on_the_personal_link_is_sent_nothing_else_of_a_shared_room() {
    for (minor, takes) in [(29, false), (30, true)] {
        let own_book = Book::new();
        let (sender, _events) = common::bind(own_book.clone(), Limits::default()).await;
        let (peer, mut asked, serving) = answers_at(&sender, &own_book, minor).await;
        let [secret, lifted, moderation, check] = of_a_shared_room();
        let secret = serde_json::from_value(secret["secret"].clone()).unwrap();
        let mut message: wire::LiftedMessage =
            serde_json::from_value(lifted["message"].clone()).unwrap();
        message.quote = Some("{\"v\":1}".into());
        let moderation = serde_json::from_value(moderation["moderation"].clone()).unwrap();
        let check = serde_json::from_value(check["check"].clone()).unwrap();
        let answers = [
            bounded(peer.send_room_secret(&secret)).await,
            bounded(peer.send_lifted(&message)).await,
            bounded(peer.send_shared_moderation(&moderation)).await,
        ];
        assert_eq!(answers.map(|it| it.is_ok()), [takes; 3], "minor {minor}");
        // Records alone are answered as not kept, so that what comes after them is tried too.
        assert_eq!(answers[2] == Err(wire::NOT_KEPT), !takes, "minor {minor}");
        let checked = bounded(peer.send_room_check(&check)).await;
        // It is answered as the others are here, which is no proof.
        assert_eq!(checked == Err(wire::BAD_REPLY), takes, "minor {minor}");
        // None of these says anything of the room, which would be asked about again and again.
        for refused in [checked.map(|_| ()), answers[0], answers[1]] {
            assert!(![Err(wire::NO_ROOM), Err(wire::BAD_POST)].contains(&refused));
        }
        let mut sent = vec![];
        while let Ok(request) = asked.try_recv() {
            sent.push(request.as_str().unwrap().to_owned());
        }
        sent.retain(|request| request != "hello");
        let expected: &[&str] = match takes {
            true => &["room_secret", "lifted", "shared_moderation", "room_check"],
            false => &[],
        };
        assert_eq!(sent, expected, "minor {minor}");
        serving.abort();
        bounded(sender.close()).await;
    }
}

#[tokio::test]
async fn room_checks_without_a_cache_or_admission_name_are_refused() {
    for (cache, named) in [(false, true), (true, false)] {
        let fake = Arc::new(FakeCache::default());
        let (target, sender, connection, _, _) = fixture_cache(
            cache.then(|| fake.clone() as Arc<dyn radio_link::room::RoomCache>),
            named,
            true,
        )
        .await;
        assert!(
            request(&connection, &check_frame()).await
                == Ok(serde_json::json!({"type":"refused", "reason":"no_room"}))
        );
        assert!(fake.checks.lock().unwrap().is_empty());
        bounded(target.close()).await;
        bounded(sender.close()).await;
    }
}

#[tokio::test]
async fn malformed_room_checks_reset_without_calling_the_cache() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, connection, _, _) = fixture_cache(Some(fake.clone()), true, true).await;
    for (field, value) in [
        ("home", "A".repeat(64)),
        ("proof", "b".repeat(63)),
        ("room", "garden/1".into()),
    ] {
        let mut invalid = check_frame();
        invalid["check"][field] = value.into();
        assert_reset(&connection, &invalid).await;
    }
    assert!(fake.checks.lock().unwrap().is_empty());
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn the_room_check_client_maps_success_and_refusals() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, _, _, _) = fixture_cache(Some(fake.clone()), true, true).await;
    let peer = bounded(sender.dial(target.id(), &target.addrs()))
        .await
        .unwrap();
    let check: wire::RoomCheck = serde_json::from_value(check_frame()["check"].clone()).unwrap();
    assert!(bounded(peer.send_room_check(&check)).await == Ok(wire::Proof("c".repeat(64))));
    for reason in [wire::NO_ROOM, wire::BAD_POST, wire::ROOM_STORE, wire::BUSY] {
        *fake.refusal.lock().unwrap() = Some(reason);
        assert!(bounded(peer.send_room_check(&check)).await == Err(reason));
    }
    *fake.refusal.lock().unwrap() = Some("unknown");
    assert!(bounded(peer.send_room_check(&check)).await == Err(wire::BAD_REPLY));
    *fake.refusal.lock().unwrap() = None;
    for invalid in [
        String::new(),
        "C".repeat(64),
        "c".repeat(63),
        "c".repeat(65),
    ] {
        *fake.check_answer.lock().unwrap() = Some(invalid);
        assert!(bounded(peer.send_room_check(&check)).await == Err("the computer did not answer"));
    }
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn room_checks_allow_two_hundred_forty_per_member_across_connections() {
    let fake = Arc::new(FakeCache::default());
    let (target, sender, connection, _, _) = fixture_cache(Some(fake.clone()), true, true).await;
    for _ in 0..240 {
        assert_eq!(
            request(&connection, &check_frame()).await.unwrap()["type"],
            "room_check"
        );
    }
    let peer = bounded(sender.dial(target.id(), &target.addrs()))
        .await
        .unwrap();
    let check: wire::RoomCheck = serde_json::from_value(check_frame()["check"].clone()).unwrap();
    assert!(bounded(peer.send_room_check(&check)).await == Err(wire::BUSY));
    assert_eq!(fake.checks.lock().unwrap().len(), 240);
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn a_member_revoked_while_the_check_frame_arrives_never_reaches_the_cache() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let observed = Arc::new(AtomicUsize::new(0));
    let fake = Arc::new(FakeCache::default());
    let (target, sender, connection, book, _) = fixture_rooms_observed(
        None,
        Some(fake.clone()),
        true,
        true,
        Limits::default(),
        Some(observed.clone()),
        false,
    )
    .await;
    assert_eq!(
        request(&connection, &check_frame()).await.unwrap()["type"],
        "room_check"
    );
    fake.checks.lock().unwrap().clear();
    let before = observed.load(Ordering::SeqCst);
    let (mut send, mut recv) = bounded(connection.open_bi()).await.unwrap();
    let bytes = serde_json::to_vec(&check_frame()).unwrap();
    send.write_all(&(bytes.len() as u32).to_be_bytes())
        .await
        .unwrap();
    send.write_all(&bytes[..bytes.len() - 1]).await.unwrap();
    bounded(async {
        while observed.load(Ordering::SeqCst) == before {
            tokio::task::yield_now().await;
        }
    })
    .await;
    book.set(sender.id(), Standing::Refused);
    send.write_all(&bytes[bytes.len() - 1..]).await.unwrap();
    send.finish().unwrap();
    assert!(bounded(recv.read_to_end(CONTROL_CAP)).await.is_err());
    common::closed(&connection, radio_link::link::REFUSED).await;
    assert!(fake.checks.lock().unwrap().is_empty());
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn a_member_revoked_while_the_check_cache_runs_gets_no_answer() {
    let fake = Arc::new(FakeCache::default());
    fake.pause.store(true, std::sync::atomic::Ordering::SeqCst);
    let (target, sender, connection, book, _) = fixture_cache(Some(fake.clone()), true, true).await;
    let attempt_connection = connection.clone();
    let attempt = tokio::spawn(async move { request(&attempt_connection, &check_frame()).await });
    bounded(async {
        while fake.checks.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await;
    book.set(sender.id(), Standing::Refused);
    assert!(bounded(attempt).await.unwrap().is_err());
    common::closed(&connection, radio_link::link::REFUSED).await;
    bounded(target.close()).await;
    bounded(sender.close()).await;
}

#[tokio::test]
async fn a_two_room_turn_uses_one_connection_and_closes_it() {
    use radio_link::{fleet_db::FleetDb, node::Node};
    use std::sync::Mutex;
    async fn answer_secret(connection: &iroh::endpoint::Connection) {
        let (mut send, mut recv) = bounded(connection.accept_bi()).await.unwrap();
        let ask: serde_json::Value = frame::read(&mut recv, CONTROL_CAP).await.unwrap();
        assert_eq!(ask, secret_frame());
        frame::write(&mut send, &serde_json::json!({"type":"ok"}), CONTROL_CAP)
            .await
            .unwrap();
        send.finish().unwrap();
    }
    let book = Book::new();
    let target = bounded(Link::bind_network(
        SecretKey::generate(),
        radio_link::endpoint::NetworkRelays::new(&["http://127.0.0.1:1".into()], &[]).unwrap(),
        Some(vec!["127.0.0.1:0".parse().unwrap()]),
        book.clone(),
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
        Arc::new(radio_link::link::Together::new(common::FLEET.into(), false)),
    ))
    .await
    .unwrap();
    let own = SecretKey::generate();
    book.set(own.public(), Standing::Accepted);
    let endpoint = target.endpoint().clone();
    let (closed, observed_close) = std::sync::mpsc::sync_channel(1);
    let responder = tokio::spawn(async move {
        let pooled = bounded(endpoint.accept()).await.unwrap().await.unwrap();
        answer_secret(&pooled).await;
        let connection = bounded(async {
            tokio::select! {
                incoming = endpoint.accept() => incoming.unwrap().await.unwrap(),
                _ = pooled.accept_bi() => panic!("a turn borrowed the pooled connection"),
            }
        })
        .await;
        for room in ["garden", "maple"] {
            let (mut send, mut recv) = bounded(connection.accept_bi()).await.unwrap();
            let ask: serde_json::Value = frame::read(&mut recv, CONTROL_CAP).await.unwrap();
            assert_eq!(ask["type"], "room_check");
            assert_eq!(ask["check"]["room"], room);
            frame::write(
                &mut send,
                &serde_json::json!({"type":"room_check", "proof":"c".repeat(64)}),
                CONTROL_CAP,
            )
            .await
            .unwrap();
            send.finish().unwrap();
        }
        tokio::select! {
            _ = common::closed(&connection, radio_link::link::IDLE) => (),
            _ = endpoint.accept() => panic!("a turn opened a second connection"),
        }
        assert!(pooled.close_reason().is_none());
        closed.send(()).unwrap();
        answer_secret(&pooled).await;
        bounded(pooled.closed()).await;
    });
    let to = target.id();
    let addrs = target.addrs();
    bounded(tokio::task::spawn_blocking(move || {
        let path = std::env::temp_dir().join(format!("radio-check-connection-{}", own.public()));
        let db = Arc::new(Mutex::new(FleetDb::open(&path.join("members.db")).unwrap()));
        db.lock().unwrap().found_network(&own, common::FLEET, "garden", &path.join("recovery.key")).unwrap();
        let node = Node::start_network(own, radio_link::endpoint::NetworkRelays::new(&["http://127.0.0.1:1".into()], &[]).unwrap(),
            Some(vec!["127.0.0.1:0".parse().unwrap()]), db, SHA.into(), Limits::default(),
            Arc::new(radio_link::link::Together::new(common::FLEET.into(), false)), Arc::new(NoHandlers), None, None,
            Arc::default(), None, None, None, None).unwrap();
        let conn = rusqlite::Connection::open(path.join("members.db")).unwrap();
        conn.execute("INSERT INTO computers (key, name, state, trusted, addrs, added) VALUES (?1, 'birch', 'accepted', 0, ?2, 1)",
            rusqlite::params![to.to_string(), serde_json::to_string(&addrs).unwrap()]).unwrap();
        let pusher = node.room_pusher();
        let secret = serde_json::from_value(secret_frame()["secret"].clone()).unwrap();
        pusher.secret(to, &secret).unwrap();
        let checks = pusher.checks(to).unwrap();
        for room in ["garden", "maple"] {
            assert!(checks.check(&wire::RoomCheck { room: room.into(), home: "a".repeat(64), proof: wire::Proof("b".repeat(64)) }) == Ok(wire::Proof("c".repeat(64))));
        }
        drop(checks);
        observed_close.recv_timeout(std::time::Duration::from_secs(3)).unwrap();
        pusher.secret(to, &secret).unwrap();
        drop(node);
        drop(conn);
        std::fs::remove_dir_all(path).unwrap();
    })).await.unwrap();
    bounded(responder).await.unwrap();
    bounded(target.close()).await;
}
