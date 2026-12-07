use super::*;

/// The most writes one network may hold for the person's review.
pub const HELD_MAX: usize = 100;
/// The refusal for a write past [`HELD_MAX`].
pub const HELD_FULL: &str = "too many posts held for that network; at most 100";

/// The kind of write held for the person's review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldKind {
    /// A room post.
    Post,
    /// A status line set.
    Status,
    /// A deliberation turn.
    Turn,
}

impl HeldKind {
    /// Returns the kind's wire word.
    pub fn word(self) -> &'static str {
        match self {
            Self::Post => "post",
            Self::Status => "status",
            Self::Turn => "turn",
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        [Self::Post, Self::Status, Self::Turn]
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

/// A write held for the person's review.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    /// The held write's identifier.
    pub id: String,
    /// The room it was written into.
    pub room: String,
    /// The room's network.
    pub network: String,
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
}

const HELD_COLUMNS: &str = "h.id, h.room, r.network, h.kind, h.author_kind, h.author, h.author_host, h.body, h.status_key, h.expires_at, h.drafted_from, h.leak_check, h.held_at";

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
        let waiting: i64 = tx
            .prepare_cached(
                "SELECT COUNT(*) FROM held h JOIN rooms r ON r.id = h.room WHERE r.network = ?1",
            )
            .and_then(|mut stmt| stmt.query_row([&network], |r| r.get(0)))
            .map_err(|_| UNREADABLE)?;
        if waiting >= HELD_MAX as i64 {
            return Err(HELD_FULL.into());
        }
        tx.prepare_cached("INSERT INTO held (id, room, author_host, author_kind, author, body, kind, status_key, expires_at, drafted_from, leak_check, held_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)")
            .and_then(|mut stmt| stmt.execute(params![id, room, author_host, author.kind, author.name, body, write.kind.word(), write.key, expires_at, write.drafted_from, write.leak_check.word(), now]))
            .map_err(|_| UNWRITABLE)?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(())
    }

    /// Lists held writes oldest first, every network's or one network's.
    pub fn held_list(&self, network: Option<&str>) -> Result<Vec<Held>, String> {
        let sql = format!(
            "SELECT {HELD_COLUMNS} FROM held h JOIN rooms r ON r.id = h.room WHERE ?1 IS NULL OR r.network = ?1 ORDER BY h.n"
        );
        self.conn
            .prepare_cached(&sql)
            .and_then(|mut stmt| stmt.query_map([network], held)?.collect())
            .map_err(|_| UNREADABLE.into())
    }

    /// Reads one held write.
    pub fn held(&self, id: &str) -> Result<Option<Held>, String> {
        let sql = format!(
            "SELECT {HELD_COLUMNS} FROM held h JOIN rooms r ON r.id = h.room WHERE h.id = ?1"
        );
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
    })
}

#[cfg(test)]
#[path = "held_tests.rs"]
mod tests;
