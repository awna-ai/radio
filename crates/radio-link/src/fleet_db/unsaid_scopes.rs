//! The networks this computer joined whose scope the person hasn't said yet, kept in its index. The
//! scope such a network has meanwhile is Radio's choice, not the person's, so it makes no link count.
use super::*;

pub(super) const SCHEMA_40: &str = "
CREATE TABLE IF NOT EXISTS unsaid_scopes (
    id TEXT PRIMARY KEY CHECK (length(id) = 64 AND id NOT GLOB '*[^0-9a-f]*')
) STRICT, WITHOUT ROWID;
";

impl FleetDb {
    /// Whether this computer joined the network `id` and the person hasn't said its scope since.
    pub fn scope_unsaid(&self, id: &str) -> Result<bool, &'static str> {
        unsaid(&self.conn, id)
    }
}

pub(super) fn unsaid(conn: &Connection, id: &str) -> Result<bool, &'static str> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM unsaid_scopes WHERE id = ?1)",
        [id],
        |row| row.get(0),
    )
    .map_err(|_| READ)
}

pub(super) fn wait(tx: &Transaction<'_>, id: &str) -> Result<(), &'static str> {
    tx.execute("INSERT OR IGNORE INTO unsaid_scopes (id) VALUES (?1)", [id])
        .map(drop)
        .map_err(|_| WRITE)
}

/// The person said it, or the network is no longer in the index.
pub(super) fn settle(tx: &Transaction<'_>, id: &str) -> Result<(), &'static str> {
    tx.execute("DELETE FROM unsaid_scopes WHERE id = ?1", [id])
        .map(drop)
        .map_err(|_| WRITE)
}
