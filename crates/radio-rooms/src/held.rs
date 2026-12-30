use super::*;

/// The most writes one network may hold for the person's review.
pub const HELD_MAX: usize = 100;
/// The refusal for a write past [`HELD_MAX`].
pub const HELD_FULL: &str = "too many posts held for that network; at most 100";
/// The refusal for a held write that is not there.
pub const NO_SUCH_HELD: &str = "no such held post";

/// The kind of write held for the person's review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldKind {
    /// A room post.
    Post,
    /// A status line set.
    Status,
    /// A deliberation turn.
    Turn,
    /// A room to open, held for its title.
    Room,
    /// A deliberation to convene, held for its question.
    Convene,
}

impl HeldKind {
    /// Returns the kind's wire word.
    pub fn word(self) -> &'static str {
        match self {
            Self::Post => "post",
            Self::Status => "status",
            Self::Turn => "turn",
            Self::Room => "room",
            Self::Convene => "convene",
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        [
            Self::Post,
            Self::Status,
            Self::Turn,
            Self::Room,
            Self::Convene,
        ]
        .into_iter()
        .find(|kind| kind.word() == word)
    }
}

/// The result of the app's leak check, as the app reported it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeakCheck {
    /// The check found nothing.
    Passed,
    /// The check found something the person should see.
    Flagged,
    /// The app sent no result.
    NotRun,
}

impl LeakCheck {
    /// Returns the result's wire word.
    pub fn word(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Flagged => "flagged",
            Self::NotRun => "not_run",
        }
    }

    /// Reads a result's wire word.
    pub fn from_word(word: &str) -> Option<Self> {
        [Self::Passed, Self::Flagged, Self::NotRun]
            .into_iter()
            .find(|check| check.word() == word)
    }
}

/// What a held write carries besides its room, author and text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeldWrite<'a> {
    /// The write's kind.
    pub kind: HeldKind,
    /// The status key, for a status line.
    pub key: Option<&'a str>,
    /// The status line's expiry, for a status line.
    pub expires_at: Option<f64>,
    /// The network the app says the text was drafted from, or `local`.
    pub drafted_from: Option<&'a str>,
    /// The app's leak check result.
    pub leak_check: LeakCheck,
}

/// A room creation held for the person's review: a room, or a deliberation with its terms.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeldRoom<'a> {
    /// The room id it would open.
    pub room: &'a str,
    /// Where the room would belong.
    pub belongs: Belongs<'a>,
    /// The room's title, or the deliberation's question.
    pub title: &'a str,
    /// A deliberation's terms as its caller keeps them, or `None` for a plain room.
    pub terms: Option<&'a str>,
    /// The network the app says the text was drafted from, or `local`.
    pub drafted_from: Option<&'a str>,
    /// The app's leak check result.
    pub leak_check: LeakCheck,
}

/// A write held for the person's review.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    /// The held write's identifier.
    pub id: String,
    /// The room it was written into, or the room a held room or deliberation would open.
    pub room: String,
    /// The room's network.
    pub network: String,
    /// The linked network the room is or would be shared with.
    pub shared_with: Option<String>,
    /// The write's kind.
    pub kind: HeldKind,
    /// The writing member.
    pub author: Author,
    /// The computer that held it.
    pub author_host: String,
    /// The cleaned text.
    pub body: String,
    /// The status key, for a status line.
    pub key: Option<String>,
    /// The status line's expiry, for a status line.
    pub expires_at: Option<f64>,
    /// The network the app says the text was drafted from, or `local`.
    pub drafted_from: Option<String>,
    /// The app's leak check result.
    pub leak_check: LeakCheck,
    /// When it was held, in seconds since the epoch.
    pub held_at: f64,
    /// A held deliberation's terms, as its caller kept them.
    pub terms: Option<String>,
}

impl Held {
    /// Where its room belongs, or would.
    pub fn belongs(&self) -> Belongs<'_> {
        Belongs {
            network: &self.network,
            shared_with: self.shared_with.as_deref(),
        }
    }
}

// A held room has no room row yet: it names the room it opens and its network itself.
const HELD_COLUMNS: &str = "h.id, COALESCE(h.room, h.opens), COALESCE(r.network, h.network), h.kind, h.author_kind, h.author, h.author_host, h.body, h.status_key, h.expires_at, h.drafted_from, h.leak_check, h.held_at, h.terms, COALESCE(r.shared_with, h.shared_with)";
const HELD_FROM: &str = "held h LEFT JOIN rooms r ON r.id = h.room";

impl RoomStore {
    /// Holds one cleaned write for the person's review, behind the per-network cap.
    #[allow(clippy::too_many_arguments)]
    pub fn hold(
        &mut self,
        id: &str,
        room: &str,
        author_host: &str,
        author: &Author,
        body: &str,
        write: HeldWrite<'_>,
        now: f64,
    ) -> Result<(), String> {
        if !is_post_id(id) {
            return Err("not a held post id".into());
        }
        if write
            .drafted_from
            .is_some_and(|network| network != "local" && !is_network_id(network))
        {
            return Err("not a network".into());
        }
        let (author_host, author, body, now, expires_at) = match write.kind {
            HeldKind::Status => {
                let key = write.key.ok_or("not a status key")?;
                let (host, status) =
                    prepare_status_set(key, body, author_host, author, write.expires_at, now)?;
                (host, status.set_by, status.line, now, status.expires_at)
            }
            HeldKind::Room | HeldKind::Convene => {
                return Err("a held room is held with hold_room".into());
            }
            HeldKind::Post | HeldKind::Turn => {
                if write.key.is_some() || write.expires_at.is_some() {
                    return Err("only a status line has a key".into());
                }
                let (host, author, body, now) = clean_message(author_host, author, body, now)?;
                (host, author, body, now, None)
            }
        };
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        let network: Option<String> = tx
            .prepare_cached("SELECT network FROM rooms WHERE id = ?1")
            .and_then(|mut stmt| stmt.query_map([room], |r| r.get(0))?.next().transpose())
            .map_err(|_| UNREADABLE)?;
        let network = network.ok_or("no such room")?;
        require_room_for_held(&tx, &network)?;
        tx.prepare_cached("INSERT INTO held (id, room, author_host, author_kind, author, body, kind, status_key, expires_at, drafted_from, leak_check, held_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)")
            .and_then(|mut stmt| stmt.execute(params![id, room, author_host, author.kind, author.name, body, write.kind.word(), write.key, expires_at, write.drafted_from, write.leak_check.word(), now]))
            .map_err(|_| UNWRITABLE)?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(())
    }

    /// Holds a room creation for the person's review, behind the per-network cap: the room is
    /// opened only when [`Self::release_room`] takes it.
    pub fn hold_room(
        &mut self,
        id: &str,
        author_host: &str,
        author: &Author,
        write: HeldRoom<'_>,
        now: f64,
    ) -> Result<(), String> {
        if !is_post_id(id) {
            return Err("not a held post id".into());
        }
        let Belongs {
            network,
            shared_with,
        } = write.belongs;
        if network != "local" && !is_network_id(network)
            || shared_with.is_some_and(|id| !is_network_id(id))
        {
            return Err("not a network".into());
        }
        if write
            .drafted_from
            .is_some_and(|network| network != "local" && !is_network_id(network))
        {
            return Err("not a network".into());
        }
        let (author_host, title, now) = clean_room(write.room, author_host, write.title, now)?;
        let author = clean_author(author)?;
        let kind = if write.terms.is_some() {
            HeldKind::Convene
        } else {
            HeldKind::Room
        };
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        let exists: bool = tx
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM rooms WHERE id = ?1)")
            .and_then(|mut stmt| stmt.query_row([write.room], |r| r.get(0)))
            .map_err(|_| UNREADABLE)?;
        if exists {
            return Err("the room already exists".into());
        }
        require_room_for_held(&tx, network)?;
        tx.prepare_cached("INSERT INTO held (id, opens, network, author_host, author_kind, author, body, kind, terms, drafted_from, leak_check, held_at, shared_with) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)")
            .and_then(|mut stmt| stmt.execute(params![id, write.room, network, author_host, author.kind, author.name, title, kind.word(), write.terms, write.drafted_from, write.leak_check.word(), now, shared_with]))
            .map_err(|_| UNWRITABLE)?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(())
    }

    /// Holds what members not bound to `network`, and to it alone, have queued for its rooms, so
    /// that it waits for the person instead of its room's home, answering how many it held. In a room
    /// shared with a linked network a member bound to that one alone is not held either. A held
    /// write keeps its queued id. A quote that still waits is given up as unreachable: it goes only
    /// into a network the person trusts more than where it is from. Past [`HELD_MAX`] a write is given
    /// up as unreachable, and a clear stays queued only for a line its room shows, since any other key
    /// would carry the member's own text unseen.
    pub fn hold_queued(&mut self, network: &str, now: f64) -> Result<usize, String> {
        self.hold_waiting(network, None, now)
    }

    /// Holds what members have queued for the rooms `network` and `other` share, once the link between
    /// the two stopped counting here, as [`Self::hold_queued`] does. A member bound to either is held too:
    /// nobody writes there without the person until it counts again. The person's own writes, quotes
    /// among them, stay queued.
    pub fn hold_stopped(&mut self, network: &str, other: &str, now: f64) -> Result<usize, String> {
        self.hold_waiting(network, Some(other), now)
    }

    /// Holds what waits for `network`'s rooms and isn't its own members', or what any member wrote into
    /// those shared with `stopped`.
    fn hold_waiting(
        &mut self,
        network: &str,
        stopped: Option<&str>,
        now: f64,
    ) -> Result<usize, String> {
        const HELD_NOW: &str = "seq IS NULL AND failed_at IS NULL AND author_kind <> 'human'
            AND EXISTS(SELECT 1 FROM rooms r WHERE r.id = outbox.room AND r.network = ?1
                AND (?2 IS NULL OR r.shared_with = ?2))
            AND (?2 IS NOT NULL OR (SELECT COUNT(DISTINCT m.network) = 1 AND (MAX(m.network) = ?1
                    OR MAX(m.network) = (SELECT shared_with FROM rooms r WHERE r.id = outbox.room))
                FROM members m WHERE m.kind = outbox.author_kind AND m.name = outbox.author) IS NOT TRUE)";
        let now = finite(now)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        super::outbox::expire(&tx, now, None)?;
        let left = HELD_MAX as i64 - held_for(&tx, network)?;
        let write = |sql: &str, values: &[&dyn rusqlite::ToSql]| {
            tx.execute(sql, values).map_err(|_| UNWRITABLE)
        };
        if stopped.is_none() {
            write(
                "UPDATE outbox SET failed_at = ?2 WHERE seq IS NULL AND failed_at IS NULL AND quote IS NOT NULL
                    AND EXISTS(SELECT 1 FROM rooms r WHERE r.id = outbox.room AND r.network = ?1)",
                &[&network, &now],
            )?;
        }
        write(
            &format!(
                "DELETE FROM outbox WHERE {HELD_NOW} AND kind = 'status_clear'
                 AND NOT EXISTS(SELECT 1 FROM room_status s WHERE s.room = outbox.room
                     AND s.key = outbox.status_key AND (s.expires_at IS NULL OR s.expires_at > ?3))"
            ),
            &[&network, &stopped, &now],
        )?;
        let held = write(
            &format!(
                "INSERT INTO held (id, room, author_host, author_kind, author, body, kind, status_key, expires_at, leak_check, held_at)
                 SELECT post_id, room, author_host, author_kind, author, body,
                     CASE kind WHEN 'post' THEN 'post' ELSE 'status' END, status_key, expires_at, 'not_run', ?3
                 FROM outbox WHERE {HELD_NOW} AND kind <> 'status_clear' ORDER BY id LIMIT ?4"
            ),
            &[&network, &stopped, &now, &left.max(0)],
        )?;
        write(
            &format!("DELETE FROM outbox WHERE {HELD_NOW} AND post_id IN (SELECT id FROM held)"),
            &[&network, &stopped],
        )?;
        write(
            &format!(
                "UPDATE outbox SET failed_at = ?3 WHERE {HELD_NOW} AND kind <> 'status_clear'"
            ),
            &[&network, &stopped, &now],
        )?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(held)
    }

    /// Lists held writes oldest first, every network's or one network's.
    pub fn held_list(&self, network: Option<&str>) -> Result<Vec<Held>, String> {
        let sql = format!(
            "SELECT {HELD_COLUMNS} FROM {HELD_FROM} WHERE ?1 IS NULL OR COALESCE(r.network, h.network) = ?1 ORDER BY h.n"
        );
        self.conn
            .prepare_cached(&sql)
            .and_then(|mut stmt| stmt.query_map([network], held)?.collect())
            .map_err(|_| UNREADABLE.into())
    }

    /// Reads one held write.
    pub fn held(&self, id: &str) -> Result<Option<Held>, String> {
        let sql = format!("SELECT {HELD_COLUMNS} FROM {HELD_FROM} WHERE h.id = ?1");
        self.conn
            .prepare_cached(&sql)
            .and_then(|mut stmt| stmt.query_map([id], held)?.next().transpose())
            .map_err(|_| UNREADABLE.into())
    }

    /// Removes one held write, answering whether it was there.
    pub fn remove_held(&mut self, id: &str) -> Result<bool, String> {
        self.conn
            .prepare_cached("DELETE FROM held WHERE id = ?1")
            .and_then(|mut stmt| stmt.execute([id]))
            .map(|removed| removed > 0)
            .map_err(|_| UNWRITABLE.into())
    }
}

impl RoomStore {
    /// Opens a held room homed here, with its deliberation's record for a held deliberation,
    /// removing its held row in the same transaction. `title` is the approved one.
    pub fn release_room(
        &mut self,
        id: &str,
        home: &str,
        title: &str,
        record: Option<&str>,
        now: f64,
    ) -> Result<(), String> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        let held: Option<(String, String, bool, Option<String>)> = tx
            .prepare_cached(
                "SELECT opens, network, terms IS NOT NULL, shared_with FROM held WHERE id = ?1 AND room IS NULL",
            )
            .and_then(|mut stmt| {
                stmt.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                    .next()
                    .transpose()
            })
            .map_err(|_| UNREADABLE)?;
        let (room, network, convene, shared_with) = held.ok_or(NO_SUCH_HELD)?;
        if convene != record.is_some() {
            return Err("not a deliberation".into());
        }
        let (home, title, now) = clean_room(&room, home, title, now)?;
        release(&tx, id)?;
        let belongs = Belongs {
            network: &network,
            shared_with: shared_with.as_deref(),
        };
        insert_new_room(&tx, &room, &home, &title, now, belongs)?;
        if let Some(record) = record {
            tx.prepare_cached("INSERT INTO deliberations (room, record) VALUES (?1, ?2)")
                .and_then(|mut stmt| stmt.execute(params![room, record]))
                .map_err(|_| UNWRITABLE)?;
        }
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(())
    }

    /// Posts a held write into a room homed here, removing its held row in the same transaction.
    pub fn release_post(
        &mut self,
        id: &str,
        room: &str,
        author_host: &str,
        author: &Author,
        body: &str,
        now: f64,
    ) -> Result<u64, String> {
        let (author_host, author, body, now) = clean_message(author_host, author, body, now)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        require_room(&tx, room, true)?;
        release(&tx, id)?;
        let seq = append(
            &tx,
            room,
            &author_host,
            &author,
            MessageKind::Post,
            &body,
            now,
            None,
        )?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(seq)
    }

    /// Sets a held status line in a room homed here, removing its held row in the same transaction.
    #[allow(clippy::too_many_arguments)]
    pub fn release_status(
        &mut self,
        id: &str,
        room: &str,
        key: &str,
        line: &str,
        author_host: &str,
        by: &Author,
        expires_at: Option<f64>,
        now: f64,
    ) -> Result<u64, String> {
        let (author_host, status) =
            prepare_status_set(key, line, author_host, by, expires_at, now)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        require_room(&tx, room, true)?;
        release(&tx, id)?;
        let seq = apply_status_set(
            &tx,
            room,
            key,
            &status.line,
            &author_host,
            &status.set_by,
            None,
            status.expires_at,
            status.set_at,
        )?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(seq)
    }

    /// Posts a held turn with its deliberation's new record, removing its held row in the same
    /// transaction.
    #[allow(clippy::too_many_arguments)]
    pub fn release_turn(
        &mut self,
        id: &str,
        room: &str,
        author_host: &str,
        author: &Author,
        body: &str,
        record: impl FnOnce(u64) -> Result<String, String>,
        now: f64,
    ) -> Result<u64, String> {
        let (author_host, author, body, now) = clean_message(author_host, author, body, now)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        cache::require_home(&tx, room)?;
        release(&tx, id)?;
        let seq = append(
            &tx,
            room,
            &author_host,
            &author,
            MessageKind::Post,
            &body,
            now,
            None,
        )?;
        let record = record(seq)?;
        let updated = tx
            .prepare_cached("UPDATE deliberations SET record = ?2 WHERE room = ?1")
            .and_then(|mut stmt| stmt.execute(params![room, record]))
            .map_err(|_| UNWRITABLE)?;
        if updated != 1 {
            return Err("not a deliberation".into());
        }
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(seq)
    }

    /// Queues a held post for a cached room's home, removing its held row in the same transaction.
    #[allow(clippy::too_many_arguments)]
    pub fn release_queued_post(
        &mut self,
        id: &str,
        room: &str,
        author_host: &str,
        author: &Author,
        body: &str,
        post_id: &str,
        now: f64,
    ) -> Result<(), String> {
        self.queue_post_releasing(
            room,
            author_host,
            author,
            body.into(),
            post_id,
            now,
            Some(id),
        )
    }

    /// Queues a held status line for a cached room's home, removing its held row in the same
    /// transaction.
    #[allow(clippy::too_many_arguments)]
    pub fn release_queued_status(
        &mut self,
        id: &str,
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
            Some(id),
        )
    }
}

/// Refuses one more held write for `network` once it holds [`HELD_MAX`], held rooms included.
fn require_room_for_held(conn: &Connection, network: &str) -> Result<(), String> {
    if held_for(conn, network)? >= HELD_MAX as i64 {
        Err(HELD_FULL.into())
    } else {
        Ok(())
    }
}

/// How many writes `network` holds, held rooms included.
fn held_for(conn: &Connection, network: &str) -> Result<i64, String> {
    conn.prepare_cached(&format!(
        "SELECT COUNT(*) FROM {HELD_FROM} WHERE COALESCE(r.network, h.network) = ?1"
    ))
    .and_then(|mut stmt| stmt.query_row([network], |r| r.get(0)))
    .map_err(|_| UNREADABLE.into())
}

/// Removes one held write inside the caller's transaction; a missing one refuses the release.
pub(super) fn release(conn: &Connection, id: &str) -> Result<(), String> {
    let removed = conn
        .prepare_cached("DELETE FROM held WHERE id = ?1")
        .and_then(|mut stmt| stmt.execute([id]))
        .map_err(|_| UNWRITABLE)?;
    if removed == 1 {
        Ok(())
    } else {
        Err(NO_SUCH_HELD.into())
    }
}

fn is_post_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn held(row: &Row<'_>) -> rusqlite::Result<Held> {
    let bad = |column: usize, word: String| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            format!("not a held word: {word}").into(),
        )
    };
    let kind: String = row.get(3)?;
    let check: String = row.get(11)?;
    Ok(Held {
        id: row.get(0)?,
        room: row.get(1)?,
        network: row.get(2)?,
        kind: HeldKind::from_word(&kind).ok_or_else(|| bad(3, kind.clone()))?,
        author: Author::member(row.get::<_, String>(4)?, row.get::<_, String>(5)?),
        author_host: row.get(6)?,
        body: row.get(7)?,
        key: row.get(8)?,
        expires_at: row.get(9)?,
        drafted_from: row.get(10)?,
        leak_check: LeakCheck::from_word(&check).ok_or_else(|| bad(11, check.clone()))?,
        held_at: row.get(12)?,
        terms: row.get(13)?,
        shared_with: row.get(14)?,
    })
}

#[cfg(test)]
#[path = "held_tests.rs"]
mod tests;
