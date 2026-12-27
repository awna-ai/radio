//! The participants this computer's person blocked in the network's rooms. The rows change only what
//! this computer answers its own apps: no record, frame or push is made from them, and the network's
//! links and membership never ask them. A blocked computer (`State::Blocked`) is another thing.
use super::*;

/// The most participants one computer blocks in a network, as many as a room holds.
pub const BLOCKED_PARTICIPANTS_MAX: i64 = 1_000;

impl FleetDb {
    /// The keys of the participants blocked here, in key order.
    pub fn blocked_participants(&self) -> Result<Vec<String>, &'static str> {
        self.conn
            .prepare("SELECT key FROM blocked_participants ORDER BY key")
            .and_then(|mut stmt| stmt.query_map([], |row| row.get(0))?.collect())
            .map_err(|_| READ)
    }

    /// Blocks a participant's key or, with `on` false, stops blocking it. Doing either again
    /// changes nothing. The key need not be a computer this store knows: one that left may still
    /// have messages in a room.
    pub fn block_participant(&mut self, key: &str, on: bool) -> Result<(), &'static str> {
        fleet::public_key(key).ok_or("not a computer key")?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        if on {
            if moderation::stored_own_key(&tx)?.as_deref() == Some(key) {
                return Err("this computer can't block itself");
            }
            let others: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM blocked_participants WHERE key <> ?1",
                    [key],
                    |row| row.get(0),
                )
                .map_err(|_| READ)?;
            if others >= BLOCKED_PARTICIPANTS_MAX {
                return Err("too many blocked participants");
            }
            tx.execute(
                "INSERT OR IGNORE INTO blocked_participants (key) VALUES (?1)",
                [key],
            )
            .map_err(|_| WRITE)?;
        } else {
            tx.execute("DELETE FROM blocked_participants WHERE key = ?1", [key])
                .map_err(|_| WRITE)?;
        }
        tx.commit().map_err(|_| WRITE)
    }
}
