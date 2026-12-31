//! A relay that does as it likes with what the computers of a network send each other. A real one
//! runs behind it, so what it passes on is as real as what it holds back.
use super::*;
use std::sync::atomic::AtomicUsize;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::Instant,
};

/// What it does with a datagram on its way to a computer.
#[derive(Clone, Copy, Debug)]
pub enum Harm {
    None,
    LosesAFifth,
    LosesAll,
    Holds(Duration),
    Repeats,
    /// Each two in the other order.
    Swaps,
    AltersAFifth,
    /// It says a fifth of them are from this computer.
    SaysAFifthFrom(EndpointId),
}

type Out = mpsc::UnboundedSender<(Instant, Vec<u8>)>;

/// One computer's connection: where to write to it, and each datagram that went there.
struct Side {
    out: Out,
    said: Vec<Vec<u8>>,
}

struct State {
    harm: Mutex<Harm>,
    harmed: AtomicUsize,
    sides: Mutex<Vec<Side>>,
}

pub struct HostileRelay {
    url: String,
    state: Arc<State>,
    _behind: iroh_relay::server::Server,
}

impl HostileRelay {
    pub async fn new() -> Self {
        let behind = test_relay().await;
        let to = behind.http_addr().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(State {
            harm: Mutex::new(Harm::None),
            harmed: AtomicUsize::new(0),
            sides: Mutex::new(vec![]),
        });
        let taking = state.clone();
        tokio::spawn(async move {
            while let Ok((computer, _)) = listener.accept().await {
                if let Ok(relay) = TcpStream::connect(to).await {
                    tokio::spawn(between(computer, relay, taking.clone()));
                }
            }
        });
        Self {
            url,
            state,
            _behind: behind,
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// From now on it does `harm`, and has not done it yet.
    pub fn does(&self, harm: Harm) {
        *self.state.harm.lock().unwrap() = harm;
        self.state.harmed.store(0, Ordering::SeqCst);
    }

    /// How many datagrams it did its harm to.
    pub fn harmed(&self) -> usize {
        self.state.harmed.load(Ordering::SeqCst)
    }

    /// Tells every computer again all that it was ever told, and answers how much that was.
    pub fn says_all_again(&self) -> usize {
        let sides = self.state.sides.lock().unwrap();
        let all: Vec<_> = sides.iter().flat_map(|side| side.said.clone()).collect();
        for side in sides.iter() {
            for datagram in &all {
                let _ = side.out.send((Instant::now(), message(datagram)));
            }
        }
        all.len()
    }

    /// Tells every computer `words`, as if `from` had sent them.
    pub fn makes_up(&self, from: EndpointId, words: &[u8]) {
        let datagram = [&[DATAGRAM][..], from.as_bytes(), &[0], words].concat();
        for side in self.state.sides.lock().unwrap().iter() {
            let _ = side.out.send((Instant::now(), message(&datagram)));
        }
    }

    /// Whether `words` were in anything it passed on, as it could read them.
    pub fn read(&self, words: &[u8]) -> bool {
        let sides = self.state.sides.lock().unwrap();
        let mut said = sides.iter().flat_map(|side| &side.said);
        said.any(|one| one.windows(words.len()).any(|part| part == words))
    }
}

/// The relay protocol's own numbers for what a relay sends on: one datagram, and several of a size.
const DATAGRAM: u8 = 6;
const DATAGRAMS: u8 = 7;

/// `datagram` as the one binary message a relay sends it in.
fn message(datagram: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0x82];
    match datagram.len() {
        short @ 0..126 => bytes.push(short as u8),
        long @ 126..=0xffff => {
            bytes.push(126);
            bytes.extend((long as u16).to_be_bytes());
        }
        long => {
            bytes.push(127);
            bytes.extend((long as u64).to_be_bytes());
        }
    }
    bytes.extend(datagram);
    bytes
}

async fn between(computer: TcpStream, relay: TcpStream, state: Arc<State>) {
    let (mut from_computer, mut to_computer) = computer.into_split();
    let (mut from_relay, mut to_relay) = relay.into_split();
    let (out, mut waiting) = mpsc::unbounded_channel::<(Instant, Vec<u8>)>();
    let up = async {
        let _ = tokio::io::copy(&mut from_computer, &mut to_relay).await;
    };
    let down = async {
        while let Some((due, bytes)) = waiting.recv().await {
            tokio::time::sleep_until(due).await;
            if to_computer.write_all(&bytes).await.is_err() {
                break;
            }
        }
    };
    // The first of the three to end closes both connections.
    tokio::select! {
        () = up => {}
        () = down => {}
        _ = through(&mut from_relay, out, &state) => {}
    }
}

/// Reads what the relay behind says to one computer and passes it on, with the harm of the moment.
async fn through(
    relay: &mut (impl AsyncRead + Unpin),
    out: Out,
    state: &State,
) -> std::io::Result<()> {
    let pass = |due, bytes| {
        let _ = out.send((due, bytes));
    };
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(relay.read_u8().await?);
    }
    let upgraded = head.starts_with(b"HTTP/1.1 101");
    pass(Instant::now(), head);
    if !upgraded {
        let mut rest = vec![0; 4096];
        loop {
            let read = relay.read(&mut rest).await?;
            if read == 0 {
                return Ok(());
            }
            pass(Instant::now(), rest[..read].to_vec());
        }
    }
    let at = {
        let mut sides = state.sides.lock().unwrap();
        sides.push(Side {
            out: out.clone(),
            said: vec![],
        });
        sides.len() - 1
    };
    let mut nth = 0usize;
    let mut held = None;
    loop {
        let kind = relay.read_u8().await?;
        let length = relay.read_u8().await?;
        let mut whole = vec![kind, length];
        // A relay never masks what it sends, so the top bit of the length is never set.
        let length = match length {
            126 => {
                let long = relay.read_u16().await?;
                whole.extend(long.to_be_bytes());
                usize::from(long)
            }
            127 => {
                let long = relay.read_u64().await?;
                whole.extend(long.to_be_bytes());
                usize::try_from(long).unwrap()
            }
            short => usize::from(short),
        };
        let mut said = vec![0; length];
        relay.read_exact(&mut said).await?;
        if kind != 0x82 || !matches!(said.first(), Some(&DATAGRAM | &DATAGRAMS)) {
            whole.extend(said);
            pass(Instant::now(), whole);
            continue;
        }
        state.sides.lock().unwrap()[at].said.push(said.clone());
        nth += 1;
        let harm = *state.harm.lock().unwrap();
        let now = Instant::now();
        let mut harmed = true;
        match harm {
            Harm::LosesAll => {}
            Harm::LosesAFifth if nth.is_multiple_of(5) => {}
            Harm::Holds(wait) => pass(now + wait, message(&said)),
            Harm::Repeats => {
                pass(now, message(&said));
                pass(now, message(&said));
            }
            Harm::Swaps => match held.take() {
                Some(earlier) => {
                    pass(now, message(&said));
                    pass(now, earlier);
                }
                None => {
                    held = Some(message(&said));
                    harmed = false;
                }
            },
            Harm::AltersAFifth if nth.is_multiple_of(5) => {
                *said.last_mut().unwrap() ^= 1;
                pass(now, message(&said));
            }
            Harm::SaysAFifthFrom(other) if nth.is_multiple_of(5) => {
                said[1..33].copy_from_slice(other.as_bytes());
                pass(now, message(&said));
            }
            Harm::None | Harm::LosesAFifth | Harm::AltersAFifth | Harm::SaysAFifthFrom(_) => {
                pass(now, message(&said));
                harmed = false;
            }
        }
        if harmed {
            state.harmed.fetch_add(1, Ordering::SeqCst);
        }
    }
}
