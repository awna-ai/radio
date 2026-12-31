//! What one computer may send on the fleet's gossip topic.
//!
//! Gossip keeps each message it is sent for 30 seconds and passes it on, and has no limit of its own
//! on how many that is. So a topic connection is never given room by itself: QUIC stops a sender
//! that has used up what it was allowed, and here a connection is allowed [`WINDOW`] at first, and
//! after that what came in on it, at [`RATE`] for all the connections of one computer.
//!
//! What came in is counted as the bytes of its packets, since QUIC does not say how much of a
//! stream was read. A computer can fill packets with nothing, and so be allowed more than it has
//! used. It saves that up, but once its open connections were given [`MOST_GIVEN`] the one that was
//! given the most is closed.
//!
//! QUIC here (noq-proto 1.3) counts what came in on a stream as read twice when the stream is
//! refused and then reset, and would let that much more come by itself. So a connection on which a
//! stream was reset is closed. For that room to bring gossip anything it takes one stream more, and
//! a connection gets the next one only from a turn, which looks for a reset after that.

use std::collections::HashMap;

use iroh::{EndpointId, endpoint::WeakConnectionHandle};
use tokio::time::{Duration, Instant};

/// What a topic connection may bring in before any more is allowed.
pub(crate) const WINDOW: u32 = 128 * 1024;
/// What one computer is allowed in a second, once it has used what it had.
const RATE: u64 = 64 * 1024;
/// The most one computer has left to use. Each new connection takes [`WINDOW`] of it.
const BURST: u64 = 1024 * 1024;
/// The least that is given back at once, so a quiet topic is not given a little on every turn.
const LEAST: u64 = 32 * 1024;
/// Given back more than this in all, the open connections of one computer are one too many.
const MOST_GIVEN: u64 = 8 * 1024 * 1024;
/// How often [`TopicRates::turn`] is to be called.
pub(crate) const EVERY: Duration = Duration::from_secs(1);

/// A topic connection, as far as its rate goes.
pub(crate) trait Line {
    /// The bytes that came in on it so far, or nothing once it is closed.
    fn received(&self) -> Option<u64>;
    /// Whether a stream of the other computer was reset on it.
    fn was_reset(&self) -> bool;
    /// Lets the other computer send that much more, and nothing after it.
    fn allow(&self, bytes: u32);
    /// Lets the other computer have one stream, and no other after it.
    fn allow_stream(&self);
    fn close(&self);
}

impl Line for WeakConnectionHandle {
    fn received(&self) -> Option<u64> {
        let connection = self.upgrade()?;
        connection
            .close_reason()
            .is_none()
            .then(|| connection.stats().udp_rx.bytes)
    }

    fn was_reset(&self) -> bool {
        self.upgrade()
            .is_some_and(|connection| connection.stats().frame_rx.reset_stream > 0)
    }

    fn allow(&self, bytes: u32) {
        if let Some(connection) = self.upgrade() {
            // Growing the window lets that much more come. At a window of zero, reading what came
            // lets nothing more come.
            connection.set_receive_window(bytes.into());
            connection.set_receive_window(0u32.into());
        }
    }

    fn allow_stream(&self) {
        if let Some(connection) = self.upgrade() {
            // This allows one only if there is none. At zero, one that ends makes room for no other.
            connection.set_max_concurrent_uni_streams(1u32.into());
            connection.set_max_concurrent_uni_streams(0u32.into());
        }
    }

    fn close(&self) {
        if let Some(connection) = self.upgrade() {
            connection.close(crate::link::IDLE.into(), &[]);
        }
    }
}

struct Open<L> {
    line: L,
    given: u64,
}

struct Computer<L> {
    left: u64,
    at: Instant,
    open: Vec<Open<L>>,
}

impl<L> Computer<L> {
    fn refill(&mut self, now: Instant) {
        let since = now.saturating_duration_since(self.at).as_millis();
        let more = u64::try_from(since)
            .unwrap_or(u64::MAX)
            .saturating_mul(RATE)
            / 1000;
        if more > 0 {
            self.left = self.left.saturating_add(more).min(BURST);
            self.at = now;
        }
    }
}

pub(crate) struct TopicRates<L = WeakConnectionHandle> {
    computers: HashMap<EndpointId, Computer<L>>,
}

impl<L> Default for TopicRates<L> {
    fn default() -> Self {
        Self {
            computers: HashMap::new(),
        }
    }
}

impl<L: Line> TopicRates<L> {
    /// Whether no computer is being counted, so nobody takes turns.
    pub(crate) fn is_empty(&self) -> bool {
        self.computers.is_empty()
    }

    /// Whether a new connection of `key` may stay: not when the computer has used up what it had.
    pub(crate) fn opened(&mut self, key: EndpointId, line: L, now: Instant) -> bool {
        let computer = self.computers.entry(key).or_insert_with(|| Computer {
            left: BURST,
            at: now,
            open: Vec::new(),
        });
        computer.refill(now);
        let Some(left) = computer.left.checked_sub(WINDOW.into()) else {
            return false;
        };
        computer.left = left;
        line.allow(0);
        line.allow_stream();
        computer.open.push(Open { line, given: 0 });
        true
    }

    /// Gives back what came in since the last turn. Returns whether there is any need of another.
    pub(crate) fn turn(&mut self, now: Instant) -> bool {
        self.computers.retain(|_, computer| {
            computer.refill(now);
            let left = &mut computer.left;
            computer.open.retain_mut(|open| {
                // The stream first: a reset that made room for it is then seen below.
                open.line.allow_stream();
                if open.line.was_reset() {
                    open.line.close();
                }
                let Some(received) = open.line.received() else {
                    return false;
                };
                let back = received.saturating_sub(open.given).min(*left);
                if back >= LEAST {
                    open.line.allow(u32::try_from(back).unwrap_or(u32::MAX));
                    open.given += back;
                    *left -= back;
                }
                true
            });
            if computer.open.iter().map(|open| open.given).sum::<u64>() > MOST_GIVEN
                && let Some(most) =
                    (0..computer.open.len()).max_by_key(|&at| computer.open[at].given)
            {
                computer.open.swap_remove(most).line.close();
            }
            !computer.open.is_empty() || computer.left < BURST
        });
        !self.computers.is_empty()
    }
}

#[cfg(test)]
#[path = "topic_rate_tests.rs"]
mod tests;
