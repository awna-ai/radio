use super::*;
use iroh_relay::ExportKeyingMaterial;
use std::{future::poll_fn, io::Write as _, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use tokio_rustls::{TlsConnector, client::TlsStream as ClientStream};

pub(crate) fn configs() -> (Arc<rustls::ServerConfig>, Arc<rustls::ClientConfig>) {
    configs_with_provider(rustls::crypto::ring::default_provider())
}

fn configs_with_provider(
    provider: rustls::crypto::CryptoProvider,
) -> (Arc<rustls::ServerConfig>, Arc<rustls::ClientConfig>) {
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let provider = Arc::new(provider);
    let server = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.der().clone()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(signing_key.serialize_der()).into(),
        )
        .unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert.der().clone()).unwrap();
    let client = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    (Arc::new(server), Arc::new(client))
}

async fn deadline<F: std::future::Future>(future: F) -> F::Output {
    tokio::time::timeout(Duration::from_secs(10), future)
        .await
        .expect("the TLS exchange did not finish")
}

async fn sockets() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (server, _) = listener.accept().await.unwrap();
    (server, client)
}

async fn pair() -> (TlsStream, ClientStream<TcpStream>) {
    let (server_config, client_config) = configs();
    let (server, client) = sockets().await;
    let connector = TlsConnector::from(client_config);
    let (server, client) = tokio::join!(
        accept(server, server_config),
        connector.connect(
            rustls::pki_types::ServerName::try_from("localhost").unwrap(),
            client
        )
    );
    (server.unwrap(), client.unwrap())
}

fn payload(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

async fn exchanged() -> (TlsStream, ClientStream<TcpStream>) {
    let (mut server, mut client) = pair().await;
    for size in [5, 100 * 1024] {
        let data = payload(size);
        let mut received = vec![0; size];
        let (sent, read) = tokio::join!(
            async {
                client.write_all(&data).await.unwrap();
                client.flush().await
            },
            server.read_exact(&mut received)
        );
        sent.unwrap();
        read.unwrap();
        assert_eq!(received, data);
        received.fill(255);
        let (sent, read) = tokio::join!(
            async {
                server.write_all(&data).await.unwrap();
                server.flush().await
            },
            client.read_exact(&mut received)
        );
        sent.unwrap();
        read.unwrap();
        assert_eq!(received, data);
    }
    (server, client)
}

#[tokio::test]
async fn records_round_trip_in_order() {
    deadline(exchanged()).await;
}

#[tokio::test]
async fn a_small_read_buffer_keeps_the_plain_remainder() {
    deadline(async {
        let (mut server, mut client) = pair().await;
        let data = payload(10_000);
        client.write_all(&data).await.unwrap();
        client.flush().await.unwrap();
        let mut received = Vec::new();
        while received.len() < data.len() {
            let mut storage = [0; 100];
            let mut buf = ReadBuf::new(&mut storage);
            poll_fn(|cx| Pin::new(&mut server).poll_read(cx, &mut buf))
                .await
                .unwrap();
            assert!(!buf.filled().is_empty());
            received.extend_from_slice(buf.filled());
        }
        assert_eq!(received, data);
        assert_eq!(server.held(), 0);
    })
    .await;
}

#[tokio::test]
async fn idle_holds_no_tls_buffers() {
    deadline(async {
        let (server, _client) = exchanged().await;
        assert_eq!(server.held(), 0);
    })
    .await;
}

async fn raw_pair() -> (TlsStream, TcpStream, rustls::ClientConnection) {
    let (server_config, client_config) = configs();
    let (server, mut client) = sockets().await;
    let handshake = async {
        let mut connection = rustls::ClientConnection::new(
            client_config,
            rustls::pki_types::ServerName::try_from("localhost").unwrap(),
        )
        .unwrap();
        loop {
            let mut outgoing = Vec::new();
            while connection.wants_write() {
                connection.write_tls(&mut outgoing).unwrap();
            }
            client.write_all(&outgoing).await.unwrap();
            if !connection.is_handshaking() {
                return (client, connection);
            }
            let mut incoming = [0; MAX_RECORD];
            let n = client.read(&mut incoming).await.unwrap();
            assert_ne!(n, 0);
            connection.read_tls(&mut &incoming[..n]).unwrap();
            connection.process_new_packets().unwrap();
        }
    };
    let (server, (client, connection)) = tokio::join!(accept(server, server_config), handshake);
    (server.unwrap(), client, connection)
}

#[tokio::test]
async fn half_a_record_is_held_then_released() {
    deadline(async {
        let (mut server, mut client, mut connection) = raw_pair().await;
        let data = payload(1000);
        connection.writer().write_all(&data).unwrap();
        let mut record = Vec::new();
        while connection.wants_write() {
            connection.write_tls(&mut record).unwrap();
        }
        client.write_all(&record[..record.len() / 2]).await.unwrap();
        let mut storage = [0; 1000];
        poll_fn(|cx| {
            let mut buf = ReadBuf::new(&mut storage);
            assert!(Pin::new(&mut server).poll_read(cx, &mut buf).is_pending());
            if server.held() == 0 {
                return Poll::Pending;
            }
            assert!(server.held() <= 1300, "held {} bytes", server.held());
            Poll::Ready(())
        })
        .await;
        client.write_all(&record[record.len() / 2..]).await.unwrap();
        server.read_exact(&mut storage).await.unwrap();
        assert_eq!(storage.as_slice(), data);
        assert_eq!(server.held(), 0);
    })
    .await;
}

#[tokio::test]
async fn flushed_output_is_released() {
    deadline(async {
        let (mut server, mut client) = pair().await;
        let data = payload(50 * 1024);
        let mut received = vec![0; data.len()];
        let ((), read) = tokio::join!(
            async {
                server.write_all(&data).await.unwrap();
                server.flush().await.unwrap();
                assert_eq!(server.held(), 0);
            },
            client.read_exact(&mut received)
        );
        read.unwrap();
        assert_eq!(received, data);
    })
    .await;
}

#[tokio::test]
async fn a_slow_reader_bounds_pending_output() {
    deadline(async {
        let (mut server, _client) = pair().await;
        let data = payload(16 * 1024);
        let mut completed = 0;
        let limit = 64 * 1024 * 1024 / data.len();
        let result = tokio::time::timeout(Duration::from_secs(2), async {
            for _ in 0..limit {
                server.write_all(&data).await.unwrap();
                completed += 1;
                tokio::task::yield_now().await;
            }
        })
        .await;
        assert!(
            result.is_err(),
            "all writes completed without back pressure"
        );
        assert!(completed < limit);
        let bound = MAX_PENDING_WRITE + 16 * 1024 + 1024;
        assert!(server.held() <= bound, "held {} bytes", server.held());
    })
    .await;
}

#[tokio::test]
async fn close_notify_ends_reads_cleanly_both_ways() {
    deadline(async {
        let (mut server, mut client) = pair().await;
        client.shutdown().await.unwrap();
        assert_eq!(server.read(&mut [0; 1]).await.unwrap(), 0);
        server.shutdown().await.unwrap();
        server.shutdown().await.unwrap();
        assert_eq!(client.read(&mut [0; 1]).await.unwrap(), 0);
        assert!(server.write_all(b"after close").await.is_err());
    })
    .await;
}

#[tokio::test]
async fn truncation_is_an_error_and_the_stream_stays_failed() {
    deadline(async {
        let (mut server, client) = pair().await;
        let (mut socket, _) = client.into_inner();
        socket.shutdown().await.unwrap();
        assert_eq!(
            server.read(&mut [0; 1]).await.unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
        assert!(server.read(&mut [0; 1]).await.is_err());
        assert!(server.write_all(b"after failure").await.is_err());
        assert!(server.flush().await.is_err());
        assert!(server.shutdown().await.is_err());
    })
    .await;
}

#[tokio::test]
async fn non_tls_and_repeated_record_headers_are_refused() {
    deadline(async {
        let (config, _) = configs();
        let (server, mut client) = sockets().await;
        let request = b"GET / HTTP/1.1\r\n".repeat(14);
        client.write_all(&request[..200]).await.unwrap();
        assert_eq!(accept(server, config.clone()).await.err().unwrap().kind(), io::ErrorKind::InvalidData);

        let (server, mut client) = sockets().await;
        let record = [22, 3, 3, 0x40, 0];
        let bytes = record.repeat(70 * 1024 / record.len() + 1);
        let mut accepting = Box::pin(accept(server, config));
        let mut sent = 0;
        loop {
            tokio::select! {
                biased;
                result = &mut accepting => {
                    assert_eq!(result.err().unwrap().kind(), io::ErrorKind::InvalidData);
                    assert!(sent < 70 * 1024, "accepted all the invalid input");
                    break;
                }
                _ = tokio::time::sleep(Duration::from_millis(1)) => {
                    let end = (sent + 512).min(bytes.len());
                    if let Err(error) = client.write_all(&bytes[sent..end]).await {
                        assert!(matches!(error.kind(), io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset));
                        assert!(accepting.await.is_err());
                        assert!(sent < 70 * 1024);
                        break;
                    }
                    sent = end;
                    assert!(sent < bytes.len(), "accepted all the invalid input");
                }
            }
        }
    })
    .await;
}

#[tokio::test]
async fn a_key_update_keeps_data_flowing_both_ways() {
    deadline(async {
        let (mut server, mut client) = pair().await;
        client.get_mut().1.refresh_traffic_keys().unwrap();
        client.write_all(b"first").await.unwrap();
        client.flush().await.unwrap();
        let mut received = [0; 5];
        server.read_exact(&mut received).await.unwrap();
        assert_eq!(&received, b"first");
        server.write_all(b"reply").await.unwrap();
        server.flush().await.unwrap();
        client.read_exact(&mut received).await.unwrap();
        assert_eq!(&received, b"reply");
        client.write_all(b"after").await.unwrap();
        client.flush().await.unwrap();
        server.read_exact(&mut received).await.unwrap();
        assert_eq!(&received, b"after");
        assert_eq!(server.held(), 0);
    })
    .await;
}

#[tokio::test]
async fn tls_has_no_keying_material() {
    deadline(async {
        let (server, _client) = pair().await;
        assert!(
            server
                .export_keying_material([0; 32], b"label", Some(b"context"))
                .is_none()
        );
    })
    .await;
}

fn client_output(client: &mut rustls::ClientConnection) -> Vec<u8> {
    let mut output = Vec::new();
    while client.wants_write() {
        client.write_tls(&mut output).unwrap();
    }
    output
}

fn deliver_output(server: &mut Session, client: &mut rustls::ClientConnection) {
    let output = std::mem::take(&mut server.outgoing);
    let mut input = output.as_slice();
    while !input.is_empty() {
        assert_ne!(client.read_tls(&mut input).unwrap(), 0);
        client.process_new_packets().unwrap();
    }
}

fn engine_pair() -> (Session, rustls::ClientConnection) {
    engine_pair_with_configs(configs())
}

fn engine_pair_with_configs(
    (server, client): (Arc<rustls::ServerConfig>, Arc<rustls::ClientConfig>),
) -> (Session, rustls::ClientConnection) {
    let mut server = Session::new(server).unwrap();
    let mut client = rustls::ClientConnection::new(
        client,
        rustls::pki_types::ServerName::try_from("localhost").unwrap(),
    )
    .unwrap();
    client.set_buffer_limit(None);
    for _ in 0..100 {
        server.incoming.extend(client_output(&mut client));
        loop {
            let step = server
                .process_incoming(&mut ReadBuf::new(&mut []), Operation::Handshake)
                .unwrap();
            match step {
                Step::Transmit => deliver_output(&mut server, &mut client),
                Step::Read => break,
                Step::Done => {
                    assert!(server.handshake_done);
                    assert!(!client.is_handshaking());
                    assert_eq!(server.incoming.capacity(), 0);
                    assert_eq!(server.outgoing.capacity(), 0);
                    return (server, client);
                }
                Step::Continue => panic!("the handshake did not advance"),
            }
        }
    }
    panic!("the handshake did not finish");
}

fn engine_read(server: &mut Session, size: usize, total: usize) -> Vec<u8> {
    let mut received = Vec::new();
    while received.len() < total {
        let mut storage = vec![0; size];
        let mut buf = ReadBuf::new(&mut storage);
        server.copy_plain(&mut buf);
        if buf.filled().is_empty() {
            server.process_incoming(&mut buf, Operation::Read).unwrap();
        }
        assert!(!buf.filled().is_empty());
        received.extend_from_slice(buf.filled());
    }
    received
}

#[test]
fn engine_records_round_trip_and_release_input() {
    use std::io::Read as _;
    let (mut server, mut client) = engine_pair();
    for size in [5, 100 * 1024] {
        let data = payload(size);
        client.writer().write_all(&data).unwrap();
        server.incoming.extend(client_output(&mut client));
        assert_eq!(engine_read(&mut server, 16 * 1024, size), data);
        assert_eq!(server.incoming.capacity(), 0);
        assert_eq!(server.plain.capacity(), 0);
        for chunk in data.chunks(16 * 1024) {
            assert_eq!(
                server
                    .process_incoming(&mut ReadBuf::new(&mut []), Operation::Write(chunk))
                    .unwrap(),
                Step::Done
            );
            deliver_output(&mut server, &mut client);
            let mut received = vec![0; chunk.len()];
            client.reader().read_exact(&mut received).unwrap();
            assert_eq!(received, chunk);
        }
    }
}

#[test]
fn engine_small_reads_release_plain_remainders() {
    let (mut server, mut client) = engine_pair();
    let data = payload(10_000);
    client.writer().write_all(&data).unwrap();
    server.incoming.extend(client_output(&mut client));
    assert_eq!(engine_read(&mut server, 100, data.len()), data);
    assert_eq!(server.plain.capacity(), 0);
    assert_eq!(server.incoming.capacity(), 0);
}

#[test]
fn engine_partial_records_are_retained_then_released() {
    let (mut server, mut client) = engine_pair();
    let data = payload(1000);
    client.writer().write_all(&data).unwrap();
    let record = client_output(&mut client);
    server
        .incoming
        .extend_from_slice(&record[..record.len() / 2]);
    assert_eq!(
        server
            .process_incoming(&mut ReadBuf::new(&mut [0; 1000]), Operation::Read)
            .unwrap(),
        Step::Read
    );
    assert!(server.incoming.capacity() > 0);
    assert!(server.incoming.capacity() <= 1300);
    server
        .incoming
        .extend_from_slice(&record[record.len() / 2..]);
    assert_eq!(engine_read(&mut server, 1000, data.len()), data);
    assert_eq!(server.incoming.capacity(), 0);
}

#[test]
fn engine_close_notify_is_read_and_sent() {
    let (mut server, mut client) = engine_pair();
    client.send_close_notify();
    server.incoming.extend(client_output(&mut client));
    assert_eq!(
        server
            .process_incoming(&mut ReadBuf::new(&mut [0; 1]), Operation::Read)
            .unwrap(),
        Step::Done
    );
    assert!(server.peer_closed);
    assert_eq!(
        server
            .process_incoming(&mut ReadBuf::new(&mut []), Operation::Close)
            .unwrap(),
        Step::Done
    );
    assert!(server.close_queued);
    assert!(!server.outgoing.is_empty());
    let output = std::mem::take(&mut server.outgoing);
    client.read_tls(&mut output.as_slice()).unwrap();
    assert!(client.process_new_packets().unwrap().peer_has_closed());
}

#[test]
fn engine_key_updates_keep_data_flowing() {
    use std::io::Read as _;
    let (mut server, mut client) = engine_pair();
    client.refresh_traffic_keys().unwrap();
    client.writer().write_all(b"first").unwrap();
    server.incoming.extend(client_output(&mut client));
    assert_eq!(engine_read(&mut server, 5, 5), b"first");
    loop {
        match server
            .process_incoming(&mut ReadBuf::new(&mut []), Operation::Write(b"reply"))
            .unwrap()
        {
            Step::Transmit => deliver_output(&mut server, &mut client),
            Step::Done => break,
            step => panic!("unexpected TLS state: {step:?}"),
        }
    }
    deliver_output(&mut server, &mut client);
    let mut received = [0; 5];
    client.reader().read_exact(&mut received).unwrap();
    assert_eq!(&received, b"reply");
    client.writer().write_all(b"after").unwrap();
    server.incoming.extend(client_output(&mut client));
    assert_eq!(engine_read(&mut server, 5, 5), b"after");
}

#[test]
fn engine_writes_preserve_waiting_plaintext() {
    let (mut server, mut client) = engine_pair();
    client.writer().write_all(b"waiting").unwrap();
    server.incoming.extend(client_output(&mut client));
    assert_eq!(
        server
            .process_incoming(&mut ReadBuf::new(&mut []), Operation::Write(b"reply"))
            .unwrap(),
        Step::Done
    );
    assert_eq!(engine_read(&mut server, 3, 7), b"waiting");
    assert_eq!(server.plain.capacity(), 0);
}

#[test]
fn engine_refuses_non_tls_input() {
    let (config, _) = configs();
    let mut server = Session::new(config).unwrap();
    server.incoming = b"GET / HTTP/1.1\r\n".repeat(14);
    assert_eq!(
        server
            .process_incoming(&mut ReadBuf::new(&mut []), Operation::Handshake)
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );
}

#[test]
fn engine_input_is_bounded_before_allocation_and_stays_failed() {
    let (config, _) = configs();
    let mut server = Session::new(config).unwrap();
    server.append(&vec![0; MAX_INCOMING - 1]).unwrap();
    let capacity = server.incoming.capacity();
    assert_eq!(
        server.append(&[0]).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(server.incoming.len(), MAX_INCOMING - 1);
    assert_eq!(server.incoming.capacity(), capacity);
    assert!(server.failed);
    assert!(server.append(&[]).is_err());
    assert!(
        server
            .process_incoming(&mut ReadBuf::new(&mut []), Operation::Handshake)
            .is_err()
    );
}

#[test]
fn engine_protocol_errors_stay_failed() {
    let (config, _) = configs();
    let mut server = Session::new(config).unwrap();
    server.append(b"GET / HTTP/1.1\r\n").unwrap();
    assert!(
        server
            .process_incoming(&mut ReadBuf::new(&mut []), Operation::Handshake)
            .is_err()
    );
    assert!(server.failed);
    assert!(server.append(&[]).is_err());
    assert!(
        server
            .process_incoming(&mut ReadBuf::new(&mut []), Operation::Read)
            .is_err()
    );
}

#[test]
fn engine_reads_append_to_a_filled_buffer() {
    let (mut server, mut client) = engine_pair();
    client.writer().write_all(b"after").unwrap();
    server.incoming.extend(client_output(&mut client));
    let mut storage = [0; 32];
    let mut buf = ReadBuf::new(&mut storage);
    buf.put_slice(b"before");
    server.process_incoming(&mut buf, Operation::Read).unwrap();
    assert_eq!(buf.filled(), b"beforeafter");
}

#[test]
fn engine_filled_buffers_do_not_skip_pending_control_records() {
    let (mut server, mut client) = engine_pair();
    match server.tls.process_tls_records(&mut []).state.unwrap() {
        ConnectionState::WriteTraffic(traffic) => traffic.refresh_traffic_keys().unwrap(),
        _ => panic!("the handshake is not complete"),
    }
    client.writer().write_all(b"after").unwrap();
    server.incoming.extend(client_output(&mut client));
    let mut storage = [0; 32];
    let mut buf = ReadBuf::new(&mut storage);
    buf.put_slice(b"before");
    let step = server.process_incoming(&mut buf, Operation::Read).unwrap();
    if step == Step::Transmit {
        deliver_output(&mut server, &mut client);
        server.process_incoming(&mut buf, Operation::Read).unwrap();
    } else {
        assert_eq!(step, Step::Done);
    }
    assert_eq!(buf.filled(), b"beforeafter");
}

#[test]
fn engine_kept_tail_has_no_spare_capacity() {
    let (mut server, mut client) = engine_pair();
    let data = payload(1000);
    client.writer().write_all(&data).unwrap();
    let record = client_output(&mut client);
    let half = record.len() / 2;
    server.append(&record[..half]).unwrap();
    server
        .process_incoming(&mut ReadBuf::new(&mut [0; 1000]), Operation::Read)
        .unwrap();
    let mut delivery = record[half..].to_vec();
    for _ in 0..4 {
        client.writer().write_all(&data).unwrap();
        delivery.extend(client_output(&mut client));
    }
    let end = delivery.len() - (record.len() - half);
    server.append(&delivery[..end]).unwrap();
    assert_eq!(engine_read(&mut server, 1000, 4000), data.repeat(4));
    assert_eq!(server.incoming.len(), half);
    assert!(server.incoming.len() < record.len());
    assert_eq!(server.incoming.capacity(), server.incoming.len());
    server.append(&delivery[end..]).unwrap();
    assert_eq!(engine_read(&mut server, 1000, 1000), data);
    assert_eq!(
        server.incoming.capacity() + server.plain.capacity() + server.outgoing.capacity(),
        0
    );
}

#[test]
fn engine_many_tiny_records_fill_one_read_in_order() {
    let (mut server, mut client) = engine_pair();
    let data = payload(500);
    let mut delivery = Vec::new();
    for byte in &data {
        client.writer().write_all(&[*byte]).unwrap();
        delivery.extend(client_output(&mut client));
    }
    server.append(&delivery).unwrap();
    let mut storage = [0; 16 * 1024];
    let mut buf = ReadBuf::new(&mut storage);
    server.process_incoming(&mut buf, Operation::Read).unwrap();
    assert_eq!(buf.filled(), data);
    assert_eq!(server.incoming.capacity(), 0);
    assert_eq!(server.plain.capacity(), 0);
}

#[tokio::test]
async fn split_reads_do_not_take_the_writers_waker() {
    let (server, client) = deadline(pair()).await;
    let (mut server_read, mut server_write) = tokio::io::split(server);
    let (mut client_read, mut client_write) = tokio::io::split(client);
    let mut writer = tokio::spawn(async move {
        let data = payload(2 * 1024 * 1024);
        for chunk in data.chunks(64 * 1024) {
            server_write.write_all(chunk).await.unwrap();
        }
        server_write.flush().await.unwrap();
    });
    let reader = tokio::spawn(async move {
        loop {
            server_read.read_exact(&mut [0; 64]).await.unwrap();
        }
    });
    let sender = tokio::spawn(async move {
        loop {
            client_write.write_all(&[17; 64]).await.unwrap();
            client_write.flush().await.unwrap();
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    });
    let mut receiver = tokio::spawn(async move {
        let expected = payload(2 * 1024 * 1024);
        let mut received = Vec::new();
        while received.len() < expected.len() {
            let mut storage = [0; 16 * 1024];
            let n = client_read.read(&mut storage).await.unwrap();
            assert_ne!(n, 0);
            received.extend_from_slice(&storage[..n]);
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert_eq!(received, expected);
    });
    let result = tokio::time::timeout(Duration::from_secs(20), async {
        (&mut writer).await.unwrap();
        (&mut receiver).await.unwrap();
    })
    .await;
    writer.abort();
    receiver.abort();
    reader.abort();
    sender.abort();
    result.expect("the split writer stalled");
}

fn renegotiation_configs() -> (Arc<rustls::ServerConfig>, Arc<rustls::ClientConfig>) {
    let mut provider = rustls::crypto::ring::default_provider();
    provider.cipher_suites =
        vec![rustls::crypto::ring::cipher_suite::TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256];
    let (server, client) = configs_with_provider(provider);
    let mut client = (*client).clone();
    client.enable_secret_extraction = true;
    (server, Arc::new(client))
}

fn data_then_renegotiation(client: rustls::ClientConnection) -> Vec<u8> {
    use rustls::crypto::cipher::{OutboundChunks, OutboundPlainMessage};

    assert_eq!(
        client.protocol_version(),
        Some(rustls::ProtocolVersion::TLSv1_2)
    );
    let (mut sequence, secrets) = client.dangerous_extract_secrets().unwrap().tx;
    let (key, iv) = match secrets {
        rustls::ConnectionTrafficSecrets::Chacha20Poly1305 { key, iv } => (key, iv),
        _ => panic!("unexpected cipher suite"),
    };
    let suite =
        match rustls::crypto::ring::cipher_suite::TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256 {
            rustls::SupportedCipherSuite::Tls12(suite) => suite,
            _ => unreachable!(),
        };
    let mut encrypter = suite.aead_alg.encrypter(key, iv.as_ref(), &[]);
    let mut record = |typ, body: &[u8]| {
        let message = OutboundPlainMessage {
            typ,
            version: rustls::ProtocolVersion::TLSv1_2,
            payload: OutboundChunks::Single(body),
        };
        let output = encrypter.encrypt(message, sequence).unwrap().encode();
        sequence += 1;
        output
    };
    let mut body = vec![0x03, 0x03];
    body.extend_from_slice(&[7; 32]);
    body.push(0); // Empty session id.
    body.extend_from_slice(&[0x00, 0x02, 0xcc, 0xa9]); // One cipher suite.
    body.extend_from_slice(&[0x01, 0x00]); // Null compression.
    let mut hello = vec![1, 0, 0, body.len() as u8];
    hello.extend_from_slice(&body);
    let mut flight = record(rustls::ContentType::ApplicationData, b"hello");
    flight.extend(record(rustls::ContentType::Handshake, &hello));
    flight
}

#[test]
fn engine_a_read_that_delivered_bytes_finishes_before_transmitting() {
    let (mut server, client) = engine_pair_with_configs(renegotiation_configs());
    server.append(&data_then_renegotiation(client)).unwrap();
    let mut storage = [0; 100];
    let mut buf = ReadBuf::new(&mut storage);
    let step = server.process_incoming(&mut buf, Operation::Read).unwrap();
    assert_eq!(buf.filled(), b"hello");
    assert_eq!(step, Step::Done);
    assert!(!server.outgoing.is_empty());
    assert_eq!(
        server
            .process_incoming(&mut ReadBuf::new(&mut []), Operation::Read)
            .unwrap(),
        Step::Transmit
    );
}

#[tokio::test]
async fn a_read_that_delivered_bytes_never_returns_pending() {
    deadline(async {
        let (server_config, client_config) = renegotiation_configs();
        let (server, mut client) = sockets().await;
        let handshake = async {
            let mut connection = rustls::ClientConnection::new(
                client_config,
                rustls::pki_types::ServerName::try_from("localhost").unwrap(),
            )
            .unwrap();
            loop {
                client
                    .write_all(&client_output(&mut connection))
                    .await
                    .unwrap();
                if !connection.is_handshaking() {
                    return connection;
                }
                let mut incoming = [0; MAX_RECORD];
                let n = client.read(&mut incoming).await.unwrap();
                assert_ne!(n, 0);
                connection.read_tls(&mut &incoming[..n]).unwrap();
                connection.process_new_packets().unwrap();
            }
        };
        let (server, connection) = tokio::join!(accept(server, server_config), handshake);
        let mut server = server.unwrap();
        let data = payload(16 * 1024);
        for writes in 0..100_000 {
            let result =
                poll_fn(|cx| Poll::Ready(Pin::new(&mut server).poll_write(cx, &data))).await;
            match result {
                Poll::Pending => break,
                Poll::Ready(result) => {
                    result.unwrap();
                    assert!(writes < 99_999, "the send buffer did not fill");
                }
            }
        }
        client
            .write_all(&data_then_renegotiation(connection))
            .await
            .unwrap();
        client.flush().await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut storage = [0; 100];
        let mut buf = ReadBuf::new(&mut storage);
        let result = poll_fn(|cx| Poll::Ready(Pin::new(&mut server).poll_read(cx, &mut buf))).await;
        assert_eq!(buf.filled(), b"hello");
        assert!(
            matches!(result, Poll::Ready(Ok(()))),
            "unexpected read result: {result:?}"
        );
    })
    .await;
}
