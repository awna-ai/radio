//! The person's marks of networks this computer isn't in, kept in its index. A network links with
//! one of them, or was asked to, and whether that link counts here needs a mark of both.
use super::*;

/// One mark of a network, whichever networks here it links with: with two, it could count beside an
/// internal one and an external one. `entry` is what a founder signs for it (`FleetBody::link_entry`),
/// so another founder of it has no mark until the person makes one, which ends this one.
pub(super) const SCHEMA_38: &str = "
CREATE TABLE IF NOT EXISTS link_marks (
    network TEXT PRIMARY KEY CHECK (length(network) = 64 AND network NOT GLOB '*[^0-9a-f]*'),
    entry TEXT NOT NULL CHECK (length(entry) = 64 AND entry NOT GLOB '*[^0-9a-f]*'),
    scope TEXT NOT NULL CHECK (scope IN ('internal', 'external'))
) STRICT;
";

/// The most marks kept, more than the 64 links that 8 networks of 8 links each can have. The oldest
/// goes first, and a link whose mark went doesn't count.
pub const LINK_MARKS_MAX: usize = 100;
const OWN_MARK: &str = "this computer has that network in its own list, and its mark there counts";

impl FleetDb {
    /// The person's mark of the network `id` under the exact founder `entry` is for. None for one this
    /// computer is in, whose own mark is the only one that counts, and for a personal network it left.
    pub fn link_mark(&self, id: &str, entry: &str) -> Result<Option<Scope>, &'static str> {
        Ok(match refused(&self.conn, id)? {
            Some(_) => None,
            None => load(&self.conn, id)?.and_then(|(of, scope)| (of == entry).then_some(scope)),
        })
    }

    /// The person's mark of the network `id`, whichever founder of it they marked: what this computer
    /// takes it for, and never whether a link with it counts.
    pub fn link_mark_of(&self, id: &str) -> Result<Option<Scope>, &'static str> {
        Ok(match refused(&self.conn, id)? {
            Some(_) => None,
            None => load(&self.conn, id)?.map(|(_, scope)| scope),
        })
    }

    /// Checks what `set_link_mark` would refuse, changing nothing, and answers the mark that goes: its
    /// entry, which may be another one, and its scope.
    pub fn check_link_mark(
        &self,
        id: &str,
        entry: &str,
        scope: Scope,
    ) -> Result<Option<(String, Scope)>, &'static str> {
        check(&self.conn, id, entry, scope)?;
        load(&self.conn, id)
    }

    /// Marks the network `id` under the founder `entry` is for, in place of any mark it has.
    pub fn set_link_mark(
        &mut self,
        id: &str,
        entry: &str,
        scope: Scope,
    ) -> Result<(), &'static str> {
        let tx = write(&mut self.conn)?;
        check(&tx, id, entry, scope)?;
        // A replaced row is a new one, so the newest marks have the highest rowids.
        tx.execute(
            "INSERT OR REPLACE INTO link_marks (network, entry, scope) VALUES (?1, ?2, ?3)",
            params![id, entry, scope.as_str()],
        )
        .and_then(|_| {
            tx.execute(
                "DELETE FROM link_marks WHERE rowid NOT IN
                    (SELECT rowid FROM link_marks ORDER BY rowid DESC LIMIT ?1)",
                [LINK_MARKS_MAX as i64],
            )
        })
        .map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)
    }
}

/// Drops the mark of a network this computer comes to be in: should it leave, the person is asked
/// again, so an older mark never outlives the one they made of it as a member.
pub(super) fn joined(tx: &Transaction<'_>, id: &str) -> Result<(), &'static str> {
    tx.execute("DELETE FROM link_marks WHERE network = ?1", [id])
        .map(drop)
        .map_err(|_| WRITE)
}

/// Whether the person marked the network `id` external from outside it, under whichever founder.
pub(super) fn external(conn: &Connection, id: &str) -> Result<bool, &'static str> {
    Ok(load(conn, id)?.is_some_and(|(_, scope)| scope == Scope::External))
}

fn check(conn: &Connection, id: &str, entry: &str, scope: Scope) -> Result<(), &'static str> {
    if scope == Scope::Personal {
        return Err("a network's scope is internal or external");
    }
    if !wire::hex64(id) {
        return Err("not a network id");
    }
    if !wire::hex64(entry) {
        return Err("not a link");
    }
    refused(conn, id)?.map_or(Ok(()), Err)
}

/// Why the network `id` takes no mark here.
fn refused(conn: &Connection, id: &str) -> Result<Option<&'static str>, &'static str> {
    // The rooms of a personal network stay here under its id, which anyone can sign a record under.
    if left_personal(conn, id)?.is_some() {
        return Ok(Some(WAS_PERSONAL));
    }
    let listed: bool = conn
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM networks WHERE id = ?1 AND state != 'left'
                UNION ALL SELECT 1 FROM later_personal WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )
        .map_err(|_| READ)?;
    Ok(listed.then_some(OWN_MARK))
}

fn load(conn: &Connection, id: &str) -> Result<Option<(String, Scope)>, &'static str> {
    let mark: Option<(String, String)> = conn
        .query_row(
            "SELECT entry, scope FROM link_marks WHERE network = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|_| READ)?;
    mark.map(|(entry, scope)| Ok((entry, Scope::parse(&scope)?)))
        .transpose()
}
