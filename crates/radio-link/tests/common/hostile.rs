use super::*;
use iroh::{
    EndpointAddr,
    address_lookup::memory::MemoryLookup,
    endpoint::{Connection, PortmapperConfig, QuicTransportConfig, VarInt, presets},
};
use iroh_gossip::api::GossipSender;
use radio_link::{
    endpoint::{ALPN, GOSSIP_ALPN},
    topic::{TOPIC_MESSAGE_MAX, topic_id},
};
use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::atomic::AtomicU64,
};
use tokio::{runtime::Handle, sync::oneshot, task::JoinHandle};

pub async fn hostile() -> iroh::Endpoint {
    endpoint(SecretKey::generate(), ALPN, 100, MemoryLookup::new()).await
}

async fn endpoint(
    key: SecretKey,
    alpn: &[u8],
    streams: u32,
    lookup: MemoryLookup,
) -> iroh::Endpoint {
    bounded(
        iroh::Endpoint::builder(presets::Minimal)
            .secret_key(key)
            .alpns(vec![alpn.to_vec()])
            .relay_mode(iroh::RelayMode::Disabled)
            .portmapper_config(PortmapperConfig::Disabled)
            .address_lookup(lookup)
            .transport_config(
                QuicTransportConfig::builder()
                    .max_concurrent_uni_streams(streams.into())
                    .build(),
            )
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0".parse::<SocketAddr>().unwrap())
            .unwrap()
            .bind(),
    )
    .await
    .unwrap()
}

/// A runtime on a thread of its own, so what runs there goes on while a test waits.
pub struct Elsewhere {
    pub handle: Handle,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Elsewhere {
    pub fn new() -> Self {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let handle = runtime.handle().clone();
        let (stop, stopped) = oneshot::channel();
        let thread = std::thread::spawn(move || {
            let _ = runtime.block_on(stopped);
        });
        Self {
            handle,
            stop: Some(stop),
            thread: Some(thread),
        }
    }
}

impl Drop for Elsewhere {
    fn drop(&mut self) {
        let _ = self.stop.take().unwrap().send(());
        let _ = self.thread.take().unwrap().join();
    }
}

/// A member on the fleet's topic whose program is not Radio. The topic itself works as it should
/// there, and it says on it whatever it is given.
#[derive(Clone)]
pub struct Gossiper(GossipSender);

impl Gossiper {
    /// Must be called on the runtime it is to go on in.
    pub async fn new(key: SecretKey, fleet: &str, to: EndpointAddr) -> Self {
        let lookup = MemoryLookup::new();
        let id = to.id;
        lookup.set_endpoint_info(to);
        let endpoint = endpoint(key, GOSSIP_ALPN, 100, lookup).await;
        let gossip = iroh_gossip::Gossip::builder()
            .alpn(GOSSIP_ALPN)
            .max_message_size(TOPIC_MESSAGE_MAX)
            .spawn(endpoint.clone());
        let topic = bounded(gossip.subscribe(topic_id(fleet), vec![id]))
            .await
            .unwrap();
        let (sender, mut receiver) = topic.split();
        bounded(receiver.joined()).await.unwrap();
        tokio::spawn(async move {
            while futures_lite::StreamExt::next(&mut receiver).await.is_some() {}
        });
        tokio::spawn(async move {
            while let Some(incoming) = endpoint.accept().await {
                if let Ok(connection) = incoming.await {
                    let _ = gossip.handle_connection(connection).await;
                }
            }
        });
        Self(sender)
    }

    /// Not checked: the topic drops what is empty or too long before it goes out.
    pub async fn say(&self, bytes: Vec<u8>) {
        let _ = self.0.broadcast(bytes.into()).await;
    }
}

/// A frame of the topic's own messages between neighbours: its length, then its bytes.
fn frame(bytes: &[u8]) -> Vec<u8> {
    let length = u32::try_from(bytes.len()).unwrap().to_be_bytes();
    [&length, bytes].concat()
}

/// "Take me as a neighbour", said as a computer that has none, which nobody may refuse.
const TAKE_ME: [u8; 4] = [0, 4, 0, 0];

/// "These computers are on the topic too", each at `addr`.
fn told_of(computers: &[EndpointId], addr: SocketAddr) -> Vec<u8> {
    let SocketAddr::V4(addr) = addr else {
        panic!("an IPv4 address")
    };
    let mut bytes = vec![0, 3, u8::try_from(computers.len()).unwrap()];
    assert!(computers.len() < 128, "one byte of length");
    // No relay, and one address: which kind it is, then its four bytes and its port.
    let mut at = vec![0, 1, 0];
    at.extend(addr.ip().octets());
    let mut port = addr.port();
    while port > 0x7f {
        at.push(port as u8 | 0x80);
        port >>= 7;
    }
    at.push(port as u8);
    for computer in computers {
        bytes.extend(computer.as_bytes());
        bytes.extend([1, at.len() as u8]);
        bytes.extend(&at);
    }
    bytes
}

/// A member that takes a place among a computer's topic neighbours, and takes it again each time
/// it loses it. It passes nothing on. With `inventing`, it also goes on naming computers that do
/// not exist, all at that address.
pub struct Squatter {
    taken: Arc<AtomicU64>,
    task: JoinHandle<()>,
}

impl Squatter {
    /// Must be called on the runtime it is to go on in.
    pub async fn new(
        key: SecretKey,
        fleet: &str,
        to: EndpointAddr,
        inventing: Option<SocketAddr>,
    ) -> Self {
        let endpoint = endpoint(key, GOSSIP_ALPN, 100, MemoryLookup::new()).await;
        let header = [topic_id(fleet).as_bytes().as_slice(), &[1]].concat();
        let taken = Arc::new(AtomicU64::new(0));
        let count = taken.clone();
        let task = tokio::spawn(async move {
            loop {
                if let Ok(connection) = endpoint.connect(to.clone(), GOSSIP_ALPN).await {
                    count.fetch_add(1, Ordering::SeqCst);
                    let _ = squat(connection, &header, inventing).await;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
        Self { taken, task }
    }

    /// How often its dial was answered. One that is refused after that counts too.
    pub fn taken(&self) -> u64 {
        self.taken.load(Ordering::SeqCst)
    }
}

impl Drop for Squatter {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn squat(connection: Connection, header: &[u8], inventing: Option<SocketAddr>) -> Option<()> {
    let mut send = connection.open_uni().await.ok()?;
    send.write_all(&[frame(header), frame(&TAKE_ME)].concat())
        .await
        .ok()?;
    let mut heard = vec![0; 4096];
    let mut said = tokio::time::interval(Duration::from_millis(100));
    let mut incoming = connection.accept_uni().await.ok()?;
    loop {
        tokio::select! {
            // It hears what is said to it, and does nothing with it.
            read = incoming.read(&mut heard) => {
                if read.ok()?.is_none() {
                    incoming = connection.accept_uni().await.ok()?;
                }
            }
            _ = said.tick(), if inventing.is_some() => {
                let invented: Vec<_> = (0..40).map(|_| SecretKey::generate().public()).collect();
                send.write_all(&frame(&told_of(&invented, inventing.unwrap()))).await.ok()?;
            }
        }
    }
}

/// A new message as a neighbour passes it on, `length` bytes long.
fn news(nth: u64, length: usize) -> Vec<u8> {
    let mut content = vec![9; length];
    content[..8].copy_from_slice(&nth.to_be_bytes());
    let mut bytes = vec![1, 0];
    bytes.extend(blake3::hash(&content).as_bytes());
    if length > 0x7f {
        bytes.push(length as u8 | 0x80);
    }
    bytes.push(if length > 0x7f { length >> 7 } else { length } as u8);
    bytes.extend(&content);
    // For the whole topic, and no hop behind it.
    bytes.extend([0, 0]);
    bytes
}

/// How a [`Pourer`] goes about it.
#[derive(Clone, Copy)]
pub enum Pours {
    /// On one connection, for as long as it lasts.
    OnOne,
    /// On a new connection each time that many bytes arrived.
    OnMany(u64),
    /// On one connection, after a stream that the other side refused and that was then reset. QUIC
    /// here counts what came in on such a stream as read twice.
    AfterReset,
}

/// A member that takes a place like a [`Squatter`] and then sends new messages of `length` bytes,
/// each as soon as the connection takes it.
pub struct Pourer {
    sent: Arc<AtomicU64>,
    reset: Arc<AtomicU64>,
    task: JoinHandle<()>,
}

impl Pourer {
    /// Must be called on the runtime it is to go on in.
    pub async fn new(
        key: SecretKey,
        fleet: &str,
        to: EndpointAddr,
        length: usize,
        how: Pours,
    ) -> Self {
        assert!((8..1 << 14).contains(&length), "one or two bytes of length");
        let endpoint = endpoint(key, GOSSIP_ALPN, 100, MemoryLookup::new()).await;
        let header = [topic_id(fleet).as_bytes().as_slice(), &[1]].concat();
        let sent = Arc::new(AtomicU64::new(0));
        let reset = Arc::new(AtomicU64::new(0));
        let (count, resets) = (sent.clone(), reset.clone());
        let task = tokio::spawn(async move {
            let mut nth = 0;
            loop {
                if let Ok(connection) = endpoint.connect(to.clone(), GOSSIP_ALPN).await {
                    let each = match how {
                        Pours::OnMany(each) => Some(each),
                        Pours::OnOne | Pours::AfterReset => None,
                    };
                    let ready = match how {
                        Pours::AfterReset => reset_one(&connection, &resets).await,
                        Pours::OnOne | Pours::OnMany(_) => Some(()),
                    };
                    if ready.is_some() {
                        let _ = pour(connection, &header, length, each, &mut nth, &count).await;
                    }
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        Self { sent, reset, task }
    }

    /// How many streams it reset.
    pub fn reset(&self) -> u64 {
        self.reset.load(Ordering::SeqCst)
    }

    /// How many bytes got through: those of a connection count once all of them did, or once it took
    /// more than a connection takes that is then refused.
    pub fn sent(&self) -> u64 {
        self.sent.load(Ordering::SeqCst)
    }
}

impl Drop for Pourer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn reset_one(connection: &Connection, resets: &AtomicU64) -> Option<()> {
    let mut send = connection.open_uni().await.ok()?;
    // The start of a frame longer than any may be.
    send.write_all(&vec![0xff; 120 << 10]).await.ok()?;
    send.stopped().await.ok()?;
    send.reset(VarInt::from_u32(0)).ok()?;
    resets.fetch_add(1, Ordering::SeqCst);
    Some(())
}

async fn pour(
    connection: Connection,
    header: &[u8],
    length: usize,
    each: Option<u64>,
    nth: &mut u64,
    sent: &AtomicU64,
) -> Option<()> {
    let mut send = connection.open_uni().await.ok()?;
    send.write_all(&[frame(header), frame(&TAKE_ME)].concat())
        .await
        .ok()?;
    let (mut here, mut counted) = (0, 0);
    while each.is_none_or(|each| here < each) {
        *nth += 1;
        let bytes = frame(&news(*nth, length));
        send.write_all(&bytes).await.ok()?;
        here += bytes.len() as u64;
        if each.is_none() && here > 256 << 10 {
            sent.fetch_add(here - counted, Ordering::SeqCst);
            counted = here;
        }
    }
    // What is written waits here until the other side has it, which one that refuses never does.
    send.finish().ok()?;
    send.stopped().await.ok()?;
    sent.fetch_add(here, Ordering::SeqCst);
    Some(())
}

/// A member that closes each connection as one it needs no more, before a word is said on it.
/// Counts them.
pub async fn closing_each(key: SecretKey) -> (SocketAddr, Arc<AtomicU64>) {
    let endpoint = endpoint(key, GOSSIP_ALPN, 0, MemoryLookup::new()).await;
    let port = endpoint.bound_sockets()[0].port();
    let closed = Arc::new(AtomicU64::new(0));
    let count = closed.clone();
    tokio::spawn(async move {
        while let Some(incoming) = endpoint.accept().await {
            if let Ok(connection) = incoming.await {
                connection.close(VarInt::from_u32(4), b"no stream");
                count.fetch_add(1, Ordering::SeqCst);
            }
        }
    });
    ((Ipv4Addr::LOCALHOST, port).into(), closed)
}
