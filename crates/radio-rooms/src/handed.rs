//! What the moderators of a shared room's own network did there, on a computer that has the room through
//! the linked one. Such a computer can't keep that network's records, so it keeps what the room's home
//! handed it beside its copy, and both go together. The records are checked before they come here.
use super::*;

/// The most hides by one signer kept here, and as many mutes, over all rooms of one home. A home can hand the
/// same records over for each of its rooms, and so takes no place from what another's hands over.
pub const HANDED_PER_SIGNER: i64 = 1_000;
/// The most of both kept of the rooms of one home.
pub const HANDED_MAX: i64 = 20_000;

pub(super) const SCHEMA: &str = "
    CREATE TABLE room_acts (
        room TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
        id TEXT NOT NULL CHECK (length(id) = 64 AND id NOT GLOB '*[^0-9a-f]*'),
        name TEXT NOT NULL CHECK (length(name) = 64 AND name NOT GLOB '*[^0-9a-f]*'),
        signer TEXT NOT NULL CHECK (length(signer) = 64 AND signer NOT GLOB '*[^0-9a-f]*'),
        seq INTEGER CHECK (seq >= 1),
        message TEXT,
        subject TEXT,
        after INTEGER CHECK (after >= 0),
        undone INTEGER NOT NULL DEFAULT 0 CHECK (undone IN (0, 1)),
        PRIMARY KEY (room, id),
        CHECK ((seq IS NULL) = (message IS NULL)),
        CHECK ((subject IS NULL) = (after IS NULL)),
        CHECK ((seq IS NULL) <> (subject IS NULL))
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX room_acts_hidden ON room_acts (room, seq);
    CREATE INDEX room_acts_signer ON room_acts (signer);
";

/// What a record does in the room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandedAct {
    /// Hides the message `seq` while its hash is this one.
    Hide { seq: u64, message: String },
    /// Leaves out what `subject` wrote after this number.
    Mute { subject: String, after: u64 },
}

/// One record of the room's own network, as this computer keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handed {
    pub id: String,
    pub signer: String,
    pub act: HandedAct,
}

/// A mute that stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandedMute {
    pub subject: String,
    pub signer: String,
    pub after: u64,
}

impl RoomStore {
    /// Whether this computer has `room` from `home_key` through `network`, the linked one, and not the
    /// room's own.
    pub fn takes_handed(&self, network: &str, home_key: &str, room: &str) -> Result<bool, String> {
        self.conn
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM rooms JOIN room_cache ON room_cache.room = rooms.id
                WHERE rooms.id = ?1 AND network = ?2 AND theirs = 1 AND home_key = ?3)",
            )
            .and_then(|mut stmt| stmt.query_row(params![room, network, home_key], |row| row.get(0)))
            .map_err(|_| UNREADABLE.into())
    }

    /// What the records kept here call the room; none before the first came.
    pub fn handed_name(&self, room: &str) -> Result<Option<String>, String> {
        self.conn
            .prepare_cached("SELECT name FROM room_acts WHERE room = ?1 LIMIT 1")
            .and_then(|mut stmt| stmt.query_row([room], |row| row.get(0)).optional())
            .map_err(|_| UNREADABLE.into())
    }

    /// Whether this computer keeps the record `id` of the room, undone or not.
    pub fn knows_handed(&self, room: &str, id: &str) -> Result<bool, String> {
        self.conn
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM room_acts WHERE room = ?1 AND id = ?2)")
            .and_then(|mut stmt| stmt.query_row([room, id], |row| row.get(0)))
            .map_err(|_| UNREADABLE.into())
    }

    /// Keeps `acts`, which call the room `name`, and marks those that `undone` names. What is past a
    /// signer's bound or the home's is left out, and one known stays as it was, undone or not.
    pub fn keep_handed(
        &mut self,
        room: &str,
        name: &str,
        acts: &[Handed],
        undone: &[String],
    ) -> Result<(), String> {
        let seen = |conn: &Connection, id: &str| {
            conn.prepare_cached("SELECT undone FROM room_acts WHERE room = ?1 AND id = ?2")
                .and_then(|mut stmt| {
                    stmt.query_row([room, id], |row| row.get::<_, bool>(0))
                        .optional()
                })
                .map_err(|_| UNREADABLE)
        };
        // Asked first on a plain read, so what is known never takes the write lock.
        let mut news = false;
        for act in acts {
            news |= seen(&self.conn, &act.id)?.is_none();
        }
        for id in undone {
            news |= seen(&self.conn, id)? == Some(false);
        }
        if !news {
            return Ok(());
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        let home: String = tx
            .query_row(
                "SELECT home_key FROM room_cache WHERE room = ?1",
                [room],
                |row| row.get(0),
            )
            .map_err(|_| UNREADABLE)?;
        let count = |sql: &str, of: &[&str]| {
            tx.prepare_cached(sql)
                .and_then(|mut stmt| {
                    stmt.query_row(rusqlite::params_from_iter(of), |row| row.get::<_, i64>(0))
                })
                .map_err(|_| UNREADABLE)
        };
        let mut left = HANDED_MAX
            - count(
                "SELECT count(*) FROM room_cache c JOIN room_acts a ON a.room = c.room
                WHERE c.home_key = ?1",
                &[&home],
            )?;
        for Handed { id, signer, act } in acts {
            if left <= 0 {
                break;
            }
            if seen(&tx, id)?.is_some() {
                continue;
            }
            let (seq, message, subject, after, by_signer) = match act {
                HandedAct::Hide { seq, message } => (
                    Some(*seq as i64),
                    Some(message),
                    None,
                    None,
                    "SELECT count(*) FROM room_acts a JOIN room_cache c ON c.room = a.room
                    WHERE c.home_key = ?1 AND signer = ?2 AND seq IS NOT NULL",
                ),
                HandedAct::Mute { subject, after } => (
                    None,
                    None,
                    Some(subject),
                    Some(*after as i64),
                    "SELECT count(*) FROM room_acts a JOIN room_cache c ON c.room = a.room
                    WHERE c.home_key = ?1 AND signer = ?2 AND seq IS NULL",
                ),
            };
            if count(by_signer, &[&home, signer])? >= HANDED_PER_SIGNER {
                continue;
            }
            tx.prepare_cached(
                "INSERT INTO room_acts (room, id, name, signer, seq, message, subject, after)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )
            .and_then(|mut stmt| {
                stmt.execute(params![
                    room, id, name, signer, seq, message, subject, after
                ])
            })
            .map_err(|_| UNWRITABLE)?;
            left -= 1;
        }
        for id in undone {
            tx.prepare_cached("UPDATE room_acts SET undone = 1 WHERE room = ?1 AND id = ?2")
                .and_then(|mut stmt| stmt.execute([room, id]))
                .map_err(|_| UNWRITABLE)?;
        }
        tx.commit().map_err(|_| UNWRITABLE.into())
    }

    /// Which of these numbers have a standing hide, whatever its message hash; all of the room's for none.
    pub fn handed_numbers(&self, room: &str, seqs: Option<&[u64]>) -> Result<Vec<u64>, String> {
        let mut numbers: Vec<u64> = self
            .conn
            .prepare_cached(
                "SELECT DISTINCT seq FROM room_acts
                WHERE room = ?1 AND seq IS NOT NULL AND undone = 0 ORDER BY seq",
            )
            .and_then(|mut stmt| {
                stmt.query_map([room], |row| row.get::<_, i64>(0))?
                    .map(|seq| u64::try_from(seq?).map_err(|_| rusqlite::Error::InvalidQuery))
                    .collect()
            })
            .map_err(|_| UNREADABLE)?;
        if let Some(seqs) = seqs {
            numbers.retain(|number| seqs.contains(number));
        }
        Ok(numbers)
    }

    /// Whether a standing hide names this exact message under this number.
    pub fn handed_hides(&self, room: &str, seq: u64, message: &str) -> Result<bool, String> {
        self.conn
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM room_acts
                WHERE room = ?1 AND seq = ?2 AND message = ?3 AND undone = 0)",
            )
            .and_then(|mut stmt| {
                let seq = i64::try_from(seq).unwrap_or(i64::MAX);
                stmt.query_row(params![room, seq, message], |row| row.get(0))
            })
            .map_err(|_| UNREADABLE.into())
    }

    /// The mutes that stand in the room, whoever they are of.
    pub fn handed_mutes(&self, room: &str) -> Result<Vec<HandedMute>, String> {
        self.conn
            .prepare_cached(
                "SELECT subject, signer, after FROM room_acts
                WHERE room = ?1 AND subject IS NOT NULL AND undone = 0 ORDER BY subject, after",
            )
            .and_then(|mut stmt| {
                stmt.query_map([room], |row| {
                    Ok(HandedMute {
                        subject: row.get(0)?,
                        signer: row.get(1)?,
                        after: u64::try_from(row.get::<_, i64>(2)?)
                            .map_err(|_| rusqlite::Error::InvalidQuery)?,
                    })
                })?
                .collect()
            })
            .map_err(|_| UNREADABLE.into())
    }

    /// Who may be owed the records of each room homed here that belongs to another network and is shared
    /// with the one of this link: the participants who hold the room with everyone in it and
    /// its secret, by room, with how many have had a place in it.
    pub fn handed_to<'a>(
        &self,
        over: impl Into<Over<'a>>,
        home: &str,
    ) -> Result<Vec<(String, String, usize)>, String> {
        let over = over.into();
        self.conn
            .prepare_cached(
                "SELECT r.id, p.key, s.participants FROM rooms r
                JOIN room_participants p ON p.room = r.id AND p.removed = 0
                JOIN room_pushes s ON s.room = r.id AND s.member = p.key AND s.secret = 1
                    AND s.participants = (SELECT MAX(position) + 1 FROM room_participants WHERE room = r.id)
                WHERE r.shared_with = ?1 AND r.home = ?2 AND instr(?3, r.network) > 0
                    AND NOT EXISTS(SELECT 1 FROM room_cache WHERE room = r.id)
                ORDER BY r.id, p.key",
            )
            .and_then(|mut stmt| {
                stmt.query_map(params![over.network, home, over.linked()], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get::<_, i64>(2)? as usize))
                })?
                .collect()
            })
            .map_err(|_| UNREADABLE.into())
    }
}

#[cfg(test)]
#[path = "handed_tests.rs"]
mod tests;
