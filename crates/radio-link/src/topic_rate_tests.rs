use super::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Default)]
struct Wire {
    received: Cell<u64>,
    allowed: RefCell<Vec<u32>>,
    streams: Cell<u32>,
    /// A stream is reset just before the other computer is let have the next one.
    resets: Cell<bool>,
    reset: Cell<bool>,
    closed: Cell<bool>,
}

impl Line for Rc<Wire> {
    fn received(&self) -> Option<u64> {
        (!self.closed.get()).then(|| self.received.get())
    }
    fn was_reset(&self) -> bool {
        self.reset.get()
    }
    fn allow(&self, bytes: u32) {
        self.allowed.borrow_mut().push(bytes);
    }
    fn allow_stream(&self) {
        self.reset.set(self.resets.get());
        self.streams.set(self.streams.get() + 1);
    }
    fn close(&self) {
        self.closed.set(true);
    }
}

impl Wire {
    /// As much more came in on it.
    fn brings(&self, bytes: u64) {
        self.received.set(self.received.get() + bytes);
    }
    fn allowed(&self) -> u64 {
        self.allowed.borrow().iter().copied().map(u64::from).sum()
    }
}

struct Told {
    rates: TopicRates<Rc<Wire>>,
    now: Instant,
}

impl Told {
    fn new() -> Self {
        Self {
            rates: TopicRates::default(),
            now: Instant::now(),
        }
    }
    fn open(&mut self, key: EndpointId) -> Option<Rc<Wire>> {
        let wire = Rc::new(Wire::default());
        self.rates
            .opened(key, wire.clone(), self.now)
            .then_some(wire)
    }
    fn turn(&mut self) -> bool {
        self.now += EVERY;
        self.rates.turn(self.now)
    }
}

fn key() -> EndpointId {
    crate::SecretKey::generate().public()
}

#[test]
fn a_connection_that_brings_much_is_given_the_rate_and_no_more() {
    let mut told = Told::new();
    let wire = told.open(key()).unwrap();
    assert_eq!(*wire.allowed.borrow(), [0], "nothing comes back by itself");
    // What it had left goes first.
    wire.brings(BURST);
    assert!(told.turn());
    assert_eq!(wire.allowed(), BURST - u64::from(WINDOW) + RATE);
    for _ in 0..10 {
        let before = wire.allowed();
        wire.brings(BURST);
        told.turn();
        assert_eq!(wire.allowed() - before, RATE);
    }
}

#[test]
fn what_came_in_is_given_back_once_and_only_in_steps() {
    let mut told = Told::new();
    let wire = told.open(key()).unwrap();
    wire.brings(LEAST - 1);
    told.turn();
    told.turn();
    assert_eq!(wire.allowed(), 0);
    wire.brings(1);
    told.turn();
    told.turn();
    assert_eq!(wire.allowed(), LEAST);
}

#[test]
fn new_connections_do_not_bring_more() {
    let mut told = Told::new();
    let key = key();
    let most = usize::try_from(BURST / u64::from(WINDOW)).unwrap();
    for _ in 0..most {
        // Given up at once: what it was allowed counts all the same.
        told.open(key).unwrap().close();
    }
    assert!(told.open(key).is_none());
    assert!(
        told.open(self::key()).is_some(),
        "another computer has its own"
    );
    told.turn();
    assert!(told.open(key).is_none());
    told.turn();
    assert!(told.open(key).is_some());
    assert!(told.open(key).is_none());
}

#[test]
fn the_connections_of_one_computer_share_its_rate() {
    let mut told = Told::new();
    let key = key();
    let wires = [(); 2].map(|()| told.open(key).unwrap());
    for wire in &wires {
        wire.brings(u64::from(u32::MAX));
    }
    told.turn();
    let before: u64 = wires.iter().map(|wire| wire.allowed()).sum();
    told.turn();
    let after: u64 = wires.iter().map(|wire| wire.allowed()).sum();
    assert_eq!(after - before, RATE);
}

#[test]
fn what_is_saved_up_ends_with_the_connection() {
    let mut told = Told::new();
    let key = key();
    let [much, little] = [(); 2].map(|()| told.open(key).unwrap());
    little.brings(LEAST);
    let turns = MOST_GIVEN / RATE + 1;
    for _ in 0..turns {
        if !much.closed.get() {
            much.brings(RATE);
            told.turn();
        }
        assert!(much.allowed() + little.allowed() <= MOST_GIVEN + RATE);
    }
    assert!(much.closed.get());
    assert!(much.allowed() > MOST_GIVEN - RATE);
    assert!(!little.closed.get());
    told.turn();
    assert!(!little.closed.get(), "the closed one no longer counts");
}

#[test]
fn a_computer_is_forgotten_once_it_has_all_of_it_again() {
    let mut told = Told::new();
    let key = key();
    let wire = told.open(key).unwrap();
    for _ in 0..60 {
        assert!(told.turn(), "it is still open");
    }
    // A new connection leaves it short, for as long as it takes to come back.
    told.open(key).unwrap().close();
    wire.close();
    assert!(told.turn(), "it has not all of it yet");
    assert!(!told.turn());
}

#[test]
fn a_connection_gets_a_stream_a_turn_and_is_closed_once_one_was_reset() {
    let mut told = Told::new();
    let key = key();
    let [wire, other] = [(); 2].map(|()| told.open(key).unwrap());
    assert_eq!(wire.streams.get(), 1);
    told.turn();
    assert_eq!(wire.streams.get(), 2);
    wire.resets.set(true);
    wire.brings(BURST);
    told.turn();
    assert!(wire.closed.get(), "seen in the turn that let it have more");
    assert_eq!(wire.allowed(), 0);
    assert!(!other.closed.get());
}
