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
    assert_eq!(registry.networks(), vec![(net(1), 2), (net(2), 1)]);
    assert!(registry.remove(&net(1)).unwrap());
    assert!(!registry.allows(&a.public()));
    assert!(registry.allows(&b.public()));
    registry.admit(&net(2), &[]).unwrap();
    assert!(!registry.allows(&b.public()));
    assert!(!registry.remove(&net(1)).unwrap());
    assert_eq!(registry.networks(), vec![(net(2), 0)]);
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
    assert_eq!(reopened.networks(), vec![(net(1), 1), (net(2), 1)]);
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
