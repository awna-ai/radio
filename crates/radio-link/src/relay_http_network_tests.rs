use crate::{fleet, membership, relay};
use iroh_relay::client::ClientBuilder;
use std::{
    fs, net::SocketAddr, os::unix::fs::DirBuilderExt, path::PathBuf, sync::Arc, time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const URL: &str = "https://relay.example";
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("radio-http-{}", fleet::new_network_id().unwrap()));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
    fn registry(&self) -> relay::Registry {
        relay::Registry::open(&self.0).unwrap()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn network(founder: &iroh::SecretKey) -> fleet::FleetRecord {
    let (record, _) =
        fleet::found_network(founder, &fleet::new_network_id().unwrap(), "test-network").unwrap();
    let mut body = record.body;
    body.relays = vec![URL.into()];
    fleet::sign(body, fleet::Signer::Founder, founder)
}
fn introduction(
    record: &fleet::FleetRecord,
    inviter: &iroh::SecretKey,
    newcomer: &iroh::SecretKey,
    counter: u64,
) -> membership::SignedRecord {
    let inviter_id = inviter.public().to_string();
    membership::sign(
        membership::RecordBody::Introduction {
            fleet: record.body.id.clone(),
            inviter: inviter_id.clone(),
            counter,
            newcomer: newcomer.public().to_string(),
            name: "test-computer".into(),
            addrs: vec![],
            consent: membership::consent(
                newcomer,
                &record.body.id,
                &inviter_id,
                "test-computer",
                &[],
            ),
        },
        inviter,
    )
}
fn removal(
    record: &fleet::FleetRecord,
    signer: &iroh::SecretKey,
    subject: &iroh::SecretKey,
    counter: u64,
) -> membership::SignedRecord {
    membership::sign(
        membership::RecordBody::Removal {
            fleet: record.body.id.clone(),
            signer: signer.public().to_string(),
            counter,
            subject: subject.public().to_string(),
        },
        signer,
    )
}
async fn server(registry: relay::Registry, url: Option<String>) -> relay::RelayServer {
    relay::serve(
        relay::RelayOptions {
            url,
            http: "127.0.0.1:0".parse().unwrap(),
            tls: None,
        },
        registry,
    )
    .await
    .unwrap()
}
async fn request(addr: SocketAddr, method: &str, path: &str, body: &str) -> (u16, String, String) {
    raw_request(addr, &format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len())).await
}
async fn raw_request(addr: SocketAddr, request: &str) -> (u16, String, String) {
    let mut socket = tokio::net::TcpStream::connect(addr).await.unwrap();
    socket.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    tokio::time::timeout(Duration::from_secs(5), socket.read_to_string(&mut response))
        .await
        .unwrap()
        .unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, head.into(), body.into())
}
async fn connect(
    addr: SocketAddr,
    key: iroh::SecretKey,
) -> Result<iroh_relay::client::Client, iroh_relay::client::ConnectError> {
    ClientBuilder::new(
        format!("http://{addr}").parse::<iroh::RelayUrl>().unwrap(),
        key,
        iroh::dns::DnsResolver::new(),
    )
    .tls_client_config(
        iroh_relay::tls::CaTlsConfig::default()
            .client_config(Arc::new(rustls::crypto::ring::default_provider()))
            .unwrap(),
    )
    .connect()
    .await
}
#[tokio::test]
async fn registration_requires_url_before_reading_body() {
    let temp = Temp::new();
    let server = server(temp.registry(), None).await;
    let addr = server.http_addr().unwrap();
    for path in [
        "/radio/v1/networks".to_owned(),
        format!("/radio/v1/networks/{}", "1".repeat(64)),
        format!("/radio/v1/networks/{}/records", "1".repeat(64)),
    ] {
        let (status, headers, body) = raw_request(addr, &format!("POST {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: 999999999\r\n\r\n")).await;
        assert_eq!(status, 403);
        assert_eq!(body, "this relay takes no networks");
        assert!(headers.to_lowercase().contains("content-security-policy:"));
        assert!(
            !headers
                .to_lowercase()
                .contains("access-control-allow-origin")
        );
    }
    server.shutdown().await.unwrap();
}
#[tokio::test]
async fn registration_http_is_strict_and_bounded() {
    let temp = Temp::new();
    let server = server(temp.registry(), Some(URL.into())).await;
    let addr = server.http_addr().unwrap();
    for (method, path, body, status, phrase) in [
        ("GET", "/radio/v1/networks", "", 405, "method not allowed"),
        ("POST", "/radio/v1/networks", "{}", 400, "not a request"),
        (
            "POST",
            "/radio/v1/networks/bad/records",
            "{}",
            404,
            "Not Found",
        ),
    ] {
        let result = request(addr, method, path, body).await;
        assert_eq!(result.0, status);
        assert_eq!(result.2, phrase);
    }
    let result = raw_request(addr, "POST /radio/v1/networks HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: 1048577\r\n\r\n").await;
    assert_eq!(
        (result.0, result.2.as_str()),
        (413, "the request is too large")
    );
    let body = " ".repeat(1_048_577);
    let result = raw_request(addr, &format!("POST /radio/v1/networks HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n", body.len())).await;
    assert_eq!(
        (result.0, result.2.as_str()),
        (413, "the request is too large")
    );
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn http_registration_and_introductions_admit_members_live() {
    let temp = Temp::new();
    let registry = temp.registry();
    let founder = iroh::SecretKey::generate();
    let newcomer = iroh::SecretKey::generate();
    let record = network(&founder);
    let token = registry
        .mint_token(
            600,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        )
        .unwrap();
    let server = server(registry.clone(), Some(URL.into())).await;
    let addr = server.http_addr().unwrap();
    assert!(connect(addr, newcomer.clone()).await.is_err());
    let body = serde_json::json!({"token":token,"proof":crate::network_rule::registration_proof(&founder, URL, &record.body.id, &token),"record":record,"history":[]}).to_string();
    let result = request(addr, "POST", "/radio/v1/networks", &body).await;
    assert_eq!(result.0, 201);
    assert!(
        result
            .1
            .to_lowercase()
            .contains("content-type: application/json")
    );
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&result.2).unwrap(),
        serde_json::json!({"network":record.body.id,"members":1})
    );
    let founder_client = connect(addr, founder.clone()).await.unwrap();
    let intro = introduction(&record, &founder, &newcomer, 1);
    let path = format!("/radio/v1/networks/{}/records", record.body.id);
    let body = serde_json::json!({"records":[intro]}).to_string();
    let result = request(addr, "POST", &path, &body).await;
    assert_eq!(
        (result.0, result.2.as_str()),
        (200, "{\"results\":[\"applied\"]}")
    );
    let newcomer_client = connect(addr, newcomer).await.unwrap();
    let result = request(addr, "POST", &path, &body).await;
    assert_eq!(
        (result.0, result.2.as_str()),
        (200, "{\"results\":[\"already\"]}")
    );
    let result = request(
        addr,
        "POST",
        &path,
        &serde_json::json!({"records":vec![intro;257]}).to_string(),
    )
    .await;
    assert_eq!((result.0, result.2.as_str()), (400, "too many records"));
    let result = request(addr, "POST", "/radio/v1/networks", &serde_json::json!({"token":"rt1.secret-request-text","record":record,"history":[],"extra":true}).to_string()).await;
    assert_eq!((result.0, result.2.as_str()), (400, "not a request"));
    drop((founder_client, newcomer_client));
    server.shutdown().await.unwrap();
}

async fn relayed_datagram(
    sender: &mut iroh_relay::client::Client,
    receiver: &mut iroh_relay::client::Client,
    from: iroh::EndpointId,
    to: iroh::EndpointId,
) {
    use futures_lite::StreamExt;
    use futures_sink::Sink;
    use iroh_relay::protos::relay::{ClientToRelayMsg, Datagrams, RelayToClientMsg};
    use std::{future::poll_fn, pin::Pin};
    let payload = Datagrams::from("a relayed datagram");
    for _ in 0..10 {
        poll_fn(|cx| Pin::new(&mut *sender).poll_ready(cx))
            .await
            .unwrap();
        Pin::new(&mut *sender)
            .start_send(ClientToRelayMsg::Datagrams {
                dst_endpoint_id: to,
                datagrams: payload.clone(),
            })
            .unwrap();
        poll_fn(|cx| Pin::new(&mut *sender).poll_flush(cx))
            .await
            .unwrap();
        if let Ok(message) = tokio::time::timeout(Duration::from_millis(300), receiver.next()).await
        {
            let RelayToClientMsg::Datagrams {
                remote_endpoint_id,
                datagrams,
            } = message.unwrap().unwrap()
            else {
                panic!("a datagram must arrive");
            };
            assert_eq!(remote_endpoint_id, from);
            assert_eq!(datagrams, payload);
            return;
        }
    }
    panic!("the datagram must arrive");
}
async fn assert_closed(client: &mut iroh_relay::client::Client) {
    use futures_lite::StreamExt;
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match client.next().await {
                None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            }
        }
    })
    .await
    .expect("the removed member must disconnect");
}
#[tokio::test]
async fn http_removal_disconnects_an_active_member_and_denies_reconnect() {
    let temp = Temp::new();
    let registry = temp.registry();
    let founder = iroh::SecretKey::generate();
    let member = iroh::SecretKey::generate();
    let record = network(&founder);
    let token = registry
        .mint_token(
            600,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        )
        .unwrap();
    let server = server(registry.clone(), Some(URL.into())).await;
    let addr = server.http_addr().unwrap();
    let body = serde_json::json!({"token":token,"proof":crate::network_rule::registration_proof(&founder, URL, &record.body.id, &token),"record":record,"history":[introduction(&record,&founder,&member,1)]}).to_string();
    assert_eq!(
        request(addr, "POST", "/radio/v1/networks", &body).await.0,
        201
    );
    let mut founder_client = connect(addr, founder.clone()).await.unwrap();
    let mut member_client = connect(addr, member.clone()).await.unwrap();
    relayed_datagram(
        &mut founder_client,
        &mut member_client,
        founder.public(),
        member.public(),
    )
    .await;
    let body = serde_json::json!({"records":[removal(&record,&founder,&member,2)]}).to_string();
    let result = request(
        addr,
        "POST",
        &format!("/radio/v1/networks/{}/records", record.body.id),
        &body,
    )
    .await;
    assert_eq!(
        (result.0, result.2.as_str()),
        (200, "{\"results\":[\"applied\"]}")
    );
    assert_closed(&mut member_client).await;
    assert!(connect(addr, member).await.is_err());
    let still_connected = connect(addr, founder).await.unwrap();
    drop((founder_client, member_client, still_connected));
    server.shutdown().await.unwrap();
}
#[tokio::test]
async fn dropping_the_relay_disconnects_every_network_member() {
    let temp = Temp::new();
    let registry = temp.registry();
    let founder = iroh::SecretKey::generate();
    let member = iroh::SecretKey::generate();
    let record = network(&founder);
    let token = registry
        .mint_token(
            600,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        )
        .unwrap();
    let server = server(registry.clone(), Some(URL.into())).await;
    let addr = server.http_addr().unwrap();
    let body = serde_json::json!({"token":token,"proof":crate::network_rule::registration_proof(&founder, URL, &record.body.id, &token),"record":record,"history":[introduction(&record,&founder,&member,1)]}).to_string();
    assert_eq!(
        request(addr, "POST", "/radio/v1/networks", &body).await.0,
        201
    );
    let mut founder_client = connect(addr, founder.clone()).await.unwrap();
    let mut member_client = connect(addr, member.clone()).await.unwrap();
    relayed_datagram(
        &mut founder_client,
        &mut member_client,
        founder.public(),
        member.public(),
    )
    .await;
    let mut body = record.body;
    body.version += 1;
    body.relays.clear();
    let updated = fleet::sign(body, fleet::Signer::Founder, &founder);
    let result = request(
        addr,
        "PUT",
        &format!("/radio/v1/networks/{}", updated.body.id),
        &serde_json::to_string(&updated).unwrap(),
    )
    .await;
    assert_eq!(
        (result.0, result.2.as_str()),
        (200, "{\"registered\":false}")
    );
    assert_closed(&mut founder_client).await;
    assert_closed(&mut member_client).await;
    assert!(connect(addr, founder).await.is_err());
    assert!(connect(addr, member).await.is_err());
    assert!(registry.networks().is_empty());
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_plain_listener_beside_tls_takes_no_networks() {
    use std::os::unix::fs::PermissionsExt;
    let temp = Temp::new();
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    fs::write(temp.0.join("cert.pem"), cert.pem()).unwrap();
    fs::write(temp.0.join("key.pem"), signing_key.serialize_pem()).unwrap();
    fs::set_permissions(temp.0.join("key.pem"), fs::Permissions::from_mode(0o600)).unwrap();
    let server = relay::serve(
        relay::RelayOptions {
            url: Some(URL.into()),
            http: "127.0.0.1:0".parse().unwrap(),
            tls: Some(relay::Tls {
                cert: temp.0.join("cert.pem"),
                key: temp.0.join("key.pem"),
                https: "127.0.0.1:0".parse().unwrap(),
                quic: None,
            }),
        },
        temp.registry(),
    )
    .await
    .unwrap();
    for (method, path) in [
        ("POST", "/radio/v1/networks".to_owned()),
        (
            "POST",
            format!("/radio/v1/networks/{}/records", "1".repeat(64)),
        ),
        ("PUT", format!("/radio/v1/networks/{}", "1".repeat(64))),
    ] {
        let result = request(server.http_addr().unwrap(), method, &path, "{}").await;
        assert_eq!((result.0, result.2.as_str()), (404, "Not Found"));
    }
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn removal_during_authentication_cannot_leave_a_live_connection() {
    use iroh_relay::server::{Access, AccessControl, ClientRequest};
    #[derive(Debug)]
    struct PausedAccess {
        registry: relay::Registry,
        checked: tokio::sync::Notify,
        resume: tokio::sync::Notify,
    }
    impl AccessControl for PausedAccess {
        async fn on_connect(&self, request: &ClientRequest) -> Access {
            let allowed = self.registry.allows(&request.endpoint_id());
            self.checked.notify_one();
            self.resume.notified().await;
            if allowed {
                Access::Allow
            } else {
                Access::Deny { reason: None }
            }
        }
    }
    let temp = Temp::new();
    let registry = temp.registry();
    let member = iroh::SecretKey::generate();
    let network = fleet::new_network_id().unwrap();
    registry
        .admit(&network, &[member.public().to_string()])
        .unwrap();
    let access = Arc::new(PausedAccess {
        registry: registry.clone(),
        checked: tokio::sync::Notify::new(),
        resume: tokio::sync::Notify::new(),
    });
    let ctx = Arc::new(super::Ctx {
        registry: registry.clone(),
        url: Some(URL.into()),
        clients: super::Clients::default(),
        key_cache: super::KeyCache::new(iroh_relay::defaults::DEFAULT_KEY_CACHE_CAPACITY),
        access: access.clone(),
        metrics: Arc::new(super::Metrics::default()),
        rate: None,
        establish: Duration::from_secs(10),
        tls: false,
        upgrades: std::sync::Mutex::new(Some(tokio::task::JoinSet::new())),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let serving = tokio::spawn(super::accept_loop(listener, None, ctx.clone(), true));
    let connecting = tokio::spawn(connect(addr, member.clone()));
    tokio::time::timeout(Duration::from_secs(3), access.checked.notified())
        .await
        .unwrap();
    registry.remove(&network).unwrap();
    assert!(!ctx.clients.disconnect(member.public(), None));
    access.resume.notify_one();
    if let Ok(mut client) = connecting.await.unwrap() {
        assert_closed(&mut client).await;
    }
    serving.abort();
    let _ = serving.await;
    ctx.shutdown_upgrades().await;
    ctx.clients.shutdown().await;
}

#[tokio::test]
async fn registration_proof_conflicts_and_list_only_updates_have_exact_statuses() {
    let temp = Temp::new();
    let registry = temp.registry();
    let founder = iroh::SecretKey::generate();
    let record = network(&founder);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let token = registry.mint_token(600, now).unwrap();
    let server = server(registry.clone(), Some(URL.into())).await;
    let addr = server.http_addr().unwrap();
    let mut body = serde_json::json!({"token":token,"record":record,"history":[]});
    let result = request(addr, "POST", "/radio/v1/networks", &body.to_string()).await;
    assert_eq!(
        (result.0, result.2.as_str()),
        (403, "the registration is not the founder's")
    );
    assert_eq!(registry.live_tokens(now).unwrap(), 1);
    body["proof"] =
        crate::network_rule::registration_proof(&founder, URL, &record.body.id, &token).into();
    assert_eq!(
        request(addr, "POST", "/radio/v1/networks", &body.to_string())
            .await
            .0,
        201
    );
    let token = registry.mint_token(600, now).unwrap();
    body["token"] = token.clone().into();
    body["proof"] =
        crate::network_rule::registration_proof(&founder, URL, &record.body.id, &token).into();
    let result = request(addr, "POST", "/radio/v1/networks", &body.to_string()).await;
    assert_eq!(
        (result.0, result.2.as_str()),
        (409, "the network is already registered")
    );
    let other = network(&founder);
    fs::write(temp.0.join(format!("{}.json", other.body.id)), b"broken").unwrap();
    body["record"] = serde_json::to_value(&other).unwrap();
    body["proof"] =
        crate::network_rule::registration_proof(&founder, URL, &other.body.id, &token).into();
    let result = request(addr, "POST", "/radio/v1/networks", &body.to_string()).await;
    assert_eq!(
        (result.0, result.2.as_str()),
        (409, "the network is already registered")
    );
    let legacy = network(&founder);
    registry
        .admit(&legacy.body.id, &[founder.public().to_string()])
        .unwrap();
    let result = request(
        addr,
        "PUT",
        &format!("/radio/v1/networks/{}", legacy.body.id),
        &serde_json::to_string(&legacy).unwrap(),
    )
    .await;
    assert_eq!(
        (result.0, result.2.as_str()),
        (404, "the network is not registered here")
    );
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn valid_records_for_an_unregistered_network_answer_not_found() {
    let temp = Temp::new();
    let server = server(temp.registry(), Some(URL.into())).await;
    let founder = iroh::SecretKey::generate();
    let record = network(&founder);
    let body = serde_json::json!({"records": [removal(&record, &founder, &founder, 1)]});
    let result = request(
        server.http_addr().unwrap(),
        "POST",
        &format!("/radio/v1/networks/{}/records", record.body.id),
        &body.to_string(),
    )
    .await;
    assert_eq!(
        (result.0, result.2.as_str()),
        (404, "the network is not registered here")
    );
    server.shutdown().await.unwrap();
}
