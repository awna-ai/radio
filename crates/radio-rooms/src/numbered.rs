use super::*;

/// The time a push carries, in milliseconds. Every computer in the room keeps this one.
pub fn millis(at: f64) -> u64 {
    (at * 1000.0) as u64
}

/// One message as its room's home numbered it, the same on every computer that holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Numbered {
    /// The key of the room's home.
    pub home: String,
    /// The key of the computer its author wrote it on.
    pub author: String,
    /// The word a push carries for its kind.
    pub kind: &'static str,
    /// Milliseconds since the epoch.
    pub sent_at: u64,
    pub body: String,
}

impl RoomStore {
    /// The newest message number this computer has had, including messages left out of a copy.
    pub fn last_number(&self, room: &str) -> Result<u64, String> {
        self.conn.prepare_cached("SELECT COALESCE((SELECT through FROM room_cache WHERE room = ?1), (SELECT MAX(seq) FROM messages WHERE room = ?1), 0)")
            .and_then(|mut stmt| stmt.query_row([room], |row| row.get::<_, i64>(0)))
            .map(|number| number as u64)
            .map_err(|_| UNREADABLE.into())
    }

    /// The key of the home of a room on `network`: `own`, this computer's key there, for a room
    /// homed here. None when no such room is held.
    pub fn room_home(
        &self,
        network: &str,
        own: &str,
        room: &str,
    ) -> Result<Option<String>, String> {
        self.conn
            .prepare_cached(
                "SELECT COALESCE(room_cache.home_key, ?3) FROM rooms LEFT JOIN room_cache ON room_cache.room = rooms.id
                WHERE rooms.id = ?1 AND rooms.network = ?2",
            )
            .and_then(|mut stmt| {
                stmt.query_map(params![room, network, own], |row| row.get(0))?
                    .next()
                    .transpose()
            })
            .map_err(|_| UNREADABLE.into())
    }

    /// Message `seq` of a room on `network`, or none when this computer does not hold it. A copy that
    /// names no author's key was kept by a Radio from before there was one, and is none too.
    pub fn numbered(
        &self,
        network: &str,
        own: &str,
        room: &str,
        seq: u64,
    ) -> Result<Option<Numbered>, String> {
        let Ok(seq) = i64::try_from(seq) else {
            return Ok(None);
        };
        type Row = (Option<String>, Option<String>, String, f64, String);
        let row: Option<Row> = self
            .conn
            .prepare_cached(
                "SELECT room_cache.home_key, author_key, kind, sent_at, body FROM messages
                JOIN rooms ON rooms.id = messages.room LEFT JOIN room_cache ON room_cache.room = rooms.id
                WHERE rooms.id = ?1 AND rooms.network = ?2 AND seq = ?3",
            )
            .and_then(|mut stmt| {
                stmt.query_map(params![room, network, seq], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
                })?
                .next()
                .transpose()
            })
            .map_err(|_| UNREADABLE)?;
        let Some((copied_from, author, kind, sent_at, body)) = row else {
            return Ok(None);
        };
        let (home, author, sent_at) = match (copied_from, author) {
            // A copy holds the milliseconds it was sent, divided; `millis` could lose one of them.
            (Some(home), Some(author)) => (home, author, (sent_at * 1000.0).round() as u64),
            (Some(_), None) => return Ok(None),
            (None, author) => {
                let author = author.unwrap_or_else(|| own.to_owned());
                (own.to_owned(), author, millis(sent_at))
            }
        };
        Ok(Some(Numbered {
            home,
            author,
            kind: MessageKind::from_word(&kind).ok_or(UNREADABLE)?.word(),
            sent_at,
            body,
        }))
    }
}
