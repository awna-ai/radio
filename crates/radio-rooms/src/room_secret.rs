use super::*;

/// The refusal for a different secret for a copy that already holds one.
pub const SECRET_DIFFERS: &str = "the room has another secret";

const HELD: &str = "SELECT EXISTS(SELECT 1 FROM room_cache WHERE room = rooms.id), secret
                FROM rooms LEFT JOIN room_secrets ON room_secrets.room = rooms.id
                WHERE rooms.id = ?1 AND network = ?2 AND network <> 'local'";

const OWED: &str = "
    FROM rooms r
    JOIN room_participants p ON p.room = r.id AND p.removed = 0
    JOIN room_pushes s ON s.room = r.id AND s.member = p.key
    WHERE r.network = ?1 AND r.home = ?2 AND r.network <> 'local'
        AND NOT EXISTS(SELECT 1 FROM room_cache WHERE room = r.id)
        AND s.participants > 0 AND s.secret = 0";

impl RoomStore {
    /// The room's secret if this computer already holds it.
    pub fn held_secret(&self, network: &str, room: &str) -> Result<Option<String>, String> {
        self.conn
            .prepare_cached(HELD)
            .and_then(|mut stmt| {
                stmt.query_map(params![room, network], |row| {
                    row.get::<_, Option<String>>(1)
                })?
                .next()
                .transpose()
            })
            .map(|secret| secret.flatten())
            .map_err(|_| UNREADABLE.into())
    }

    /// The held secret of a room on `network`; a home makes one the first time it is asked.
    pub fn room_secret(&self, network: &str, room: &str) -> Result<Option<String>, String> {
        let held: Option<(bool, Option<String>)> = self
            .conn
            .prepare_cached(HELD)
            .and_then(|mut stmt| {
                stmt.query_map(params![room, network], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .next()
                    .transpose()
            })
            .map_err(|_| UNREADABLE)?;
        let Some((cached, secret)) = held else {
            return Ok(None);
        };
        if cached || secret.is_some() {
            return Ok(secret);
        }
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).map_err(|_| UNWRITABLE)?;
        let secret: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        self.conn
            .prepare_cached(
                "INSERT INTO room_secrets (room, secret)
                SELECT id, ?3 FROM rooms WHERE id = ?1 AND network = ?2 AND network <> 'local'
                    AND NOT EXISTS(SELECT 1 FROM room_cache WHERE room = rooms.id)
                ON CONFLICT DO NOTHING",
            )
            .and_then(|mut stmt| stmt.execute(params![room, network, secret]))
            .map_err(|_| UNWRITABLE)?;
        self.held_secret(network, room)
    }

    /// The first held room after `after_room` whose secret is still owed to this participant.
    pub fn secret_owed(
        &self,
        member: &str,
        network: &str,
        home: &str,
        after_room: &str,
    ) -> Result<Option<(String, String)>, String> {
        let room: Option<String> = self
            .conn
            .prepare_cached(&format!(
                "SELECT r.id {OWED} AND p.key = ?3 AND r.id > ?4 ORDER BY r.id LIMIT 1"
            ))
            .and_then(|mut stmt| {
                stmt.query_map(params![network, home, member, after_room], |row| row.get(0))?
                    .next()
                    .transpose()
            })
            .map_err(|_| UNREADABLE)?;
        let Some(room) = room else {
            return Ok(None);
        };
        Ok(self
            .room_secret(network, &room)?
            .map(|secret| (room, secret)))
    }

    /// Lists participants owed a room's secret, in key order, except `own`.
    pub fn owed_secrets(
        &self,
        network: &str,
        home: &str,
        own: &str,
    ) -> Result<Vec<String>, String> {
        self.conn
            .prepare_cached(&format!(
                "SELECT DISTINCT p.key {OWED} AND p.key <> ?3 ORDER BY p.key"
            ))
            .and_then(|mut stmt| {
                stmt.query_map(params![network, home, own], |row| row.get(0))?
                    .collect()
            })
            .map_err(|_| UNREADABLE.into())
    }

    /// Records that a participant holds this room's secret.
    pub fn secret_held(&mut self, member: &str, room: &str) -> Result<(), String> {
        self.conn
            .prepare_cached("UPDATE room_pushes SET secret = 1 WHERE member = ?1 AND room = ?2")
            .and_then(|mut stmt| stmt.execute(params![member, room]))
            .map(|_| ())
            .map_err(|_| UNWRITABLE.into())
    }

    /// Forgets which secrets were sent on this network, so a restarted worker sends them again.
    pub fn forget_sent_secrets(&mut self, network: &str) -> Result<(), String> {
        self.conn
            .prepare_cached(
                "UPDATE room_pushes SET secret = 0
                WHERE room IN (SELECT id FROM rooms WHERE network = ?1)",
            )
            .and_then(|mut stmt| stmt.execute([network]))
            .map(|_| ())
            .map_err(|_| UNWRITABLE.into())
    }

    /// Keeps the first secret sent by this copy's home, refusing a different one later.
    pub fn keep_secret(
        &mut self,
        network: &str,
        home_key: &str,
        room: &str,
        secret: &str,
    ) -> Result<(), String> {
        if !needs_secret(&self.conn, network, home_key, room, secret)? {
            return Ok(());
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        if !needs_secret(&tx, network, home_key, room, secret)? {
            return Ok(());
        }
        tx.prepare_cached("INSERT INTO room_secrets (room, secret) VALUES (?1, ?2)")
            .and_then(|mut stmt| stmt.execute(params![room, secret]))
            .map_err(|_| UNWRITABLE)?;
        tx.commit().map_err(|_| UNWRITABLE.into())
    }
}

/// Checks both before and inside the write transaction; only a copy missing its secret needs it.
fn needs_secret(
    conn: &Connection,
    network: &str,
    home_key: &str,
    room: &str,
    secret: &str,
) -> Result<bool, String> {
    let held: Option<Option<String>> = conn
        .prepare_cached(
            "SELECT secret FROM rooms JOIN room_cache ON room_cache.room = rooms.id
            LEFT JOIN room_secrets ON room_secrets.room = rooms.id
            WHERE rooms.id = ?1 AND network = ?2 AND network <> 'local' AND home_key = ?3",
        )
        .and_then(|mut stmt| {
            stmt.query_map(params![room, network, home_key], |row| row.get(0))?
                .next()
                .transpose()
        })
        .map_err(|_| UNREADABLE)?;
    let held = held.ok_or("no such room")?;
    if !is_network_id(secret) {
        return Err(MESSAGE_INVALID.into());
    }
    match held {
        None => Ok(true),
        Some(held) if held == secret => Ok(false),
        Some(_) => Err(SECRET_DIFFERS.into()),
    }
}

#[cfg(test)]
#[path = "room_secret_tests.rs"]
mod tests;
