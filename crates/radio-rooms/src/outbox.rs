use super::*;

/// A room whose home cannot currently receive another queued post.
pub const ROOM_UNREACHABLE: &str = "the room is unreachable";

/// The kind of write waiting for its room's home.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueuedKind {
    /// A room post.
    Post,
    /// A status line set.
    StatusSet,
    /// A status line clear.
    StatusClear,
}

impl QueuedKind {
    /// Returns the kind's wire word.
    pub fn word(self) -> &'static str {
        match self {
            Self::Post => "post",
            Self::StatusSet => "status_set",
            Self::StatusClear => "status_clear",
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        [Self::Post, Self::StatusSet, Self::StatusClear]
            .into_iter()
            .find(|kind| kind.word() == word)
    }
}

/// What a queued row carries besides a post's fields.
struct Edit<'a> {
    kind: QueuedKind,
    key: Option<&'a str>,
    expires_at: Option<f64>,
    quote: Option<&'a str>,
}

/// A queued post and its delivery state.
#[derive(Debug, Clone, PartialEq)]
pub struct Queued {
    /// The stable retry identifier.
    pub post_id: String,
    /// The queued write kind.
    pub kind: QueuedKind,
    /// The status key, for a status edit.
    pub status_key: Option<String>,
    /// The status line expiry, for a status set.
    pub expires_at: Option<f64>,
    /// The room identifier.
    pub room: String,
    /// The room home's display name.
    pub home: String,
    /// The key bound to the room's cache.
    pub home_key: String,
    /// The posting member.
    pub author: Author,
    /// The computer that queued the post.
    pub author_host: String,
    /// The cleaned message body.
    pub body: String,
    /// The quote a post brings in, whose body is then [`QUOTE_BODY`].
    pub quote: Option<String>,
    /// When the post was queued, in seconds since the epoch.
    pub queued_at: f64,
    /// The home's sequence number, when delivered.
    pub seq: Option<u64>,
    /// When the home numbered the post.
    pub delivered_at: Option<f64>,
    /// When delivery became unreachable.
    pub failed_at: Option<f64>,
    /// The other network of a room shared with a linked one.
    pub shared_with: Option<String>,
}

/// A room's messages, its outbox when it is another computer's, and the key of the computer that wrote
/// each message, by its number.
pub type RoomRead = (Vec<Message>, Option<Vec<Queued>>, HashMap<u64, String>);

impl RoomStore {
    /// Queues a status set for the home's bound key, cleaned as a local set is.
    #[allow(clippy::too_many_arguments)]
    pub fn queue_status_set(
        &mut self,
        room: &str,
        author_host: &str,
        by: &Author,
        key: &str,
        line: &str,
        expires_at: Option<f64>,
        post_id: &str,
        now: f64,
    ) -> Result<(), String> {
        self.queue_status_set_releasing(
            room,
            author_host,
            by,
            key,
            line,
            expires_at,
            post_id,
            now,
            None,
        )
    }

    /// [`Self::queue_status_set`], also removing the held write `release` names, if any.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn queue_status_set_releasing(
        &mut self,
        room: &str,
        author_host: &str,
        by: &Author,
        key: &str,
        line: &str,
        expires_at: Option<f64>,
        post_id: &str,
        now: f64,
        release: Option<&str>,
    ) -> Result<(), String> {
        let (author_host, status) =
            prepare_status_set(key, line, author_host, by, expires_at, now)?;
        self.enqueue(
            room,
            &author_host,
            &status.set_by,
            &status.line,
            Edit {
                kind: QueuedKind::StatusSet,
                key: Some(key),
                expires_at: status.expires_at,
                quote: None,
            },
            post_id,
            status.set_at,
            release,
        )
    }

    /// Queues a status clear for the home's bound key; its body is the key.
    pub fn queue_status_clear(
        &mut self,
        room: &str,
        author_host: &str,
        by: &Author,
        key: &str,
        post_id: &str,
        now: f64,
    ) -> Result<(), String> {
        let (author_host, by, now) = prepare_status_clear(key, author_host, by, now)?;
        self.enqueue(
            room,
            &author_host,
            &by,
            key,
            Edit {
                kind: QueuedKind::StatusClear,
                key: Some(key),
                expires_at: None,
                quote: None,
            },
            post_id,
            now,
            None,
        )
    }

    /// Removes an edit the home applied without an event, whatever its waiting state.
    pub fn applied(&mut self, post_id: &str) -> Result<(), String> {
        self.conn
            .prepare_cached("DELETE FROM outbox WHERE post_id = ?1 AND seq IS NULL")
            .and_then(|mut stmt| stmt.execute([post_id]))
            .map(|_| ())
            .map_err(|_| UNWRITABLE.into())
    }

    /// Reads a room from one consistent snapshot.
    pub fn read_with_outbox(
        &self,
        room: &str,
        since: Option<u64>,
        limit: usize,
        left_out: &[(String, u64)],
    ) -> Result<RoomRead, String> {
        let left_out: HashMap<_, _> = left_out.iter().cloned().collect();
        let tx = self.conn.unchecked_transaction().map_err(|_| UNREADABLE)?;
        let messages = match since {
            Some(after) => self.since_except(room, after, limit, &left_out)?,
            None => self.tail_except(room, limit, &left_out)?,
        };
        let outbox = if self.is_cached(room)? {
            Some(self.outbox(room)?)
        } else {
            None
        };
        let authors = self.author_keys(room, &messages)?;
        tx.commit().map_err(|_| UNREADABLE)?;
        Ok((messages, outbox, authors))
    }

    /// Queues a cleaned post for the home's bound key.
    pub fn queue_post<'a>(
        &mut self,
        room: &str,
        author_host: &str,
        author: &Author,
        text: impl Into<Text<'a>>,
        post_id: &str,
        now: f64,
    ) -> Result<(), String> {
        self.queue_post_releasing(room, author_host, author, text.into(), post_id, now, None)
    }

    /// [`Self::queue_post`], also removing the held write `release` names, if any.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn queue_post_releasing(
        &mut self,
        room: &str,
        author_host: &str,
        author: &Author,
        text: Text<'_>,
        post_id: &str,
        now: f64,
        release: Option<&str>,
    ) -> Result<(), String> {
        let (author_host, author, body, now) =
            clean_message(author_host, author, text.body(), now)?;
        self.enqueue(
            room,
            &author_host,
            &author,
            &body,
            Edit {
                kind: QueuedKind::Post,
                key: None,
                expires_at: None,
                quote: text.quote(),
            },
            post_id,
            now,
            release,
        )
    }

    /// Stores one cleaned write behind the per-home cap, after expiring that home's old rows,
    /// removing the held write `release` names in the same transaction.
    #[allow(clippy::too_many_arguments)]
    fn enqueue(
        &mut self,
        room: &str,
        author_host: &str,
        author: &Author,
        body: &str,
        edit: Edit<'_>,
        post_id: &str,
        now: f64,
        release: Option<&str>,
    ) -> Result<(), String> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        if let Some(id) = release {
            super::held::release(&tx, id)?;
        }
        let home: Option<(String, String)> = tx.prepare_cached("SELECT rooms.home, room_cache.home_key FROM rooms JOIN room_cache ON room_cache.room = rooms.id WHERE rooms.id = ?1")
            .and_then(|mut stmt| stmt.query_map([room], |r| Ok((r.get(0)?, r.get(1)?)))?.next().transpose()).map_err(|_| UNREADABLE)?;
        let (home, home_key) = home.ok_or("no such room")?;
        expire(&tx, now, Some(&home_key))?;
        let waiting: i64 = tx.prepare_cached("SELECT COUNT(*) FROM outbox o JOIN room_cache c ON c.room = o.room WHERE c.home_key = ?1 AND o.seq IS NULL AND o.failed_at IS NULL")
            .and_then(|mut stmt| stmt.query_row([home_key], |r| r.get(0))).map_err(|_| UNREADABLE)?;
        if waiting >= 1000 {
            return Err(ROOM_UNREACHABLE.into());
        }
        tx.prepare_cached("INSERT INTO outbox (post_id, room, home, author_host, author_kind, author, body, queued_at, kind, status_key, expires_at, quote) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)")
            .and_then(|mut stmt| stmt.execute(params![post_id, room, home, author_host, author.kind, author.name, body, now, edit.kind.word(), edit.key, edit.expires_at, edit.quote])).map_err(|_| UNWRITABLE)?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(())
    }
    /// Lists every retained outbox state for a room in queue order.
    pub fn outbox(&self, room: &str) -> Result<Vec<Queued>, String> {
        self.conn.prepare_cached("SELECT o.post_id, o.room, o.home, COALESCE(c.home_key, ''), o.author_kind, o.author, o.author_host, o.body, o.queued_at, o.seq, o.delivered_at, o.failed_at, o.kind, o.status_key, o.expires_at, o.quote, (SELECT shared_with FROM rooms WHERE id = o.room) FROM outbox o LEFT JOIN room_cache c ON c.room = o.room WHERE o.room = ?1 ORDER BY o.id")
            .and_then(|mut stmt| stmt.query_map([room], queued)?.collect()).map_err(|_| UNREADABLE.into())
    }
    /// Lists the writes waiting for the rooms that came over one network's link, in queue order, at most
    /// `per_home` for each home key, and as many again for the rooms shared with each linked network.
    /// Those for a room shared with a linked network are left out, and wait on, unless `over` names
    /// that one.
    pub fn waiting<'a>(
        &self,
        over: impl Into<Over<'a>>,
        per_home: usize,
    ) -> Result<Vec<Queued>, String> {
        let over = over.into();
        self.conn.prepare_cached("SELECT post_id, room, home, home_key, author_kind, author, author_host, body, queued_at, seq, delivered_at, failed_at, kind, status_key, expires_at, quote, shared_with FROM (SELECT o.id, r.shared_with, o.post_id, o.room, o.home, c.home_key, o.author_kind, o.author, o.author_host, o.body, o.queued_at, o.seq, o.delivered_at, o.failed_at, o.kind, o.status_key, o.expires_at, o.quote, ROW_NUMBER() OVER (PARTITION BY c.home_key, r.shared_with ORDER BY o.id) AS place FROM outbox o JOIN room_cache c ON c.room = o.room JOIN rooms r ON r.id = o.room WHERE r.network = ?2 AND (r.shared_with IS NULL OR instr(?3, r.shared_with) > 0) AND o.seq IS NULL AND o.failed_at IS NULL) WHERE place <= ?1 ORDER BY id")
            .and_then(|mut stmt| stmt.query_map(params![per_home.min(i64::MAX as usize) as i64, over.network, over.linked()], queued)?.collect()).map_err(|_| UNREADABLE.into())
    }
    /// The linked networks whose rooms shared with `network` have writes of members waiting here.
    pub fn waiting_links(&self, network: &str) -> Result<Vec<String>, String> {
        self.conn.prepare_cached("SELECT DISTINCT r.shared_with FROM outbox o JOIN rooms r ON r.id = o.room WHERE r.network = ?1 AND r.shared_with IS NOT NULL AND o.author_kind <> 'human' AND o.seq IS NULL AND o.failed_at IS NULL")
            .and_then(|mut stmt| stmt.query_map([network], |r| r.get(0))?.collect()).map_err(|_| UNREADABLE.into())
    }
    /// Whether the write `post_id` still waits to be sent: one held or given up since does not.
    pub fn is_waiting(&self, post_id: &str) -> Result<bool, String> {
        self.conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM outbox WHERE post_id = ?1 AND seq IS NULL AND failed_at IS NULL)")
            .and_then(|mut stmt| stmt.query_row([post_id], |r| r.get(0))).map_err(|_| UNREADABLE.into())
    }
    /// Expires old waiting posts and removes abandoned outbox rows.
    pub fn expire_outbox(&mut self, now: f64) -> Result<usize, String> {
        let now = finite(now)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        let mut changed = expire(&tx, now, None)?;
        changed += tx.prepare_cached("DELETE FROM outbox WHERE failed_at < ?1 OR (seq IS NOT NULL AND queued_at < ?1) OR NOT EXISTS(SELECT 1 FROM room_cache c WHERE c.room = outbox.room)")
            .and_then(|mut stmt| stmt.execute([now - super::cache::CACHE_AGE])).map_err(|_| UNWRITABLE)?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(changed)
    }
    /// Records a post's number, even one already given up on, and removes it when already cached.
    /// A write held while it was on its way has left, so it is held no longer.
    pub fn delivered(&mut self, post_id: &str, seq: u64, now: f64) -> Result<(), String> {
        let now = finite(now)?;
        let seq = i64::try_from(seq).map_err(|_| UNWRITABLE)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        tx.prepare_cached("UPDATE outbox SET seq = ?2, delivered_at = ?3, failed_at = NULL WHERE post_id = ?1 AND seq IS NULL")
            .and_then(|mut stmt| stmt.execute(params![post_id, seq, now])).map_err(|_| UNWRITABLE)?;
        tx.prepare_cached("DELETE FROM held WHERE id = ?1")
            .and_then(|mut stmt| stmt.execute([post_id]))
            .map_err(|_| UNWRITABLE)?;
        remove_cached(&tx)?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(())
    }
    /// Permanently refuses a waiting post.
    pub fn refuse_queued(&mut self, post_id: &str, now: f64) -> Result<(), String> {
        let now = finite(now)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        tx.prepare_cached("UPDATE outbox SET failed_at = ?2 WHERE post_id = ?1 AND seq IS NULL AND failed_at IS NULL")
            .and_then(|mut stmt| stmt.execute(params![post_id, now])).map_err(|_| UNWRITABLE)?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "outbox_tests.rs"]
mod tests;

fn queued(row: &Row<'_>) -> rusqlite::Result<Queued> {
    let word: String = row.get(12)?;
    let kind = QueuedKind::from_word(&word).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            12,
            rusqlite::types::Type::Text,
            "not an outbox kind".into(),
        )
    })?;
    let seq: Option<i64> = row.get(9)?;
    let seq = seq
        .map(|seq| {
            u64::try_from(seq).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    9,
                    rusqlite::types::Type::Integer,
                    Box::new(error),
                )
            })
        })
        .transpose()?;
    Ok(Queued {
        post_id: row.get(0)?,
        kind,
        status_key: row.get(13)?,
        expires_at: row.get(14)?,
        room: row.get(1)?,
        home: row.get(2)?,
        home_key: row.get(3)?,
        author: Author::member(row.get::<_, String>(4)?, row.get::<_, String>(5)?),
        author_host: row.get(6)?,
        body: row.get(7)?,
        quote: row.get(15)?,
        queued_at: row.get(8)?,
        seq,
        delivered_at: row.get(10)?,
        failed_at: row.get(11)?,
        shared_with: row.get(16)?,
    })
}

pub(super) fn remove_cached(conn: &Connection) -> Result<usize, String> {
    conn.prepare_cached("DELETE FROM outbox WHERE seq IS NOT NULL AND EXISTS(SELECT 1 FROM room_cache c WHERE c.room = outbox.room AND c.through >= outbox.seq)")
        .and_then(|mut stmt| stmt.execute([])).map_err(|_| UNWRITABLE.into())
}

pub(super) fn expire(conn: &Connection, now: f64, home_key: Option<&str>) -> Result<usize, String> {
    conn.prepare_cached("UPDATE outbox SET failed_at = ?1 WHERE seq IS NULL AND failed_at IS NULL AND queued_at < ?2 AND (?3 IS NULL OR EXISTS(SELECT 1 FROM room_cache c WHERE c.room = outbox.room AND c.home_key = ?3))")
        .and_then(|mut stmt| stmt.execute(params![now, now - 86400.0, home_key])).map_err(|_| UNWRITABLE.into())
}
