use super::*;
use iroh_relay::{client::ClientBuilder, http::ProtocolVersion};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "radio-relay-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
    fn registry(&self) -> Registry {
        Registry::open(&self.0).unwrap()
    }
    fn write(&self, name: &str, body: &[u8], mode: u32) {
        let path = self.0.join(name);
        fs::write(&path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn net(n: u8) -> String {
    format!("{n:064x}")
}
fn key() -> iroh::SecretKey {
    iroh::SecretKey::generate()
}
async fn access(registry: &Registry, key: &iroh::SecretKey) -> Access {
    let (parts, _) = http::Request::new(()).into_parts();
    RelayAccess(registry.clone())
        .on_connect(&ClientRequest::new(
            key.public(),
            ProtocolVersion::V1,
            parts,
        ))
        .await
}
#[tokio::test]
async fn an_unknown_endpoint_is_denied() {
    let temp = Temp::new();
    assert_eq!(
        access(&temp.registry(), &key()).await,
        Access::Deny { reason: None }
    );
}
#[tokio::test]
async fn an_admitted_networks_member_is_allowed() {
    let temp = Temp::new();
    let registry = temp.registry();
    let member = key();
    registry
        .admit(&net(1), &[member.public().to_string()])
        .unwrap();
    assert!(registry.allows(&member.public()));
    assert_eq!(access(&registry, &member).await, Access::Allow);
    assert_eq!(
        access(&registry, &key()).await,
        Access::Deny { reason: None }
    );
}
#[test]
fn networks_stay_apart() {
    let temp = Temp::new();
    let registry = temp.registry();
    let a = key();
    let b = key();
    registry
        .admit(&net(1), &[a.public().to_string(), b.public().to_string()])
        .unwrap();
    registry.admit(&net(2), &[b.public().to_string()]).unwrap();
    assert_eq!(
        registry.networks(),
        vec![(net(1), 2, Limits::LEGACY), (net(2), 1, Limits::LEGACY)]
    );
    assert!(registry.remove(&net(1)).unwrap());
    assert!(!registry.allows(&a.public()));
    assert!(registry.allows(&b.public()));
    registry.admit(&net(2), &[]).unwrap();
    assert!(!registry.allows(&b.public()));
    assert!(!registry.remove(&net(1)).unwrap());
    assert_eq!(registry.networks(), vec![(net(2), 0, Limits::LEGACY)]);
}
#[test]
fn the_registry_survives_a_reopen() {
    let temp = Temp::new();
    let registry = temp.registry();
    let member = key();
    for n in [1, 2] {
        registry
            .admit(&net(n), &[member.public().to_string()])
            .unwrap();
    }
    let reopened = temp.registry();
    assert!(reopened.allows(&member.public()));
    assert_eq!(
        reopened.networks(),
        vec![(net(1), 1, Limits::LEGACY), (net(2), 1, Limits::LEGACY)]
    );
    for (path, mode) in [
        (temp.0.clone(), 0o700),
        (temp.0.join(format!("{}.json", net(1))), 0o600),
    ] {
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            mode
        );
    }
}
#[test]
fn a_damaged_network_file_admits_no_one() {
    let temp = Temp::new();
    let member = key();
    let stranger = key();
    temp.registry()
        .admit(&net(1), &[member.public().to_string()])
        .unwrap();
    let id = stranger.public().to_string();
    let bodies = [
        b"broken".to_vec(),
        serde_json::to_vec(&serde_json::json!({"members": vec![&id; 250_001]})).unwrap(),
        serde_json::to_vec(&serde_json::json!({"members": [&id]})).unwrap(),
        serde_json::to_vec(&serde_json::json!({"members": [&id, &id]})).unwrap(),
        vec![b' '; 16 * 1024 * 1024 + 1],
        serde_json::to_vec(&serde_json::json!({"members": [&id], "extra": true})).unwrap(),
        br#"{"members":["invalid"]}"#.to_vec(),
    ];
    for (i, body) in bodies.iter().enumerate() {
        temp.write(
            &format!("{}.json", net(i as u8 + 2)),
            body,
            if i == 2 { 0o644 } else { 0o600 },
        );
    }
    temp.write("ignored", b"broken", 0o644);
    let registry = temp.registry();
    assert_eq!(
        registry.unreadable(),
        (2..=8)
            .map(|n| format!("{}.json", net(n)))
            .collect::<Vec<_>>()
    );
    assert!(registry.allows(&member.public()));
    assert!(!registry.allows(&stranger.public()));
}
#[test]
fn the_relay_folder_must_be_private() {
    let temp = Temp::new();
    fs::set_permissions(&temp.0, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        Registry::open(&temp.0).unwrap_err(),
        "the relay folder is not usable"
    );
    fs::set_permissions(&temp.0, fs::Permissions::from_mode(0o700)).unwrap();
    let link = Temp::new();
    let path = link.0.join("alias");
    symlink(&temp.0, &path).unwrap();
    assert_eq!(
        Registry::open(&path).unwrap_err(),
        "the relay folder is not usable"
    );
    assert_eq!(
        Registry::open(&path.join("")).unwrap_err(),
        "the relay folder is not usable"
    );
}
#[test]
fn a_read_only_relay_folder_is_refused() {
    let temp = Temp::new();
    fs::set_permissions(&temp.0, fs::Permissions::from_mode(0o500)).unwrap();
    let result = Registry::open(&temp.0);
    fs::set_permissions(&temp.0, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(result.unwrap_err(), "the relay folder is not usable");
}
#[test]
fn opening_an_existing_registry_never_creates_a_folder() {
    let temp = Temp::new();
    let missing = temp.0.join("missing");
    let result = Registry::open_existing(&missing);
    assert_eq!(result.unwrap_err(), "the relay folder is not usable");
    assert!(!missing.exists());
}

#[test]
fn only_open_sweeps_regular_stale_temp_files() {
    let temp = Temp::new();
    let stale = format!(".{}.123-456", net(1));
    temp.write(&stale, b"partial", 0o600);
    let unrelated = format!(".{}.123-x", net(1));
    temp.write(&unrelated, b"keep", 0o600);
    let directory = format!(".{}.1-2", net(2));
    fs::create_dir(temp.0.join(&directory)).unwrap();
    let link = format!(".{}.3-4", net(3));
    symlink(temp.0.join(&stale), temp.0.join(&link)).unwrap();
    Registry::open_existing(&temp.0).unwrap();
    assert!(temp.0.join(&stale).exists());
    temp.registry();
    assert!(!temp.0.join(&stale).exists());
    assert!(temp.0.join(&unrelated).exists());
    assert!(temp.0.join(&directory).is_dir());
    assert!(
        fs::symlink_metadata(temp.0.join(&link))
            .unwrap()
            .is_symlink()
    );
}

fn assert_skipped_without_blocking(temp: &Temp, name: String) {
    let path = temp.0.clone();
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || send.send(Registry::open(&path)).unwrap());
    let registry = receive
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .unwrap();
    assert_eq!(registry.unreadable(), vec![name]);
    assert!(registry.networks().is_empty());
}

#[test]
fn a_symlink_network_file_is_skipped_without_blocking() {
    let temp = Temp::new();
    temp.write("target", br#"{"members":[]}"#, 0o600);
    let name = format!("{}.json", net(1));
    symlink(temp.0.join("target"), temp.0.join(&name)).unwrap();
    assert_skipped_without_blocking(&temp, name);
}

#[test]
fn a_fifo_network_file_is_skipped_without_blocking() {
    use std::os::unix::ffi::OsStrExt;
    let temp = Temp::new();
    let name = format!("{}.json", net(1));
    let path = CString::new(temp.0.join(&name).as_os_str().as_bytes()).unwrap();
    // SAFETY: path is a terminated filename; mkfifo reads it and creates no descriptor.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    assert_skipped_without_blocking(&temp, name);
}

#[test]
fn a_failed_write_preserves_admitted_members() {
    let temp = Temp::new();
    let registry = temp.registry();
    let member = key().public();
    let replacement = key().public();
    registry.admit(&net(1), &[member.to_string()]).unwrap();
    fs::set_permissions(&temp.0, fs::Permissions::from_mode(0o500)).unwrap();
    let result = registry.admit(&net(1), &[replacement.to_string()]);
    fs::set_permissions(&temp.0, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(result.is_err());
    assert!(registry.allows(&member));
    assert!(!registry.allows(&replacement));
    assert_eq!(registry.networks(), vec![(net(1), 1, Limits::LEGACY)]);
    assert!(temp.registry().allows(&member));
}

fn tls(temp: &Temp, quic: bool) -> Tls {
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    temp.write("cert.pem", cert.pem().as_bytes(), 0o644);
    temp.write("key.pem", signing_key.serialize_pem().as_bytes(), 0o600);
    Tls {
        cert: temp.0.join("cert.pem"),
        key: temp.0.join("key.pem"),
        https: "127.0.0.1:0".parse().unwrap(),
        quic: quic.then(|| "127.0.0.1:0".parse().unwrap()),
    }
}

async fn assert_key_refused(temp: &Temp, tls: Tls) {
    let result = serve(
        RelayOptions {
            per_ip: crate::relay::PER_IP_DEFAULT,
            url: None,
            http: "127.0.0.1:0".parse().unwrap(),
            tls: Some(tls),
        },
        temp.registry(),
    )
    .await;
    assert_eq!(result.unwrap_err(), "the relay certificate is not usable");
}

#[tokio::test]
async fn a_public_tls_key_is_refused() {
    let temp = Temp::new();
    let tls = tls(&temp, false);
    fs::set_permissions(&tls.key, fs::Permissions::from_mode(0o644)).unwrap();
    assert_key_refused(&temp, tls).await;
}

#[tokio::test]
async fn a_symlink_tls_key_is_refused() {
    let temp = Temp::new();
    let mut tls = tls(&temp, false);
    let alias = temp.0.join("alias.pem");
    symlink(&tls.key, &alias).unwrap();
    tls.key = alias;
    assert_key_refused(&temp, tls).await;
}

#[tokio::test]
async fn another_users_tls_key_is_refused_when_chown_is_available() {
    use std::os::unix::ffi::OsStrExt;
    let temp = Temp::new();
    let tls = tls(&temp, false);
    let path = CString::new(tls.key.as_os_str().as_bytes()).unwrap();
    // SAFETY: geteuid has no preconditions, and chown reads a terminated path.
    let changed = unsafe { libc::chown(path.as_ptr(), libc::geteuid().wrapping_add(1), !0) };
    if changed != 0 {
        eprintln!("skipped ownership case: chown is not permitted");
        return;
    }
    assert_key_refused(&temp, tls).await;
}

async fn assert_tls_serves(quic: bool) {
    let temp = Temp::new();
    let tls = tls(&temp, quic);
    let server = serve(
        RelayOptions {
            per_ip: crate::relay::PER_IP_DEFAULT,
            url: None,
            http: "127.0.0.1:0".parse().unwrap(),
            tls: Some(tls),
        },
        temp.registry(),
    )
    .await
    .expect("TLS relay must start");
    let https = server.https_addr().expect("HTTPS must be bound");
    assert!(https.ip().is_loopback());
    assert_ne!(https.port(), 0);
    assert_eq!(server.quic_addr().is_some(), quic);
    if let Some(address) = server.quic_addr() {
        assert!(address.ip().is_loopback());
        assert_ne!(address.port(), 0);
    }
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn tls_serves_without_quic() {
    assert_tls_serves(false).await;
}

#[tokio::test]
async fn tls_serves_with_quic() {
    assert_tls_serves(true).await;
}
#[test]
fn refusals_are_exact() {
    let temp = Temp::new();
    let registry = temp.registry();
    assert_eq!(registry.admit("bad", &[]).unwrap_err(), "not a network");
    assert_eq!(
        registry.admit(&net(1), &["bad".into()]).unwrap_err(),
        "not an endpoint id"
    );
    assert_eq!(
        registry
            .admit(&net(1), &vec![key().public().to_string(); 250_001])
            .unwrap_err(),
        "too many members"
    );
    assert!(registry.networks().is_empty());
    assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 0);
}
#[tokio::test]
async fn a_live_relay_admits_only_registered_members() {
    let temp = Temp::new();
    let registry = temp.registry();
    let member = key();
    registry
        .admit(&net(1), &[member.public().to_string()])
        .unwrap();
    let result = serve(
        RelayOptions {
            per_ip: crate::relay::PER_IP_DEFAULT,
            url: None,
            http: "127.0.0.1:0".parse().unwrap(),
            tls: None,
        },
        registry.clone(),
    )
    .await;
    assert!(result.is_ok(), "relay must start: {result:?}");
    let server = result.unwrap();
    let url: iroh::RelayUrl = format!("http://{}", server.http_addr().unwrap())
        .parse()
        .unwrap();
    assert!(server.quic_addr().is_none());
    let connect = |secret| {
        ClientBuilder::new(url.clone(), secret, iroh::dns::DnsResolver::new()).tls_client_config(
            iroh_relay::tls::CaTlsConfig::default()
                .client_config(std::sync::Arc::new(rustls::crypto::ring::default_provider()))
                .unwrap(),
        )
    };
    let client = tokio::time::timeout(Duration::from_secs(5), connect(member.clone()).connect())
        .await
        .unwrap()
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(5), connect(key()).connect())
            .await
            .unwrap()
            .is_err()
    );
    registry.remove(&net(1)).unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(5), connect(member).connect())
            .await
            .unwrap()
            .is_err()
    );
    drop(client);
    server.shutdown().await.unwrap();
}

#[test]
fn a_failed_folder_sync_after_rename_updates_memory() {
    let temp = Temp::new();
    let registry = temp.registry();
    let member = key().public();
    let replacement = key().public();
    registry.admit(&net(1), &[member.to_string()]).unwrap();
    registry.fail_folder_sync.store(true, Ordering::Relaxed);
    assert_eq!(
        registry
            .admit(&net(1), &[replacement.to_string()])
            .unwrap_err(),
        FOLDER
    );
    assert!(temp.registry().allows(&replacement));
    assert!(!registry.allows(&member));
    assert!(registry.allows(&replacement));
    assert_eq!(registry.networks(), vec![(net(1), 1, Limits::LEGACY)]);
}

#[test]
fn a_failed_folder_sync_after_remove_updates_memory() {
    let temp = Temp::new();
    let registry = temp.registry();
    let member = key().public();
    registry.admit(&net(1), &[member.to_string()]).unwrap();
    registry.fail_folder_sync.store(true, Ordering::Relaxed);
    assert_eq!(registry.remove(&net(1)).unwrap_err(), FOLDER);
    assert!(!temp.0.join(format!("{}.json", net(1))).exists());
    assert!(!temp.registry().allows(&member));
    assert!(!registry.allows(&member));
    assert!(registry.networks().is_empty());
}

#[test]
fn sweeping_an_already_missing_temp_file_is_skipped() {
    let temp = Temp::new();
    let folder = private_folder(&temp.0, false).unwrap();
    let name = format!(".{}.123-456", net(1));
    assert_eq!(sweep_temp(&folder, &name), Ok(false));
    assert_eq!(unlink_at(&folder, &name), Ok(false));
    assert!(temp.registry().networks().is_empty());
}

#[tokio::test]
async fn two_members_relay_a_datagram() {
    use futures_lite::StreamExt;
    use futures_sink::Sink;
    use iroh_relay::protos::relay::{ClientToRelayMsg, Datagrams, RelayToClientMsg};
    use std::{future::poll_fn, pin::Pin};

    let temp = Temp::new();
    let registry = temp.registry();
    let a = key();
    let b = key();
    registry
        .admit(&net(1), &[a.public().to_string(), b.public().to_string()])
        .unwrap();
    let server = serve_with(
        RelayOptions {
            per_ip: crate::relay::PER_IP_DEFAULT,
            url: None,
            http: "127.0.0.1:0".parse().unwrap(),
            tls: None,
        },
        registry,
        Duration::from_millis(300),
    )
    .await
    .unwrap();
    let url: iroh::RelayUrl = format!("http://{}", server.http_addr().unwrap())
        .parse()
        .unwrap();
    let connect = |secret| {
        ClientBuilder::new(url.clone(), secret, iroh::dns::DnsResolver::new()).tls_client_config(
            iroh_relay::tls::CaTlsConfig::default()
                .client_config(Arc::new(rustls::crypto::ring::default_provider()))
                .unwrap(),
        )
    };
    let mut sender = tokio::time::timeout(Duration::from_secs(5), connect(a.clone()).connect())
        .await
        .unwrap()
        .unwrap();
    let mut receiver = tokio::time::timeout(Duration::from_secs(5), connect(b.clone()).connect())
        .await
        .unwrap()
        .unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let payload = Datagrams::from("a relayed datagram");
    let mut received = None;
    // Authentication can finish just before the receiving member is registered.
    for _ in 0..10 {
        poll_fn(|cx| Pin::new(&mut sender).poll_ready(cx))
            .await
            .unwrap();
        Pin::new(&mut sender)
            .start_send(ClientToRelayMsg::Datagrams {
                dst_endpoint_id: b.public(),
                datagrams: payload.clone(),
            })
            .unwrap();
        poll_fn(|cx| Pin::new(&mut sender).poll_flush(cx))
            .await
            .unwrap();
        if let Ok(message) = tokio::time::timeout(Duration::from_millis(500), receiver.next()).await
        {
            received = Some(message.unwrap().unwrap());
            break;
        }
    }
    let RelayToClientMsg::Datagrams {
        remote_endpoint_id,
        datagrams,
    } = received.expect("the datagram must arrive")
    else {
        panic!("the receiver got a different message");
    };
    assert_eq!(remote_endpoint_id, a.public());
    assert_eq!(datagrams, payload);
    drop((sender, receiver));
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn two_members_relay_a_datagram_over_tls() {
    use futures_lite::StreamExt;
    use futures_sink::Sink;
    use iroh_relay::protos::relay::{ClientToRelayMsg, Datagrams, RelayToClientMsg};
    use std::{future::poll_fn, pin::Pin};

    let temp = Temp::new();
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    temp.write("cert.pem", cert.pem().as_bytes(), 0o644);
    temp.write("key.pem", signing_key.serialize_pem().as_bytes(), 0o600);
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert.der().clone()).unwrap();
    let client_config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    let registry = temp.registry();
    let a = key();
    let b = key();
    registry
        .admit(&net(1), &[a.public().to_string(), b.public().to_string()])
        .unwrap();
    let server = serve_with(
        RelayOptions {
            per_ip: crate::relay::PER_IP_DEFAULT,
            url: None,
            http: "127.0.0.1:0".parse().unwrap(),
            tls: Some(Tls {
                cert: temp.0.join("cert.pem"),
                key: temp.0.join("key.pem"),
                https: "127.0.0.1:0".parse().unwrap(),
                quic: None,
            }),
        },
        registry,
        Duration::from_millis(300),
    )
    .await
    .unwrap();
    let url: iroh::RelayUrl = format!("https://localhost:{}", server.https_addr().unwrap().port())
        .parse()
        .unwrap();
    let connect = |secret| {
        ClientBuilder::new(url.clone(), secret, iroh::dns::DnsResolver::new())
            .tls_client_config(client_config.clone())
    };
    let mut sender = tokio::time::timeout(Duration::from_secs(5), connect(a.clone()).connect())
        .await
        .unwrap()
        .unwrap();
    let mut receiver = tokio::time::timeout(Duration::from_secs(5), connect(b.clone()).connect())
        .await
        .unwrap()
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(5), connect(key()).connect())
            .await
            .unwrap()
            .is_err()
    );
    tokio::time::sleep(Duration::from_secs(1)).await;
    let payload = Datagrams::from("a relayed datagram");
    let mut received = None;
    // Authentication can finish just before the receiving member is registered.
    for _ in 0..10 {
        poll_fn(|cx| Pin::new(&mut sender).poll_ready(cx))
            .await
            .unwrap();
        Pin::new(&mut sender)
            .start_send(ClientToRelayMsg::Datagrams {
                dst_endpoint_id: b.public(),
                datagrams: payload.clone(),
            })
            .unwrap();
        poll_fn(|cx| Pin::new(&mut sender).poll_flush(cx))
            .await
            .unwrap();
        if let Ok(message) = tokio::time::timeout(Duration::from_millis(500), receiver.next()).await
        {
            received = Some(message.unwrap().unwrap());
            break;
        }
    }
    let RelayToClientMsg::Datagrams {
        remote_endpoint_id,
        datagrams,
    } = received.expect("the datagram must arrive")
    else {
        panic!("the receiver got a different message");
    };
    assert_eq!(remote_endpoint_id, a.public());
    assert_eq!(datagrams, payload);
    drop((sender, receiver));
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_tls_relay_admits_only_registered_members() {
    let temp = Temp::new();
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    temp.write("cert.pem", cert.pem().as_bytes(), 0o644);
    temp.write("key.pem", signing_key.serialize_pem().as_bytes(), 0o600);
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert.der().clone()).unwrap();
    let client_config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    let registry = temp.registry();
    let member = key();
    registry
        .admit(&net(1), &[member.public().to_string()])
        .unwrap();
    let server = serve(
        RelayOptions {
            per_ip: crate::relay::PER_IP_DEFAULT,
            url: None,
            http: "127.0.0.1:0".parse().unwrap(),
            tls: Some(Tls {
                cert: temp.0.join("cert.pem"),
                key: temp.0.join("key.pem"),
                https: "127.0.0.1:0".parse().unwrap(),
                quic: None,
            }),
        },
        registry,
    )
    .await
    .unwrap();
    let url: iroh::RelayUrl = format!("https://localhost:{}", server.https_addr().unwrap().port())
        .parse()
        .unwrap();
    let connect = |secret| {
        ClientBuilder::new(url.clone(), secret, iroh::dns::DnsResolver::new())
            .tls_client_config(client_config.clone())
    };
    let client = tokio::time::timeout(Duration::from_secs(5), connect(member).connect())
        .await
        .unwrap()
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(5), connect(key()).connect())
            .await
            .unwrap()
            .is_err()
    );
    drop(client);
    server.shutdown().await.unwrap();
}

async fn short_establish_server(registry: Registry) -> RelayServer {
    serve_with(
        RelayOptions {
            per_ip: crate::relay::PER_IP_DEFAULT,
            url: None,
            http: "127.0.0.1:0".parse().unwrap(),
            tls: None,
        },
        registry,
        Duration::from_millis(300),
    )
    .await
    .unwrap()
}

fn upgrade_request() -> Vec<u8> {
    let key = data_encoding::BASE64.encode(b"the sample nonce");
    format!("GET /relay HTTP/1.1\r\nHost: localhost\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: iroh-relay-v2\r\n\r\n").into_bytes()
}

async fn read_upgrade(socket: &mut tokio::net::TcpStream) {
    use tokio::io::AsyncReadExt;
    let mut headers = Vec::new();
    while !headers.ends_with(b"\r\n\r\n") {
        headers.push(socket.read_u8().await.unwrap());
        assert!(headers.len() < 4096);
    }
    assert!(headers.starts_with(b"HTTP/1.1 101 "));
}

#[tokio::test]
async fn a_silent_http_connection_expires() {
    use tokio::io::AsyncReadExt;
    let temp = Temp::new();
    let server = short_establish_server(temp.registry()).await;
    let mut socket = tokio::net::TcpStream::connect(server.http_addr().unwrap())
        .await
        .unwrap();
    let mut byte = [0];
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), socket.read(&mut byte))
            .await
            .unwrap()
            .unwrap(),
        0
    );
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_silent_upgraded_connection_expires() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let temp = Temp::new();
    let server = short_establish_server(temp.registry()).await;
    let mut socket = tokio::net::TcpStream::connect(server.http_addr().unwrap())
        .await
        .unwrap();
    socket.write_all(&upgrade_request()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        read_upgrade(&mut socket).await;
        // The relay may send its challenge before the authentication deadline.
        let mut bytes = Vec::new();
        socket.read_to_end(&mut bytes).await.unwrap();
    })
    .await
    .unwrap();
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_server_keeps_the_receive_limit() {
    let temp = Temp::new();
    let server = serve(
        RelayOptions {
            per_ip: crate::relay::PER_IP_DEFAULT,
            url: None,
            http: "127.0.0.1:0".parse().unwrap(),
            tls: None,
        },
        temp.registry(),
    )
    .await
    .unwrap();
    let rate = server
        .receive_limit()
        .expect("the receive limit must be set");
    assert_eq!(u32::from(rate.bytes_per_second), RECEIVE_RATE);
    assert_eq!(rate.max_burst_bytes.map(u32::from), Some(RECEIVE_BURST));
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn bytes_before_the_upgrade_are_refused() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let temp = Temp::new();
    let server = short_establish_server(temp.registry()).await;
    let mut socket = tokio::net::TcpStream::connect(server.http_addr().unwrap())
        .await
        .unwrap();
    let mut request = upgrade_request();
    request.extend_from_slice(&[0x82, 0x80, 3, 7, 11, 13]);
    socket.write_all(&request).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        read_upgrade(&mut socket).await;
        let mut bytes = Vec::new();
        socket.read_to_end(&mut bytes).await.unwrap();
        assert!(
            bytes.is_empty(),
            "no relay challenge may follow the upgrade"
        );
    })
    .await
    .unwrap();
    server.shutdown().await.unwrap();
}

#[test]
fn separate_registries_preserve_minted_and_spent_tokens() {
    let temp = Temp::new();
    let mint = temp.registry();
    let spend = temp.registry();
    let (send, receive) = std::sync::mpsc::sync_channel(16);
    let receive = Arc::new(Mutex::new(receive));
    let start = Arc::new(std::sync::Barrier::new(16));
    let mut minters = Vec::new();
    let mut spenders = Vec::new();
    for _ in 0..8 {
        let registry = mint.clone();
        let send = send.clone();
        let barrier = start.clone();
        minters.push(std::thread::spawn(move || {
            barrier.wait();
            let mut unspent = Vec::new();
            for index in 0..40 {
                let token = registry.mint_token(60, 100, crate::relay::Limits::DEFAULT)?;
                if index % 20 == 0 {
                    unspent.push(token);
                } else {
                    send.send(token).unwrap();
                }
                assert!(registry.live_tokens(100).unwrap() <= TOKENS_MAX);
            }
            Ok::<_, String>(unspent)
        }));
        let registry = spend.clone();
        let incoming = receive.clone();
        let barrier = start.clone();
        spenders.push(std::thread::spawn(move || {
            barrier.wait();
            let mut spent = Vec::new();
            loop {
                let token = incoming.lock().unwrap().recv();
                let Ok(token) = token else { break };
                let first = registry.spend_token(&token, 100);
                let second = registry.spend_token(&token, 100);
                let live = registry.live_tokens(100);
                spent.push((token, first, second, live));
            }
            spent
        }));
    }
    drop(send);
    let minted: Vec<_> = minters
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect();
    let spent: Vec<_> = spenders
        .into_iter()
        .flat_map(|thread| thread.join().unwrap())
        .collect();
    let spent_count = spent.len();
    for (token, first, second, live) in spent {
        assert_eq!(first, Ok(()), "a freshly minted token must be live");
        assert_eq!(second, Err("not a live token".into()));
        assert!(live.unwrap() <= TOKENS_MAX);
        assert_eq!(
            spend.spend_token(&token, 100).unwrap_err(),
            "not a live token"
        );
    }
    let unspent: Vec<_> = minted.into_iter().flat_map(Result::unwrap).collect();
    assert_eq!(unspent.len(), 16);
    assert_eq!(spent_count, 304);
    assert_eq!(mint.live_tokens(100).unwrap(), unspent.len());
    for token in unspent {
        spend.spend_token(&token, 100).unwrap();
        assert_eq!(
            spend.spend_token(&token, 100).unwrap_err(),
            "not a live token"
        );
    }
    assert_eq!(mint.live_tokens(100).unwrap(), 0);
}

#[test]
fn admit_tokens_are_private_and_spent_once() {
    let temp = Temp::new();
    let registry = temp.registry();
    let token = registry
        .mint_token(86_400, 100, crate::relay::Limits::DEFAULT)
        .unwrap();
    assert!(token.starts_with("rt1.") && token.len() == 68);
    assert!(
        token[4..]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    assert_eq!(registry.live_tokens(100).unwrap(), 1);
    let stored: serde_json::Value =
        serde_json::from_slice(&fs::read(temp.0.join("tokens.json")).unwrap()).unwrap();
    use sha2::Digest;
    assert_eq!(
        stored["tokens"][0]["hash"],
        data_encoding::HEXLOWER.encode(&sha2::Sha256::digest(token.as_bytes()))
    );
    assert_eq!(stored["tokens"][0]["expires"], 86_500);
    for entry in fs::read_dir(&temp.0).unwrap() {
        let bytes = fs::read(entry.unwrap().path()).unwrap();
        assert!(
            !bytes
                .windows(token.len())
                .any(|window| window == token.as_bytes())
        );
    }
    assert_eq!(
        fs::metadata(temp.0.join("tokens.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o7777,
        0o600
    );
    let registry = temp.registry();
    registry.spend_token(&token, 100).unwrap();
    assert_eq!(
        registry.spend_token(&token, 100).unwrap_err(),
        "not a live token"
    );
    assert_eq!(registry.live_tokens(100).unwrap(), 0);
}

#[test]
fn an_admit_token_is_live_until_the_second_before_expiry() {
    let temp = Temp::new();
    let registry = temp.registry();
    let token = registry
        .mint_token(60, 100, crate::relay::Limits::DEFAULT)
        .unwrap();
    assert_eq!(registry.spend_token(&token, 159), Ok(()));
    assert_eq!(
        registry.spend_token(&token, 159).unwrap_err(),
        "not a live token"
    );
}

#[test]
fn malformed_tokens_are_refused_before_reading_a_damaged_file() {
    let temp = Temp::new();
    temp.write("tokens.json", b"broken", 0o600);
    let registry = temp.registry();
    for token in ["wrong".to_owned(), format!("rt1.{}", "A".repeat(64))] {
        assert_eq!(
            registry.spend_token(&token, 100).unwrap_err(),
            "not a live token"
        );
    }
    assert_eq!(fs::read(temp.0.join("tokens.json")).unwrap(), b"broken");
}

#[test]
fn oversized_and_duplicate_token_lists_are_refused_without_changes() {
    let temp = Temp::new();
    let registry = temp.registry();
    let token = registry
        .mint_token(60, 100, crate::relay::Limits::DEFAULT)
        .unwrap();
    let hash = token_hash(&token);
    let mut oversized: Vec<_> = (0..TOKENS_MAX)
        .map(|n| serde_json::json!({"hash": format!("{n:064x}"), "expires": 160}))
        .collect();
    let entry = serde_json::json!({"hash": hash, "expires": 160});
    oversized.push(entry.clone());
    for entries in [oversized, vec![entry.clone(), entry]] {
        let bytes = serde_json::to_vec(&serde_json::json!({"tokens": entries})).unwrap();
        temp.write("tokens.json", &bytes, 0o600);
        assert_eq!(registry.live_tokens(100).unwrap_err(), FOLDER);
        assert_eq!(
            registry
                .mint_token(60, 100, crate::relay::Limits::DEFAULT)
                .unwrap_err(),
            FOLDER
        );
        assert_eq!(registry.spend_token(&token, 100).unwrap_err(), FOLDER);
        assert_eq!(fs::read(temp.0.join("tokens.json")).unwrap(), bytes);
    }
}

#[test]
fn expired_and_unknown_admit_tokens_have_one_error() {
    let temp = Temp::new();
    let registry = temp.registry();
    let token = registry
        .mint_token(60, 100, crate::relay::Limits::DEFAULT)
        .unwrap();
    assert_eq!(
        registry.spend_token(&token, 160).unwrap_err(),
        "not a live token"
    );
    assert_eq!(
        registry.spend_token("wrong", 100).unwrap_err(),
        "not a live token"
    );
    let unknown = format!("rt1.{}", "0".repeat(64));
    assert_eq!(
        registry.spend_token(&unknown, 100).unwrap_err(),
        "not a live token"
    );
    registry
        .mint_token(60, 160, crate::relay::Limits::DEFAULT)
        .unwrap();
    let value: serde_json::Value =
        serde_json::from_slice(&fs::read(temp.0.join("tokens.json")).unwrap()).unwrap();
    assert_eq!(value["tokens"].as_array().unwrap().len(), 1);
    assert_eq!(value["tokens"][0]["expires"], 220);
}

#[test]
fn admit_tokens_stop_at_the_live_cap_and_expiry_frees_a_place() {
    let temp = Temp::new();
    let registry = temp.registry();
    registry
        .mint_token(60, 100, crate::relay::Limits::DEFAULT)
        .unwrap();
    for _ in 1..64 {
        registry
            .mint_token(61, 100, crate::relay::Limits::DEFAULT)
            .unwrap();
    }
    assert_eq!(
        registry
            .mint_token(60, 100, crate::relay::Limits::DEFAULT)
            .unwrap_err(),
        "too many live tokens"
    );
    assert_eq!(registry.live_tokens(160).unwrap(), 63);
    registry
        .mint_token(60, 160, crate::relay::Limits::DEFAULT)
        .unwrap();
    assert_eq!(registry.live_tokens(160).unwrap(), 64);
}

#[test]
fn admit_token_lifetimes_are_bounded_and_cannot_overflow() {
    let temp = Temp::new();
    let registry = temp.registry();
    for ttl in [59, 604_801] {
        assert_eq!(
            registry
                .mint_token(ttl, 100, crate::relay::Limits::DEFAULT)
                .unwrap_err(),
            "not a token lifetime"
        );
    }
    assert_eq!(
        registry
            .mint_token(60, u64::MAX, crate::relay::Limits::DEFAULT)
            .unwrap_err(),
        "not a token lifetime"
    );
    assert!(!temp.0.join("tokens.json").exists());
}

#[tokio::test]
async fn damaged_admit_tokens_do_not_stop_networks_or_get_overwritten() {
    let mut registries = Vec::new();
    for (body, mode) in [
        (b"broken".to_vec(), 0o600),
        (br#"{"tokens":[]}"#.to_vec(), 0o644),
        (vec![b' '; 65_537], 0o600),
        (br#"{"tokens":[],"extra":true}"#.to_vec(), 0o600),
        (br#"{"tokens":[{"hash":"wrong","expires":100}]}"#.to_vec(), 0o600),
        (br#"{"tokens":[{"hash":"0000000000000000000000000000000000000000000000000000000000000000","expires":100,"extra":true}]}"#.to_vec(), 0o600),
    ] {
        let temp = Temp::new();
        let member = key().public();
        temp.registry().admit(&net(1), &[member.to_string()]).unwrap();
        temp.write("tokens.json", &body, mode);
        let registry = temp.registry();
        assert_eq!(registry.mint_token(60, 100, crate::relay::Limits::DEFAULT).unwrap_err(), FOLDER);
        assert_eq!(registry.spend_token(&format!("rt1.{}", "0".repeat(64)), 100).unwrap_err(), FOLDER);
        assert_eq!(registry.live_tokens(100).unwrap_err(), FOLDER);
        assert_eq!(fs::read(temp.0.join("tokens.json")).unwrap(), body);
        assert!(registry.allows(&member));
        registries.push((temp, registry));
    }
    for (_temp, registry) in registries {
        let server = serve(
            RelayOptions {
                per_ip: crate::relay::PER_IP_DEFAULT,
                url: None,
                http: "127.0.0.1:0".parse().unwrap(),
                tls: None,
            },
            registry,
        )
        .await
        .unwrap();
        server.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn linked_admit_tokens_are_refused_without_overwriting_the_target() {
    let temp = Temp::new();
    let member = key().public();
    temp.registry()
        .admit(&net(1), &[member.to_string()])
        .unwrap();
    let body = br#"{"tokens":[]}"#;
    temp.write("target", body, 0o600);
    symlink(temp.0.join("target"), temp.0.join("tokens.json")).unwrap();
    let registry = temp.registry();
    assert_eq!(
        registry
            .mint_token(60, 100, crate::relay::Limits::DEFAULT)
            .unwrap_err(),
        FOLDER
    );
    assert_eq!(
        registry
            .spend_token(&format!("rt1.{}", "0".repeat(64)), 100)
            .unwrap_err(),
        FOLDER
    );
    assert_eq!(registry.live_tokens(100).unwrap_err(), FOLDER);
    assert_eq!(fs::read(temp.0.join("target")).unwrap(), body);
    assert!(
        fs::symlink_metadata(temp.0.join("tokens.json"))
            .unwrap()
            .is_symlink()
    );
    assert!(registry.allows(&member));
    let server = serve(
        RelayOptions {
            per_ip: crate::relay::PER_IP_DEFAULT,
            url: None,
            http: "127.0.0.1:0".parse().unwrap(),
            tls: None,
        },
        registry,
    )
    .await
    .unwrap();
    server.shutdown().await.unwrap();
}

#[test]
fn opening_sweeps_only_regular_admit_token_temps() {
    let temp = Temp::new();
    temp.write(".tokens.123-456", b"partial", 0o600);
    temp.write(".tokens.123-x", b"keep", 0o600);
    temp.write(".other.123-456", b"keep", 0o600);
    fs::create_dir(temp.0.join(".tokens.123-789")).unwrap();
    symlink(temp.0.join("missing"), temp.0.join(".tokens.123-987")).unwrap();
    Registry::open_existing(&temp.0).unwrap();
    assert!(temp.0.join(".tokens.123-456").exists());
    temp.registry();
    assert!(!temp.0.join(".tokens.123-456").exists());
    assert!(temp.0.join(".tokens.123-x").exists());
    assert!(temp.0.join(".other.123-456").exists());
    assert!(temp.0.join(".tokens.123-789").is_dir());
    assert!(
        fs::symlink_metadata(temp.0.join(".tokens.123-987"))
            .unwrap()
            .is_symlink()
    );
}

#[test]
fn another_users_admit_tokens_are_refused_when_chown_is_available() {
    use std::os::unix::ffi::OsStrExt;
    let temp = Temp::new();
    let body = br#"{"tokens":[]}"#;
    temp.write("tokens.json", body, 0o600);
    let path = CString::new(temp.0.join("tokens.json").as_os_str().as_bytes()).unwrap();
    // SAFETY: geteuid has no preconditions and chown reads a terminated path.
    let changed = unsafe { libc::chown(path.as_ptr(), libc::geteuid().wrapping_add(1), !0) };
    if changed != 0 {
        eprintln!("skipped ownership case: chown is not permitted");
        return;
    }
    let registry = temp.registry();
    assert_eq!(
        registry
            .mint_token(60, 100, crate::relay::Limits::DEFAULT)
            .unwrap_err(),
        FOLDER
    );
    assert_eq!(
        registry
            .spend_token(&format!("rt1.{}", "0".repeat(64)), 100)
            .unwrap_err(),
        FOLDER
    );
    assert_eq!(registry.live_tokens(100).unwrap_err(), FOLDER);
    assert_eq!(fs::read(temp.0.join("tokens.json")).unwrap(), body);
}

#[tokio::test]
async fn per_ip_cap_survives_upgrade_and_releases_closed_sockets() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let temp = Temp::new();
    let registry = temp.registry();
    let member = key();
    registry
        .admit(&net(1), &[member.public().to_string()])
        .unwrap();
    let server = serve_with(
        RelayOptions {
            per_ip: 2,
            url: None,
            http: "127.0.0.1:0".parse().unwrap(),
            tls: None,
        },
        registry,
        Duration::from_secs(30),
    )
    .await
    .unwrap();
    let addr = server.http_addr().unwrap();
    let mut first = tokio::net::TcpStream::connect(addr).await.unwrap();
    first
        .write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    let mut response = [0; 1024];
    assert!(first.read(&mut response).await.unwrap() > 0);
    let mut upgraded = crate::relay_test_support::network::connect(addr, member)
        .await
        .unwrap();
    let mut third = tokio::net::TcpStream::connect(addr).await.unwrap();
    assert!(
        matches!(
            tokio::time::timeout(Duration::from_secs(1), third.read(&mut response)).await,
            Ok(Ok(0))
        ),
        "the third socket must read EOF at once"
    );
    // Both admitted sockets still answer, including the one upgraded to WebSocket.
    first
        .write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    assert!(first.read(&mut response).await.unwrap() > 0);
    use futures_lite::StreamExt;
    assert!(
        tokio::time::timeout(Duration::from_millis(30), upgraded.next())
            .await
            .is_err()
    );
    drop(first);
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut replacement = tokio::net::TcpStream::connect(addr).await.unwrap();
    replacement
        .write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut body = String::new();
    replacement.read_to_string(&mut body).await.unwrap();
    assert!(body.starts_with("HTTP/1.1 200"));
    server.shutdown().await.unwrap();
}

#[test]
fn an_old_network_above_the_default_member_cap_still_loads() {
    let temp = Temp::new();
    let members: Vec<_> = (0..1001).map(|_| key().public().to_string()).collect();
    temp.write(
        &format!("{}.json", net(1)),
        &serde_json::to_vec(&serde_json::json!({"members": members})).unwrap(),
        0o600,
    );
    let registry = temp.registry();
    assert!(
        registry.unreadable().is_empty(),
        "the old network must load"
    );
    assert!(registry.allows(&members[0].parse().unwrap()));
    assert_eq!(
        registry.networks(),
        vec![(
            net(1),
            1001,
            Limits {
                members: 250_000,
                rate: NETWORK_RATE_DEFAULT
            }
        )]
    );
}

#[test]
fn old_files_use_legacy_limits_and_invalid_limits_are_unreadable() {
    let temp = Temp::new();
    temp.write(&format!("{}.json", net(1)), b"{\"members\":[]}", 0o600);
    temp.write(
        "tokens.json",
        format!(
            "{{\"tokens\":[{{\"hash\":\"{}\",\"expires\":200}}]}}",
            "a".repeat(64)
        )
        .as_bytes(),
        0o600,
    );
    let registry = temp.registry();
    assert_eq!(registry.networks(), vec![(net(1), 0, Limits::LEGACY)]);
    assert_eq!(registry.live_tokens(100), Ok(1));
    for limits in [
        "{\"members\":0,\"rate\":65536}",
        "{\"members\":250001,\"rate\":65536}",
        "{\"members\":1,\"rate\":65535}",
        "{\"members\":1,\"rate\":1073741825}",
        "{\"members\":1,\"rate\":65536,\"extra\":1}",
    ] {
        temp.write(
            &format!("{}.json", net(2)),
            format!("{{\"members\":[],\"limits\":{limits}}}").as_bytes(),
            0o600,
        );
        assert_eq!(
            temp.registry().unreadable(),
            vec![format!("{}.json", net(2))]
        );
    }
    let a = key().public().to_string();
    let b = key().public().to_string();
    temp.write(
        &format!("{}.json", net(2)),
        serde_json::to_vec(
            &serde_json::json!({"members":[a,b],"limits":{"members":1,"rate":65536}}),
        )
        .unwrap()
        .as_slice(),
        0o600,
    );
    assert_eq!(
        temp.registry().unreadable(),
        vec![format!("{}.json", net(2))]
    );
}

#[test]
fn budgets_are_shared_preserved_and_removed_with_networks() {
    let temp = Temp::new();
    let registry = temp.registry();
    let member = key();
    registry
        .admit(&net(1), &[member.public().to_string()])
        .unwrap();
    let first = registry.budgets(&member.public()).pop().unwrap();
    registry
        .admit(&net(1), &[member.public().to_string()])
        .unwrap();
    assert!(Arc::ptr_eq(&first, &registry.budgets(&member.public())[0]));
    registry
        .admit(&net(2), &[member.public().to_string()])
        .unwrap();
    assert_eq!(registry.budgets(&member.public()).len(), 2);
    registry.remove(&net(1)).unwrap();
    assert_eq!(registry.budgets(&member.public()).len(), 1);
    registry.remove(&net(2)).unwrap();
    assert!(registry.budgets(&member.public()).is_empty());
    assert_eq!(Arc::strong_count(&first), 1);
}
