//! How much room one network's rooms take on this computer.
//!
//! Each room's row keeps its size, about what the store's file holds for it: a fixed amount for the
//! room and its status, for each participant and for each message, and a page of four kilobytes for
//! each one a message of more than 512 bytes may spill into. A network's size is its rooms' together.
//! Triggers keep both, whatever writes or removes the rows.
use super::*;

/// The refusal for a write into a network whose rooms take all the space they may here.
pub const ROOMS_FULL: &str = "that network's rooms are full on this computer";

/// The most space one network's rooms may take on this computer, in bytes. The last write or push
/// may pass it by its own size.
const SPACE: i64 = 1 << 30;

macro_rules! message_size {
    ($row:literal) => {
        concat!(
            "(1024 + (octet_length(",
            $row,
            ".body) + octet_length(",
            $row,
            ".author) + octet_length(",
            $row,
            ".author_host) + 3583) / 4096 * 4096)"
        )
    };
}

/// The migration that sizes every room.
pub(super) const SIZES: &str = concat!(
    "
    ALTER TABLE rooms ADD COLUMN size INTEGER NOT NULL DEFAULT 16384;
    UPDATE rooms SET size = size
        + 512 * (SELECT COUNT(*) FROM room_participants WHERE room = rooms.id)
        + (SELECT COALESCE(SUM(",
    message_size!("messages"),
    "), 0) FROM messages WHERE room = rooms.id);
    CREATE TABLE network_space (network TEXT PRIMARY KEY, size INTEGER NOT NULL) STRICT, WITHOUT ROWID;
    INSERT INTO network_space SELECT network, SUM(size) FROM rooms GROUP BY network;
    CREATE TRIGGER room_added AFTER INSERT ON rooms BEGIN
        INSERT INTO network_space VALUES (NEW.network, NEW.size)
            ON CONFLICT (network) DO UPDATE SET size = size + excluded.size;
    END;
    CREATE TRIGGER room_removed AFTER DELETE ON rooms BEGIN
        UPDATE network_space SET size = size - OLD.size WHERE network = OLD.network;
    END;
    CREATE TRIGGER room_resized AFTER UPDATE OF size ON rooms BEGIN
        UPDATE network_space SET size = size + NEW.size - OLD.size WHERE network = NEW.network;
    END;
    CREATE TRIGGER message_added AFTER INSERT ON messages BEGIN
        UPDATE rooms SET size = size + ",
    message_size!("NEW"),
    " WHERE id = NEW.room;
    END;
    CREATE TRIGGER message_removed AFTER DELETE ON messages BEGIN
        UPDATE rooms SET size = size - ",
    message_size!("OLD"),
    " WHERE id = OLD.room;
    END;
    CREATE TRIGGER participant_added AFTER INSERT ON room_participants BEGIN
        UPDATE rooms SET size = size + 512 WHERE id = NEW.room;
    END;
    CREATE TRIGGER participant_removed AFTER DELETE ON room_participants BEGIN
        UPDATE rooms SET size = size - 512 WHERE id = OLD.room;
    END;
"
);

fn is_full(conn: &Connection, network: &str) -> Result<bool, String> {
    conn.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM network_space WHERE network = ?1 AND size >= ?2)",
    )
    .and_then(|mut stmt| stmt.query_row(params![network, SPACE], |row| row.get(0)))
    .map_err(|_| UNREADABLE.into())
}

/// Refuses a new message or room of a network whose rooms are full here.
pub(super) fn require_space(conn: &Connection, network: &str) -> Result<(), String> {
    if is_full(conn, network)? {
        Err(ROOMS_FULL.into())
    } else {
        Ok(())
    }
}

impl RoomStore {
    /// Whether a network's rooms take all the space they may here.
    pub fn network_full(&self, network: &str) -> Result<bool, String> {
        is_full(&self.conn, network)
    }

    /// Refuses a new message by this computer into a network whose rooms are full here.
    pub fn require_space(&self, network: &str) -> Result<(), String> {
        require_space(&self.conn, network)
    }
}

#[cfg(test)]
#[path = "space_tests.rs"]
pub(in crate::store) mod tests;
