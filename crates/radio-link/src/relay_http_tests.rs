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
    let ctx = Ctx {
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
}

#[tokio::test]
async fn tls_keying_material_matches_the_client() {
    use tokio_rustls::{TlsAcceptor, TlsConnector};
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let server_config = rustls::ServerConfig::builder_with_provider(provider.clone())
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
    let client_config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let socket = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (server, _) = listener.accept().await.unwrap();
    let plain = Conn::Plain(server);
    assert!(
        plain
            .export_keying_material([0; 32], b"label", Some(b"context"))
            .is_none()
    );
    let Conn::Plain(server) = plain else {
        unreachable!()
    };
    let acceptor = TlsAcceptor::from(Arc::new(server_config));
    let connector = TlsConnector::from(Arc::new(client_config));
    let (server, client) = tokio::join!(
        acceptor.accept(server),
        connector.connect(
            rustls::pki_types::ServerName::try_from("localhost").unwrap(),
            socket
        )
    );
    let server = Conn::Tls(Box::new(server.unwrap()));
    let client = client.unwrap();
    let expected = client
        .get_ref()
        .1
        .export_keying_material([0; 32], b"label", Some(b"context"))
        .unwrap();
    assert_eq!(
        server.export_keying_material([0; 32], b"label", Some(b"context")),
        Some(expected)
    );
}
