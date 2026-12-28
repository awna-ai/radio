//! Messages of another network's room, kept beside the one message that brings them in.
use super::*;

/// The body of the message a quote is kept beside: all that a reader which does not know quotes
/// ever gets of one.
pub const QUOTE_BODY: &str = "The person brought in a quote from another network.";

macro_rules! quote_size {
    ($row:literal) => {
        concat!("((octet_length(", $row, ".quote) + 5119) / 4096 * 4096)")
    };
}

/// The migration that lets a quote wait in the outbox, and counts each one in its room's size: what
/// it holds, in the pages of four kilobytes it may fill.
pub(super) const SHARED: &str = concat!(
    "
    ALTER TABLE outbox ADD COLUMN quote TEXT;
    UPDATE rooms SET size = size + (SELECT SUM(",
    quote_size!("room_quotes"),
    ") FROM room_quotes WHERE room = rooms.id)
        WHERE EXISTS(SELECT 1 FROM room_quotes WHERE room = rooms.id);
    CREATE TRIGGER quote_added AFTER INSERT ON room_quotes BEGIN
        UPDATE rooms SET size = size + ",
    quote_size!("NEW"),
    " WHERE id = NEW.room;
    END;
    CREATE TRIGGER quote_removed AFTER DELETE ON room_quotes BEGIN
        UPDATE rooms SET size = size - ",
    quote_size!("OLD"),
    " WHERE id = OLD.room;
    END;
"
);

/// What a post says: the person's or a member's own words, or a quote, which the message itself never
/// repeats.
#[derive(Clone, Copy)]
pub enum Text<'a> {
    Said(&'a str),
    /// The caller's own text, kept as given beside a message that says [`QUOTE_BODY`].
    Quote(&'a str),
}

impl<'a> Text<'a> {
    /// The message's body.
    pub fn body(self) -> &'a str {
        match self {
            Self::Said(body) => body,
            Self::Quote(_) => QUOTE_BODY,
        }
    }

    /// What is kept beside the message.
    pub fn quote(self) -> Option<&'a str> {
        match self {
            Self::Said(_) => None,
            Self::Quote(quote) => Some(quote),
        }
    }

    /// The bytes it counts as for a rate, the quote's among them.
    pub fn size(self) -> usize {
        self.body().len() + self.quote().map_or(0, str::len)
    }
}

impl<'a> From<&'a str> for Text<'a> {
    fn from(body: &'a str) -> Self {
        Self::Said(body)
    }
}

impl<'a> From<&'a String> for Text<'a> {
    fn from(body: &'a String) -> Self {
        Self::Said(body)
    }
}

/// Keeps a quote beside the message that brings it in.
pub(super) fn keep(
    conn: &Connection,
    room: &str,
    seq: u64,
    quote: Option<&str>,
) -> Result<(), String> {
    if let Some(quote) = quote {
        conn.prepare_cached("INSERT INTO room_quotes (room, seq, quote) VALUES (?1, ?2, ?3)")
            .and_then(|mut stmt| stmt.execute(params![room, seq as i64, quote]))
            .map_err(|_| UNWRITABLE)?;
    }
    Ok(())
}

impl RoomStore {
    /// The quotes kept beside `room`'s messages from `first` to `last`, by number.
    pub fn quotes(
        &self,
        room: &str,
        first: u64,
        last: u64,
    ) -> Result<HashMap<u64, String>, String> {
        self.conn
            .prepare_cached(
                "SELECT seq, quote FROM room_quotes WHERE room = ?1 AND seq BETWEEN ?2 AND ?3",
            )
            .and_then(|mut stmt| {
                stmt.query_map(params![room, number(first), number(last)], |row| {
                    Ok((row.get::<_, i64>(0)? as u64, row.get(1)?))
                })?
                .collect()
            })
            .map_err(|_| UNREADABLE.into())
    }

    /// The quotes kept beside these messages of `room`, a run of them, by number.
    pub(super) fn quotes_of(
        &self,
        room: &str,
        messages: &[Message],
    ) -> Result<HashMap<u64, String>, String> {
        match (messages.first(), messages.last()) {
            (Some(first), Some(last)) => self.quotes(room, first.seq, last.seq),
            _ => Ok(HashMap::new()),
        }
    }

    /// The messages of `room` with these numbers, in their order there, and the key of whose computer
    /// wrote each. One that is not there, or that `left_out` leaves out of a read, is not answered.
    pub fn messages_numbered(
        &self,
        room: &str,
        seqs: &[u64],
        left_out: &[(String, u64)],
    ) -> Result<(Vec<Message>, HashMap<u64, String>), String> {
        let left_out: HashMap<_, _> = left_out.iter().cloned().collect();
        let home = self.home_key(room)?;
        let rows: Vec<(Message, Option<String>)> = self
            .conn
            .prepare_cached(
                "SELECT seq, kind, author_host, author_kind, author, body, sent_at, delivered_at,
                COALESCE(author_key, ?3) FROM messages
                WHERE room = ?1 AND seq IN (SELECT value FROM json_each(?2)) ORDER BY seq",
            )
            .and_then(|mut stmt| {
                stmt.query_map(
                    params![room, remote_status::json_numbers(seqs), home],
                    |row| Ok((message_row(row)?, row.get(8)?)),
                )?
                .collect()
            })
            .map_err(|_| UNREADABLE)?;
        let mut messages = Vec::new();
        let mut authors = HashMap::new();
        for (message, key) in rows {
            if let Some(key) = key {
                if left_out.get(&key).is_some_and(|after| message.seq > *after) {
                    continue;
                }
                authors.insert(message.seq, key);
            }
            messages.push(message);
        }
        Ok((messages, authors))
    }

    /// Who wrote each of the messages of `room` with these numbers, in their order there.
    pub fn authors_numbered(&self, room: &str, seqs: &[u64]) -> Result<Vec<(u64, Author)>, String> {
        self.conn
            .prepare_cached(
                "SELECT seq, author_kind, author FROM messages
                WHERE room = ?1 AND seq IN (SELECT value FROM json_each(?2)) ORDER BY seq",
            )
            .and_then(|mut stmt| {
                stmt.query_map(params![room, remote_status::json_numbers(seqs)], |row| {
                    let author = Author::member(row.get::<_, String>(1)?, row.get::<_, String>(2)?);
                    Ok((row.get::<_, i64>(0)? as u64, author))
                })?
                .collect()
            })
            .map_err(|_| UNREADABLE.into())
    }

    /// The numbers of `room`'s posts, or none when it holds more than `posts` of them or more than
    /// `messages` messages of any kind. It reads no more of the room than that.
    pub fn post_numbers(
        &self,
        room: &str,
        posts: usize,
        messages: usize,
    ) -> Result<Option<Vec<u64>>, String> {
        let kinds: Vec<(i64, bool)> = self
            .conn
            .prepare_cached(
                "SELECT seq, kind = 'post' FROM messages WHERE room = ?1 ORDER BY seq LIMIT ?2",
            )
            .and_then(|mut stmt| {
                stmt.query_map(params![room, messages as i64 + 1], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect()
            })
            .map_err(|_| UNREADABLE)?;
        let read = kinds.len();
        let numbers: Vec<_> = kinds
            .into_iter()
            .filter(|(_, post)| *post)
            .map(|(seq, _)| seq as u64)
            .collect();
        Ok((read <= messages && numbers.len() <= posts).then_some(numbers))
    }

    /// How many status changes `room` holds from `first` to `last`.
    pub fn status_changes_between(&self, room: &str, first: u64, last: u64) -> Result<u64, String> {
        self.conn
            .prepare_cached(
                "SELECT COUNT(*) FROM messages
                WHERE room = ?1 AND seq BETWEEN ?2 AND ?3 AND kind != 'post'",
            )
            .and_then(|mut stmt| {
                stmt.query_row(params![room, number(first), number(last)], |row| {
                    row.get::<_, i64>(0)
                })
            })
            .map(|changes| changes as u64)
            .map_err(|_| UNREADABLE.into())
    }
}

fn number(seq: u64) -> i64 {
    i64::try_from(seq).unwrap_or(i64::MAX)
}

#[cfg(test)]
#[path = "quotes_tests.rs"]
mod tests;
