use super::*;

/// A room identifier already belongs to a different home or network.
pub const ROOM_HELD: &str = "room_held";
/// Cached rooms can only be written at their home.
pub const HOMED_ELSEWHERE: &str = "the room is homed on another computer";

/// A contiguous batch of messages and the home's current status snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedPush {
    /// The room identifier.
    pub room: String,
    /// The room title.
    pub title: String,
    /// When the home created the room, in seconds since the epoch.
    pub created: f64,
    /// The sequence immediately preceding this batch.
    pub after: u64,
    /// Whether this batch begins the retained history.
    pub from_start: bool,
    /// Messages with the home's sequence numbers.
    pub messages: Vec<Message>,
    /// The quotes some of these messages bring in, by number.
    pub quotes: HashMap<u64, String>,
    /// The complete live status snapshot.
    pub status: Vec<StatusLine>,
}

/// An outgoing batch, in the same store representation as an incoming push.
pub type Batch = CachedPush;

impl RoomStore {
    /// Whether a room is a cache belonging to another computer.
    pub fn is_cached(&self, room: &str) -> Result<bool, String> {
        cached(&self.conn, room)
    }

    /// Checks room visibility and whether writes belong on this computer.
    pub fn require_writable(&self, room: &str, networks: bool) -> Result<(), String> {
        require_room(&self.conn, room, networks)
    }

    /// Removes cached history older than thirty days, returning the number of rooms removed. It looks
    /// for it before it takes the write lock, and lets the lock go every few rooms, so a large cache
    /// does not keep other writers out.
    pub fn prune_cache(&mut self, now: f64) -> Result<usize, String> {
        let now = finite(now)?;
        let mut removed = 0;
        for rooms in aged(&self.conn, now)?.chunks(PRUNED_AT_ONCE) {
            let tx = self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|_| UNWRITABLE)?;
            for room in rooms {
                removed += prune(&tx, room, now)?;
            }
            tx.commit().map_err(|_| UNWRITABLE)?;
        }
        Ok(removed)
    }

    /// Applies a home's contiguous batch, or answers the position already held.
    pub fn cache_push(
        &mut self,
        network: &str,
        home_name: &str,
        home_key: &str,
        push: &CachedPush,
        now: f64,
    ) -> Result<u64, String> {
        self.apply_push(network, home_name, home_key, push, None, now)
            .map(|held| held.through)
    }

    /// Applies one push whole or not at all. With `people`, the room's participants come with it, each
    /// message's `author_host` is its author's key, as a status line's `set_by_key` is its setter's,
    /// and a push may carry people and no message. Without, no line's key is kept.
    pub(super) fn apply_push(
        &mut self,
        network: &str,
        home_name: &str,
        home_key: &str,
        push: &CachedPush,
        people: Option<super::participants::Incoming<'_>>,
        now: f64,
    ) -> Result<Positions, String> {
        let now = finite(now)?;
        // A plain read first, so a member of another network whose push is refused never waits for
        // the write lock, nor holds it.
        if people.is_some()
            && let Standing::Elsewhere(held) =
                standing(&self.conn, network, home_key, push, people.as_ref())?
        {
            return Ok(held);
        }
        if people.is_some() {
            space::require_space(&self.conn, network)?;
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        let (held, participants_held, known) =
            match standing(&tx, network, home_key, push, people.as_ref())? {
                Standing::Elsewhere(held) => return Ok(held),
                Standing::Next {
                    new,
                    through,
                    participants,
                    known,
                } => {
                    if new {
                        tx.prepare_cached("DELETE FROM outbox WHERE room = ?1")
                            .and_then(|mut stmt| stmt.execute([&push.room]))
                            .map_err(|_| UNWRITABLE)?;
                    }
                    (through, participants, known)
                }
            };
        // Again under the lock, so pushes racing on other connections never pass a cap together.
        if people.is_some() {
            space::require_space(&tx, network)?;
        }
        let (home, title, created) = clean_room(&push.room, home_name, &push.title, push.created)?;
        not_ahead(created, now)?;
        let people_only = people
            .as_ref()
            .is_some_and(|people| !people.keys.is_empty());
        if push.messages.is_empty() && !people_only || push.messages.len() > 32 {
            return Err(MESSAGE_INVALID.into());
        }
        let mut expected = push.after;
        let mut messages = Vec::with_capacity(push.messages.len());
        for message in &push.messages {
            expected = expected
                .checked_add(1)
                .filter(|seq| *seq <= i64::MAX as u64)
                .ok_or(MESSAGE_INVALID)?;
            if message.seq != expected {
                return Err(MESSAGE_INVALID.into());
            }
            let shown = match &people {
                Some(_) if message.author_host == home_key => home_name.to_owned(),
                Some(people) => (people.name_of)(&message.author_host)
                    .unwrap_or_else(|| message.author_host.clone()),
                None => message.author_host.clone(),
            };
            let said = text(push, message);
            let (author_host, author, body, sent_at) =
                clean_message(&shown, &message.author, said.body(), message.sent_at)?;
            not_ahead(sent_at, now)?;
            let delivered_at = message.delivered_at.map(finite).transpose()?;
            if let Some(delivered_at) = delivered_at {
                not_ahead(delivered_at, now)?;
            }
            messages.push(Message {
                seq: message.seq,
                kind: message.kind,
                author_host,
                author,
                body,
                sent_at,
                delivered_at,
            });
        }
        let mut status = Vec::with_capacity(push.status.len().min(STATUS_MAX_KEYS));
        let mut keys = std::collections::BTreeSet::new();
        let mut bytes = 0;
        if push.status.len() > STATUS_MAX_KEYS {
            return Err("the room has too much status".into());
        }
        for line in &push.status {
            not_ahead(line.set_at, now)?;
            let set_by_key = people.as_ref().and(line.set_by_key.clone());
            let (_, line) = prepare_status_set(
                &line.key,
                &line.line,
                home_name,
                &line.set_by,
                line.expires_at,
                line.set_at,
            )?;
            bytes += line.line.len();
            if bytes > STATUS_MAX_BYTES || !keys.insert(line.key.clone()) {
                return Err("the room has too much status".into());
            }
            status.push(StatusLine { set_by_key, ..line });
        }
        let (shared_with, theirs) = share(people.as_ref());
        tx.prepare_cached("INSERT INTO rooms (id, home, title, created, network, shared_with, theirs) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT (id) DO UPDATE SET title = excluded.title, created = excluded.created")
            .and_then(|mut stmt| stmt.execute(params![push.room, home, title, created, network, shared_with, theirs])).map_err(|_| UNWRITABLE)?;
        for (position, key) in known.iter().enumerate().skip(participants_held) {
            insert_participant(&tx, &push.room, key, position as i64)?;
        }
        let through = messages.last().map_or(held, |message| message.seq);
        let old = |message: &Message| message.sent_at < now - CACHE_AGE;
        for (message, pushed) in messages.iter().zip(&push.messages) {
            // What the next prune would drop is not stored: a push reads no more than it brings.
            if old(message) {
                continue;
            }
            if people
                .as_ref()
                .is_some_and(|people| people.leaves_out(&pushed.author_host))
            {
                continue;
            }
            let author_key = people.as_ref().map(|_| pushed.author_host.as_str());
            let quote = text(push, pushed).quote();
            // One past the rate is left out and the room goes on, so its home can't stop it.
            if let Some(author) = author_key
                && let Some(people) = &people
                && !rates::within_rate(
                    &tx,
                    &push.room,
                    home_key,
                    author,
                    message,
                    quote,
                    people.rate,
                )?
            {
                continue;
            }
            tx.prepare_cached("INSERT INTO messages (room, seq, kind, author_host, author_kind, author, body, sent_at, delivered_at, author_key) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)")
                .and_then(|mut stmt| stmt.execute(params![push.room, message.seq as i64, message.kind.word(), message.author_host, message.author.kind, message.author.name, message.body, message.sent_at, message.delivered_at, author_key])).map_err(|_| UNWRITABLE)?;
            quotes::keep(&tx, &push.room, message.seq, quote)?;
        }
        tx.prepare_cached("DELETE FROM room_status WHERE room = ?1")
            .and_then(|mut stmt| stmt.execute([&push.room]))
            .map_err(|_| UNWRITABLE)?;
        for status in &status {
            tx.prepare_cached("INSERT INTO room_status (room, key, line, set_by_kind, set_by, set_at, expires_at, set_by_key) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)")
                .and_then(|mut stmt| stmt.execute(params![push.room, status.key, status.line, status.set_by.kind, status.set_by.name, status.set_at, status.expires_at, status.set_by_key])).map_err(|_| UNWRITABLE)?;
        }
        tx.prepare_cached("INSERT INTO room_cache (room, home_key, through, cached_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT (room) DO UPDATE SET through = excluded.through, cached_at = excluded.cached_at")
            .and_then(|mut stmt| stmt.execute(params![push.room, home_key, through as i64, now])).map_err(|_| UNWRITABLE)?;
        super::outbox::remove_cached(&tx)?;
        if !messages.is_empty() && messages.iter().all(old) {
            tx.prepare_cached("DELETE FROM rooms WHERE id = ?1 AND NOT EXISTS(SELECT 1 FROM messages WHERE room = ?1)")
                .and_then(|mut stmt| stmt.execute([&push.room])).map_err(|_| UNWRITABLE)?;
        }
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(Positions {
            through,
            participants: known.len() as u64,
        })
    }
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;

/// What a pushed message says. Beside a quote its own words are not read.
fn text<'a>(push: &'a CachedPush, message: &'a Message) -> Text<'a> {
    match push.quotes.get(&message.seq) {
        Some(quote) if message.kind == MessageKind::Post => Text::Quote(quote),
        _ => Text::Said(&message.body),
    }
}

/// Where a push stands against what is held of its room.
enum Standing {
    /// It does not follow what is held, which is this; nothing is stored.
    Elsewhere(Positions),
    /// It comes next.
    Next {
        new: bool,
        through: u64,
        participants: usize,
        /// The room's participants, with the ones this push brings.
        known: Vec<String>,
    },
}

/// Finds where a push stands. The sender of a push with people may be a stranger to every other room
/// here, so a room it may not fill is refused only where the same push for a new room would be stored.
fn standing(
    conn: &Connection,
    network: &str,
    home_key: &str,
    push: &CachedPush,
    people: Option<&super::participants::Incoming<'_>>,
) -> Result<Standing, String> {
    let (shared_with, theirs) = share(people);
    let room: Option<(bool, Option<String>, Option<i64>)> = conn.prepare_cached("SELECT rooms.network = ?2 AND rooms.shared_with IS ?3 AND rooms.theirs = ?4, room_cache.home_key, room_cache.through FROM rooms LEFT JOIN room_cache ON room_cache.room = rooms.id WHERE rooms.id = ?1")
        .and_then(|mut stmt| stmt.query_map(params![push.room, network, shared_with, theirs], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.next().transpose()).map_err(|_| UNREADABLE)?;
    let new = room.is_none();
    let (foreign, through) = match room {
        Some((true, Some(stored_key), Some(through))) if stored_key == home_key => {
            (false, u64::try_from(through).map_err(|_| UNREADABLE)?)
        }
        Some(_) => (true, 0),
        None => (false, 0),
    };
    if foreign && people.is_none() {
        return Err(ROOM_HELD.into());
    }
    let mut known = if people.is_some() && !foreign {
        places(conn, &push.room)?
    } else {
        Vec::new()
    };
    let held = known.len();
    if push.after != through && !(through == 0 && push.from_start)
        || people.is_some_and(|people| people.after != held as u64)
    {
        return Ok(Standing::Elsewhere(Positions {
            through,
            participants: held as u64,
        }));
    }
    if let Some(people) = people {
        people.join(&mut known, home_key, push)?;
    }
    if foreign {
        return Err(ROOM_HELD.into());
    }
    Ok(Standing::Next {
        new,
        through,
        participants: held,
        known,
    })
}

/// The other network of the pushed room, when it is a shared one, and whether the room belongs to it.
fn share<'a>(people: Option<&super::participants::Incoming<'a>>) -> (Option<&'a str>, bool) {
    people
        .and_then(|people| people.shared)
        .map_or((None, false), |shared| {
            (Some(shared.network.as_str()), shared.theirs)
        })
}

fn cached(conn: &Connection, room: &str) -> Result<bool, String> {
    conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM room_cache WHERE room = ?1)")
        .and_then(|mut stmt| stmt.query_row([room], |row| row.get(0)))
        .map_err(|_| UNREADABLE.into())
}

/// Refuses another computer's time further ahead of this clock than two computers' clocks may differ.
pub(super) fn not_ahead(at: f64, now: f64) -> Result<(), String> {
    if at > now + FUTURE_SKEW {
        Err("not a time".into())
    } else {
        Ok(())
    }
}

pub(super) fn require_home(conn: &Connection, room: &str) -> Result<(), String> {
    if cached(conn, room)? {
        Err(HOMED_ELSEWHERE.into())
    } else {
        Ok(())
    }
}

pub(super) const CACHE_AGE: f64 = 30.0 * 86400.0;
/// The rooms one transaction of a prune goes over.
const PRUNED_AT_ONCE: usize = 64;
/// How far ahead of this clock a home's time may be: a member's 120 s post window plus the link's 120 s push window,
/// with a minute to spare. A later time would keep a cached message past the thirty-day prune.
pub(super) const FUTURE_SKEW: f64 = 300.0;

/// The cached rooms that hold something older than thirty days, or nothing and are that old.
fn aged(conn: &Connection, now: f64) -> Result<Vec<String>, String> {
    conn.prepare_cached("SELECT room FROM room_cache WHERE COALESCE((SELECT MIN(sent_at) FROM messages WHERE messages.room = room_cache.room), cached_at) < ?1")
        .and_then(|mut stmt| stmt.query_map([now - CACHE_AGE], |row| row.get(0))?.collect())
        .map_err(|_| UNREADABLE.into())
}

/// Removes one cached room's messages older than thirty days, and the room when it holds none newer.
/// Returns the number of rooms removed. A room no longer cached is left as it is.
fn prune(conn: &Connection, room: &str, now: f64) -> Result<usize, String> {
    let removed = conn.prepare_cached("DELETE FROM rooms WHERE id = (SELECT room FROM room_cache WHERE room = ?1 AND COALESCE((SELECT MAX(sent_at) FROM messages WHERE room = ?1), cached_at) < ?2)")
        .and_then(|mut stmt| stmt.execute(params![room, now - CACHE_AGE])).map_err(|_| UNWRITABLE)?;
    conn.prepare_cached("DELETE FROM messages WHERE room = (SELECT room FROM room_cache WHERE room = ?1) AND sent_at < ?2")
        .and_then(|mut stmt| stmt.execute(params![room, now - CACHE_AGE]))
        .map_err(|_| UNWRITABLE)?;
    Ok(removed)
}
