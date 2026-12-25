use crate::relay_test_support::network::*;
use crate::{fleet, relay};
use std::{fs, net::SocketAddr, sync::Arc, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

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
#[tokio::test]
async fn registration_requires_url_before_reading_body() {
    let temp = Temp::new();
    let server = server(temp.registry(), None).await;
    let addr = server.http_addr().unwrap();
    for path in [
        "/radio/v1/networks".to_owned(),
        format!("/radio/v1/networks/{}", "1".repeat(64)),
        format!("/radio/v1/networks/{}/records", "1".repeat(64)),
        format!("/radio/v1/networks/{}/out", "1".repeat(64)),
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
            crate::relay::Limits::DEFAULT,
        )
        .unwrap();
    let server = server(registry.clone(), Some(URL.into())).await;
    let addr = server.http_addr().unwrap();
    assert!(connect(addr, newcomer.clone()).await.is_err());
    let body = serde_json::json!({"token":token,"proof":crate::network_rule::registration_proof(&founder, URL, &record.body.id, &token),"record":record,"records":[record],"history":[]}).to_string();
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
    let result = request(addr, "POST", "/radio/v1/networks", &serde_json::json!({"token":"rt1.secret-request-text","record":record,"records":[record],"history":[],"extra":true}).to_string()).await;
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
            crate::relay::Limits::DEFAULT,
        )
        .unwrap();
    let server = server(registry.clone(), Some(URL.into())).await;
    let addr = server.http_addr().unwrap();
    let body = serde_json::json!({"token":token,"proof":crate::network_rule::registration_proof(&founder, URL, &record.body.id, &token),"record":record,"records":[record],"history":[{"under":0,"record":introduction(&record,&founder,&member,1)}]}).to_string();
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
async fn http_removal_disconnects_a_member_still_in_another_network() {
    let temp = Temp::new();
    let registry = temp.registry();
    let founder = iroh::SecretKey::generate();
    let other_founder = iroh::SecretKey::generate();
    let member = iroh::SecretKey::generate();
    let record = network(&founder);
    let other_record = network(&other_founder);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let server = server(registry.clone(), Some(URL.into())).await;
    let addr = server.http_addr().unwrap();
    for (record, founder) in [(&record, &founder), (&other_record, &other_founder)] {
        let token = registry
            .mint_token(600, now, relay::Limits::DEFAULT)
            .unwrap();
        let body = serde_json::json!({
            "token": token,
            "proof": crate::network_rule::registration_proof(founder, URL, &record.body.id, &token),
            "record": record,
            "records": [record],
            "history": [{"under": 0, "record": introduction(record, founder, &member, 1)}]
        });
        assert_eq!(
            request(addr, "POST", "/radio/v1/networks", &body.to_string())
                .await
                .0,
            201
        );
    }
    let mut other_client = connect(addr, other_founder.clone()).await.unwrap();
    let mut member_client = connect(addr, member.clone()).await.unwrap();
    relayed_datagram(
        &mut other_client,
        &mut member_client,
        other_founder.public(),
        member.public(),
    )
    .await;
    let body = serde_json::json!({"records": [removal(&record, &founder, &member, 2)]});
    let result = request(
        addr,
        "POST",
        &format!("/radio/v1/networks/{}/records", record.body.id),
        &body.to_string(),
    )
    .await;
    assert_eq!(
        (result.0, result.2.as_str()),
        (200, "{\"results\":[\"applied\"]}")
    );
    assert!(registry.allows(&member.public()));
    assert_closed(&mut member_client).await;
    let mut reconnected = connect(addr, member.clone()).await.unwrap();
    relayed_datagram(
        &mut reconnected,
        &mut other_client,
        member.public(),
        other_founder.public(),
    )
    .await;
    drop((other_client, member_client, reconnected));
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
            crate::relay::Limits::DEFAULT,
        )
        .unwrap();
    let server = server(registry.clone(), Some(URL.into())).await;
    let addr = server.http_addr().unwrap();
    let body = serde_json::json!({"token":token,"proof":crate::network_rule::registration_proof(&founder, URL, &record.body.id, &token),"record":record,"records":[record],"history":[{"under":0,"record":introduction(&record,&founder,&member,1)}]}).to_string();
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
            per_ip: crate::relay::PER_IP_DEFAULT,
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
        ("PUT", format!("/radio/v1/networks/{}/out", "1".repeat(64))),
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
        endpoints: Arc::default(),
        ips: Arc::default(),
        per_ip: crate::relay::PER_IP_DEFAULT,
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
    let token = registry
        .mint_token(600, now, crate::relay::Limits::DEFAULT)
        .unwrap();
    let server = server(registry.clone(), Some(URL.into())).await;
    let addr = server.http_addr().unwrap();
    let mut body =
        serde_json::json!({"token":token,"record":record,"records":[record],"history":[]});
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
    let token = registry
        .mint_token(600, now, crate::relay::Limits::DEFAULT)
        .unwrap();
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
    body["records"] = serde_json::json!([other]);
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

#[tokio::test]
async fn endpoint_connections_are_capped_and_slots_are_reused() {
    use futures_lite::StreamExt;
    let temp = Temp::new();
    let registry = temp.registry();
    let member = iroh::SecretKey::generate();
    registry
        .admit(&"a".repeat(64), &[member.public().to_string()])
        .unwrap();
    let server = server(registry, None).await;
    let addr = server.http_addr().unwrap();
    let mut clients = Vec::new();
    for _ in 0..4 {
        clients.push(connect(addr, member.clone()).await.unwrap());
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut fifth = connect(addr, member.clone()).await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                match fifth.next().await {
                    None | Some(Err(_)) => break,
                    Some(Ok(_)) => {}
                }
            }
        })
        .await
        .is_ok(),
        "the fifth connection must close"
    );
    for client in &mut clients {
        assert!(
            tokio::time::timeout(Duration::from_millis(20), async {
                loop {
                    match client.next().await {
                        None | Some(Err(_)) => break,
                        Some(Ok(_)) => {}
                    }
                }
            })
            .await
            .is_err(),
            "the first four connections must stay open"
        );
    }
    drop(clients.remove(0));
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut replacement = connect(addr, member).await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(100), replacement.next())
            .await
            .is_err()
    );
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn full_network_refusals_cross_the_http_boundary() {
    let temp = Temp::new();
    let registry = temp.registry();
    let founder = crate::SecretKey::generate();
    let newcomer = crate::SecretKey::generate();
    let record = network(&founder);
    let intro = introduction(&record, &founder, &newcomer, 1);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let token = registry
        .mint_token(
            60,
            now,
            relay::Limits {
                members: 1,
                rate: 65536,
            },
        )
        .unwrap();
    let proof = crate::network_rule::registration_proof(&founder, URL, &record.body.id, &token);
    let mut body = serde_json::json!({"token":token, "proof":proof, "record":record, "records":[record], "history":[{"under":0,"record":intro}]} );
    let server = server(registry.clone(), Some(URL.into())).await;
    let addr = server.http_addr().unwrap();
    let result = request(addr, "POST", "/radio/v1/networks", &body.to_string()).await;
    assert_eq!((result.0, result.2.as_str()), (403, "the network is full"));
    assert_eq!(registry.live_tokens(now), Ok(1));
    body["history"] = serde_json::json!([]);
    assert_eq!(
        request(addr, "POST", "/radio/v1/networks", &body.to_string())
            .await
            .0,
        201
    );
    let result = request(
        addr,
        "POST",
        &format!("/radio/v1/networks/{}/records", record.body.id),
        &serde_json::json!({"records":[intro]}).to_string(),
    )
    .await;
    assert_eq!(result.0, 200);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&result.2).unwrap(),
        serde_json::json!({"results":["refused: the network is full"]})
    );
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn http_out_list_disconnects_and_restores_a_member() {
    let temp = Temp::new();
    let registry = temp.registry();
    let founder = iroh::SecretKey::generate();
    let member = iroh::SecretKey::generate();
    let other = iroh::SecretKey::generate();
    let record = network(&founder);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let token = registry
        .mint_token(600, now, relay::Limits::DEFAULT)
        .unwrap();
    let server = server(registry.clone(), Some(URL.into())).await;
    let addr = server.http_addr().unwrap();
    let body = serde_json::json!({
        "token": token,
        "proof": crate::network_rule::registration_proof(&founder, URL, &record.body.id, &token),
        "record": record,
        "records": [record],
        "history": [
            {"under": 0, "record": introduction(&record, &founder, &member, 1)},
            {"under": 0, "record": introduction(&record, &founder, &other, 2)}
        ]
    });
    assert_eq!(
        request(addr, "POST", "/radio/v1/networks", &body.to_string())
            .await
            .0,
        201
    );
    let mut founder_client = connect(addr, founder.clone()).await.unwrap();
    let mut member_client = connect(addr, member.clone()).await.unwrap();
    let mut other_client = connect(addr, other.clone()).await.unwrap();
    relayed_datagram(
        &mut founder_client,
        &mut member_client,
        founder.public(),
        member.public(),
    )
    .await;
    let path = format!("/radio/v1/networks/{}/out", record.body.id);
    let list = crate::relay_out::sign(
        crate::relay_out::OutBody {
            network: record.body.id.clone(),
            relay: URL.into(),
            version: 1,
            out: vec![member.public().to_string()],
        },
        &founder,
    );
    let body = serde_json::to_string(&list).unwrap();
    let result = request(addr, "PUT", &path, &body).await;
    assert_eq!((result.0, result.2.as_str()), (200, "{\"version\":1}"));
    assert_closed(&mut member_client).await;
    assert!(connect(addr, member.clone()).await.is_err());
    assert!(!registry.allows(&member.public()));
    relayed_datagram(
        &mut founder_client,
        &mut other_client,
        founder.public(),
        other.public(),
    )
    .await;
    let replay = request(addr, "PUT", &path, &body).await;
    assert_eq!((replay.0, replay.2.as_str()), (200, "{\"version\":1}"));
    let list = crate::relay_out::sign(
        crate::relay_out::OutBody {
            network: record.body.id.clone(),
            relay: URL.into(),
            version: 2,
            out: vec![],
        },
        &founder,
    );
    let result = request(addr, "PUT", &path, &serde_json::to_string(&list).unwrap()).await;
    assert_eq!((result.0, result.2.as_str()), (200, "{\"version\":2}"));
    assert!(registry.allows(&member.public()));
    let mut reconnected = connect(addr, member.clone()).await.unwrap();
    relayed_datagram(
        &mut reconnected,
        &mut founder_client,
        member.public(),
        founder.public(),
    )
    .await;
    let result = request(addr, "PUT", &path, &body).await;
    assert_eq!((result.0, result.2.as_str()), (409, "{\"version\":2}"));
    drop((founder_client, member_client, other_client, reconnected));
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn http_out_list_disconnects_a_member_still_carried_in_another_network() {
    let temp = Temp::new();
    let registry = temp.registry();
    let founder = iroh::SecretKey::generate();
    let other_founder = iroh::SecretKey::generate();
    let member = iroh::SecretKey::generate();
    let record = network(&founder);
    let other_record = network(&other_founder);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let server = server(registry.clone(), Some(URL.into())).await;
    let addr = server.http_addr().unwrap();
    for (record, founder) in [(&record, &founder), (&other_record, &other_founder)] {
        let token = registry
            .mint_token(600, now, relay::Limits::DEFAULT)
            .unwrap();
        let body = serde_json::json!({
            "token": token,
            "proof": crate::network_rule::registration_proof(founder, URL, &record.body.id, &token),
            "record": record,
            "records": [record],
            "history": [{"under": 0, "record": introduction(record, founder, &member, 1)}]
        });
        assert_eq!(
            request(addr, "POST", "/radio/v1/networks", &body.to_string())
                .await
                .0,
            201
        );
    }
    let mut other_client = connect(addr, other_founder.clone()).await.unwrap();
    let mut member_client = connect(addr, member.clone()).await.unwrap();
    relayed_datagram(
        &mut other_client,
        &mut member_client,
        other_founder.public(),
        member.public(),
    )
    .await;
    let list = crate::relay_out::sign(
        crate::relay_out::OutBody {
            network: record.body.id.clone(),
            relay: URL.into(),
            version: 1,
            out: vec![member.public().to_string()],
        },
        &founder,
    );
    let result = request(
        addr,
        "PUT",
        &format!("/radio/v1/networks/{}/out", record.body.id),
        &serde_json::to_string(&list).unwrap(),
    )
    .await;
    assert_eq!((result.0, result.2.as_str()), (200, "{\"version\":1}"));
    assert!(registry.allows(&member.public()));
    assert_closed(&mut member_client).await;
    let mut reconnected = connect(addr, member.clone()).await.unwrap();
    relayed_datagram(
        &mut reconnected,
        &mut other_client,
        member.public(),
        other_founder.public(),
    )
    .await;
    drop((other_client, member_client, reconnected));
    server.shutdown().await.unwrap();
}
