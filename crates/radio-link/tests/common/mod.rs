#![allow(dead_code)]

pub mod hostile;
#[cfg(feature = "relay")]
pub mod hostile_relay;

use radio_link::{
    EndpointId, SecretKey,
    admit::{Admission, Limits, Standing},
    link::{Event, Link, Local},
    wire::{Hello, Protocol},
};
use std::{
    collections::HashMap,
    future::Future,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{sync::mpsc, time::timeout};

/// The longest one step of a test may take. It finds a step that hangs, so it is no measure of how
/// quick Radio is: a test of that sets a limit of its own. A step of several dials took 14 seconds
/// on a Mac busy with five runs of the join tests at low priority. It stays under the 30 seconds
/// Radio gives a handler.
pub const WAIT: Duration = Duration::from_secs(20);
pub const FLEET: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
pub const SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

pub struct Book {
    pub standing: Mutex<HashMap<EndpointId, Standing>>,
    pub records: Mutex<HashMap<EndpointId, radio_link::computer_record::ComputerRecord>>,
    pub join: AtomicBool,
    pub fleet: Option<String>,
}

impl Book {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            standing: Mutex::new(HashMap::new()),
            records: Mutex::new(HashMap::new()),
            join: AtomicBool::new(false),
            fleet: Some(FLEET.into()),
        })
    }

    pub fn set(&self, key: EndpointId, standing: Standing) {
        self.standing.lock().unwrap().insert(key, standing);
    }

    pub fn set_record(&self, key: EndpointId, record: radio_link::computer_record::ComputerRecord) {
        self.records.lock().unwrap().insert(key, record);
    }

    pub fn set_join(&self, open: bool) {
        self.join.store(open, Ordering::SeqCst);
    }
}

impl Admission for Book {
    fn computer_record(
        &self,
        _own: &EndpointId,
        key: &EndpointId,
    ) -> Option<radio_link::computer_record::ComputerRecord> {
        self.records.lock().unwrap().get(key).cloned()
    }

    fn standing(&self, key: &EndpointId) -> Standing {
        self.standing
            .lock()
            .unwrap()
            .get(key)
            .copied()
            .unwrap_or(Standing::Unknown)
    }

    fn join_open(&self) -> bool {
        self.join.load(Ordering::SeqCst)
    }

    fn fleet(&self) -> Option<String> {
        self.fleet.clone()
    }

    /// Always an answer, so a test can tell an ask that was counted from one that got lost.
    fn linked(
        &self,
        _entry: &str,
        _place: Option<radio_link::link_ask::Place>,
    ) -> Option<radio_link::linked_link::Held> {
        Some(radio_link::linked_link::Held::Same)
    }
}

#[track_caller]
pub fn bounded<T>(future: impl Future<Output = T>) -> impl Future<Output = T> {
    let caller = std::panic::Location::caller();
    async move {
        timeout(WAIT, future)
            .await
            .unwrap_or_else(|_| panic!("the operation timed out at {caller}"))
    }
}

pub async fn bind(book: Arc<Book>, limits: Limits) -> (Link, mpsc::Receiver<Event>) {
    bind_key(SecretKey::generate(), book, limits).await
}

pub async fn bind_key(
    key: SecretKey,
    book: Arc<Book>,
    limits: Limits,
) -> (Link, mpsc::Receiver<Event>) {
    bind_key_rooms_only(key, book, limits, false).await
}

pub async fn bind_key_rooms_only(
    key: SecretKey,
    book: Arc<Book>,
    limits: Limits,
    rooms_only: bool,
) -> (Link, mpsc::Receiver<Event>) {
    let link = bounded(Link::bind(
        key,
        &["127.0.0.1:0".parse().unwrap()],
        book,
        limits,
        Local {
            rooms: None,
            room_cache: None,
            rooms_only,
            shared: Arc::default(),
            deliveries: None,
            name: "garden".into(),
            sha: SHA.into(),
            clients: None,
        },
        std::sync::Arc::new(radio_link::handler::NoHandlers),
    ))
    .await
    .unwrap();
    let (sender, receiver) = mpsc::channel(64);
    link.serve(sender);
    (link, receiver)
}

pub fn hello() -> Hello {
    Hello {
        protocol: Protocol { major: 1, minor: 0 },
        fleet: FLEET.into(),
        sha: SHA.into(),
        arch: "aarch64".into(),
        name: "juniper".into(),
    }
}

pub async fn empty(events: &mut mpsc::Receiver<Event>) {
    assert!(
        timeout(Duration::from_millis(100), events.recv())
            .await
            .is_err(),
        "an unexpected event arrived"
    );
}

pub fn address(link: &Link) -> iroh::EndpointAddr {
    iroh::EndpointAddr::from_parts(
        link.id(),
        link.addrs().into_iter().map(iroh::TransportAddr::Ip),
    )
}

pub async fn closed(connection: &iroh::endpoint::Connection, code: u32) {
    match bounded(connection.closed()).await {
        iroh::endpoint::ConnectionError::ApplicationClosed(close) => {
            assert_eq!(close.error_code, code.into());
            assert!(close.reason.is_empty());
        }
        other => panic!("expected an application close, got {other:?}"),
    }
}

/// Checks that a block closed this connection at once, and not only some time later.
pub async fn cut_off(connection: &iroh::endpoint::Connection) {
    timeout(
        Duration::from_secs(5),
        closed(connection, radio_link::link::REFUSED),
    )
    .await
    .expect("the blocked computer stayed connected");
}

pub struct Raw {
    pub key: SecretKey,
    endpoint: iroh::Endpoint,
}

impl Raw {
    pub fn id(&self) -> EndpointId {
        self.endpoint.id()
    }

    pub async fn connect(&self, server: &Link, alpn: &[u8]) -> iroh::endpoint::Connection {
        bounded(self.endpoint.connect(address(server), alpn))
            .await
            .unwrap()
    }

    pub async fn close(&self) {
        self.endpoint.close().await;
    }
}

pub async fn raw_bind(book: Arc<Book>, limits: Limits) -> Raw {
    let key = SecretKey::generate();
    Raw {
        key: key.clone(),
        endpoint: bounded(radio_link::endpoint::bind(
            key,
            &["127.0.0.1:0".parse().unwrap()],
            Arc::new(radio_link::admit::Gate::new(book, limits)),
        ))
        .await
        .unwrap(),
    }
}

#[cfg(feature = "relay")]
pub async fn test_relay() -> iroh_relay::server::Server {
    test_relay_with_access(Arc::new(iroh_relay::server::AllowAll)).await
}

#[cfg(feature = "relay")]
pub async fn test_relay_with_access(
    access: Arc<dyn iroh_relay::server::DynAccessControl>,
) -> iroh_relay::server::Server {
    use iroh_relay::server::{RelayConfig, Server, ServerConfig};
    let mut relay = RelayConfig::new((std::net::Ipv4Addr::LOCALHOST, 0));
    relay.access = access;
    let mut config = ServerConfig::default();
    config.relay = Some(relay);
    bounded(Server::spawn(config)).await.unwrap()
}

#[cfg(feature = "relay")]
pub fn test_relay_url(server: &iroh_relay::server::Server) -> iroh::RelayUrl {
    format!("http://{}", server.http_addr().unwrap())
        .parse()
        .unwrap()
}
