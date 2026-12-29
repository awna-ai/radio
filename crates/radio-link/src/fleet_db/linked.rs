//! The networks a network links with. A link is two entries, one in each network's own record,
//! signed by its founder: it stands only while each record names the other. This store keeps the
//! other network's newest record beside each entry. Whether a link counts on this computer is also
//! up to its own marks of the two networks, which this store doesn't hold.
use super::moderation::network;
use super::*;
use crate::link_ask::LinkedCopy;

/// The most networks one network links with, as `FleetRecord::verify` counts them.
const LINKS_MAX: usize = 8;
const NOT_LINKED: &str = "the network isn't linked with that one";
// An older Radio joins no personal network whose record names a link.
const PERSONAL: &str = "the personal network can't be linked yet";
const OVERTAKEN: &str = "that network has a newer founder than the one who signed this";
const NOT_FOUNDER_SIGNED: &str = "that record isn't signed by its network's founder";

/// One network this store's network links with, as its founder signed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedNetwork {
    /// The other network's `FleetBody::link_entry`, as it was when it was signed.
    pub entry: String,
    /// The newest record this computer has of the other network; none until one reaches it.
    pub record: Option<FleetRecord>,
    /// Whether that record names this network too, under the founder the entry was signed for, so
    /// the link stands. Never while this network has a new founder who has signed nothing yet.
    pub agreed: bool,
}

/// A network that may link with another, for that one's `FleetDb::copy_for`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OtherSide {
    /// The entries in its record.
    pub links: Vec<String>,
    /// Its own `FleetBody::link_entry`, under each founder it had: one who was replaced may be the
    /// one the other network named.
    pub own: Vec<String>,
    /// The newest record it holds from each founder it links with.
    pub held: Vec<FleetRecord>,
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
        let tx = write(&mut self.conn)?;
        let record = link(&tx, key, other)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(record)
    }

    /// Signs the record without `entry`, and closes the ask open for it, which would link the two
    /// again. It names the entry, not a network's id, because a computer may have the entry with no
    /// record of the network it is for.
    pub fn unlink_network(
        &mut self,
        key: &iroh::SecretKey,
        entry: &str,
    ) -> Result<FleetRecord, &'static str> {
        let tx = write(&mut self.conn)?;
        if !founded(&tx, key)?
            .body
            .links
            .iter()
            .any(|held| held == entry)
        {
            return Err(NOT_LINKED);
        }
        // The ask may be to a newer founder than the entry is for. A row that can't be read is no
        // reason to keep the link.
        let held = load(&tx, entry).ok().flatten();
        let network = held.map(|held| held.record.body.id);
        let record = next_founder_record(&tx, key, 1, |body| {
            body.links.retain(|held| held != entry);
            Ok(())
        })?;
        write_fleet_record(&tx, &record)?;
        link_asks::close_for(&tx, entry)?;
        if let Some(network) = network {
            link_asks::close(&tx, &network)?;
        }
        tx.commit().map_err(|_| WRITE)?;
        Ok(record)
    }

    /// Keeps a record of a linked network, whoever passed it on: its founder's signature and this
    /// network's own entry vouch for it. One that names a new founder, signed by the recovery key the
    /// entry was signed for, ends the link. False when the one held is at least as new, so an old
    /// record never brings back a link the other network ended.
    pub fn apply_linked_record(&mut self, other: &FleetRecord) -> Result<bool, &'static str> {
        let tx = write(&mut self.conn)?;
        let current = linkable(&tx)?;
        let kept = if current.body.links.contains(&other.body.link_entry()) {
            founder_signed(other)?;
            keep(&tx, &founders(other))?
        } else {
            let held = recovered_from(&tx, &current, other)?.ok_or(NOT_LINKED)?;
            other.verify()?;
            // Only a new epoch names a new founder, as `fleet::accept` has it.
            other.body.epoch > held.place().epoch
                && keep(
                    &tx,
                    &LinkedCopy {
                        record: held.record,
                        ended: Some(other.clone()),
                    },
                )?
        };
        tx.commit().map_err(|_| WRITE)?;
        Ok(kept)
    }

    /// Keeps a copy of a linked network's record, whoever passed it on, as `apply_linked_record`
    /// does: it needs no earlier record here to end a link, since the copy brings its own.
    pub fn apply_linked(&mut self, copy: &LinkedCopy) -> Result<bool, &'static str> {
        let entry = copy.entry();
        let newer = |conn: &Connection| {
            if !linkable(conn)?.body.links.contains(&entry) {
                return Err(NOT_LINKED);
            }
            Ok(load(conn, &entry)?.is_none_or(|held| copy.place() > held.place()))
        };
        // Asked first on a plain read, so what is refused or known never takes the write lock.
        if !newer(&self.conn)? {
            return Ok(false);
        }
        copy.verify()?;
        let tx = write(&mut self.conn)?;
        if !newer(&tx)? {
            return Ok(false);
        }
        keep(&tx, copy)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(true)
    }

    /// The copy kept for `entry`; none when none has come, or the network has no such entry.
    pub fn linked_copy(&self, entry: &str) -> Result<Option<LinkedCopy>, &'static str> {
        load(&self.conn, entry)
    }

    /// What this network's members show the network `other`, whose store that is: this network's
    /// newest record under the entry `other` has for it and, once the recovery key named a new
    /// founder, that record too. Only what this network's founder agreed to show: a record that names
    /// `other`, or the first one after it that no longer does, which ends the link. What `other` holds
    /// may name it where nothing here does: this computer joined later, or whoever took the founder's
    /// key signed it for `other` alone. A recovery is shown beside any record `other` holds from the
    /// founder it replaced, so that no such record outlives it there. None when there is neither.
    pub fn copy_for(&self, other: &OtherSide) -> Result<Option<LinkedCopy>, &'static str> {
        let id = network(&self.conn)?.body.id;
        let mut chain = self
            .conn
            .prepare("SELECT record FROM fleet_records ORDER BY seq DESC")
            .map_err(|_| READ)?;
        let mut rows = chain.query([]).map_err(|_| READ)?;
        let held = other
            .held
            .iter()
            .find(|held| held.body.id == id && other.links.contains(&held.body.link_entry()));
        let names =
            |record: &FleetRecord| record.body.links.iter().any(|to| other.own.contains(to));
        let mut ended: Option<FleetRecord> = None;
        let mut unlinked: Option<FleetRecord> = None;
        while let Some(row) = rows.next().map_err(|_| READ)? {
            let text: String = row.get(0).map_err(|_| READ)?;
            let record: FleetRecord = serde_json::from_str(&text).map_err(|_| READ)?;
            if record.signer == fleet::Signer::Recovery {
                // All under one entry are of one epoch, which starts with a recovery's record.
                if unlinked.is_some() {
                    break;
                }
                ended = ended.or(Some(record));
            } else if other.links.contains(&record.body.link_entry()) {
                if names(&record) {
                    let record = unlinked.unwrap_or(record);
                    return Ok(Some(LinkedCopy { record, ended }));
                }
                if held.is_some_and(|held| record.body.version <= held.body.version) {
                    break;
                }
                unlinked = Some(record);
            }
        }
        let Some(held) = held else {
            return Ok(None);
        };
        let ended = ended.filter(|ended| {
            ended.body.epoch > held.body.epoch && ended.body.recovery == held.body.recovery
        });
        let record = unlinked.filter(|_| names(held));
        if record.is_none() && ended.is_none() {
            return Ok(None);
        }
        let record = record.unwrap_or_else(|| held.clone());
        Ok(Some(LinkedCopy { record, ended }))
    }

    /// This network, as `copy_for` in the store of one it links with needs to know it.
    pub fn other_side(&self) -> Result<OtherSide, &'static str> {
        let mut own = vec![];
        let mut chain = self
            .conn
            .prepare("SELECT record FROM fleet_records ORDER BY seq DESC")
            .map_err(|_| READ)?;
        let mut rows = chain.query([]).map_err(|_| READ)?;
        while let Some(row) = rows.next().map_err(|_| READ)? {
            let text: String = row.get(0).map_err(|_| READ)?;
            let record: FleetRecord = serde_json::from_str(&text).map_err(|_| READ)?;
            let entry = record.body.link_entry();
            if !own.contains(&entry) {
                own.push(entry);
            }
        }
        let links = self.fleet()?.map(|fleet| fleet.body.links);
        let links = links.unwrap_or_default();
        let mut held = vec![];
        for entry in &links {
            held.extend(load(&self.conn, entry)?.map(|copy| copy.record));
        }
        Ok(OtherSide { links, own, held })
    }

    /// The networks this one links with, in the order its founder signed them.
    pub fn linked_networks(&self) -> Result<Vec<LinkedNetwork>, &'static str> {
        let tx = self.conn.unchecked_transaction().map_err(|_| READ)?;
        linked_in(&tx)
    }
}

pub(super) fn linked_in(conn: &Connection) -> Result<Vec<LinkedNetwork>, &'static str> {
    let Some(current) = load_fleet(conn)? else {
        return Ok(vec![]);
    };
    let own = current.body.link_entry();
    let signed = current.signer == fleet::Signer::Founder;
    current
        .body
        .links
        .iter()
        .map(|entry| {
            let copy = load(conn, entry)?;
            Ok(LinkedNetwork {
                entry: entry.clone(),
                agreed: copy.as_ref().is_some_and(|copy| {
                    signed && copy.ended.is_none() && copy.record.body.links.contains(&own)
                }),
                record: copy.map(|copy| copy.newest().clone()),
            })
        })
        .collect()
}

/// This network's record, when it is one that links.
pub(super) fn linkable(conn: &Connection) -> Result<FleetRecord, &'static str> {
    let current = load_fleet(conn)?.ok_or("not in a fleet")?;
    if !network_store(conn)? {
        return Err(PERSONAL);
    }
    Ok(current)
}

/// This network's record, when `key` is its founder's.
pub(super) fn founded(
    conn: &Connection,
    key: &iroh::SecretKey,
) -> Result<FleetRecord, &'static str> {
    let current = linkable(conn)?;
    if key.public().to_string() != current.body.founder {
        return Err(NOT_THE_FOUNDER);
    }
    Ok(current)
}

/// Refuses a record from before the newest founder known here of a network linked with this one.
pub(super) fn not_overtaken(
    conn: &Connection,
    current: &FleetRecord,
    other: &FleetRecord,
) -> Result<(), &'static str> {
    for entry in &current.body.links {
        if let Some(held) = load(conn, entry)?
            && held.newest().body.id == other.body.id
            && held.newest().body.epoch > other.body.epoch
        {
            return Err(OVERTAKEN);
        }
    }
    Ok(())
}

/// The entry a link with `other` replaces, if any, when the founder may sign one for it.
pub(super) fn replaced(
    conn: &Connection,
    current: &FleetRecord,
    other: &FleetRecord,
) -> Result<Option<String>, &'static str> {
    if other.body.id == current.body.id {
        return Err("a network can't be linked with itself");
    }
    not_overtaken(conn, current, other)?;
    // What a replaced founder signed goes with the new one's first record, so it takes no place.
    let inherited = current.signer == fleet::Signer::Recovery;
    let entry = other.body.link_entry();
    let mut stale = None;
    let mut unknown = false;
    for signed in &current.body.links {
        match load(conn, signed)? {
            Some(held) if held.newest().body.id == other.body.id => {
                if held.newest().body.link_entry() != entry {
                    return Err(
                        "that network is linked here under another founder; unlink it first",
                    );
                }
                stale = Some(signed.clone());
            }
            Some(_) => {}
            None => unknown = !inherited,
        }
    }
    if current.body.links.contains(&entry) {
        return Ok(None);
    }
    // It may be this same network, under a founder it no longer has.
    if unknown {
        return Err("a network linked before isn't known on this computer; unlink it first");
    }
    if stale.is_none() && !inherited && current.body.links.len() >= LINKS_MAX {
        return Err("too many linked networks; at most 8");
    }
    Ok(stale)
}

/// Signs `other` into this network's record and keeps its record. A record signed by the recovery
/// key is signed again by the founder it named, even when the entry is in it already. This founder's
/// own ask to that network closes.
pub(super) fn link(
    conn: &Connection,
    key: &iroh::SecretKey,
    other: &FleetRecord,
) -> Result<FleetRecord, &'static str> {
    let current = founded(conn, key)?;
    let stale = replaced(conn, &current, other)?;
    founder_signed(other)?;
    let entry = other.body.link_entry();
    let record = if current.signer == fleet::Signer::Founder && current.body.links.contains(&entry)
    {
        current
    } else {
        let record = next_founder_record(conn, key, 1, |body| {
            body.links.retain(|signed| Some(signed) != stale.as_ref());
            body.links.push(entry.clone());
            Ok(())
        })?;
        write_fleet_record(conn, &record)?;
        record
    };
    keep(conn, &founders(other))?;
    // It is answered: left open, it could link the two again after they were unlinked.
    link_asks::close(conn, &other.body.id)?;
    Ok(record)
}

/// The recovery key may name a new founder, but it may not link.
fn founder_signed(other: &FleetRecord) -> Result<(), &'static str> {
    if other.signer != fleet::Signer::Founder {
        return Err(NOT_FOUNDER_SIGNED);
    }
    other.verify()
}

fn founders(record: &FleetRecord) -> LinkedCopy {
    LinkedCopy {
        record: record.clone(),
        ended: None,
    }
}

/// What is held of the linked network that `other` names a new founder of. Only a recovery-signed
/// record can: anyone may write that network's recovery key into a record of their own.
fn recovered_from(
    conn: &Connection,
    current: &FleetRecord,
    other: &FleetRecord,
) -> Result<Option<LinkedCopy>, &'static str> {
    if other.signer != fleet::Signer::Recovery {
        return Ok(None);
    }
    for entry in &current.body.links {
        if let Some(held) = load(conn, entry)?
            && held.record.body.id == other.body.id
            && held.record.body.recovery == other.body.recovery
        {
            return Ok(Some(held));
        }
    }
    Ok(None)
}

fn load(conn: &Connection, entry: &str) -> Result<Option<LinkedCopy>, &'static str> {
    let Some((record, ended)) = conn
        .query_row(
            "SELECT record, ended FROM linked_networks WHERE entry = ?1",
            [entry],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
        )
        .optional()
        .map_err(|_| READ)?
    else {
        return Ok(None);
    };
    let parse = |text: &str| serde_json::from_str(text).map_err(|_| READ);
    let copy = LinkedCopy {
        record: parse(&record)?,
        ended: ended.as_deref().map(parse).transpose()?,
    };
    if copy.verify().is_err() || copy.entry() != entry {
        return Err(READ);
    }
    Ok(Some(copy))
}

/// Keeps a verified copy under its entry unless the one held is at least as new.
fn keep(conn: &Connection, copy: &LinkedCopy) -> Result<bool, &'static str> {
    let entry = copy.entry();
    if load(conn, &entry)?.is_some_and(|held| copy.place() <= held.place()) {
        return Ok(false);
    }
    let text = |record: &FleetRecord| serde_json::to_string(record).map_err(|_| WRITE);
    conn.execute(
        "INSERT OR REPLACE INTO linked_networks (entry, record, ended) VALUES (?1, ?2, ?3)",
        params![
            entry,
            text(&copy.record)?,
            copy.ended.as_ref().map(text).transpose()?
        ],
    )
    .map_err(|_| WRITE)?;
    Ok(true)
}

/// Drops what is kept of the networks `record` no longer links with.
pub(super) fn drop_unlinked(conn: &Connection, record: &FleetRecord) -> Result<(), &'static str> {
    let links = serde_json::to_string(&record.body.links).map_err(|_| WRITE)?;
    for table in ["linked_networks", "linked_members"] {
        conn.execute(
            &format!("DELETE FROM {table} WHERE entry NOT IN (SELECT value FROM json_each(?1))"),
            [&links],
        )
        .map_err(|_| WRITE)?;
    }
    Ok(())
}
