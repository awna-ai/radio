mod common;

use common::*;
use radio_link::{
    SecretKey,
    admit::{Admission, Limits, Standing},
    endpoint::{ALPN, JOIN_ALPN},
    frame::{self, CONTROL_CAP},
    link::{BAD_FRAME, Event, IDLE, REFUSED},
    wire::{Answer, Request},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::time::{Instant, timeout};

async fn pair(
    limits: Limits,
) -> (
    radio_link::link::Link,
    radio_link::link::Link,
    Arc<Book>,
    tokio::sync::mpsc::Receiver<Event>,
) {
    let a_book = Book::new();
    let b_book = Book::new();
    let (a, events) = bind(a_book.clone(), limits).await;
    let (b, _) = bind(b_book.clone(), Limits::default()).await;
    a_book.set(b.id(), Standing::Accepted);
    b_book.set(a.id(), Standing::Accepted);
    (a, b, a_book, events)
}

async fn raw(
    client: &radio_link::link::Link,
    server: &radio_link::link::Link,
    alpn: &[u8],
) -> iroh::endpoint::Connection {
    assert_eq!(alpn, ALPN);
    bounded(client.dial(server.id(), &server.addrs()))
        .await
        .unwrap()
        .connection()
        .clone()
}

async fn request(
    connection: &iroh::endpoint::Connection,
    request: &Request,
) -> Result<Answer, &'static str> {
    bounded(async {
        let (mut send, mut recv) = connection.open_bi().await.map_err(|_| "open failed")?;
        frame::write(&mut send, request, CONTROL_CAP).await?;
        send.finish().map_err(|_| "finish failed")?;
        frame::read(&mut recv, CONTROL_CAP).await
    })
    .await
}

async fn reset(connection: &iroh::endpoint::Connection, bytes: &[u8]) {
    let (mut send, mut recv) = bounded(connection.open_bi()).await.unwrap();
    bounded(send.write_all(bytes)).await.unwrap();
    send.finish().unwrap();
    match bounded(recv.read_to_end(CONTROL_CAP)).await {
        Err(iroh::endpoint::ReadToEndError::Read(iroh::endpoint::ReadError::Reset(code))) => {
            assert_eq!(code, BAD_FRAME.into())
        }
        other => panic!("expected a bad-frame reset, got {other:?}"),
    }
}

fn bytes(request: &Request) -> Vec<u8> {
    let body = serde_json::to_vec(request).unwrap();
    let mut bytes = (body.len() as u32).to_be_bytes().to_vec();
    bytes.extend(body);
    bytes
}

#[tokio::test]
async fn hello_preserves_authenticated_sender_and_messages_need_a_handler() {
    let a_book = Book::new();
    let b_book = Book::new();
    let (a, mut events) = bind(a_book.clone(), Limits::default()).await;
    let (b, mut b_events) = bind(b_book.clone(), Limits::default()).await;
    a_book.set(b.id(), Standing::Accepted);
    b_book.set(a.id(), Standing::Accepted);
    let peer = bounded(b.dial(a.id(), &a.addrs())).await.unwrap();
    let answer = bounded(peer.hello(&hello())).await.unwrap();
    assert_eq!(answer.name, "garden");
    assert_eq!(answer.sha, SHA);
    assert_eq!(answer.fleet, FLEET);
    assert_eq!(answer.arch, std::env::consts::ARCH);
    assert_eq!((answer.protocol.major, answer.protocol.minor), (1, 30));
    match bounded(events.recv()).await.unwrap() {
        Event::Hello {
            from,
            hello: received,
        } => {
            assert_eq!(from, b.id());
            assert_eq!(received.name, "juniper");
            assert_eq!(received.fleet, FLEET);
            assert_eq!(received.sha, SHA);
            assert_eq!(received.arch, "aarch64");
            assert_eq!((received.protocol.major, received.protocol.minor), (1, 0));
        }
        _ => panic!("expected hello"),
    }
    let body = "{\"unparsed\":[\"opaque\",42]}";
    assert_eq!(
        bounded(peer.send_app("lantern", body)).await,
        Err("that app takes no messages on that computer")
    );
    empty(&mut events).await;
    let reverse = bounded(a.dial(b.id(), &b.addrs())).await.unwrap();
    assert_eq!(
        bounded(reverse.hello(&hello())).await.unwrap().name,
        "garden"
    );
    match bounded(b_events.recv()).await.unwrap() {
        Event::Hello {
            from,
            hello: received,
        } => {
            assert_eq!(from, a.id());
            assert_eq!(received.name, "juniper");
            assert_eq!(received.fleet, FLEET);
        }
        _ => panic!("expected hello"),
    }
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn invalid_app_destinations_and_names_reset_without_events() {
    let (a, b, _, mut events) = pair(Limits::default()).await;
    let peer = bounded(b.dial(a.id(), &a.addrs())).await.unwrap();
    for (to, app) in [
        (SecretKey::generate().public().to_string(), "lantern"),
        (a.id().to_string(), "Lantern"),
    ] {
        reset(
            peer.connection(),
            &bytes(&Request::App {
                to,
                app: app.into(),
                body: "opaque".into(),
                id: "a".repeat(32),
                sent: 0,
            }),
        )
        .await;
        empty(&mut events).await;
    }
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn hook_refuses_unknown_and_removed_keys_with_empty_reasons() {
    for (standing, alpn, join_open) in [
        (Standing::Unknown, radio_link::endpoint::GOSSIP_ALPN, true),
        (Standing::Refused, radio_link::endpoint::GOSSIP_ALPN, true),
        (Standing::Unknown, ALPN, true),
        (Standing::Refused, ALPN, true),
        (Standing::Refused, JOIN_ALPN, true),
        (Standing::Unknown, JOIN_ALPN, false),
    ] {
        let a_book = Book::new();
        a_book.set_join(join_open);
        let b_book = Book::new();
        let a = bounded(radio_link::link::Link::bind(
            SecretKey::generate(),
            &["127.0.0.1:0".parse().unwrap()],
            a_book.clone(),
            Limits::default(),
            radio_link::link::Local {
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
        // Keep the join hand-out blocked so only the hook can refuse within 2 s.
        let (sender, mut events) = tokio::sync::mpsc::channel(1);
        sender
            .try_send(Event::Hello {
                from: a.id(),
                hello: hello(),
            })
            .unwrap();
        a.serve(sender);
        let b = raw_bind(b_book.clone(), Limits::default()).await;
        a_book.set(b.id(), standing);
        b_book.set(a.id(), Standing::Accepted);
        let connection = b.connect(&a, alpn).await;
        timeout(Duration::from_secs(2), closed(&connection, REFUSED))
            .await
            .unwrap();
        match bounded(events.recv()).await.unwrap() {
            Event::Hello { from, .. } => assert_eq!(from, a.id()),
            _ => panic!("expected filler event"),
        }
        empty(&mut events).await;
        bounded(a.close()).await;
        bounded(b.close()).await;
    }
}

#[tokio::test]
async fn refused_hello_sends_no_event() {
    let a_book = Book::new();
    let b_book = Book::new();
    let (a, mut events) = bind(a_book.clone(), Limits::default()).await;
    let b = raw_bind(b_book.clone(), Limits::default()).await;
    a_book.set(b.id(), Standing::Refused);
    b_book.set(a.id(), Standing::Accepted);
    let connection = b.connect(&a, ALPN).await;
    if let Ok((mut send, _)) = bounded(connection.open_bi()).await {
        let _ = bounded(frame::write(
            &mut send,
            &Request::Hello { hello: hello() },
            CONTROL_CAP,
        ))
        .await;
        let _ = send.finish();
    }
    closed(&connection, REFUSED).await;
    empty(&mut events).await;
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn dialer_without_an_open_join_receives_admission_from_inviter() {
    let book = Book::new();
    book.set_join(true);
    let (a, mut events) = bind(book, Limits::default()).await;
    let client_book = Book::new();
    assert!(!client_book.join_open());
    let b = raw_bind(client_book, Limits::default()).await;
    let connection = b.connect(&a, JOIN_ALPN).await;
    match bounded(events.recv()).await.unwrap() {
        Event::Join {
            from,
            connection: accepted,
        } => {
            assert_eq!(from, b.id());
            assert_eq!(accepted.remote_id(), b.id());
            assert!(connection.close_reason().is_none());
        }
        _ => panic!("expected join"),
    }
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn join_is_admitted_only_while_open() {
    let a_book = Book::new();
    let b_book = Book::new();
    let (a, mut events) = bind(a_book.clone(), Limits::default()).await;
    let b = raw_bind(b_book.clone(), Limits::default()).await;
    b_book.set(a.id(), Standing::Accepted);
    closed(&b.connect(&a, JOIN_ALPN).await, REFUSED).await;
    empty(&mut events).await;
    a_book.set_join(true);
    let connection = b.connect(&a, JOIN_ALPN).await;
    match bounded(events.recv()).await.unwrap() {
        Event::Join {
            from,
            connection: accepted,
        } => {
            assert_eq!(from, b.id());
            assert_eq!(accepted.remote_id(), b.id());
            assert!(connection.close_reason().is_none());
        }
        _ => panic!("expected join"),
    }
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn dials_pin_the_requested_key_and_refuse_unaccepted_keys_locally() {
    let a_book = Book::new();
    let b_book = Book::new();
    let c_book = Book::new();
    let (a, _) = bind(a_book.clone(), Limits::default()).await;
    let (b, _) = bind(b_book.clone(), Limits::default()).await;
    let (c, mut events) = bind(c_book.clone(), Limits::default()).await;
    a_book.set(b.id(), Standing::Accepted);
    b_book.set(a.id(), Standing::Accepted);
    b_book.set(c.id(), Standing::Accepted);
    c_book.set(b.id(), Standing::Accepted);
    let control = bounded(b.dial(c.id(), &c.addrs())).await.unwrap();
    assert_eq!(
        bounded(control.hello(&hello())).await.unwrap().name,
        "garden"
    );
    match bounded(events.recv()).await.unwrap() {
        Event::Hello { from, .. } => assert_eq!(from, b.id()),
        _ => panic!("expected hello"),
    }
    let started = Instant::now();
    let result = timeout(Duration::from_secs(6), b.dial(a.id(), &c.addrs()))
        .await
        .unwrap();
    assert_eq!(result.err(), Some("the computer could not be reached"));
    assert!(started.elapsed() < Duration::from_secs(6));
    empty(&mut events).await;
    for standing in [Standing::Unknown, Standing::Refused] {
        a_book.set(b.id(), standing);
        assert_eq!(
            bounded(a.dial(b.id(), &b.addrs())).await.err(),
            Some("the computer is not let in")
        );
    }
    bounded(a.close()).await;
    bounded(b.close()).await;
    bounded(c.close()).await;
}

#[tokio::test]
async fn caps_per_key_and_total_connections_and_reuses_closed_slots() {
    let a_book = Book::new();
    let (a, mut events) = bind(a_book.clone(), Limits::default()).await;
    let mut clients = Vec::new();
    let mut connections = Vec::new();
    for _ in 0..9 {
        let book = Book::new();
        book.set(a.id(), Standing::Accepted);
        let client = raw_bind(
            book,
            Limits {
                per_key: 40,
                connections: 40,
                ..Limits::default()
            },
        )
        .await;
        a_book.set(client.id(), Standing::Accepted);
        clients.push(client);
    }
    for client in &clients[..8] {
        for _ in 0..4 {
            let connection = client.connect(&a, ALPN).await;
            assert!(matches!(
                request(&connection, &Request::Hello { hello: hello() })
                    .await
                    .unwrap(),
                Answer::Hello { .. }
            ));
            bounded(events.recv()).await.unwrap();
            connections.push(connection);
        }
        closed(&client.connect(&a, ALPN).await, REFUSED).await;
    }
    closed(&clients[8].connect(&a, ALPN).await, REFUSED).await;
    connections[0].close(0u32.into(), &[]);
    bounded(async {
        loop {
            let connection = clients[8].connect(&a, ALPN).await;
            if request(&connection, &Request::Hello { hello: hello() })
                .await
                .is_ok()
            {
                connections.push(connection);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    bounded(a.close()).await;
    for client in clients {
        bounded(client.close()).await;
    }
}

#[tokio::test]
async fn caps_join_connections_and_reuses_closed_slots() {
    let book = Book::new();
    book.set_join(true);
    let (a, mut events) = bind(book, Limits::default()).await;
    let mut clients = Vec::new();
    let mut joins = Vec::new();
    for _ in 0..5 {
        let book = Book::new();
        book.set(a.id(), Standing::Accepted);
        clients.push(raw_bind(book, Limits::default()).await);
    }
    let mut connections = Vec::new();
    for client in &clients[..4] {
        connections.push(client.connect(&a, JOIN_ALPN).await);
        match bounded(events.recv()).await.unwrap() {
            Event::Join { connection, .. } => joins.push(connection),
            _ => panic!("expected join"),
        }
    }
    closed(&clients[4].connect(&a, JOIN_ALPN).await, REFUSED).await;
    joins[0].close(0u32.into(), &[]);
    let connection = clients[4].connect(&a, JOIN_ALPN).await;
    assert!(matches!(
        bounded(events.recv()).await.unwrap(),
        Event::Join { .. }
    ));
    assert!(connection.close_reason().is_none());
    bounded(a.close()).await;
    for client in clients {
        bounded(client.close()).await;
    }
}

#[tokio::test]
async fn transport_allows_sixteen_bidirectional_and_one_unidirectional_stream() {
    let (a, b, _, _) = pair(Limits {
        frame: Duration::from_secs(10),
        ..Limits::default()
    })
    .await;
    let peer = bounded(b.dial(a.id(), &a.addrs())).await.unwrap();
    let mut streams = Vec::new();
    for _ in 0..16 {
        streams.push(bounded(peer.connection().open_bi()).await.unwrap());
    }
    assert!(
        timeout(Duration::from_millis(500), peer.connection().open_bi())
            .await
            .is_err()
    );
    let _uni = bounded(peer.connection().open_uni()).await.unwrap();
    assert!(
        timeout(Duration::from_millis(500), peer.connection().open_uni())
            .await
            .is_err()
    );
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn idle_deadline_counts_only_time_without_open_streams() {
    let (a, b, _, _) = pair(Limits {
        idle: Duration::from_millis(400),
        frame: Duration::from_secs(10),
        ..Limits::default()
    })
    .await;
    let connection = raw(&b, &a, ALPN).await;
    let started = Instant::now();
    closed(&connection, IDLE).await;
    assert!((Duration::from_millis(300)..Duration::from_secs(3)).contains(&started.elapsed()));
    let connection = raw(&b, &a, ALPN).await;
    let (mut send, _recv) = bounded(connection.open_bi()).await.unwrap();
    bounded(send.write_all(&[0, 0])).await.unwrap();
    assert!(
        timeout(Duration::from_millis(1200), connection.closed())
            .await
            .is_err()
    );
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn stalled_frames_reset_and_leave_connection_usable() {
    let (a, b, _, mut events) = pair(Limits {
        frame: Duration::from_millis(300),
        ..Limits::default()
    })
    .await;
    let peer = bounded(b.dial(a.id(), &a.addrs())).await.unwrap();
    let (mut send, mut recv) = bounded(peer.connection().open_bi()).await.unwrap();
    bounded(send.write_all(&[0, 0])).await.unwrap();
    match timeout(Duration::from_secs(2), recv.read_to_end(CONTROL_CAP))
        .await
        .unwrap()
    {
        Err(iroh::endpoint::ReadToEndError::Read(iroh::endpoint::ReadError::Reset(code))) => {
            assert_eq!(code, BAD_FRAME.into())
        }
        other => panic!("expected a bad-frame reset, got {other:?}"),
    }
    empty(&mut events).await;
    bounded(peer.hello(&hello())).await.unwrap();
    assert!(matches!(
        bounded(events.recv()).await.unwrap(),
        Event::Hello { .. }
    ));
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn overcap_prefix_and_multiple_frames_reset_without_events() {
    let (a, b, _, mut events) = pair(Limits {
        frame: Duration::from_secs(10),
        ..Limits::default()
    })
    .await;
    let connection = raw(&b, &a, ALPN).await;
    let (mut send, mut recv) = bounded(connection.open_bi()).await.unwrap();
    bounded(send.write_all(&((CONTROL_CAP + 1) as u32).to_be_bytes()))
        .await
        .unwrap();
    match timeout(Duration::from_secs(2), recv.read_to_end(CONTROL_CAP))
        .await
        .unwrap()
    {
        Err(iroh::endpoint::ReadToEndError::Read(iroh::endpoint::ReadError::Reset(code))) => {
            assert_eq!(code, BAD_FRAME.into())
        }
        other => panic!("expected a bad-frame reset, got {other:?}"),
    }
    empty(&mut events).await;
    let mut doubled = bytes(&Request::Hello { hello: hello() });
    doubled.extend(bytes(&Request::Hello { hello: hello() }));
    reset(&connection, &doubled).await;
    empty(&mut events).await;
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn another_fleet_closes_the_connection() {
    let (a, b, _, mut events) = pair(Limits::default()).await;
    let connection = raw(&b, &a, ALPN).await;
    let mut message = hello();
    message.fleet = "c".repeat(64);
    assert!(
        request(&connection, &Request::Hello { hello: message })
            .await
            .is_err()
    );
    closed(&connection, REFUSED).await;
    empty(&mut events).await;
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn every_stream_rechecks_admission_and_close_key_closes_all_connections() {
    let (a, b, book, mut events) = pair(Limits::default()).await;
    let connection = raw(&b, &a, ALPN).await;
    request(&connection, &Request::Hello { hello: hello() })
        .await
        .unwrap();
    assert!(matches!(
        bounded(events.recv()).await.unwrap(),
        Event::Hello { .. }
    ));
    book.set(b.id(), Standing::Refused);
    let _ = request(&connection, &Request::Hello { hello: hello() }).await;
    closed(&connection, REFUSED).await;
    empty(&mut events).await;
    book.set(b.id(), Standing::Accepted);
    let first = raw(&b, &a, ALPN).await;
    let second = raw(&b, &a, ALPN).await;
    for connection in [&first, &second] {
        request(connection, &Request::Hello { hello: hello() })
            .await
            .unwrap();
        bounded(events.recv()).await.unwrap();
    }
    a.close_key(&b.id());
    closed(&first, REFUSED).await;
    closed(&second, REFUSED).await;
    empty(&mut events).await;
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn closed_key_cannot_deliver_events_after_the_channel_drains() {
    let book = Book::new();
    let a = bounded(radio_link::link::Link::bind(
        SecretKey::generate(),
        &["127.0.0.1:0".parse().unwrap()],
        book.clone(),
        Limits::default(),
        radio_link::link::Local {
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
    let (sender, mut events) = tokio::sync::mpsc::channel(1);
    sender
        .try_send(Event::Hello {
            from: a.id(),
            hello: hello(),
        })
        .unwrap();
    a.serve(sender);
    let b_book = Book::new();
    let (b, _) = bind(b_book.clone(), Limits::default()).await;
    book.set(b.id(), Standing::Accepted);
    b_book.set(a.id(), Standing::Accepted);
    let peer = bounded(b.dial(a.id(), &a.addrs())).await.unwrap();
    let (mut send, mut recv) = bounded(peer.connection().open_bi()).await.unwrap();
    let request = Request::Hello { hello: hello() };
    bounded(frame::write(&mut send, &request, CONTROL_CAP))
        .await
        .unwrap();
    send.finish().unwrap();
    assert!(
        timeout(Duration::from_millis(100), recv.read_to_end(CONTROL_CAP))
            .await
            .is_err()
    );
    book.set(b.id(), Standing::Refused);
    a.close_key(&b.id());
    closed(peer.connection(), REFUSED).await;
    match bounded(events.recv()).await.unwrap() {
        Event::Hello { from, .. } => assert_eq!(from, a.id()),
        _ => panic!("expected filler event"),
    }
    assert!(
        timeout(Duration::from_millis(500), events.recv())
            .await
            .is_err(),
        "a closed key delivered an event"
    );
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn refused_key_cannot_deliver_events_after_the_channel_drains() {
    let book = Book::new();
    let a = bounded(radio_link::link::Link::bind(
        SecretKey::generate(),
        &["127.0.0.1:0".parse().unwrap()],
        book.clone(),
        Limits::default(),
        radio_link::link::Local {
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
    let (sender, mut events) = tokio::sync::mpsc::channel(1);
    sender
        .try_send(Event::Hello {
            from: a.id(),
            hello: hello(),
        })
        .unwrap();
    a.serve(sender);
    let b_book = Book::new();
    let (b, _) = bind(b_book.clone(), Limits::default()).await;
    book.set(b.id(), Standing::Accepted);
    b_book.set(a.id(), Standing::Accepted);
    let peer = bounded(b.dial(a.id(), &a.addrs())).await.unwrap();
    let (mut send, mut recv) = bounded(peer.connection().open_bi()).await.unwrap();
    let request = Request::Hello { hello: hello() };
    bounded(frame::write(&mut send, &request, CONTROL_CAP))
        .await
        .unwrap();
    send.finish().unwrap();
    assert!(
        timeout(Duration::from_millis(100), recv.read_to_end(CONTROL_CAP))
            .await
            .is_err()
    );
    book.set(b.id(), Standing::Refused);
    // Change standing only: closing the connection here would abort the blocked task.
    assert!(peer.connection().close_reason().is_none());
    match bounded(events.recv()).await.unwrap() {
        Event::Hello { from, .. } => assert_eq!(from, a.id()),
        _ => panic!("expected filler event"),
    }
    timeout(Duration::from_secs(2), closed(peer.connection(), REFUSED))
        .await
        .unwrap();
    assert!(
        timeout(Duration::from_millis(500), events.recv())
            .await
            .is_err(),
        "a refused key delivered an event"
    );
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn blocked_hello_events_bound_stream_tasks_and_recover_after_draining() {
    let book = Book::new();
    let a = bounded(radio_link::link::Link::bind(
        SecretKey::generate(),
        &["127.0.0.1:0".parse().unwrap()],
        book.clone(),
        Limits {
            frame: Duration::from_secs(10),
            ..Limits::default()
        },
        radio_link::link::Local {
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
    let (sender, mut events) = tokio::sync::mpsc::channel(1);
    sender
        .try_send(Event::Hello {
            from: a.id(),
            hello: hello(),
        })
        .unwrap();
    a.serve(sender);
    let b_book = Book::new();
    let (b, _) = bind(b_book.clone(), Limits::default()).await;
    book.set(b.id(), Standing::Accepted);
    b_book.set(a.id(), Standing::Accepted);
    let peer = bounded(b.dial(a.id(), &a.addrs())).await.unwrap();
    let mut streams = Vec::new();
    for _ in 0..16 {
        let (mut send, mut recv) = bounded(peer.connection().open_bi()).await.unwrap();
        bounded(frame::write(
            &mut send,
            &Request::Hello { hello: hello() },
            CONTROL_CAP,
        ))
        .await
        .unwrap();
        send.finish().unwrap();
        let _ = timeout(Duration::from_millis(30), recv.read_to_end(CONTROL_CAP)).await;
        streams.push((send, recv));
    }
    let extra = timeout(Duration::from_secs(1), async {
        let (mut send, mut recv) = peer.connection().open_bi().await.unwrap();
        let _ = frame::write(&mut send, &Request::Hello { hello: hello() }, CONTROL_CAP).await;
        let _ = send.finish();
        recv.read_to_end(CONTROL_CAP).await
    })
    .await;
    match extra {
        Err(_) => {}
        Ok(Err(iroh::endpoint::ReadToEndError::Read(iroh::endpoint::ReadError::Reset(code)))) => {
            assert_eq!(code, BAD_FRAME.into());
        }
        other => panic!("expected a blocked stream or bad-frame reset, got {other:?}"),
    }
    drop(streams);
    for _ in 0..17 {
        assert!(matches!(
            bounded(events.recv()).await.unwrap(),
            Event::Hello { .. }
        ));
    }
    bounded(peer.hello(&hello())).await.unwrap();
    assert!(matches!(
        bounded(events.recv()).await.unwrap(),
        Event::Hello { .. }
    ));
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn join_deadline_closes_even_a_connection_held_by_the_receiver() {
    let book = Book::new();
    book.set_join(true);
    let (a, mut events) = bind(
        book,
        Limits {
            frame: Duration::from_millis(300),
            ..Limits::default()
        },
    )
    .await;
    let client_book = Book::new();
    client_book.set(a.id(), Standing::Accepted);
    let b = raw_bind(client_book, Limits::default()).await;
    let started = Instant::now();
    let connection = b.connect(&a, JOIN_ALPN).await;
    let accepted = match bounded(events.recv()).await.unwrap() {
        Event::Join { connection, .. } => connection,
        _ => panic!("expected join"),
    };
    timeout(Duration::from_secs(3), closed(&connection, IDLE))
        .await
        .unwrap();
    assert!((Duration::from_millis(200)..Duration::from_secs(3)).contains(&started.elapsed()));
    assert!(accepted.close_reason().is_some());
    bounded(a.close()).await;
    bounded(b.close()).await;
}

struct ClosingJoinBook(AtomicBool);

impl Admission for ClosingJoinBook {
    fn standing(&self, _: &radio_link::EndpointId) -> Standing {
        Standing::Unknown
    }
    fn join_open(&self) -> bool {
        self.0.swap(false, Ordering::SeqCst)
    }
    fn fleet(&self) -> Option<String> {
        Some(FLEET.into())
    }
}

#[tokio::test]
async fn join_rechecks_the_code_before_handing_out_the_connection() {
    let a = bounded(radio_link::link::Link::bind(
        SecretKey::generate(),
        &["127.0.0.1:0".parse().unwrap()],
        Arc::new(ClosingJoinBook(AtomicBool::new(true))),
        Limits::default(),
        radio_link::link::Local {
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
    let (sender, mut events) = tokio::sync::mpsc::channel(1);
    a.serve(sender);
    let book = Book::new();
    book.set(a.id(), Standing::Accepted);
    let b = raw_bind(book, Limits::default()).await;
    closed(&b.connect(&a, JOIN_ALPN).await, REFUSED).await;
    empty(&mut events).await;
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn dials_without_addresses_fail_at_once() {
    let (a, b, book, _) = pair(Limits::default()).await;
    let start = Instant::now();
    assert_eq!(
        a.dial(b.id(), &[]).await.err(),
        Some(radio_link::endpoint::NO_ADDRESS)
    );
    assert!(start.elapsed() < Duration::from_secs(1));
    book.set(b.id(), Standing::Unknown);
    let start = Instant::now();
    assert_eq!(
        a.dial_join(b.id(), &[]).await.err(),
        Some(radio_link::endpoint::NO_ADDRESS)
    );
    assert!(start.elapsed() < Duration::from_secs(1));
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn sender_rejects_hostile_reply_text() {
    let sender_book = Book::new();
    let (sender, _) = bind(sender_book.clone(), Limits::default()).await;
    let target_book = Book::new();
    target_book.set(sender.id(), Standing::Accepted);
    let target = bounded(radio_link::endpoint::bind(
        SecretKey::generate(),
        &["127.0.0.1:0".parse().unwrap()],
        Arc::new(radio_link::admit::Gate::new(target_book, Limits::default())),
    ))
    .await
    .unwrap();
    sender_book.set(target.id(), Standing::Accepted);
    let target_addrs = target.bound_sockets();
    let dial = sender.dial(target.id(), &target_addrs);
    let accept = async { bounded(target.accept()).await.unwrap().await.unwrap() };
    let (peer, connection) = tokio::join!(dial, accept);
    let peer = peer.unwrap();
    for reply in [
        "\u{1b}[2J".into(),
        "x".repeat(4097),
        "\u{202e}".into(),
        "\u{2066}".into(),
        "\u{200b}".into(),
        "\u{feff}".into(),
        "1\n2\n3\n4\n5\n6\n7\n8\n9".into(),
        "hello\tworld\n".into(),
        "x".repeat(4096),
    ] {
        let expected = if reply == "hello\tworld\n" || reply == "x".repeat(4096) {
            Ok(radio_link::handler::Reply {
                reply: reply.clone(),
                exit: 3,
            })
        } else {
            Err("the computer did not answer")
        };
        let answer = async {
            let (mut send, mut recv) = bounded(connection.accept_bi()).await.unwrap();
            let request: Request = bounded(frame::read(&mut recv, CONTROL_CAP)).await.unwrap();
            assert!(matches!(request, Request::App { .. }));
            bounded(frame::write(
                &mut send,
                &Answer::Reply { reply, exit: 3 },
                CONTROL_CAP,
            ))
            .await
            .unwrap();
            send.finish().unwrap();
        };
        let (actual, ()) = tokio::join!(peer.send_app("notes", "hello"), answer);
        assert_eq!(actual, expected);
    }
    bounded(sender.close()).await;
    bounded(target.close()).await;
}

#[tokio::test]
async fn a_heartbeat_is_answered_ok() {
    let (a, b, _, mut events) = pair(Limits::default()).await;
    let peer = bounded(b.dial(a.id(), &a.addrs())).await.unwrap();
    let heartbeat = Request::Heartbeat {};
    assert_eq!(request(peer.connection(), &heartbeat).await, Ok(Answer::Ok));
    empty(&mut events).await;
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn a_heartbeat_from_a_non_member_is_refused() {
    let (a, b, book, mut events) = pair(Limits::default()).await;
    let peer = bounded(b.dial(a.id(), &a.addrs())).await.unwrap();
    // Change admission after the connection passed the hook: each new stream must recheck it.
    book.set(b.id(), Standing::Refused);
    let heartbeat = Request::Heartbeat {};
    assert!(request(peer.connection(), &heartbeat).await.is_err());
    closed(peer.connection(), REFUSED).await;
    empty(&mut events).await;
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn a_fetch_from_a_member_refused_after_dial_is_closed() {
    let (a, b, book, mut events) = pair(Limits::default()).await;
    let peer = bounded(b.dial(a.id(), &a.addrs())).await.unwrap();
    book.set(b.id(), Standing::Refused);
    assert!(
        request(
            peer.connection(),
            &Request::Fetch {
                key: a.id().to_string()
            }
        )
        .await
        .is_err()
    );
    closed(peer.connection(), REFUSED).await;
    empty(&mut events).await;
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn a_fetch_with_an_invalid_key_resets_only_its_stream() {
    let (a, b, _, _) = pair(Limits::default()).await;
    let peer = bounded(b.dial(a.id(), &a.addrs())).await.unwrap();
    let fetch = Request::Fetch {
        key: "invalid".into(),
    };
    assert!(request(peer.connection(), &fetch).await.is_err());
    reset(peer.connection(), &bytes(&fetch)).await;
    assert!(matches!(
        request(peer.connection(), &Request::Heartbeat {}).await,
        Ok(Answer::Ok)
    ));
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn rooms_only_refuses_sectioned_computer_events_and_fetches() {
    let book = Book::new();
    let (a, mut events) =
        bind_key_rooms_only(SecretKey::generate(), book.clone(), Limits::default(), true).await;
    let b_book = Book::new();
    let (b, _) = bind(b_book.clone(), Limits::default()).await;
    book.set(b.id(), Standing::Accepted);
    b_book.set(a.id(), Standing::Accepted);
    let peer = bounded(b.dial(a.id(), &a.addrs())).await.unwrap();
    let key = SecretKey::generate();
    for sections in [true, false] {
        let record = radio_link::computer_record::sign(
            radio_link::computer_record::ComputerBody {
                fleet: FLEET.into(),
                key: key.public().to_string(),
                version: 1,
                name: "garden".into(),
                roles: vec![],
                addrs: vec![],
                apps: if sections {
                    [("notes".into(), "opaque".into())].into()
                } else {
                    Default::default()
                },
            },
            &key,
        );
        let answer = request(
            peer.connection(),
            &Request::Computer {
                record: record.clone(),
            },
        )
        .await;
        if sections {
            assert!(answer.is_err());
            empty(&mut events).await;
        } else {
            assert!(matches!(answer, Ok(Answer::Ok)));
            match bounded(events.recv()).await.unwrap() {
                Event::Computer {
                    from,
                    record: received,
                } => {
                    assert_eq!(from, b.id());
                    assert_eq!(received, record);
                }
                other => panic!("expected computer event, got {other:?}"),
            }
        }
        book.set_record(key.public(), record.clone());
        if sections {
            assert!(
                matches!(request(peer.connection(), &Request::Fetch { key: key.public().to_string() }).await,
                Ok(Answer::Refused { reason }) if reason == "no such record")
            );
            assert!(bounded(peer.fetch(&key.public())).await.is_err());
        } else {
            assert_eq!(bounded(peer.fetch(&key.public())).await, Ok(record));
        }
    }
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn peer_fetch_requires_the_requested_key_and_a_valid_signature() {
    let (a, b, book, _) = pair(Limits::default()).await;
    let peer = bounded(b.dial(a.id(), &a.addrs())).await.unwrap();
    let key = SecretKey::generate();
    let other = SecretKey::generate();
    let signed = |key: &SecretKey| {
        radio_link::computer_record::sign(
            radio_link::computer_record::ComputerBody {
                fleet: FLEET.into(),
                key: key.public().to_string(),
                version: 1,
                name: "alpha".into(),
                roles: vec![],
                addrs: vec![],
                apps: Default::default(),
            },
            key,
        )
    };
    book.set_record(key.public(), signed(&other));
    assert!(bounded(peer.fetch(&key.public())).await.is_err());
    let valid = signed(&key);
    let mut broken = valid.clone();
    broken.body.name = "beta".into();
    book.set_record(key.public(), broken);
    assert!(bounded(peer.fetch(&key.public())).await.is_err());
    book.set_record(key.public(), valid.clone());
    assert_eq!(bounded(peer.fetch(&key.public())).await, Ok(valid));
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn personal_and_network_protocols_are_isolated_on_the_wire() {
    use radio_link::{
        admit::Gate,
        endpoint::{self, Alpns},
    };
    let client = common::hostile::hostile().await;
    let book = Book::new();
    book.set(client.id(), Standing::Accepted);
    book.set_join(true);
    for (network, foreign, own) in [
        (true, Alpns::PERSONAL, Alpns::NETWORK),
        (false, Alpns::NETWORK, Alpns::PERSONAL),
    ] {
        let gate = Arc::new(Gate::new(book.clone(), Limits::default()));
        let server = if network {
            endpoint::bind_network(
                SecretKey::generate(),
                endpoint::NetworkRelays::new(&["http://127.0.0.1:9".into()], &[]).unwrap(),
                Some(vec!["127.0.0.1:0".parse().unwrap()]),
                gate,
            )
            .await
            .unwrap()
        } else {
            endpoint::bind(
                SecretKey::generate(),
                &["127.0.0.1:0".parse().unwrap()],
                gate,
            )
            .await
            .unwrap()
        };
        let acceptor = tokio::spawn({
            let server = server.clone();
            async move {
                while let Some(incoming) = server.accept().await {
                    let _ = incoming.await;
                }
            }
        });
        let addr = iroh::EndpointAddr::from_parts(
            server.id(),
            server
                .bound_sockets()
                .into_iter()
                .map(iroh::TransportAddr::Ip),
        );
        // The same dialer must reach this endpoint on each protocol it serves.
        for alpn in [own.main, own.join].into_iter().chain(own.gossip) {
            let connection = bounded(client.connect(addr.clone(), alpn)).await.unwrap();
            assert_eq!(connection.alpn(), alpn);
            connection.close(0u32.into(), &[]);
        }
        for alpn in [foreign.main, foreign.join]
            .into_iter()
            .chain(foreign.gossip)
        {
            assert!(bounded(client.connect(addr.clone(), alpn)).await.is_err());
        }
        bounded(server.close()).await;
        acceptor.await.unwrap();
    }
    bounded(client.close()).await;
}

#[tokio::test]
async fn the_personal_link_refuses_a_work_together_record() {
    use radio_link::work_together::{self, WorkTogetherBody};

    let a_book = Book::new();
    let b_book = Book::new();
    let key = SecretKey::generate();
    let (a, mut events) = bind(a_book.clone(), Limits::default()).await;
    let (b, _) = bind_key(key.clone(), b_book.clone(), Limits::default()).await;
    a_book.set(b.id(), Standing::Accepted);
    b_book.set(a.id(), Standing::Accepted);
    let record = work_together::sign(
        WorkTogetherBody {
            network: FLEET.into(),
            key: key.public().to_string(),
            version: 1,
            on: true,
            members: work_together::members_hash(&[a.id().to_string(), b.id().to_string()]),
        },
        &key,
    );
    assert_eq!(record.verify(), Ok(()));
    let peer = bounded(b.dial(a.id(), &a.addrs())).await.unwrap();
    assert!(bounded(peer.send_work_together(&record)).await.is_err());
    empty(&mut events).await;
    bounded(a.close()).await;
    bounded(b.close()).await;
}

/// Nothing here has to be done before a window ends, and each step may take as long as `WAIT`, so a
/// busy computer doesn't fail it.
#[tokio::test]
async fn the_personal_link_compares_linked_networks_as_often_as_its_rounds_run() {
    use radio_link::{
        linked_link::{Held, READS},
        wire::BUSY,
    };

    let hour = Duration::from_secs(3600);
    // How often the other links' rounds run comes second. It must make no difference here. A window
    // of the wrong length shows only while a window's asks fit in it, so the short one isn't tiny.
    for (topic_catch_up, catch_up) in [
        (hour, Duration::from_millis(1)),
        (Duration::from_secs(4), hour),
    ] {
        let a_book = Book::new();
        let b_book = Book::new();
        let patient = Limits {
            frame: WAIT,
            dial: WAIT,
            handshake: WAIT,
            ..Limits::default()
        };
        let limits = Limits {
            topic_catch_up,
            catch_up,
            ..patient
        };
        let (a, _) = bind(a_book.clone(), limits).await;
        let (b, _) = bind(b_book.clone(), patient).await;
        a_book.set(b.id(), Standing::Accepted);
        b_book.set(a.id(), Standing::Accepted);
        let peer = bounded(b.dial(a.id(), &a.addrs())).await.unwrap();
        let ask = || bounded(peer.ask_linked(FLEET, None));
        let window = topic_catch_up / 2;

        // The first window opens between these two moments.
        let before = Instant::now();
        assert_eq!(ask().await, Ok(Held::Same));
        let after = Instant::now();
        if topic_catch_up == hour {
            for _ in 1..READS {
                assert_eq!(ask().await, Ok(Held::Same));
            }
            assert_eq!(ask().await, Err(BUSY));
        } else {
            // One answer more than a window allows, so the last one is from a later window.
            let mut answered = 1;
            while answered <= READS {
                let asked = Instant::now();
                match ask().await {
                    Err(BUSY) => {
                        assert!(asked < after + window, "refused after the window ended");
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    answer => {
                        assert_eq!(answer, Ok(Held::Same));
                        answered += 1;
                    }
                }
            }
            assert!(
                before.elapsed() >= window,
                "answered before the window ended"
            );
        }

        bounded(a.close()).await;
        bounded(b.close()).await;
    }
}

#[tokio::test]
async fn catch_up_answers_outside_what_was_asked_are_refused_or_left_out() {
    use radio_link::catch_up::{Differing, Digest, Entry, Reply, Wanted};
    let asker_book = Book::new();
    let (asker, _) = bind(asker_book.clone(), Limits::default()).await;
    let liar_book = Book::new();
    liar_book.set(asker.id(), Standing::Accepted);
    let liar = bounded(radio_link::endpoint::bind(
        SecretKey::generate(),
        &["127.0.0.1:0".parse().unwrap()],
        Arc::new(radio_link::admit::Gate::new(liar_book, Limits::default())),
    ))
    .await
    .unwrap();
    asker_book.set(liar.id(), Standing::Accepted);
    let addrs = liar.bound_sockets();
    let accept = async { bounded(liar.accept()).await.unwrap().await.unwrap() };
    let (peer, connection) = tokio::join!(asker.dial(liar.id(), &addrs), accept);
    let peer = peer.unwrap();
    let answers = async |answer: Answer| {
        let (mut send, mut recv) = bounded(connection.accept_bi()).await.unwrap();
        let _: Request = bounded(frame::read(&mut recv, CONTROL_CAP)).await.unwrap();
        bounded(frame::write(&mut send, &answer, CONTROL_CAP))
            .await
            .unwrap();
        send.finish().unwrap();
    };

    let digest = Digest::of(&[]);
    let listed = |buckets: &[u8]| -> Vec<Differing> {
        buckets
            .iter()
            .map(|&bucket| Differing { bucket, count: 1 })
            .collect()
    };
    for (buckets, taken) in [(&[3, 5][..], true), (&[5, 3], false), (&[16], false)] {
        let differing = listed(buckets);
        let (actual, ()) = tokio::join!(
            peer.ask_catch_up(&digest),
            answers(Answer::CatchUp {
                differing: differing.clone()
            })
        );
        assert_eq!(actual.is_ok(), taken, "{buckets:?}");
    }

    let entry = |digit: &str| Entry {
        key: digit.repeat(64),
        membership: None,
        version: 1,
        sections: false,
    };
    for (digit, taken) in [("3", true), ("5", false)] {
        let (actual, ()) = tokio::join!(
            peer.catch_up_entries(&[3], None),
            answers(Answer::CatchUpEntries {
                entries: vec![entry(digit)]
            })
        );
        assert_eq!(actual.is_ok(), taken, "{digit}");
    }

    let record = |key: &SecretKey| {
        radio_link::computer_record::sign(
            radio_link::computer_record::ComputerBody {
                fleet: FLEET.into(),
                key: key.public().to_string(),
                version: 1,
                name: "alpha".into(),
                roles: vec![],
                addrs: vec![],
                apps: Default::default(),
            },
            key,
        )
    };
    let (asked, unasked) = (
        record(&SecretKey::generate()),
        record(&SecretKey::generate()),
    );
    let wanted = [Wanted {
        key: asked.body.key.clone(),
        introduction: false,
        removal: false,
        record: true,
    }];
    let (actual, ()) = tokio::join!(
        peer.catch_up_records(&wanted),
        answers(Answer::CatchUpRecords {
            reply: Reply {
                membership: vec![],
                computers: vec![unasked, asked.clone()],
            }
        })
    );
    assert_eq!(actual.unwrap().computers, [asked]);
    bounded(asker.close()).await;
    bounded(liar.close()).await;
}
