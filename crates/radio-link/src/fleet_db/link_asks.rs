//! Asking another network to link, and answering. The ask goes over the other network's own link,
//! from a member of it that founded the asking network, and waits in its founder's store. The
//! asking founder's store keeps the ask too: only while it is there does agreeing link the two.
use super::linked::{founded, link, linkable, not_overtaken, replaced};
use super::moderation::{accepted, stored_own_key};
use super::*;
use crate::link_ask::{LinkAsk, LinkAskBody, sign_ask};

/// `ended` is the record that named the linked network a new founder, beside the one its entry is
/// for. An earlier version, in no release, kept it alone, which can't be read now: such a row goes, and with
/// it what this computer knew of the recovery, until a member shows it again. An ask is kept with the
/// entry of the network whose store it is in, and goes when a new founder changes that: the ask was
/// made by, or to, the one before.
pub(super) const SCHEMA_35: &str = "
ALTER TABLE linked_networks ADD COLUMN ended TEXT;
DELETE FROM linked_networks WHERE json_extract(record, '$.signer') = 'recovery';
CREATE TABLE IF NOT EXISTS link_asks (
    member TEXT NOT NULL CHECK (length(member) = 64),
    network TEXT NOT NULL CHECK (length(network) = 64),
    entry TEXT NOT NULL,
    ask TEXT NOT NULL,
    PRIMARY KEY (member, network)
) STRICT;
CREATE TABLE IF NOT EXISTS open_link_asks (
    network TEXT PRIMARY KEY CHECK (length(network) = 64),
    entry TEXT NOT NULL,
    ask TEXT NOT NULL
) STRICT;
";

/// The most asks that wait for one network's founder.
pub const LINK_ASKS_MAX: usize = 64;
/// The most of them from one member, who may have founded several networks.
pub const LINK_ASKS_PER_MEMBER: usize = 4;
/// The most asks a founder has open, as many as the networks one network links with.
pub const OPEN_LINK_ASKS_MAX: usize = 8;
const NOT_ASKED: &str = "that network didn't ask to link";

impl FleetDb {
    /// Checks what `ask_to_link` would refuse, signing nothing.
    pub fn check_ask_to_link(
        &self,
        key: &iroh::SecretKey,
        other: &FleetRecord,
    ) -> Result<(), &'static str> {
        may_ask(&self.conn, key, other).map(drop)
    }

    /// Checks what `agree_to_link` would refuse of an `ask` that waits here, signing nothing.
    pub fn check_agree_to_link(
        &self,
        key: &iroh::SecretKey,
        ask: &LinkAsk,
    ) -> Result<(), &'static str> {
        let current = founded(&self.conn, key)?;
        replaced(&self.conn, &current, &ask.body.record).map(drop)
    }

    /// Signs an ask to link this network with `other`, which this computer is a member of under the
    /// key `member`, and keeps it open. Asking again replaces the ask. After a recovery the founder
    /// signs a record of its own first: the other side takes none signed by the recovery key.
    pub fn ask_to_link(
        &mut self,
        key: &iroh::SecretKey,
        member: &iroh::EndpointId,
        other: &FleetRecord,
    ) -> Result<LinkAsk, &'static str> {
        let tx = write(&mut self.conn)?;
        let current = may_ask(&tx, key, other)?;
        let record = if current.signer == fleet::Signer::Founder {
            current
        } else {
            let record = next_founder_record(&tx, key, 1, |_| Ok(()))?;
            write_fleet_record(&tx, &record)?;
            record
        };
        let entry = record.body.link_entry();
        let body = LinkAskBody {
            from: member.to_string(),
            to: other.body.link_entry(),
            record,
        };
        let ask = sign_ask(body, key);
        tx.execute(
            "INSERT OR REPLACE INTO open_link_asks (network, entry, ask) VALUES (?1, ?2, ?3)",
            params![other.body.id, entry, text(&ask)?],
        )
        .map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(ask)
    }

    /// The asks this founder has open, each with the id of the network it asked.
    pub fn open_link_asks(&self) -> Result<Vec<(String, LinkAsk)>, &'static str> {
        asks(
            &self.conn,
            "SELECT network, ask FROM open_link_asks ORDER BY rowid",
        )
    }

    /// Closes this founder's ask to `network`, so an answer to it links nothing. False when none is
    /// open. The other founder is told apart from this, and may be off.
    pub fn close_link_ask(
        &mut self,
        key: &iroh::SecretKey,
        network: &str,
    ) -> Result<bool, &'static str> {
        let tx = write(&mut self.conn)?;
        founded(&tx, key)?;
        let closed = close(&tx, network)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(closed)
    }

    /// Signs this founder's entry for `other` when that network's newest record here, signed by the
    /// founder that was asked, names this one, and the ask is still open; the ask then closes. None
    /// when there is nothing to sign yet.
    pub fn settle_link_ask(
        &mut self,
        key: &iroh::SecretKey,
        other: &FleetRecord,
    ) -> Result<Option<FleetRecord>, &'static str> {
        let tx = write(&mut self.conn)?;
        let current = founded(&tx, key)?;
        let open: Option<LinkAsk> = one(
            &tx,
            "SELECT ask FROM open_link_asks WHERE network = ?1",
            [&other.body.id],
        )?;
        let agreed = open.is_some_and(|ask| ask.body.to == other.body.link_entry())
            && other.body.links.contains(&current.body.link_entry());
        if !agreed {
            return Ok(None);
        }
        let record = link(&tx, key, other)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(Some(record))
    }

    /// Keeps an ask that `from`, a member, handed this network's founder; one it made before for the
    /// same network goes. False when it waits here already. `from` is the key the link
    /// authenticated, never one read from a message.
    pub fn take_link_ask(
        &mut self,
        ask: &LinkAsk,
        from: &iroh::EndpointId,
    ) -> Result<bool, &'static str> {
        let body = &ask.body;
        let other = &body.record.body;
        let fits = |conn: &Connection| {
            let current = linkable(conn)?;
            let own = stored_own_key(conn)?;
            if own.as_ref() != Some(&current.body.founder) {
                return Err("only the network's founder is asked to link");
            }
            if body.from != from.to_string() || !accepted(conn, &body.from, own.as_deref())? {
                return Err("not a member");
            }
            if body.to != current.body.link_entry() || other.id == current.body.id {
                return Err("not an ask to link with this network");
            }
            not_overtaken(conn, &current, &body.record)?;
            let waiting = waiting(conn)?;
            if waiting.contains(ask) {
                return Ok(false);
            }
            let mut mine = 0;
            let mut all = 0;
            for held in &waiting {
                if held.body.from != body.from || held.body.record.body.id != other.id {
                    all += 1;
                    mine += usize::from(held.body.from == body.from);
                }
            }
            if all >= LINK_ASKS_MAX || mine >= LINK_ASKS_PER_MEMBER {
                return Err("too many asks to link are waiting");
            }
            Ok(true)
        };
        // Asked first on a plain read, so what is refused or known never takes the write lock.
        if !fits(&self.conn)? {
            return Ok(false);
        }
        ask.verify()?;
        let tx = write(&mut self.conn)?;
        if !fits(&tx)? {
            return Ok(false);
        }
        tx.execute(
            "INSERT OR REPLACE INTO link_asks (member, network, entry, ask) VALUES (?1, ?2, ?3, ?4)",
            params![body.from, other.id, body.to, text(ask)?],
        )
        .map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(true)
    }

    /// The asks that wait for this founder's answer, the oldest first; none from a computer that is
    /// no longer a member.
    pub fn link_asks(&self) -> Result<Vec<LinkAsk>, &'static str> {
        waiting(&self.conn)
    }

    /// Agrees to a waiting ask: signs the asking network into this one's record, which then goes to
    /// the asker with every other member. The ask is over. `entry` is the `FleetBody::link_entry` of
    /// the record the founder was shown: the asker may have put another in its place meanwhile. The
    /// two founders can compare it: a stolen founder key can ask, and nothing here tells.
    pub fn agree_to_link(
        &mut self,
        key: &iroh::SecretKey,
        from: &str,
        entry: &str,
    ) -> Result<FleetRecord, &'static str> {
        let tx = write(&mut self.conn)?;
        let ask = waiting(&tx)?
            .into_iter()
            .find(|ask| ask.body.from == from && ask.body.record.body.link_entry() == entry)
            .ok_or(NOT_ASKED)?;
        let record = link(&tx, key, &ask.body.record)?;
        drop_ask(&tx, from, &ask.body.record.body.id)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(record)
    }

    /// Declines a waiting ask, which is over. The asker isn't told.
    pub fn decline_link_ask(
        &mut self,
        key: &iroh::SecretKey,
        from: &str,
        network: &str,
    ) -> Result<(), &'static str> {
        let tx = write(&mut self.conn)?;
        founded(&tx, key)?;
        if !drop_ask(&tx, from, network)? {
            return Err(NOT_ASKED);
        }
        tx.commit().map_err(|_| WRITE)
    }

    /// Drops the ask that `from` made for `network` and takes back. False when none waits. `from`
    /// is the key the link authenticated.
    pub fn take_back_link_ask(
        &mut self,
        from: &iroh::EndpointId,
        network: &str,
    ) -> Result<bool, &'static str> {
        drop_ask(&self.conn, &from.to_string(), network)
    }
}

/// This network's record, when its founder may ask `other` to link.
fn may_ask(
    conn: &Connection,
    key: &iroh::SecretKey,
    other: &FleetRecord,
) -> Result<FleetRecord, &'static str> {
    let current = founded(conn, key)?;
    other.verify()?;
    replaced(conn, &current, other)?;
    let open: i64 = conn
        .query_row(
            "SELECT count(*) FROM open_link_asks WHERE network <> ?1",
            [&other.body.id],
            |row| row.get(0),
        )
        .map_err(|_| READ)?;
    if open >= OPEN_LINK_ASKS_MAX as i64 {
        return Err("too many asks to link are open; at most 8");
    }
    Ok(current)
}

/// Asks are few and small, so each answer reads them all.
fn waiting(conn: &Connection) -> Result<Vec<LinkAsk>, &'static str> {
    let own = stored_own_key(conn)?;
    let mut waiting = Vec::new();
    for (member, ask) in asks(conn, "SELECT member, ask FROM link_asks ORDER BY rowid")? {
        if accepted(conn, &member, own.as_deref())? {
            waiting.push(ask);
        }
    }
    Ok(waiting)
}

fn asks(conn: &Connection, sql: &str) -> Result<Vec<(String, LinkAsk)>, &'static str> {
    let rows: Vec<(String, String)> = conn
        .prepare(sql)
        .and_then(|mut stmt| {
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
        })
        .map_err(|_| READ)?;
    rows.into_iter()
        .map(|(of, text)| Ok((of, serde_json::from_str(&text).map_err(|_| READ)?)))
        .collect()
}

fn one(
    conn: &Connection,
    sql: &str,
    of: impl rusqlite::Params,
) -> Result<Option<LinkAsk>, &'static str> {
    conn.query_row(sql, of, |row| row.get::<_, String>(0))
        .optional()
        .map_err(|_| READ)?
        .map(|text| serde_json::from_str(&text).map_err(|_| READ))
        .transpose()
}

/// Closes this founder's ask to the network `entry` is for, when one is open.
pub(super) fn close_for(conn: &Connection, entry: &str) -> Result<(), &'static str> {
    conn.execute(
        "DELETE FROM open_link_asks WHERE json_extract(ask, '$.body.to') = ?1",
        [entry],
    )
    .map(drop)
    .map_err(|_| WRITE)
}

pub(super) fn close(conn: &Connection, network: &str) -> Result<bool, &'static str> {
    conn.execute("DELETE FROM open_link_asks WHERE network = ?1", [network])
        .map(|closed| closed > 0)
        .map_err(|_| WRITE)
}

fn drop_ask(conn: &Connection, member: &str, network: &str) -> Result<bool, &'static str> {
    conn.execute(
        "DELETE FROM link_asks WHERE member = ?1 AND network = ?2",
        [member, network],
    )
    .map(|dropped| dropped > 0)
    .map_err(|_| WRITE)
}

fn text(ask: &LinkAsk) -> Result<String, &'static str> {
    serde_json::to_string(ask).map_err(|_| WRITE)
}

/// Drops the asks made by or to a founder `record` replaced.
pub(super) fn drop_stale(conn: &Connection, record: &FleetRecord) -> Result<(), &'static str> {
    let entry = record.body.link_entry();
    for table in ["link_asks", "open_link_asks"] {
        conn.execute(&format!("DELETE FROM {table} WHERE entry <> ?1"), [&entry])
            .map_err(|_| WRITE)?;
    }
    Ok(())
}

/// Drops what a computer that left asked for, with its other rows.
pub(super) fn forget(conn: &Connection, key: &str) -> Result<(), &'static str> {
    conn.execute("DELETE FROM link_asks WHERE member = ?1", [key])
        .map(drop)
        .map_err(|_| WRITE)
}
