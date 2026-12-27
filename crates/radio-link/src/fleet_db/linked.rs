//! The networks a network links with. A link is two entries, one in each network's own record,
//! signed by its founder: it stands only while each record names the other. This store keeps the
//! other network's newest record beside each entry. Whether a link counts on this computer is also
//! up to its own marks of the two networks, which this store doesn't hold.
use super::*;

/// The most networks one network links with, as `FleetRecord::verify` counts them.
const LINKS_MAX: usize = 8;
const NOT_LINKED: &str = "the network isn't linked with that one";
// An older Radio joins no personal network whose record names a link.
const PERSONAL: &str = "the personal network can't be linked yet";
const NOT_FOUNDER_SIGNED: &str = "that record isn't signed by its network's founder";

/// One network this store's network links with, as its founder signed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedNetwork {
    /// The other network's `FleetBody::link_entry`, as it was when it was signed.
    pub entry: String,
    /// The newest record this computer has of the other network; none until one reaches it.
    pub record: Option<FleetRecord>,
    /// Whether that record names this network too, under the founder the entry was signed for, so
    /// the link stands.
    pub agreed: bool,
}

impl FleetDb {
    /// Signs an entry for `other` into this network's record. The same entry again only keeps the
    /// newer record of the two. A network known here to have a new founder is linked again under
    /// that one, in place of the old entry; under any other it must be unlinked first, because a
    /// record alone doesn't show that its founder has a right to the id.
    pub fn link_network(
        &mut self,
        key: &iroh::SecretKey,
        other: &FleetRecord,
    ) -> Result<FleetRecord, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let current = load_fleet(&tx)?.ok_or("not in a fleet")?;
        if !network_store(&tx)? {
            return Err(PERSONAL);
        }
        if key.public().to_string() != current.body.founder {
            return Err(NOT_THE_FOUNDER);
        }
        if other.body.id == current.body.id {
            return Err("a network can't be linked with itself");
        }
        founder_signed(other)?;
        let entry = other.body.link_entry();
        let mut stale = None;
        let mut unknown = false;
        for signed in &current.body.links {
            match load_linked(&tx, signed)? {
                Some(held) if held.body.id == other.body.id => {
                    if held.body.link_entry() != entry {
                        return Err(
                            "that network is linked here under another founder; unlink it first",
                        );
                    }
                    stale = Some(signed.clone());
                }
                Some(_) => {}
                None => unknown = true,
            }
        }
        let record = if current.body.links.contains(&entry) {
            current
        } else {
            // It may be this same network, under a founder it no longer has.
            if unknown {
                return Err(
                    "a network linked before isn't known on this computer; unlink it first",
                );
            }
            let record = next_founder_record(&tx, key, 1, |body| {
                body.links.retain(|signed| Some(signed) != stale.as_ref());
                if body.links.len() >= LINKS_MAX {
                    return Err("too many linked networks; at most 8");
                }
                body.links.push(entry.clone());
                Ok(())
            })?;
            write_fleet_record(&tx, &record)?;
            record
        };
        keep_linked(&tx, &entry, other)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(record)
    }

    /// Signs the record without `entry`. It names the entry, not a network's id, because a computer
    /// may have the entry with no record of the network it is for.
    pub fn unlink_network(
        &mut self,
        key: &iroh::SecretKey,
        entry: &str,
    ) -> Result<FleetRecord, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let record = next_founder_record(&tx, key, 1, |body| {
            let at = body.links.iter().position(|held| held == entry);
            body.links.remove(at.ok_or(NOT_LINKED)?);
            Ok(())
        })?;
        write_fleet_record(&tx, &record)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(record)
    }

    /// Keeps a record of a linked network, whoever passed it on: its founder's signature and this
    /// network's own entry vouch for it. One that names a new founder, signed by the recovery key the
    /// entry was signed for, ends the link. False when the one held is at least as new, so an old
    /// record never brings back a link the other network ended.
    pub fn apply_linked_record(&mut self, other: &FleetRecord) -> Result<bool, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let current = load_fleet(&tx)?.ok_or("not in a fleet")?;
        if !network_store(&tx)? {
            return Err(PERSONAL);
        }
        let entry = other.body.link_entry();
        let kept = if current.body.links.contains(&entry) {
            founder_signed(other)?;
            keep_linked(&tx, &entry, other)?
        } else {
            let (entry, epoch) = recovered_from(&tx, &current, other)?.ok_or(NOT_LINKED)?;
            other.verify()?;
            // Only a new epoch names a new founder, as `fleet::accept` has it.
            other.body.epoch > epoch && keep_linked(&tx, &entry, other)?
        };
        tx.commit().map_err(|_| WRITE)?;
        Ok(kept)
    }

    /// The networks this one links with, in the order its founder signed them.
    pub fn linked_networks(&self) -> Result<Vec<LinkedNetwork>, &'static str> {
        let tx = self.conn.unchecked_transaction().map_err(|_| READ)?;
        let Some(current) = load_fleet(&tx)? else {
            return Ok(vec![]);
        };
        let own = current.body.link_entry();
        current
            .body
            .links
            .iter()
            .map(|entry| {
                let record = load_linked(&tx, entry)?;
                Ok(LinkedNetwork {
                    entry: entry.clone(),
                    agreed: record.as_ref().is_some_and(|other| {
                        other.body.link_entry() == *entry && other.body.links.contains(&own)
                    }),
                    record,
                })
            })
            .collect()
    }
}

/// The recovery key may name a new founder, but it may not link.
fn founder_signed(other: &FleetRecord) -> Result<(), &'static str> {
    if other.signer != fleet::Signer::Founder {
        return Err(NOT_FOUNDER_SIGNED);
    }
    other.verify()
}

/// The entry of the linked network that `other` names a new founder of, and the epoch of the record
/// held for it. Only a recovery-signed record can: anyone may write that network's recovery key into
/// a record of their own.
fn recovered_from(
    conn: &Connection,
    current: &FleetRecord,
    other: &FleetRecord,
) -> Result<Option<(String, u64)>, &'static str> {
    if other.signer != fleet::Signer::Recovery {
        return Ok(None);
    }
    for entry in &current.body.links {
        if let Some(held) = load_linked(conn, entry)?
            && held.body.id == other.body.id
            && held.body.recovery == other.body.recovery
        {
            return Ok(Some((entry.clone(), held.body.epoch)));
        }
    }
    Ok(None)
}

fn load_linked(conn: &Connection, entry: &str) -> Result<Option<FleetRecord>, &'static str> {
    let Some(text) = conn
        .query_row(
            "SELECT record FROM linked_networks WHERE entry = ?1",
            [entry],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|_| READ)?
    else {
        return Ok(None);
    };
    let record: FleetRecord = serde_json::from_str(&text).map_err(|_| READ)?;
    record.verify().map_err(|_| READ)?;
    Ok(Some(record))
}

/// Keeps a verified record under its entry unless the one held is at least as new.
fn keep_linked(conn: &Connection, entry: &str, other: &FleetRecord) -> Result<bool, &'static str> {
    let newer = |held: &FleetRecord| {
        (other.body.epoch, other.body.version) > (held.body.epoch, held.body.version)
    };
    if load_linked(conn, entry)?.is_some_and(|held| !newer(&held)) {
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO linked_networks (entry, record) VALUES (?1, ?2)
         ON CONFLICT(entry) DO UPDATE SET record = excluded.record",
        params![entry, serde_json::to_string(other).map_err(|_| WRITE)?],
    )
    .map_err(|_| WRITE)?;
    Ok(true)
}

/// Drops what is kept of the networks `record` no longer links with.
pub(super) fn drop_unlinked(conn: &Connection, record: &FleetRecord) -> Result<(), &'static str> {
    let links = serde_json::to_string(&record.body.links).map_err(|_| WRITE)?;
    conn.execute(
        "DELETE FROM linked_networks WHERE entry NOT IN (SELECT value FROM json_each(?1))",
        [links],
    )
    .map_err(|_| WRITE)?;
    Ok(())
}
