use super::*;
use futures_lite::StreamExt;
use std::{future::poll_fn, num::NonZeroU32};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

fn frame(op: u8, fin: bool, payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![op | if fin { 128 } else { 0 }];
    match payload.len() {
        0..=125 => bytes.push(128 | payload.len() as u8),
        126..=65535 => {
            bytes.push(128 | 126);
            bytes.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        }
        _ => {
            bytes.push(128 | 127);
            bytes.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        }
    }
    let mask = [3, 7, 11, 13];
    bytes.extend_from_slice(&mask);
    bytes.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    bytes
}
fn pair() -> (WsStream<DuplexStream>, DuplexStream) {
    let (a, b) = tokio::io::duplex(2 * MAX_MESSAGE + 100);
    (WsStream::new(a, None).unwrap(), b)
}
async fn flush(ws: &mut WsStream<DuplexStream>) {
    poll_fn(|cx| Pin::new(&mut *ws).poll_flush(cx))
        .await
        .unwrap();
}
async fn pending(ws: &mut WsStream<DuplexStream>) {
    poll_fn(|cx| {
        assert!(Pin::new(&mut *ws).poll_next(cx).is_pending());
        Poll::Ready(())
    })
    .await;
}
async fn server_frame(peer: &mut DuplexStream) -> (u8, Vec<u8>, u8) {
    let mut head = [0; 2];
    peer.read_exact(&mut head).await.unwrap();
    assert_eq!(head[0] & 128, 128);
    assert_eq!(head[1] & 128, 0);
    let len = match head[1] {
        126 => peer.read_u16().await.unwrap() as usize,
        127 => peer.read_u64().await.unwrap() as usize,
        n => n as usize,
    };
    let mut body = vec![0; len];
    peer.read_exact(&mut body).await.unwrap();
    (head[0] & 15, body, head[1])
}

#[tokio::test]
async fn binary_frames_and_read_buffers() {
    let (mut ws, mut peer) = pair();
    let a = frame(2, true, b"first");
    let b = frame(2, true, b"second");
    peer.write_all(&[a, b].concat()).await.unwrap();
    assert_eq!(ws.next().await.unwrap().unwrap(), "first");
    assert_eq!(
        ws.held(),
        frame(2, true, b"first").len() + frame(2, true, b"second").len()
    );
    assert_eq!(ws.next().await.unwrap().unwrap(), "second");
    assert_eq!(ws.held(), 0);
    let bytes = frame(2, true, b"split");
    for (i, byte) in bytes.iter().enumerate() {
        peer.write_all(&[*byte]).await.unwrap();
        if i + 1 < bytes.len() {
            pending(&mut ws).await;
            assert!(ws.held() > i, "held() too small at i={i}");
            assert!(
                ws.held() <= std::cmp::max(8, 2 * (i + 1)),
                "held() too large at i={i}"
            );
        }
    }
    assert_eq!(ws.next().await.unwrap().unwrap(), "split");
    assert_eq!(ws.held(), 0);
    peer.write_all(&frame(2, true, b"")).await.unwrap();
    assert!(ws.next().await.unwrap().unwrap().is_empty());
}

#[tokio::test]
async fn protocol_errors_send_the_close_status() {
    let mut reserved = frame(2, true, b"");
    reserved[0] |= 64;
    let mut length = vec![130, 255];
    length.extend_from_slice(&(1u64 << 63).to_be_bytes());
    let cases = [
        (vec![130, 0], "a frame was not masked", 1002),
        (reserved, "a reserved bit was set", 1002),
        (frame(3, true, b""), "an unknown frame type", 1002),
        (frame(1, true, b""), "a text frame", 1003),
        (
            frame(9, true, &[0; 126]),
            "a control frame too long or fragmented",
            1002,
        ),
        (
            frame(9, false, b""),
            "a control frame too long or fragmented",
            1002,
        ),
        (frame(0, true, b""), "a continuation with no message", 1002),
        (
            [frame(2, false, b"x"), frame(2, true, b"y")].concat(),
            "a new message inside a message",
            1002,
        ),
        (length, "a frame length out of range", 1002),
    ];
    for (bytes, message, status) in cases {
        let (mut ws, mut peer) = pair();
        peer.write_all(&bytes).await.unwrap();
        peer.shutdown().await.unwrap();
        assert_eq!(ws.next().await.unwrap().unwrap_err().to_string(), message);
        let (op, body, _) = server_frame(&mut peer).await;
        assert_eq!(op, 8);
        assert_eq!(body, (status as u16).to_be_bytes());
        assert!(ws.next().await.is_none());
    }
}

#[tokio::test]
async fn oversized_headers_fail_before_the_payload() {
    let (mut ws, mut peer) = pair();
    let mut header = vec![130, 255];
    header.extend_from_slice(&((MAX_MESSAGE + 1) as u64).to_be_bytes());
    peer.write_all(&header).await.unwrap();
    assert_eq!(
        ws.next().await.unwrap().unwrap_err().to_string(),
        "a message too long"
    );
    assert!(ws.held() <= 14);
    assert_eq!(server_frame(&mut peer).await.1, 1009u16.to_be_bytes());
}

#[tokio::test]
async fn fragmented_messages_obey_the_total_cap() {
    let (mut ws, mut peer) = pair();
    peer.write_all(
        &[
            frame(2, false, b"a"),
            frame(0, false, b"b"),
            frame(0, true, b"c"),
        ]
        .concat(),
    )
    .await
    .unwrap();
    assert_eq!(ws.next().await.unwrap().unwrap(), "abc");
    assert_eq!(ws.held(), 0);
    peer.write_all(&frame(2, false, &vec![0; MAX_MESSAGE]))
        .await
        .unwrap();
    pending(&mut ws).await;
    peer.write_all(&frame(0, true, b"x")).await.unwrap();
    assert_eq!(
        ws.next().await.unwrap().unwrap_err().to_string(),
        "a message too long"
    );
    assert_eq!(server_frame(&mut peer).await.1, 1009u16.to_be_bytes());
}

#[tokio::test]
async fn controls_and_end_of_input() {
    let (mut ws, mut peer) = pair();
    peer.write_all(&frame(9, true, b"hello")).await.unwrap();
    pending(&mut ws).await;
    assert_eq!(server_frame(&mut peer).await, (10, b"hello".to_vec(), 5));
    assert_eq!(ws.held(), 0);
    peer.write_all(&frame(10, true, b"ignored")).await.unwrap();
    pending(&mut ws).await;
    peer.write_all(&frame(8, true, &[3, 232, 1, 2]))
        .await
        .unwrap();
    assert!(ws.next().await.is_none());
    assert_eq!(server_frame(&mut peer).await, (8, vec![3, 232], 2));
    assert!(ws.next().await.is_none());
    let (mut ws, mut peer) = pair();
    peer.shutdown().await.unwrap();
    assert!(ws.next().await.is_none());
    for bytes in [vec![130], frame(2, false, b"")] {
        let (mut ws, mut peer) = pair();
        peer.write_all(&bytes).await.unwrap();
        peer.shutdown().await.unwrap();
        assert_eq!(
            ws.next().await.unwrap().unwrap_err().to_string(),
            "the connection ended inside a frame"
        );
    }
}

#[tokio::test]
async fn pings_without_reading_keep_queued_pongs_bounded() {
    let (io, mut peer) = tokio::io::duplex(1024);
    let mut ws = WsStream::new(io, None).unwrap();
    let ping = frame(9, true, &[0; 125]);
    let mut most_held = 0;
    for _ in 0..2000 {
        peer.write_all(&ping).await.unwrap();
        pending(&mut ws).await;
        most_held = most_held.max(ws.held());
    }
    // A following message proves every ping was read without ending the stream.
    peer.write_all(&frame(2, true, b"after pings"))
        .await
        .unwrap();
    assert_eq!(ws.next().await.unwrap().unwrap(), "after pings");
    let bound = 64 * 1024 + 127 + 16 * 1024;
    assert!(most_held < bound, "held {most_held} bytes, bound {bound}");
}

#[tokio::test]
async fn sink_lengths_flush_and_close() {
    let (mut ws, mut peer) = pair();
    for len in [0, 125, 126, 65535, 65536] {
        let payload = Bytes::from(vec![31; len]);
        poll_fn(|cx| Pin::new(&mut ws).poll_ready(cx))
            .await
            .unwrap();
        Pin::new(&mut ws).start_send(payload.clone()).unwrap();
        flush(&mut ws).await;
        assert_eq!(ws.held(), 0);
        let (op, body, form) = server_frame(&mut peer).await;
        assert_eq!(op, 2);
        assert_eq!(body, payload);
        assert_eq!(
            form,
            if len <= 125 {
                len as u8
            } else if len <= 65535 {
                126
            } else {
                127
            }
        );
    }
    poll_fn(|cx| Pin::new(&mut ws).poll_close(cx))
        .await
        .unwrap();
    assert_eq!(
        server_frame(&mut peer).await,
        (8, 1000u16.to_be_bytes().to_vec(), 2)
    );
    assert!(Pin::new(&mut ws).start_send(Bytes::new()).is_err());
}

#[tokio::test(start_paused = true)]
async fn a_rate_limited_read_waits_for_refill() {
    let (io, mut peer) = tokio::io::duplex(8192);
    let mut rate = ClientRateLimit::new(NonZeroU32::new(10_000).unwrap());
    rate.max_burst_bytes = NonZeroU32::new(1000);
    let mut ws = WsStream::new(io, Some(rate)).unwrap();
    peer.write_all(&frame(2, true, &vec![1; 2000]))
        .await
        .unwrap();
    assert_eq!(ws.next().await.unwrap().unwrap().len(), 2000);
    peer.write_all(&frame(2, true, b"later")).await.unwrap();
    pending(&mut ws).await;
    tokio::time::advance(Duration::from_millis(99)).await;
    pending(&mut ws).await;
    tokio::time::advance(Duration::from_millis(201)).await;
    assert_eq!(ws.next().await.unwrap().unwrap(), "later");
}

#[tokio::test]
async fn unusable_rate_limits_are_refused() {
    let (io, _) = tokio::io::duplex(1);
    let result = WsStream::new(io, Some(ClientRateLimit::new(NonZeroU32::new(1).unwrap())));
    assert_eq!(
        result.err().unwrap().to_string(),
        "the rate limit is not usable"
    );
}

#[test]
fn keying_material_is_delegated() {
    struct Exporter;
    impl ExportKeyingMaterial for Exporter {
        fn export_keying_material<T: AsMut<[u8]>>(
            &self,
            mut output: T,
            label: &[u8],
            context: Option<&[u8]>,
        ) -> Option<T> {
            assert_eq!(label, b"label");
            assert_eq!(context, Some(&b"context"[..]));
            output.as_mut().fill(42);
            Some(output)
        }
    }
    let ws = WsStream::new(Exporter, None).unwrap();
    assert_eq!(
        ws.export_keying_material([0; 4], b"label", Some(b"context")),
        Some([42; 4])
    );
}

#[tokio::test]
async fn a_slow_reader_releases_written_output() {
    let (io, mut peer) = tokio::io::duplex(1024);
    let mut ws = WsStream::new(io, None).unwrap();
    let ping = frame(9, true, &[0; 125]);
    let mut read = [0; 100];
    for _ in 0..40_000 {
        peer.write_all(&ping).await.unwrap();
        pending(&mut ws).await;
        peer.read_exact(&mut read).await.unwrap();
    }
    peer.write_all(&frame(2, true, b"done")).await.unwrap();
    assert_eq!(ws.next().await.unwrap().unwrap(), "done");
    let bound = MAX_PENDING_WRITE + 16 * 1024 + 256;
    assert!(ws.held() < bound, "held {} bytes, bound {bound}", ws.held());
}

#[tokio::test]
async fn many_frames_in_one_read_flush_their_pongs() {
    let (mut ws, mut peer) = pair();
    let mut batch = frame(9, true, b"").repeat(2000);
    batch.extend(frame(2, true, b"after batch"));
    peer.write_all(&batch).await.unwrap();
    assert_eq!(ws.next().await.unwrap().unwrap(), "after batch");
    assert_eq!(ws.held(), 0);
    for _ in 0..2000 {
        assert_eq!(server_frame(&mut peer).await, (10, vec![], 0));
    }
}

fn attach_budget(ws: &mut WsStream<DuplexStream>, budgets: Vec<Arc<Mutex<Bucket>>>) {
    let counts = Arc::new(Mutex::new(std::collections::HashMap::new()));
    let slot = EndpointSlot::take(&counts, iroh::SecretKey::generate().public(), 4).unwrap();
    ws.attach(budgets, slot);
}

#[tokio::test(start_paused = true)]
async fn shared_network_budget_delays_combined_reads_but_not_another_network() {
    let shared = Arc::new(Mutex::new(
        Bucket::new(2000, 1000, Duration::from_millis(100)).unwrap(),
    ));
    let other = Arc::new(Mutex::new(
        Bucket::new(2000, 1000, Duration::from_millis(100)).unwrap(),
    ));
    let (mut first, mut a) = pair();
    let (mut second, mut b) = pair();
    let (mut independent, mut c) = pair();
    attach_budget(&mut first, vec![shared.clone()]);
    attach_budget(&mut second, vec![shared]);
    attach_budget(&mut independent, vec![other]);
    a.write_all(&frame(2, true, &[1; 1400])).await.unwrap();
    assert_eq!(first.next().await.unwrap().unwrap().len(), 1400);
    b.write_all(&frame(2, true, &[2; 1400])).await.unwrap();
    pending(&mut second).await;
    c.write_all(&frame(2, true, &[3; 1400])).await.unwrap();
    assert_eq!(independent.next().await.unwrap().unwrap().len(), 1400);
    tokio::time::advance(Duration::from_millis(799)).await;
    pending(&mut second).await;
    tokio::time::advance(Duration::from_millis(101)).await;
    assert_eq!(second.next().await.unwrap().unwrap().len(), 1400);
}

#[tokio::test]
async fn poisoned_network_budget_ends_the_stream() {
    let budget = Arc::new(Mutex::new(
        Bucket::new(2000, 1000, Duration::from_millis(100)).unwrap(),
    ));
    let poison = budget.clone();
    let _ = std::thread::spawn(move || {
        let _guard = poison.lock().unwrap();
        panic!("poison the budget");
    })
    .join();
    let (mut ws, mut peer) = pair();
    attach_budget(&mut ws, vec![budget]);
    peer.write_all(&frame(2, true, b"garden")).await.unwrap();
    assert!(ws.next().await.unwrap().is_err());
    assert!(ws.next().await.is_none());
}

#[tokio::test(start_paused = true)]
async fn attached_budgets_wait_for_the_latest_deadline() {
    for slow_first in [false, true] {
        let slow = Arc::new(Mutex::new(
            Bucket::new(200, 100, Duration::from_millis(100)).unwrap(),
        ));
        let fast = Arc::new(Mutex::new(
            Bucket::new(200, 1000, Duration::from_millis(100)).unwrap(),
        ));
        let (mut ws, mut peer) = pair();
        attach_budget(
            &mut ws,
            if slow_first {
                vec![slow, fast]
            } else {
                vec![fast, slow]
            },
        );
        peer.write_all(&frame(2, true, &[1; 1000])).await.unwrap();
        pending(&mut ws).await;
        tokio::time::advance(Duration::from_secs(8)).await;
        pending(&mut ws).await;
        tokio::time::advance(Duration::from_millis(100)).await;
        assert_eq!(ws.next().await.unwrap().unwrap().len(), 1000);
    }
}
