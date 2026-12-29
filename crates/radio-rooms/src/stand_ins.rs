use super::*;

const OWED: &str = "
    JOIN room_participants p ON p.room = i.room AND p.key = i.member AND p.removed = 0
    JOIN room_pushes s ON s.room = i.room AND s.member = i.member AND s.through >= i.seq";
const HOMED: &str =
    "(r.network = ?1 OR r.shared_with = ?1) AND r.home = ?2 AND r.network <> 'local'
    AND NOT EXISTS(SELECT 1 FROM room_cache WHERE room = r.id)";

fn stand_ins_query() -> String {
    format!(
        "SELECT DISTINCT r.id, i.seq FROM rooms r
        CROSS JOIN room_stand_ins i ON i.room = r.id {OWED}
        WHERE {HOMED} AND r.id >= ?3 AND (r.shared_with IS NULL
            OR instr(?6, CASE r.network WHEN ?1 THEN r.shared_with ELSE r.network END) > 0)
        AND (i.room, i.seq) > (?3, ?4) ORDER BY r.id, i.seq LIMIT ?5"
    )
}

impl RoomStore {
    /// Restores a cached stand-in without changing the home's number, provenance or times.
    #[allow(clippy::too_many_arguments)]
    pub fn replace_stand_in<'a>(
        &mut self,
        network: &str,
        home_key: &str,
        room: &str,
        seq: u64,
        author: &Author,
        text: impl Into<Text<'a>>,
        stand_in: impl Fn(&Message) -> bool,
        rate: Rate,
        now: f64,
    ) -> Result<(), String> {
        let text = text.into();
        let body = text.body();
        if replacement(
            &self.conn, network, home_key, room, seq, author, body, &stand_in,
        )?
        .is_none()
        {
            return Ok(());
        }
        finite(now)?;
        space::require_space(&self.conn, network)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        let Some((mut message, author_key)) =
            replacement(&tx, network, home_key, room, seq, author, body, &stand_in)?
        else {
            return Ok(());
        };
        if author.is_human() {
            return Err(MESSAGE_INVALID.into());
        }
        let (_, author, body, _) =
            clean_message(&message.author_host, author, body, message.sent_at)?;
        space::require_space(&tx, network)?;
        message.author = author;
        message.body = body;
        tx.prepare_cached("DELETE FROM messages WHERE room = ?1 AND seq = ?2")
            .and_then(|mut stmt| stmt.execute(params![room, seq as i64]))
            .map_err(|_| UNWRITABLE)?;
        if !rates::within_rate(
            &tx,
            room,
            home_key,
            author_key.as_deref().unwrap_or(home_key),
            &message,
            text.quote(),
            rate,
        )? {
            return Ok(());
        }
        tx.prepare_cached("INSERT INTO messages (room, seq, kind, author_host, author_kind, author, body, sent_at, delivered_at, author_key) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)")
            .and_then(|mut stmt| stmt.execute(params![room, seq as i64, message.kind.word(), message.author_host, message.author.kind, message.author.name, message.body, message.sent_at, message.delivered_at, author_key])).map_err(|_| UNWRITABLE)?;
        quotes::keep(&tx, room, seq, text.quote())?;
        tx.commit().map_err(|_| UNWRITABLE.into())
    }

    /// A message still owed to this participant, in the form carried by a push.
    pub fn lifted_message(
        &self,
        member: &str,
        network: &str,
        home: &str,
        room: &str,
        seq: u64,
    ) -> Result<Option<Message>, String> {
        let Ok(seq) = i64::try_from(seq) else {
            return Ok(None);
        };
        let owed: Option<(Message, Option<String>, String)> = self
            .conn
            .prepare_cached(&format!(
                "SELECT m.seq, m.kind, m.author_host, m.author_kind, m.author,
                m.body, m.sent_at, m.delivered_at, m.author_key,
                (SELECT key FROM room_participants WHERE room = i.room AND position = 0)
            FROM room_stand_ins i {OWED} JOIN rooms r ON r.id = i.room
            JOIN messages m ON m.room = i.room AND m.seq = i.seq
            WHERE {HOMED} AND i.member = ?3 AND i.room = ?4 AND i.seq = ?5"
            ))
            .and_then(|mut stmt| {
                stmt.query_map(params![network, home, member, room, seq], |row| {
                    Ok((message_row(row)?, row.get(8)?, row.get(9)?))
                })?
                .next()
                .transpose()
            })
            .map_err(|_| UNREADABLE)?;
        let Some((mut message, author, own)) = owed else {
            return Ok(None);
        };
        self.push_author(&mut message, author, &own)?;
        Ok(Some(message))
    }

    /// Records that the participant no longer needs this stand-in replaced.
    pub fn stand_in_replaced(&mut self, member: &str, room: &str, seq: u64) -> Result<(), String> {
        let Ok(seq) = i64::try_from(seq) else {
            return Ok(());
        };
        self.conn
            .prepare_cached(
                "DELETE FROM room_stand_ins WHERE member = ?1 AND room = ?2 AND seq = ?3",
            )
            .and_then(|mut stmt| stmt.execute(params![member, room, seq]))
            .map(|_| ())
            .map_err(|_| UNWRITABLE.into())
    }

    /// Records stand-ins before their push is sent, including a push whose answer may be lost.
    pub fn stand_ins_sending(
        &mut self,
        member: &str,
        room: &str,
        seqs: &[u64],
    ) -> Result<(), String> {
        if seqs.is_empty() {
            return Ok(());
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        for seq in seqs {
            let seq = i64::try_from(*seq).map_err(|_| MESSAGE_INVALID)?;
            tx.prepare_cached("INSERT INTO room_stand_ins (room, seq, member) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING")
                .and_then(|mut stmt| stmt.execute(params![room, seq, member])).map_err(|_| UNWRITABLE)?;
        }
        tx.commit().map_err(|_| UNWRITABLE.into())
    }

    /// One page of messages whose stand-ins are still owed to active participants, in key order.
    pub fn stand_ins<'a>(
        &self,
        over: impl Into<Over<'a>>,
        home: &str,
        after: Option<(&str, u64)>,
        limit: usize,
    ) -> Result<Vec<(String, u64)>, String> {
        let over = over.into();
        let (room, seq) = after.unwrap_or(("", 0));
        self.conn
            .prepare_cached(&stand_ins_query())
            .and_then(|mut stmt| {
                stmt.query_map(
                    params![
                        over.network,
                        home,
                        room,
                        i64::try_from(seq).unwrap_or(i64::MAX),
                        i64::try_from(limit).unwrap_or(i64::MAX),
                        over.linked()
                    ],
                    |row| {
                        Ok((
                            row.get(0)?,
                            u64::try_from(row.get::<_, i64>(1)?)
                                .map_err(|_| rusqlite::Error::InvalidQuery)?,
                        ))
                    },
                )?
                .collect()
            })
            .map_err(|_| UNREADABLE.into())
    }

    /// The active participants whose held position has reached this stand-in.
    pub fn stand_in_members(&self, room: &str, seq: u64) -> Result<Vec<String>, String> {
        let Ok(seq) = i64::try_from(seq) else {
            return Ok(Vec::new());
        };
        self.conn
            .prepare_cached(&format!(
                "SELECT i.member FROM room_stand_ins i {OWED} WHERE i.room = ?1 AND i.seq = ?2 ORDER BY i.member"
            ))
            .and_then(|mut stmt| {
                stmt.query_map(params![room, seq], |row| row.get(0))?
                    .collect()
            })
            .map_err(|_| UNREADABLE.into())
    }
}

#[allow(clippy::too_many_arguments)]
fn replacement(
    conn: &Connection,
    network: &str,
    home_key: &str,
    room: &str,
    seq: u64,
    author: &Author,
    body: &str,
    stand_in: &impl Fn(&Message) -> bool,
) -> Result<Option<(Message, Option<String>)>, String> {
    let Ok(seq) = i64::try_from(seq) else {
        return Ok(None);
    };
    let held = conn.prepare_cached("SELECT m.seq, m.kind, m.author_host, m.author_kind, m.author,
            m.body, m.sent_at, m.delivered_at, m.author_key
        FROM rooms r JOIN room_cache c ON c.room = r.id JOIN messages m ON m.room = r.id
        WHERE r.network = ?1 AND r.network <> 'local' AND c.home_key = ?2 AND r.id = ?3 AND m.seq = ?4")
        .and_then(|mut stmt| stmt.query_map(params![network, home_key, room, seq], |row| {
            Ok((message_row(row)?, row.get::<_, Option<String>>(8)?))
        })?.next().transpose()).map_err(|_| UNREADABLE)?;
    let Some((message, key)) = held else {
        return Ok(None);
    };
    if stand_in(&message) {
        return Ok(Some((message, key)));
    }
    if message.author == *author && message.body == body {
        Ok(None)
    } else {
        Err(MESSAGE_INVALID.into())
    }
}

#[cfg(test)]
#[path = "stand_ins_tests.rs"]
mod tests;
