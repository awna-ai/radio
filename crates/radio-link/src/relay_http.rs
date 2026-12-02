//! HTTP entry points for the relay's pooled WebSocket stream.
use crate::relay_ws::WsStream;
use http::{HeaderMap, Method, Response, StatusCode, header};
use hyper::{body::Incoming, server::conn::http1::Builder as HttpBuilder, service::service_fn};
use hyper_util::rt::TokioIo;
use iroh_relay::{
    ExportKeyingMaterial, KeyCache,
    http::{CLIENT_AUTH_HEADER, ProtocolVersion, RELAY_PATH, RELAY_PROBE_PATH},
    protos::handshake,
    server::{
        ClientRateLimit, ClientRequest, DynAccessControl, Metrics, client::Config,
        clients::Clients, streams::RelayedStream,
    },
};
use sha1::{Digest, Sha1};
use std::{
    convert::Infallible,
    io,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    task::JoinSet,
};

pub(crate) const ESTABLISH_TIMEOUT: Duration = Duration::from_secs(30);
const TLS_HEADERS: [(&str, &str); 2] = [
    (
        "strict-transport-security",
        "max-age=63072000; includeSubDomains",
    ),
    (
        "content-security-policy",
        "default-src 'none'; frame-ancestors 'none'; form-action 'none'; base-uri 'self'; block-all-mixed-content; plugin-types 'none'",
    ),
];

pub(crate) enum Conn {
    Plain(TcpStream),
    Tls(Box<tokio_rustls::server::TlsStream<TcpStream>>),
}

impl AsyncRead for Conn {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(io) => Pin::new(io).poll_read(cx, buf),
            Self::Tls(io) => Pin::new(io).poll_read(cx, buf),
        }
    }
}
impl AsyncWrite for Conn {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(io) => Pin::new(io).poll_write(cx, buf),
            Self::Tls(io) => Pin::new(io).poll_write(cx, buf),
        }
    }
    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(io) => Pin::new(io).poll_flush(cx),
            Self::Tls(io) => Pin::new(io).poll_flush(cx),
        }
    }
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(io) => Pin::new(io).poll_shutdown(cx),
            Self::Tls(io) => Pin::new(io).poll_shutdown(cx),
        }
    }
    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(io) => Pin::new(io).poll_write_vectored(cx, bufs),
            Self::Tls(io) => Pin::new(io).poll_write_vectored(cx, bufs),
        }
    }
    fn is_write_vectored(&self) -> bool {
        match self {
            Self::Plain(io) => io.is_write_vectored(),
            Self::Tls(io) => io.is_write_vectored(),
        }
    }
}
impl ExportKeyingMaterial for Conn {
    fn export_keying_material<T: AsMut<[u8]>>(
        &self,
        output: T,
        label: &[u8],
        context: Option<&[u8]>,
    ) -> Option<T> {
        match self {
            Self::Plain(_) => None,
            Self::Tls(io) => io
                .get_ref()
                .1
                .export_keying_material(output, label, context)
                .ok(),
        }
    }
}

fn response(status: StatusCode, body: &str) -> Response<String> {
    let mut response = Response::new(body.to_owned());
    *response.status_mut() = status;
    response
}

fn security_headers(response: &mut Response<String>) {
    for (name, value) in TLS_HEADERS {
        response.headers_mut().insert(
            header::HeaderName::from_static(name),
            header::HeaderValue::from_static(value),
        );
    }
}

// The pure upgrade returns the HTTP rejection for the caller to serve.
#[allow(clippy::result_large_err)]
fn upgrade(
    parts: &http::request::Parts,
) -> Result<(Response<String>, ProtocolVersion), Response<String>> {
    let bad = || response(StatusCode::BAD_REQUEST, "the upgrade is not usable");
    let headers = &parts.headers;
    if !headers
        .get(header::UPGRADE)
        .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"websocket"))
    {
        return Err(bad());
    }
    let key = headers.get(header::SEC_WEBSOCKET_KEY).ok_or_else(bad)?;
    let version = headers.get(header::SEC_WEBSOCKET_VERSION).ok_or_else(bad)?;
    if version.as_bytes() != b"13" {
        let mut response = bad();
        response.headers_mut().insert(
            header::SEC_WEBSOCKET_VERSION,
            header::HeaderValue::from_static("13"),
        );
        return Err(response);
    }
    let protocols = headers
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(bad)?;
    let protocol = protocols
        .split(',')
        .filter_map(|value| ProtocolVersion::match_from_str(value.trim()))
        .max()
        .ok_or_else(bad)?;
    let mut hash = Sha1::new();
    hash.update(key.as_bytes());
    hash.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    let accept = data_encoding::BASE64.encode(&hash.finalize());
    let mut result = response(StatusCode::SWITCHING_PROTOCOLS, "");
    let headers = result.headers_mut();
    headers.insert(
        header::UPGRADE,
        header::HeaderValue::from_static("websocket"),
    );
    headers.insert(
        header::CONNECTION,
        header::HeaderValue::from_static("upgrade"),
    );
    headers.insert(
        header::SEC_WEBSOCKET_ACCEPT,
        header::HeaderValue::from_str(&accept).map_err(|_| bad())?,
    );
    headers.insert(header::SEC_WEBSOCKET_PROTOCOL, protocol.to_header_value());
    Ok((result, protocol))
}

fn route(
    method: &Method,
    path: &str,
    headers: &HeaderMap,
    relay_listener: bool,
    tls: bool,
) -> Response<String> {
    let mut result =
        if *method == Method::GET && path == "/generate_204" && (!relay_listener || !tls) {
            let mut result = response(StatusCode::NO_CONTENT, "");
            if let Some(challenge) = headers.get("x-iroh-challenge")
                && !challenge.is_empty()
                && challenge.len() < 64
                && challenge
                    .as_bytes()
                    .iter()
                    .all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(byte))
                && let Ok(value) = header::HeaderValue::from_bytes(
                    &[b"response ".as_slice(), challenge.as_bytes()].concat(),
                )
            {
                result.headers_mut().insert("x-iroh-response", value);
            }
            result
        } else if *method == Method::GET && relay_listener {
            match path {
                "/" | "/index.html" => {
                    let mut result = response(
                        StatusCode::OK,
                        "<html><body>\nThis is a Radio relay.\n</body></html>\n",
                    );
                    result.headers_mut().insert(
                        header::CONTENT_TYPE,
                        header::HeaderValue::from_static("text/html; charset=utf-8"),
                    );
                    result
                }
                RELAY_PROBE_PATH => {
                    let mut result = response(StatusCode::OK, "");
                    result.headers_mut().insert(
                        header::ACCESS_CONTROL_ALLOW_ORIGIN,
                        header::HeaderValue::from_static("*"),
                    );
                    result
                }
                "/robots.txt" => response(StatusCode::OK, "User-agent: *\nDisallow: /\n"),
                "/healthz" => {
                    let mut result = response(StatusCode::OK, "{\"status\":\"ok\"}");
                    result.headers_mut().insert(
                        header::CONTENT_TYPE,
                        header::HeaderValue::from_static("application/json"),
                    );
                    result
                }
                _ => response(StatusCode::NOT_FOUND, "Not Found"),
            }
        } else {
            response(StatusCode::NOT_FOUND, "Not Found")
        };
    if relay_listener {
        security_headers(&mut result);
    }
    result
}

pub(crate) struct Ctx {
    pub(crate) clients: Clients,
    pub(crate) key_cache: KeyCache,
    pub(crate) access: Arc<dyn DynAccessControl>,
    pub(crate) metrics: Arc<Metrics>,
    pub(crate) rate: Option<ClientRateLimit>,
    pub(crate) establish: Duration,
    pub(crate) tls: bool,
    pub(crate) upgrades: Mutex<Option<JoinSet<()>>>,
}

impl Ctx {
    fn spawn_upgrade(&self, task: impl std::future::Future<Output = ()> + Send + 'static) -> bool {
        let mut upgrades = match self.upgrades.lock() {
            Ok(upgrades) => upgrades,
            Err(poisoned) => poisoned.into_inner(),
        };
        let Some(tasks) = upgrades.as_mut() else {
            return false;
        };
        while tasks.try_join_next().is_some() {}
        tasks.spawn(task);
        true
    }

    pub(crate) async fn shutdown_upgrades(&self) {
        let tasks = {
            let mut upgrades = match self.upgrades.lock() {
                Ok(upgrades) => upgrades,
                Err(poisoned) => poisoned.into_inner(),
            };
            upgrades.take()
        };
        if let Some(mut tasks) = tasks {
            tasks.abort_all();
            while tasks.join_next().await.is_some() {}
        }
    }
}

async fn handle(
    mut request: http::Request<Incoming>,
    ctx: Arc<Ctx>,
    relay_listener: bool,
) -> Result<Response<String>, Infallible> {
    if relay_listener && request.method() == Method::GET && request.uri().path() == RELAY_PATH {
        let on_upgrade = hyper::upgrade::on(&mut request);
        let (parts, _) = request.into_parts();
        let mut result = match upgrade(&parts) {
            Ok((response, version)) => {
                ctx.spawn_upgrade({
                    let ctx = ctx.clone();
                    async move {
                        let _ = tokio::time::timeout(ctx.establish, async move {
                            let upgraded = on_upgrade.await.map_err(|_| ())?;
                            let upgraded = upgraded.downcast::<TokioIo<Conn>>().map_err(|_| ())?;
                            if !upgraded.read_buf.is_empty() {
                                return Err(());
                            }
                            let mut ws = WsStream::new(upgraded.io.into_inner(), ctx.rate)
                                .map_err(|_| ())?;
                            let client_auth_header = parts.headers.get(CLIENT_AUTH_HEADER).cloned();
                            let auth = handshake::serverside(&mut ws, client_auth_header)
                                .await
                                .map_err(|_| ())?;
                            let request = ClientRequest::new(auth.client_key, version, parts);
                            let guard = auth
                                .authorize_with(&request, &ctx.access, &mut ws)
                                .await
                                .map_err(|_| ())?;
                            let config = Config::new(
                                guard,
                                RelayedStream::new(ws, ctx.key_cache.clone()),
                                version,
                            );
                            ctx.clients.register(config, ctx.metrics.clone());
                            Ok::<_, ()>(())
                        })
                        .await;
                    }
                });
                response
            }
            Err(response) => response,
        };
        security_headers(&mut result);
        Ok(result)
    } else {
        Ok(route(
            request.method(),
            request.uri().path(),
            request.headers(),
            relay_listener,
            ctx.tls,
        ))
    }
}

pub(crate) async fn serve_connection(conn: Conn, ctx: Arc<Ctx>, relay_listener: bool) {
    let service = service_fn(move |request| handle(request, ctx.clone(), relay_listener));
    let _ = HttpBuilder::new()
        .serve_connection(TokioIo::new(conn), service)
        .with_upgrades()
        .await;
}

pub(crate) async fn accept_loop(
    listener: TcpListener,
    tls: Option<tokio_rustls::TlsAcceptor>,
    ctx: Arc<Ctx>,
    relay_listener: bool,
) {
    let mut tasks = JoinSet::new();
    loop {
        while tasks.try_join_next().is_some() {}
        match listener.accept().await {
            Ok((socket, _)) => {
                if socket.set_nodelay(true).is_err() {
                    continue;
                }
                let tls = tls.clone();
                let ctx = ctx.clone();
                tasks.spawn(async move {
                    let _ = tokio::time::timeout(ctx.establish, async move {
                        let conn = match tls {
                            Some(tls) => match tls.accept(socket).await {
                                Ok(conn) => Conn::Tls(Box::new(conn)),
                                Err(_) => return,
                            },
                            None => Conn::Plain(socket),
                        };
                        serve_connection(conn, ctx, relay_listener).await;
                    })
                    .await;
                });
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

#[cfg(test)]
#[path = "relay_http_tests.rs"]
mod tests;
