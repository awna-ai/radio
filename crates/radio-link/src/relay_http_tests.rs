use super::*;

fn request() -> http::request::Parts {
    http::Request::builder()
        .method(Method::GET)
        .uri("/relay")
        .header("upgrade", "WebSocket")
        .header(
            "sec-websocket-key",
            data_encoding::BASE64.encode(b"the sample nonce"),
        )
        .header("sec-websocket-version", "13")
        .header(
            "sec-websocket-protocol",
            "iroh-relay-v1, other, iroh-relay-v2",
        )
        .body(())
        .unwrap()
        .into_parts()
        .0
}

#[test]
fn the_upgrade_uses_the_sample_key_and_highest_protocol() {
    let (response, version) = upgrade(&request()).unwrap();
    assert_eq!(response.status(), 101);
    assert_eq!(version, ProtocolVersion::V2);
    assert_eq!(response.headers()["upgrade"], "websocket");
    assert_eq!(response.headers()["connection"], "upgrade");
    assert_eq!(
        response.headers()["sec-websocket-accept"],
        "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
    );
    assert_eq!(
        response.headers()["sec-websocket-protocol"],
        "iroh-relay-v2"
    );
}

#[test]
fn missing_and_wrong_upgrade_headers_are_refused() {
    for header in [
        "upgrade",
        "sec-websocket-key",
        "sec-websocket-version",
        "sec-websocket-protocol",
    ] {
        let mut parts = request();
        parts.headers.remove(header);
        assert_eq!(upgrade(&parts).unwrap_err().status(), 400, "{header}");
    }
    for (header, value) in [
        ("upgrade", "other"),
        ("sec-websocket-version", "12"),
        ("sec-websocket-protocol", "other"),
    ] {
        let mut parts = request();
        parts.headers.insert(header, value.parse().unwrap());
        let response = upgrade(&parts).unwrap_err();
        assert_eq!(response.status(), 400, "{header}");
        if header == "sec-websocket-version" {
            assert_eq!(response.headers()["sec-websocket-version"], "13");
        }
    }
    let mut parts = request();
    parts.headers.insert(
        "sec-websocket-protocol",
        http::HeaderValue::from_bytes(b"\xff").unwrap(),
    );
    assert_eq!(upgrade(&parts).unwrap_err().status(), 400);
}

#[test]
fn captive_portal_challenges_are_bounded_and_routed() {
    for (challenge, echo) in [
        ("Abc09._-", true),
        ("bad challenge!", false),
        ("", false),
        (&"a".repeat(64), false),
    ] {
        let mut headers = http::HeaderMap::new();
        headers.insert("x-iroh-challenge", challenge.parse().unwrap());
        for (relay, tls, status) in [(true, false, 204), (true, true, 404), (false, true, 204)] {
            let response = route(&Method::GET, "/generate_204", &headers, relay, tls);
            assert_eq!(response.status(), status);
            assert_eq!(
                response.headers().contains_key("x-iroh-response"),
                echo && status == 204
            );
            if echo && status == 204 {
                assert_eq!(
                    response.headers()["x-iroh-response"],
                    format!("response {challenge}")
                );
            }
        }
    }
}

#[test]
fn relay_routes_have_their_bodies_and_security_headers() {
    let headers = http::HeaderMap::new();
    for (path, status, body, content) in [
        (
            "/",
            200,
            "<html><body>\nThis is a Radio relay.\n</body></html>\n",
            Some("text/html; charset=utf-8"),
        ),
        (
            "/index.html",
            200,
            "<html><body>\nThis is a Radio relay.\n</body></html>\n",
            Some("text/html; charset=utf-8"),
        ),
        ("/ping", 200, "", None),
        (
            "/healthz",
            200,
            "{\"status\":\"ok\"}",
            Some("application/json"),
        ),
        ("/robots.txt", 200, "User-agent: *\nDisallow: /\n", None),
        ("/missing", 404, "Not Found", None),
    ] {
        let response = route(&Method::GET, path, &headers, true, true);
        assert_eq!(response.status(), status);
        assert_eq!(response.body(), body);
        assert_eq!(
            response
                .headers()
                .get("content-type")
                .map(|value| value.to_str().unwrap()),
            content
        );
        assert_eq!(
            response.headers()["strict-transport-security"],
            "max-age=63072000; includeSubDomains"
        );
        assert_eq!(
            response.headers()["content-security-policy"],
            "default-src 'none'; frame-ancestors 'none'; form-action 'none'; base-uri 'self'; block-all-mixed-content; plugin-types 'none'"
        );
        assert_eq!(
            route(&Method::GET, path, &headers, false, true).status(),
            404
        );
        assert_eq!(
            route(&Method::POST, path, &headers, true, true).status(),
            404
        );
    }
    assert_eq!(
        route(&Method::GET, "/ping", &headers, true, false).headers()["access-control-allow-origin"],
        "*"
    );
}

#[derive(Debug)]
struct Deny;
impl iroh_relay::server::AccessControl for Deny {
    async fn on_connect(&self, _: &ClientRequest) -> iroh_relay::server::Access {
        iroh_relay::server::Access::Deny { reason: None }
    }
}

#[tokio::test]
async fn shutdown_cancels_upgrades_and_refuses_new_ones() {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct OnDrop(Arc<AtomicBool>);
    impl Drop for OnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let folder = std::env::temp_dir().join(format!(
        "radio-http-context-{}",
        crate::fleet::new_network_id().unwrap()
    ));
    let registry = crate::relay::Registry::open(&folder).unwrap();
    let ctx = Ctx {
        endpoints: Arc::default(),
        ips: Arc::default(),
        per_ip: crate::relay::PER_IP_DEFAULT,
        registry,
        url: None,
        clients: Clients::default(),
        key_cache: KeyCache::new(iroh_relay::defaults::DEFAULT_KEY_CACHE_CAPACITY),
        access: Arc::new(Deny),
        metrics: Arc::new(Metrics::default()),
        rate: None,
        establish: ESTABLISH_TIMEOUT,
        tls: false,
        upgrades: Mutex::new(Some(JoinSet::new())),
    };
    let cancelled = Arc::new(AtomicBool::new(false));
    let guard = OnDrop(cancelled.clone());
    let (started, ready) = tokio::sync::oneshot::channel();
    assert!(ctx.spawn_upgrade(async move {
        let _guard = guard;
        started.send(()).unwrap();
        std::future::pending::<()>().await;
    }));
    ready.await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(1), ctx.shutdown_upgrades())
            .await
            .is_ok()
    );
    assert!(cancelled.load(Ordering::SeqCst));
    assert!(!ctx.spawn_upgrade(async {}));
    ctx.shutdown_upgrades().await;
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn plain_and_tls_have_no_keying_material() {
    let (server_config, client_config) = crate::relay_tls::tests::configs();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let socket = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (server, _) = listener.accept().await.unwrap();
    let counts = Arc::default();
    let slot = IpSlot::take(&counts, ip_key("127.0.0.1".parse().unwrap()), 2).unwrap();
    let plain = Conn::Plain {
        io: server,
        _slot: slot,
    };
    assert!(
        plain
            .export_keying_material([0; 32], b"label", Some(b"context"))
            .is_none()
    );
    let Conn::Plain {
        io: server,
        _slot: slot,
    } = plain
    else {
        unreachable!()
    };
    let connector = tokio_rustls::TlsConnector::from(client_config);
    let (server, client) = tokio::join!(
        crate::relay_tls::accept(server, server_config),
        connector.connect(
            rustls::pki_types::ServerName::try_from("localhost").unwrap(),
            socket
        )
    );
    let server = Conn::Tls {
        io: Box::new(server.unwrap()),
        _slot: slot,
    };
    let _client = client.unwrap();
    assert!(
        server
            .export_keying_material([0; 32], b"label", Some(b"context"))
            .is_none()
    );
}

#[test]
fn registration_requires_chain_and_each_history_tag() {
    let founder = iroh::SecretKey::generate();
    let (record, _) =
        crate::fleet::found_network(&founder, &crate::fleet::new_network_id().unwrap(), "garden")
            .unwrap();
    let mut body = serde_json::json!({"token":"test-token", "record":record, "records":[record], "history":[]});
    assert!(serde_json::from_value::<Registration>(body.clone()).is_ok());
    body.as_object_mut().unwrap().remove("records");
    assert!(serde_json::from_value::<Registration>(body.clone()).is_err());
    body["records"] = serde_json::json!([record]);
    let entry = crate::relay_test_support::network::introduction(
        &record,
        &founder,
        &iroh::SecretKey::generate(),
        1,
    );
    body["history"] = serde_json::json!([{"record":entry}]);
    assert!(serde_json::from_value::<Registration>(body.clone()).is_err());
    body["history"][0]["under"] = serde_json::json!(0);
    assert!(serde_json::from_value::<Registration>(body.clone()).is_ok());
    for under in [
        serde_json::json!(-1),
        serde_json::json!(0.5),
        serde_json::json!("0"),
    ] {
        body["history"][0]["under"] = under;
        assert!(serde_json::from_value::<Registration>(body.clone()).is_err());
    }
}

#[test]
fn address_keys_normalize_mapped_ipv4_and_group_ipv6_by_prefix() {
    use crate::relay_caps::ip_key;
    let key = |ip: &str| ip_key(ip.parse().unwrap());
    assert_eq!(key("127.0.0.1"), key("::ffff:127.0.0.1"));
    assert_ne!(key("127.0.0.1"), key("127.0.0.2"));
    assert_eq!(key("2001:db8:1:2::1"), key("2001:db8:1:2:ffff::2"));
    assert_ne!(key("2001:db8:1:2::1"), key("2001:db8:1:3::1"));
    assert_ne!(key("::127.0.0.1"), key("127.0.0.1"));
}

#[test]
fn connection_slots_refuse_overflow_and_remove_idle_counters() {
    let counts = Arc::default();
    let key = ip_key("127.0.0.1".parse().unwrap());
    let first = IpSlot::take(&counts, key, 2).unwrap();
    let second = IpSlot::take(&counts, key, 2).unwrap();
    assert!(IpSlot::take(&counts, key, 2).is_none());
    drop(first);
    assert_eq!(counts.lock().unwrap().get(&key), Some(&1));
    let replacement = IpSlot::take(&counts, key, 2).unwrap();
    drop(second);
    drop(replacement);
    assert!(counts.lock().unwrap().is_empty());
}

#[test]
fn out_list_path_requires_a_network_id_and_put() {
    let network = "1".repeat(64);
    let path = format!("/radio/v1/networks/{network}/out");
    let route = NetworkPath::parse(&path).expect("the list has a route");
    assert!(matches!(&route, NetworkPath::Out(id) if id == &network));
    assert_eq!(route.method(), Method::PUT);
    for invalid in [
        "/radio/v1/networks/bad/out".to_owned(),
        format!("/radio/v1/networks/{}/out", "1".repeat(63)),
        format!("/radio/v1/networks/{network}/out/"),
        format!("/radio/v1/networks/{network}/out/extra"),
    ] {
        assert!(NetworkPath::parse(&invalid).is_none(), "{invalid}");
    }
}
