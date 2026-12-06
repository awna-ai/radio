#![cfg(feature = "relay")]
mod common;

use common::*;
use futures_lite::StreamExt;
use iroh::{
    TransportAddr,
    endpoint::{Connection, PathEvent},
};
use radio_link::{
    SecretKey,
    admit::{Limits, Standing},
    link::{Link, Local},
};
use std::{sync::Arc, time::Duration};
use tokio::time::timeout;

async fn network(
    relays: radio_link::endpoint::NetworkRelays,
    book: Arc<Book>,
) -> (Link, tokio::sync::mpsc::Receiver<radio_link::link::Event>) {
    let link = bounded(Link::bind_network(
        SecretKey::generate(),
        relays,
        None,
        book,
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
        Arc::new(radio_link::handler::NoHandlers),
        Arc::new(radio_link::link::Together::new("a".repeat(64), true)),
    ))
    .await
    .unwrap();
    let (sender, events) = tokio::sync::mpsc::channel(64);
    link.serve(sender);
    (link, events)
}

fn relay_paths(connection: &Connection) {
    let paths = connection.paths();
    assert!(!paths.is_empty());
    for path in paths.iter() {
        assert!(matches!(path.remote_addr(), TransportAddr::Relay(_)));
    }
}

fn watch(connection: Connection) -> tokio::task::JoinHandle<()> {
    let mut events = connection.path_events();
    relay_paths(&connection);
    tokio::spawn(async move {
        let _connection = connection;
        while let Some(event) = events.next().await {
            match event {
                PathEvent::Opened { remote_addr, .. }
                | PathEvent::Closed { remote_addr, .. }
                | PathEvent::Selected { remote_addr, .. } => {
                    assert!(matches!(remote_addr, TransportAddr::Relay(_)))
                }
                other => panic!("unobserved path event: {other:?}"),
            }
        }
    })
}

#[tokio::test]
async fn network_links_use_only_their_relays_and_publish_no_ip() {
    let server = test_relay().await;
    let relay = test_relay_url(&server);
    let a_book = Book::new();
    let b_book = Book::new();
    let (a, mut a_events) = network(
        radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
        a_book.clone(),
    )
    .await;
    let (b, mut b_events) = network(
        radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
        b_book.clone(),
    )
    .await;
    a_book.set(b.id(), Standing::Accepted);
    b_book.set(a.id(), Standing::Accepted);
    for link in [&a, &b] {
        assert!(link.addrs().is_empty());
        assert!(link.endpoint().bound_sockets().is_empty());
        assert_eq!(link.sync_topic().await, Err(radio_link::link::NO_TOPIC));
        timeout(Duration::from_secs(10), link.endpoint().online())
            .await
            .unwrap();
    }
    // An unusable supplied IP must be ignored when direct is off.
    let peer = bounded(b.dial(a.id(), &["0.0.0.0:7341".parse().unwrap()]))
        .await
        .unwrap();
    let outgoing = watch(peer.connection().clone());
    bounded(peer.hello(&hello())).await.unwrap();
    let reverse = bounded(a.peer(b.id(), &[])).await.unwrap();
    let signer = SecretKey::generate();
    let record = radio_link::membership::sign(
        radio_link::membership::RecordBody::Removal {
            fleet: FLEET.into(),
            signer: signer.public().to_string(),
            counter: 1,
            subject: SecretKey::generate().public().to_string(),
        },
        &signer,
    );
    bounded(peer.send_record(&record)).await.unwrap();
    let received = bounded(async {
        loop {
            if let Some(radio_link::link::Event::Record { connection, .. }) = a_events.recv().await
            {
                break connection;
            }
        }
    })
    .await;
    let incoming = watch(received);
    let reverse_outgoing = watch(reverse.connection().clone());
    bounded(reverse.hello(&hello())).await.unwrap();
    bounded(reverse.send_record(&record)).await.unwrap();
    let reverse_received = bounded(async {
        loop {
            if let Some(radio_link::link::Event::Record { connection, .. }) = b_events.recv().await
            {
                break connection;
            }
        }
    })
    .await;
    let reverse_incoming = watch(reverse_received);
    for (link, remote) in [(&a, b.id()), (&b, a.id())] {
        let info = bounded(link.endpoint().remote_info(remote)).await.unwrap();
        for addr in info.addrs() {
            assert!(!matches!(addr.addr(), TransportAddr::Ip(_)));
        }
    }
    a_book.set_join(true);
    let join = bounded(b.dial_join(a.id(), &[])).await.unwrap();
    assert_eq!(join.alpn(), radio_link::endpoint::NET_JOIN_ALPN);
    let join_outgoing = watch(join.clone());
    let join_received = bounded(async {
        loop {
            if let Some(radio_link::link::Event::Join { connection, .. }) = a_events.recv().await {
                break connection;
            }
        }
    })
    .await;
    let join_incoming = watch(join_received);
    for (link, remote) in [(&a, b.id()), (&b, a.id())] {
        let info = bounded(link.endpoint().remote_info(remote)).await.unwrap();
        assert!(
            info.addrs()
                .all(|addr| !matches!(addr.addr(), TransportAddr::Ip(_)))
        );
    }
    join.close(0u32.into(), &[]);
    relay_paths(peer.connection());
    relay_paths(reverse.connection());
    bounded(a.close()).await;
    bounded(b.close()).await;
    for watcher in [
        outgoing,
        incoming,
        reverse_outgoing,
        reverse_incoming,
        join_outgoing,
        join_incoming,
    ] {
        timeout(Duration::from_secs(10), watcher)
            .await
            .unwrap()
            .unwrap();
    }
    bounded(server.shutdown()).await.unwrap();
}

#[tokio::test]
async fn personal_control_connects_on_an_ip_path() {
    let a_book = Book::new();
    let b_book = Book::new();
    let (a, _events) = bind(a_book.clone(), Limits::default()).await;
    let (b, _events) = bind(b_book.clone(), Limits::default()).await;
    a_book.set(b.id(), Standing::Accepted);
    b_book.set(a.id(), Standing::Accepted);
    let peer = bounded(b.dial(a.id(), &a.addrs())).await.unwrap();
    bounded(peer.hello(&hello())).await.unwrap();
    assert!(
        peer.connection()
            .paths()
            .iter()
            .any(|path| path.is_selected() && matches!(path.remote_addr(), TransportAddr::Ip(_)))
    );
    bounded(a.close()).await;
    bounded(b.close()).await;
}

#[tokio::test]
async fn direct_network_links_take_an_ip_path() {
    let server = test_relay().await;
    let relay = test_relay_url(&server);
    let a_book = Book::new();
    let b_book = Book::new();
    let mut links = Vec::new();
    for book in [&a_book, &b_book] {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = socket.local_addr().unwrap();
        drop(socket);
        let link = bounded(Link::bind_network(
            SecretKey::generate(),
            radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
            Some(vec![addr]),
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
            Arc::new(radio_link::handler::NoHandlers),
            Arc::new(radio_link::link::Together::new("a".repeat(64), true)),
        ))
        .await
        .unwrap();
        assert_eq!(link.addrs(), vec![addr]);
        let (sender, events) = tokio::sync::mpsc::channel(64);
        link.serve(sender);
        links.push((link, events));
    }
    let (a, _a_events) = links.remove(0);
    let (b, _b_events) = links.remove(0);
    a_book.set(b.id(), Standing::Accepted);
    b_book.set(a.id(), Standing::Accepted);
    let peer = bounded(b.dial(a.id(), &a.addrs())).await.unwrap();
    bounded(peer.hello(&hello())).await.unwrap();
    assert!(
        peer.connection()
            .paths()
            .iter()
            .any(|path| path.is_selected() && matches!(path.remote_addr(), TransportAddr::Ip(_)))
    );
    let (relay_only, _events) = network(
        radio_link::endpoint::NetworkRelays::new(&[relay.to_string()], &[]).unwrap(),
        Book::new(),
    )
    .await;
    assert!(relay_only.addrs().is_empty());
    bounded(relay_only.close()).await;
    bounded(a.close()).await;
    bounded(b.close()).await;
    bounded(server.shutdown()).await.unwrap();
}

#[tokio::test]
async fn a_member_keeps_her_home_relay_and_fails_over_to_the_runner_up() {
    use radio_link::{endpoint::NetworkRelays, home_relay::home_relays_of};
    use std::collections::BTreeSet;
    use tokio::time::{Instant, sleep};

    async fn at_home(link: &Link, relay: &iroh::RelayUrl) {
        timeout(Duration::from_secs(10), async {
            loop {
                let urls = link
                    .endpoint()
                    .addr()
                    .relay_urls()
                    .cloned()
                    .collect::<BTreeSet<_>>();
                if link.home_relay().as_ref() == Some(relay)
                    && urls == BTreeSet::from([relay.clone()])
                {
                    break;
                }
                sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("the member did not settle on the expected relay within 10 seconds");
    }

    async fn send(
        dialer: &Link,
        member: &Link,
        events: &mut tokio::sync::mpsc::Receiver<radio_link::link::Event>,
        counter: u64,
    ) {
        let signer = SecretKey::generate();
        let record = radio_link::membership::sign(
            radio_link::membership::RecordBody::Removal {
                fleet: FLEET.into(),
                signer: signer.public().to_string(),
                counter,
                subject: SecretKey::generate().public().to_string(),
            },
            &signer,
        );
        timeout(Duration::from_secs(10), async {
            let peer = bounded(dialer.dial(member.id(), &[])).await.unwrap();
            let outgoing = watch(peer.connection().clone());
            bounded(peer.send_record(&record)).await.unwrap();
            let connection = bounded(async {
                loop {
                    if let Some(radio_link::link::Event::Record {
                        record: received,
                        connection,
                        ..
                    }) = events.recv().await
                    {
                        assert_eq!(received, record);
                        break connection;
                    }
                }
            })
            .await;
            let incoming = watch(connection);
            peer.connection().close(0u32.into(), &[]);
            bounded(outgoing).await.unwrap();
            bounded(incoming).await.unwrap();
        })
        .await
        .expect("a fresh relay-only send did not arrive within 10 seconds");
    }

    let a = test_relay().await;
    let b = test_relay().await;
    let urls = [
        test_relay_url(&a).to_string(),
        test_relay_url(&b).to_string(),
    ];
    let relays = NetworkRelays::new(&urls, &[])
        .unwrap()
        .with_timing(Duration::from_millis(500), Duration::from_millis(500));
    let member_book = Book::new();
    let dialer_book = Book::new();
    let (member, mut events) = network(relays.clone(), member_book.clone()).await;
    let (dialer, _events) = network(relays, dialer_book.clone()).await;
    member_book.set(dialer.id(), Standing::Accepted);
    dialer_book.set(member.id(), Standing::Accepted);
    let chosen = home_relays_of(&member.id(), &urls, &[]).unwrap();
    let home: iroh::RelayUrl = chosen.home.parse().unwrap();
    let fallback: iroh::RelayUrl = chosen.fallback.unwrap().parse().unwrap();
    assert_eq!(member.home_relay(), Some(home.clone()));
    at_home(&member, &home).await;
    send(&dialer, &member, &mut events, 1).await;

    let (home_server, fallback_server) = if home == test_relay_url(&a) {
        (a, b)
    } else {
        (b, a)
    };
    let port = home_server.http_addr().unwrap().port();
    bounded(home_server.shutdown()).await.unwrap();
    let lost = Instant::now();
    at_home(&member, &fallback).await;
    assert!(lost.elapsed() < Duration::from_secs(10));
    send(&dialer, &member, &mut events, 2).await;

    use iroh_relay::server::{RelayConfig, Server, ServerConfig};
    let mut config = ServerConfig::default();
    config.relay = Some(RelayConfig::new((std::net::Ipv4Addr::LOCALHOST, port)));
    let restarted = bounded(Server::spawn(config)).await.unwrap();
    at_home(&member, &home).await;
    send(&dialer, &member, &mut events, 3).await;
    bounded(member.close()).await;
    bounded(dialer.close()).await;
    bounded(restarted.shutdown()).await.unwrap();
    bounded(fallback_server.shutdown()).await.unwrap();
}
