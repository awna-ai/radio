//! How much one participant may write into the rooms of a network that is not the person's own.
//!
//! A write counts at the later of the time its author gave and the time its home numbered it. The
//! home counts the minute and the day before each new write and the clock's own, so none of them ever
//! holds more than the rate. A receiver counts by the clock's own minutes and days: the same totals
//! whatever order the rooms come in, and never less than an honest home let through.
use super::*;

/// The refusal for a write past the rate; the same write may pass later.
pub const RATE_REACHED: &str = "too many writes into that network; try again later";

const MINUTE: f64 = 60.0;
const DAY: f64 = 86_400.0;

/// The most posts one participant may make in a minute and in a day, and the most status edits. The
/// caller says it: a network's founder sets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rate {
    pub minute: u32,
    pub day: u32,
}

impl Rate {
    /// The lower of the two, for each span.
    pub fn lower(self, other: Self) -> Self {
        Self {
            minute: self.minute.min(other.minute),
            day: self.day.min(other.day),
        }
    }

    /// Each span a write is counted in, and the most of them it may hold.
    fn spans(self) -> [(f64, i64); 2] {
        [(MINUTE, self.minute.into()), (DAY, self.day.into())]
    }
}

/// The most text, in bytes, one participant's posts may hold in a day, their quotes among it, and its
/// status messages.
const TEXT: i64 = 1024 * 1024;

/// What a rate counts: posts and status edits each have their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counted {
    /// A room post, a deliberation turn among them.
    Post,
    /// A status line set or cleared.
    Status,
}

macro_rules! sent {
    ($rooms:literal) => {
        concat!(
            "SELECT COUNT(*), COALESCE(SUM(octet_length(m.body) + COALESCE((SELECT octet_length(q.quote)
                    FROM room_quotes q WHERE q.room = m.room AND q.seq = m.seq), 0)), 0)
                FROM messages m WHERE m.author_key IS ?1
                AND MAX(m.sent_at, COALESCE(m.delivered_at, m.sent_at)) >= ?2
                AND MAX(m.sent_at, COALESCE(m.delivered_at, m.sent_at)) < ?3
                AND (m.kind = 'post') = ?4 AND ",
            $rooms
        )
    };
}
/// One author's messages in the rooms of a network homed here, those shared with it among them; no key
/// is this home's own. Of the personal network's rooms, which have no rate, `?6` leaves out all but the
/// shared ones.
const SENT_HERE: &str = sent!(
    "EXISTS(SELECT 1 FROM rooms r WHERE r.id = m.room AND (r.network = ?5 OR r.shared_with = ?5)
            AND (r.shared_with IS NOT NULL OR NOT ?6))
        AND NOT EXISTS(SELECT 1 FROM room_cache c WHERE c.room = m.room)"
);
/// One author's messages in the rooms one home sends, the room being filled among them.
const SENT_BY_HOME: &str = sent!(
    "(m.room = ?5 OR EXISTS(SELECT 1 FROM room_cache c WHERE c.room = m.room AND c.home_key = ?6))"
);
/// One participant's status edits, those that changed nothing included. A key belongs to one network, but
/// one of the person's own computers writes with its one into their other rooms too, which have no
/// participants and no rate.
const EDITS: &str = "SELECT COUNT(*), 0 FROM remote_edits e
    WHERE sender = ?1 AND received_at >= ?2 AND received_at < ?3
        AND EXISTS(SELECT 1 FROM room_participants p WHERE p.room = e.room)";

/// When the clock's own minute or day that holds `at` began.
fn start_of(at: f64, span: f64) -> f64 {
    (at / span).floor() * span
}

/// Refuses one more write of `text` bytes at `at` when `sent`, the writes and their bytes from one
/// time to another, finds the rate reached in the minute or the day before it. Writes a little ahead
/// count too, as clocks differ, and so does the rest of the clock's minute or day, as a receiver
/// counts it; one further ahead is an old clock's mistake.
fn require(
    rate: Rate,
    at: f64,
    text: usize,
    sent: impl Fn(f64, f64) -> rusqlite::Result<(i64, i64)>,
) -> Result<(), String> {
    for (span, most) in rate.spans() {
        let to = (at + cache::FUTURE_SKEW).max(start_of(at, span) + span);
        let (count, bytes) = sent((at - span).next_up(), to).map_err(|_| UNREADABLE)?;
        if count >= most || bytes + text as i64 > TEXT {
            return Err(RATE_REACHED.into());
        }
    }
    Ok(())
}

/// Refuses one more of an author's messages here past the rate. `author` is the participant's key,
/// none for this computer. A key is only kept with a message in a room that has participants.
#[allow(clippy::too_many_arguments)]
pub(super) fn require_rate(
    conn: &Connection,
    network: &str,
    shared_only: bool,
    author: Option<&str>,
    counted: Counted,
    text: usize,
    rate: Rate,
    at: f64,
) -> Result<(), String> {
    require(rate, at, text, |from, to| {
        conn.prepare_cached(SENT_HERE)?.query_row(
            params![
                author,
                from,
                to,
                counted == Counted::Post,
                network,
                shared_only
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    })
}

/// Refuses a status edit past its sender's rate at this home.
pub(super) fn require_edit_rate(
    conn: &Connection,
    sender: &str,
    rate: Rate,
    at: f64,
) -> Result<(), String> {
    require(rate, at, 0, |from, to| {
        conn.prepare_cached(EDITS)?
            .query_row(params![sender, from, to], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
    })
}

/// Whether a pushed message, with the quote it brings in, is within what its author may write at the
/// home that sends it. Nobody signs a post yet, so a home can put words under a key; counted by home,
/// those use up nothing the key's owner may write at another.
pub(super) fn within_rate(
    conn: &Connection,
    room: &str,
    home_key: &str,
    author: &str,
    message: &Message,
    quote: Option<&str>,
    rate: Rate,
) -> Result<bool, String> {
    let text = message.body.len() + quote.map_or(0, str::len);
    let at = message
        .delivered_at
        .map_or(message.sent_at, |numbered| numbered.max(message.sent_at));
    for (span, most) in rate.spans() {
        let start = start_of(at, span);
        let (count, bytes): (i64, i64) = conn
            .prepare_cached(SENT_BY_HOME)
            .and_then(|mut stmt| {
                stmt.query_row(
                    params![
                        author,
                        start,
                        start + span,
                        message.kind == MessageKind::Post,
                        room,
                        home_key
                    ],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
            })
            .map_err(|_| UNREADABLE)?;
        if count >= most || bytes + text as i64 > TEXT {
            return Ok(false);
        }
    }
    Ok(true)
}

impl RoomStore {
    /// Refuses one more write of `text` bytes by this computer into the rooms homed here on `network`
    /// once it would pass `rate`, as every participant's would be. With `shared_only`, for the personal
    /// network, only what it wrote into the rooms shared with a linked one counts.
    pub fn require_own_rate(
        &self,
        network: &str,
        shared_only: bool,
        counted: Counted,
        text: usize,
        rate: Rate,
        now: f64,
    ) -> Result<(), String> {
        require_rate(
            &self.conn,
            network,
            shared_only,
            None,
            counted,
            text,
            rate,
            finite(now)?,
        )
    }
}

#[cfg(test)]
#[path = "rates_tests.rs"]
pub(in crate::store) mod tests;
