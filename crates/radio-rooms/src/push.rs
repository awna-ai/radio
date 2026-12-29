use super::*;

use super::cache::CACHE_AGE;

impl RoomStore {
    /// Returns the first home room after `after_room` (by id) with a batch still owed to this member.
    pub fn push_batch(
        &self,
        member: &str,
        network: &str,
        home: &str,
        now: f64,
        max_messages: usize,
        after_room: &str,
    ) -> Result<Option<Batch>, String> {
        if network == "local" || max_messages == 0 {
            return Ok(None);
        }
        let now = finite(now)?;
        let row: Option<(RoomRow, i64, Option<i64>)> = self.conn.prepare_cached(
            "SELECT id, home, title, created, last_seq, network, shared_with, through, start FROM (
                SELECT id, home, title, created, network, shared_with,
                    COALESCE((SELECT MAX(seq) FROM messages WHERE room = rooms.id), 0) AS last_seq,
                    COALESCE((SELECT through FROM room_pushes WHERE member = ?1 AND room = rooms.id), 0) AS through,
                    (SELECT MIN(seq) FROM messages WHERE room = rooms.id AND sent_at >= ?4) AS start
                FROM rooms WHERE network = ?2 AND shared_with IS NULL AND home = ?3 AND id > ?5
                    AND NOT EXISTS(SELECT 1 FROM room_cache WHERE room = rooms.id)
            ) WHERE last_seq > through AND (through > 0 OR start IS NOT NULL) ORDER BY id LIMIT 1"
        ).and_then(|mut stmt| stmt.query_map(params![member, network, home, now - CACHE_AGE, after_room], |row| Ok((room_row(row)?, row.get(7)?, row.get(8)?)))?.next().transpose()).map_err(|_| UNREADABLE)?;
        let Some((room, through, start)) = row else {
            return Ok(None);
        };
        let through = u64::try_from(through).map_err(|_| UNREADABLE)?;
        let after = if through == 0 {
            let start = start
                .and_then(|start| u64::try_from(start).ok())
                .ok_or(UNREADABLE)?;
            start.checked_sub(1).ok_or(UNREADABLE)?
        } else {
            through
        };
        let messages = self.since(&room.id, after, max_messages.min(32))?;
        let quotes = self.quotes_of(&room.id, &messages)?;
        let status = self.status(&room.id, now)?;
        Ok(Some(Batch {
            room: room.id,
            title: room.title,
            created: room.created,
            after,
            from_start: through == 0,
            messages,
            quotes,
            status,
        }))
    }

    /// Records a member's position, clamped to the home's last sequence number.
    pub fn pushed(&mut self, member: &str, room: &str, through: u64) -> Result<(), String> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        let through = i64::try_from(through).unwrap_or(i64::MAX);
        let updated = tx.prepare_cached("INSERT INTO room_pushes (member, room, through) SELECT ?1, id, MIN(?3, COALESCE((SELECT MAX(seq) FROM messages WHERE messages.room = rooms.id), 0)) FROM rooms WHERE id = ?2 ON CONFLICT (member, room) DO UPDATE SET through = excluded.through")
            .and_then(|mut stmt| stmt.execute(params![member, room, through])).map_err(|_| UNWRITABLE)?;
        if updated != 1 {
            return Err("no such room".into());
        }
        tx.commit().map_err(|_| UNWRITABLE.into())
    }
}
