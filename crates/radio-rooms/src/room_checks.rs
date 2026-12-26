use super::*;

const COPIES: &str = "
    FROM rooms r
    JOIN room_cache c ON c.room = r.id
    JOIN room_secrets s ON s.room = r.id
    JOIN room_participants p ON p.room = r.id AND p.removed = 0
    WHERE r.network = ?1 AND r.network <> 'local' AND p.key <> c.home_key";
const UNCHECKED: &str = "
    AND NOT EXISTS(SELECT 1 FROM room_checks k WHERE k.room = r.id AND k.member = p.key)";

/// A copy whose secret has not been compared with this participant's.
pub struct UncheckedRoom {
    pub room: String,
    pub home: String,
    pub secret: String,
}

impl RoomStore {
    /// Participants with an unsettled copy, in key order, except this computer and the home.
    pub fn unchecked_members(&self, network: &str, own: &str) -> Result<Vec<String>, String> {
        self.conn
            .prepare_cached(&format!(
                "SELECT DISTINCT p.key {COPIES} {UNCHECKED} AND p.key <> ?2 ORDER BY p.key"
            ))
            .and_then(|mut stmt| {
                stmt.query_map(params![network, own], |row| row.get(0))?
                    .collect()
            })
            .map_err(|_| UNREADABLE.into())
    }

    /// The first unsettled copy for this participant after the given room id.
    pub fn next_unchecked(
        &self,
        member: &str,
        network: &str,
        after_room: &str,
    ) -> Result<Option<UncheckedRoom>, String> {
        self.conn
            .prepare_cached(&format!(
                "SELECT r.id, c.home_key, s.secret {COPIES} {UNCHECKED}
                AND p.key = ?2 AND r.id > ?3 ORDER BY r.id LIMIT 1"
            ))
            .and_then(|mut stmt| {
                stmt.query_map(params![network, member, after_room], |row| {
                    Ok(UncheckedRoom {
                        room: row.get(0)?,
                        home: row.get(1)?,
                        secret: row.get(2)?,
                    })
                })?
                .next()
                .transpose()
            })
            .map_err(|_| UNREADABLE.into())
    }

    /// The copy's held secret only for one of its participants other than its home.
    pub fn check_secret(
        &self,
        network: &str,
        home: &str,
        room: &str,
        member: &str,
    ) -> Result<Option<String>, String> {
        self.conn
            .prepare_cached(&format!(
                "SELECT s.secret {COPIES} AND c.home_key = ?2 AND r.id = ?3 AND p.key = ?4"
            ))
            .and_then(|mut stmt| {
                stmt.query_map(params![network, home, room, member], |row| row.get(0))?
                    .next()
                    .transpose()
            })
            .map_err(|_| UNREADABLE.into())
    }

    /// Keeps this participant's outcome without taking a write lock for an unchanged one.
    pub fn checked(&mut self, room: &str, member: &str, differs: bool) -> Result<(), String> {
        let held: Option<bool> = self
            .conn
            .prepare_cached("SELECT differs FROM room_checks WHERE room = ?1 AND member = ?2")
            .and_then(|mut stmt| {
                stmt.query_row(params![room, member], |row| row.get(0))
                    .optional()
            })
            .map_err(|_| UNREADABLE)?;
        if held == Some(differs) {
            return Ok(());
        }
        self.conn
            .prepare_cached(
                "INSERT INTO room_checks (room, member, differs) VALUES (?1, ?2, ?3)
                ON CONFLICT (room, member) DO UPDATE SET differs = excluded.differs
                WHERE room_checks.differs <> excluded.differs",
            )
            .and_then(|mut stmt| stmt.execute(params![room, member, differs]))
            .map(|_| ())
            .map_err(|_| UNWRITABLE.into())
    }

    /// Whether any participant was given a different secret for this room.
    pub fn secrets_differ(&self, room: &str) -> Result<bool, String> {
        self.conn
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM room_checks WHERE room = ?1 AND differs = 1)",
            )
            .and_then(|mut stmt| stmt.query_row([room], |row| row.get(0)))
            .map_err(|_| UNREADABLE.into())
    }
}

#[cfg(test)]
#[path = "room_checks_tests.rs"]
mod tests;
