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
    /// Accepted participants with an unsettled copy, in key order, except this computer and the home.
    pub fn unchecked_members(
        &self,
        network: &str,
        own: &str,
        accepted: &std::collections::HashSet<String>,
    ) -> Result<Vec<String>, String> {
        self.conn
            .prepare_cached(&format!(
                "SELECT p.key {COPIES} {UNCHECKED} AND p.key <> ?2"
            ))
            .and_then(|mut stmt| {
                stmt.query_map(params![network, own], |row| row.get::<_, String>(0))?
                    .filter_map(|row| match row {
                        Ok(key) if accepted.contains(&key) => Some(Ok(key)),
                        Ok(_) => None,
                        Err(error) => Some(Err(error)),
                    })
                    .collect::<Result<std::collections::BTreeSet<_>, _>>()
                    .map(|keys| keys.into_iter().collect())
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

    /// The participants given a different secret for this room.
    pub fn differing_members(&self, room: &str) -> Result<Vec<String>, String> {
        self.conn
            .prepare_cached(
                "SELECT k.member FROM room_checks k
                JOIN room_participants p ON p.room = k.room AND p.key = k.member
                WHERE k.room = ?1 AND k.differs = 1 AND p.removed = 0 ORDER BY k.member",
            )
            .and_then(|mut stmt| stmt.query_map([room], |row| row.get(0))?.collect())
            .map_err(|_| UNREADABLE.into())
    }
}

#[cfg(test)]
#[path = "room_checks_tests.rs"]
mod tests;
