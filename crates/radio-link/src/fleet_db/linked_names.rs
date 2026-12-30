//! What the members of the networks linked with this one are called: the name each one signed for its
//! own network, and the vouches its founder and admitters signed. A record is kept under the link's
//! entry and goes with it. Who is a member there and who may vouch is asked again on every read.
use super::linked::{LinkedNetwork, linked_in};
use super::linked_members::{self, is_linked_member, standing};
use super::moderation::{accepted, network, stored_own_key};
use super::participants::{as_json, held, held_name, may_vouch, pairs, side_by_side};
use super::*;
use crate::participant::{NAMES_MAX, Participant, Record};

/// The most names and vouches kept of one linked network: a name for each member, and as many vouches.
pub const LINKED_NAMES_MAX: usize = 2 * LINKED_MEMBERS_MAX;
const TOO_MANY: &str = "too many names at once";

pub(super) const SCHEMA_43: &str = "
CREATE TABLE IF NOT EXISTS linked_names (
    entry TEXT NOT NULL CHECK (length(entry) = 64),
    signer TEXT NOT NULL CHECK (length(signer) = 64),
    subject TEXT NOT NULL CHECK (length(subject) = 64),
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT CHECK (name IS NOT NULL OR signer <> subject),
    signature TEXT NOT NULL,
    PRIMARY KEY (entry, signer, subject)
) STRICT;
";

/// What this computer does with a name or a vouch it was handed.
enum Name {
    /// To be kept, under this entry.
    New(String),
    Known,
    /// Of somebody this computer doesn't know as a member there. Not told apart from one that is kept:
    /// whoever holds a record could else ask who is in a shared room here.
    Unknown,
    Refused,
}

impl FleetDb {
    /// The records to hand the networks linked with this one, of those of `keys` that are members here
    /// now: the name each one signed, a vouch that counts for exactly that name, and the vouches that
    /// were taken back. A vouch for a former name stays here, since it would say what that was.
    pub fn names_to_show(&self, keys: &[String]) -> Result<Vec<Record>, &'static str> {
        let tx = self.conn.unchecked_transaction().map_err(|_| READ)?;
        let fleet = network(&tx)?;
        let own = stored_own_key(&tx)?;
        let mut signers = Vec::new();
        for signer in std::iter::once(&fleet.body.founder).chain(&fleet.body.admitters) {
            if accepted(&tx, signer, own.as_deref())? {
                signers.push(signer);
            }
        }
        let mut records = Vec::new();
        for key in keys {
            if !accepted(&tx, key, own.as_deref())? {
                continue;
            }
            let Some(name) = held_name(&tx, key)? else {
                continue;
            };
            let mut vouched = false;
            let mut vouches = Vec::new();
            for signer in &signers {
                if let Some(Record::Vouch(vouch)) = held(&tx, signer, key)? {
                    let counts = vouch.body.name.as_ref() == Some(&name.body.name);
                    if vouch.body.name.is_none() || counts && !vouched {
                        vouched |= counts;
                        vouches.push(Record::Vouch(vouch));
                    }
                }
            }
            records.push(Record::Name(name));
            records.append(&mut vouches);
        }
        Ok(records)
    }

    /// Keeps the names and vouches that count here at `now`, whoever handed them over: the signatures
    /// say whose they are. False when one is made up, or of no network linked with this one, or a vouch
    /// by somebody who gives none there, or when the list is full.
    pub fn apply_linked_names(
        &mut self,
        records: &[Record],
        now: f64,
    ) -> Result<bool, &'static str> {
        if records.len() > NAMES_MAX {
            return Err(TOO_MANY);
        }
        // Asked first on a plain read, so what is refused or known never takes the write lock.
        let networks = linked_in(&self.conn)?;
        let mut all = true;
        let mut new = Vec::new();
        for record in records {
            // The signature first: a made-up record would else be told what is known here.
            if record.verify().is_err() {
                all = false;
                continue;
            }
            match look(&self.conn, &networks, record, now)? {
                Name::New(_) => new.push(record),
                Name::Known | Name::Unknown => {}
                Name::Refused => all = false,
            }
        }
        if new.is_empty() {
            return Ok(all);
        }
        let tx = write(&mut self.conn)?;
        let networks = linked_in(&tx)?;
        let mut cleaned = HashSet::new();
        for record in new {
            match look(&tx, &networks, record, now)? {
                Name::New(entry) => {
                    // Once for all the records of a message: a second time would find nothing.
                    if is_full(&tx, &entry, record)? && cleaned.insert(entry.clone()) {
                        drop_ended(&tx, &networks, &entry, now)?;
                    }
                    if is_full(&tx, &entry, record)? {
                        all = false;
                    } else {
                        keep(&tx, &entry, record)?;
                    }
                }
                Name::Known | Name::Unknown => {}
                Name::Refused => all = false,
            }
        }
        tx.commit().map_err(|_| WRITE)?;
        Ok(all)
    }

    /// Those of `keys` that are members, at `now`, of the network linked with this one under `entry`,
    /// each with the name it signed there and who vouches for it, compared with the others. Whether the
    /// link counts by this computer's own marks this store can't say: ask that first.
    pub fn linked_participants(
        &self,
        entry: &str,
        keys: &[String],
        now: f64,
    ) -> Result<Vec<Participant>, &'static str> {
        let tx = self.conn.unchecked_transaction().map_err(|_| READ)?;
        let networks = linked_in(&tx)?;
        let Some(record) = standing(&networks, entry) else {
            return Ok(vec![]);
        };
        let mut members = Vec::new();
        for key in keys {
            if !members.contains(key) && is_linked_member(&tx, record, entry, key, now)? {
                members.push(key.clone());
            }
        }
        let among = as_json(&members)?;
        let names = pairs(
            &tx,
            "SELECT signer, name FROM json_each(?2) AS member CROSS JOIN linked_names
             ON entry = ?1 AND signer = member.value AND subject = member.value",
            [entry, &among],
        )?;
        let mut participants = side_by_side(&members, &names);
        for signer in std::iter::once(&record.body.founder).chain(&record.body.admitters) {
            let given = pairs(
                &tx,
                "SELECT subject, name FROM json_each(?3) AS member CROSS JOIN linked_names
                 ON entry = ?1 AND signer = ?2 AND subject = member.value
                 WHERE subject <> signer AND name IS NOT NULL",
                [entry, signer, &among],
            )?;
            for one in &mut participants {
                if one.vouched_by.is_none()
                    && one.name.is_some()
                    && given.get(&one.key) == one.name.as_ref()
                {
                    one.vouched_by = Some(signer.clone());
                }
            }
        }
        Ok(participants)
    }
}

/// Everything but the record's signature and the room for it.
fn look(
    conn: &Connection,
    networks: &[LinkedNetwork],
    record: &Record,
    now: f64,
) -> Result<Name, &'static str> {
    let of = |link: &&LinkedNetwork| {
        (link.record.as_ref()).is_some_and(|other| other.body.id == record.network())
    };
    let Some((entry, other)) = networks
        .iter()
        .filter(of)
        .find_map(|link| Some((&link.entry, standing(networks, &link.entry)?)))
    else {
        return Ok(Name::Refused);
    };
    if matches!(record, Record::Vouch(_)) && !may_vouch(other, record.signer()) {
        return Ok(Name::Refused);
    }
    if !is_linked_member(conn, other, entry, record.subject(), now)? {
        return Ok(Name::Unknown);
    }
    let kept: Option<(i64, String)> = conn
        .prepare_cached(
            "SELECT version, signature FROM linked_names
             WHERE entry = ?1 AND signer = ?2 AND subject = ?3",
        )
        .and_then(|mut stmt| {
            stmt.query_row([entry, record.signer(), record.subject()], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()
        })
        .map_err(|_| READ)?;
    let (version, signature) = record.rank();
    let newer = kept.is_none_or(|(kept, by)| (version as i64, signature) > (kept, by.as_str()));
    Ok(if newer {
        Name::New(entry.clone())
    } else {
        Name::Known
    })
}

/// Whether the list has no room for a record that takes the place of none.
fn is_full(conn: &Connection, entry: &str, record: &Record) -> Result<bool, &'static str> {
    conn.query_row(
        "SELECT count(*) >= ?2 AND NOT EXISTS
             (SELECT 1 FROM linked_names WHERE entry = ?1 AND signer = ?3 AND subject = ?4)
         FROM linked_names WHERE entry = ?1",
        params![
            entry,
            LINKED_NAMES_MAX as i64,
            record.signer(),
            record.subject()
        ],
        |row| row.get(0),
    )
    .map_err(|_| READ)
}

/// Keeps a record in place of the one held by that signer about that member.
fn keep(conn: &Connection, entry: &str, record: &Record) -> Result<(), &'static str> {
    let (version, signature) = record.rank();
    let name = match record {
        Record::Name(record) => Some(&record.body.name),
        Record::Vouch(record) => record.body.name.as_ref(),
    };
    conn.execute(
        "INSERT OR REPLACE INTO linked_names (entry, signer, subject, version, name, signature)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            entry,
            record.signer(),
            record.subject(),
            version as i64,
            name,
            signature
        ],
    )
    .map(drop)
    .map_err(|_| WRITE)
}

/// Drops what counts for nothing any more: the cards that ended, the names of those no card is left of,
/// and the vouches of them or by somebody who gives none.
fn drop_ended(
    conn: &Connection,
    networks: &[LinkedNetwork],
    entry: &str,
    now: f64,
) -> Result<(), &'static str> {
    let Some(record) = standing(networks, entry) else {
        return Ok(());
    };
    linked_members::drop_ended(conn, networks, entry, now)?;
    let signers: Vec<_> = std::iter::once(&record.body.founder)
        .chain(&record.body.admitters)
        .collect();
    conn.execute(
        "DELETE FROM linked_names WHERE entry = ?1 AND (
             (subject <> ?2 AND subject NOT IN
                 (SELECT subject FROM linked_members WHERE entry = ?1))
             OR (signer <> subject AND signer NOT IN (SELECT value FROM json_each(?3))))",
        params![
            entry,
            record.body.founder,
            serde_json::to_string(&signers).map_err(|_| WRITE)?
        ],
    )
    .map_err(|_| WRITE)?;
    Ok(())
}
