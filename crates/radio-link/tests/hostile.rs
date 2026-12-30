mod common;

use common::hostile::hostile;
use common::*;
use iroh::endpoint::{ConnectOptions, ConnectionError};
use radio_link::{
    admit::{Limits, Standing},
    endpoint::ALPN,
    frame::{self, CONTROL_CAP},
    link::{Event, REFUSED},
    wire::{Answer, Request},
};
use std::time::Duration;
use tokio::time::timeout;

#[tokio::test]
async fn an_unknown_alpn_fails_the_handshake() {
    let book = Book::new();
    let (server, mut events) = bind(book.clone(), Limits::default()).await;
    let client = hostile().await;
    book.set(client.id(), Standing::Accepted);
    assert!(
        bounded(client.connect(address(&server), b"radio/2"))
            .await
            .is_err()
    );
    empty(&mut events).await;
    bounded(client.close()).await;
    bounded(server.close()).await;
}

#[tokio::test]
async fn removed_member_cannot_replay_a_hello_in_early_data() {
    let book = Book::new();
    let (server, mut events) = bind(book.clone(), Limits::default()).await;
    let client = hostile().await;
    book.set(client.id(), Standing::Accepted);
    let connection = bounded(client.connect(address(&server), ALPN))
        .await
        .unwrap();
    let (mut send, mut recv) = bounded(connection.open_bi()).await.unwrap();
    bounded(frame::write(
        &mut send,
        &Request::Hello { hello: hello() },
        CONTROL_CAP,
    ))
    .await
    .unwrap();
    send.finish().unwrap();
    let answer: Answer = bounded(frame::read(&mut recv, CONTROL_CAP)).await.unwrap();
    assert!(matches!(answer, Answer::Hello { .. }));
    match bounded(events.recv()).await.unwrap() {
        Event::Hello { from, .. } => assert_eq!(from, client.id()),
        _ => panic!("expected hello"),
    }
    connection.close(0u32.into(), &[]);
    drop(send);
    drop(recv);
    drop(connection);
    book.set(client.id(), Standing::Refused);
    let connecting =
        bounded(client.connect_with_opts(address(&server), ALPN, ConnectOptions::new()))
            .await
            .unwrap();
    let early = match connecting.into_0rtt() {
        Ok(connection) => connection,
        Err(_) => panic!("the server issued no ticket"),
    };
    let (mut send, _recv) = bounded(early.open_bi()).await.unwrap();
    bounded(frame::write(
        &mut send,
        &Request::Hello { hello: hello() },
        CONTROL_CAP,
    ))
    .await
    .unwrap();
    send.finish().unwrap();
    match bounded(early.closed()).await {
        ConnectionError::ApplicationClosed(close) => {
            assert_eq!(close.error_code, REFUSED.into());
            assert!(close.reason.is_empty());
        }
        other => panic!("expected an application close, got {other:?}"),
    }
    empty(&mut events).await;
    bounded(client.close()).await;
    bounded(server.close()).await;
}

#[tokio::test]
async fn a_close_does_not_wait_for_a_slow_computer_that_stopped_answering() {
    let book = Book::new();
    let limits = Limits {
        close: Duration::from_millis(100),
        dial: Duration::from_secs(20),
        ..Limits::default()
    };
    let (link, _events) = bind(book.clone(), limits).await;
    let (tell, told) = tokio::sync::oneshot::channel();
    let (_answer_again, silent) = std::sync::mpsc::channel::<()>();
    // A thread of its own, so it can stop answering while the link goes on.
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let endpoint = hostile().await;
                tell.send((endpoint.id(), endpoint.bound_sockets()))
                    .unwrap();
                let incoming = endpoint.accept().await.unwrap();
                // The first round trip sets how long a close waits: about nine times as long. It
                // counts from the last packet sent, and those go out after 0, 1, 3 and 7 seconds.
                std::thread::sleep(Duration::from_secs(5));
                let _connection = incoming.await.unwrap();
                let _ = silent.recv();
            });
    });
    let (peer, addrs) = bounded(told).await.unwrap();
    book.set(peer, Standing::Accepted);
    let connection = link.dial(peer, &addrs).await.unwrap();
    let round_trip = connection
        .connection()
        .rtt(iroh::endpoint::PathId::ZERO)
        .unwrap();
    assert!(round_trip > Duration::from_millis(500), "{round_trip:?}");
    timeout(Duration::from_secs(4), link.close())
        .await
        .expect("the close waited for the other computer");
}
