//! The names and vouches this computer keeps for one network: see `crate::participant`.
use super::moderation::{accepted, network, stored_own_key};
use super::*;
use crate::participant::{
    self, NameBody, NameRecord, Participant, VouchBody, VouchRecord, compared, fingerprint,
};

/// A name for each key, and a vouch for each signer and key, the newest version of each. A row
/// goes with its computer; what a former admitter signed stays, and `participants` leaves it out.
pub(super) const SCHEMA_31: &str = "
CREATE TABLE IF NOT EXISTS participant_names (
    key TEXT PRIMARY KEY CHECK (length(key) = 64),
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT NOT NULL,
    record TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS vouches (
    signer TEXT NOT NULL CHECK (length(signer) = 64),
    subject TEXT NOT NULL CHECK (length(subject) = 64),
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT,
    record TEXT NOT NULL,
    PRIMARY KEY (signer, subject)
) STRICT;
";

const NOT_A_MEMBER: &str = "not a member";
const NOT_AN_ADMITTER: &str = "only the founder or an admitter does that";

impl FleetDb {
    /// Signs the name this computer shows in this network, cleaned. False with the record held when
    /// it is that name already.
    pub fn set_participant_name(
        &mut self,
        key: &iroh::SecretKey,
        name: &str,
        now: f64,
    ) -> Result<(NameRecord, bool), &'static str> {
        let name = participant::clean_name(name)?;
        let tx = write(&mut self.conn)?;
        let (fleet, own) = signer(&tx, key)?;
        let held: Option<NameRecord> = held(&tx, NAME, [&own])?;
        if let Some(record) = held.as_ref().filter(|record| record.body.name == name) {
            return Ok((record.clone(), false));
        }
        let body = NameBody {
            network: fleet.body.id,
            key: own,
            version: next_version(held.map(|record| record.body.version), now),
            name,
        };
        let record = participant::sign_name(body, key);
        record.verify()?;
        store_name(&tx, &record)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok((record, true))
    }

    /// Signs that `subject` is `name`, which must be the name it shows here now, or, without a
    /// name, that this computer no longer vouches for it. False with the record held when that
    /// says so already.
    pub fn vouch(
        &mut self,
        key: &iroh::SecretKey,
        subject: &str,
        name: Option<&str>,
        now: f64,
    ) -> Result<(VouchRecord, bool), &'static str> {
        let tx = write(&mut self.conn)?;
        let (fleet, own) = signer(&tx, key)?;
        if !may_vouch(&fleet, &own) {
            return Err(NOT_AN_ADMITTER);
        }
        if subject == own {
            return Err("nobody vouches for themselves");
        }
        if !accepted(&tx, subject, Some(&own))? {
            return Err(NOT_A_MEMBER);
        }
        let shown: Option<NameRecord> = held(&tx, NAME, [subject])?;
        if name.is_some() && shown.as_ref().map(|record| record.body.name.as_str()) != name {
            return Err("that computer shows another name");
        }
        let held: Option<VouchRecord> = held(&tx, VOUCH, [own.as_str(), subject])?;
        if name.is_none() && held.is_none() {
            return Err("nothing to take back");
        }
        if let Some(record) = held
            .as_ref()
            .filter(|held| held.body.name.as_deref() == name)
        {
            return Ok((record.clone(), false));
        }
        let body = VouchBody {
            network: fleet.body.id,
            signer: own,
            subject: subject.to_owned(),
            version: next_version(held.map(|record| record.body.version), now),
            name: name.map(str::to_owned),
        };
        let record = participant::sign_vouch(body, key);
        record.verify()?;
        store_vouch(&tx, &record)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok((record, true))
    }

    /// Checks a name that `from`, a member, handed over, and keeps it when it is newer than the one
    /// held. It may be another member's, or this computer's own from before its store was put back:
    /// the signature says whose. `from` is the key the link authenticated, never one read from a
    /// message.
    pub fn apply_participant_name(
        &mut self,
        record: &NameRecord,
        from: &iroh::EndpointId,
    ) -> Result<bool, &'static str> {
        let body = &record.body;
        let newer = |conn: &Connection| {
            let own = stored_own_key(conn)?;
            handed_over(conn, &body.network, from, own.as_deref())?;
            if !accepted(conn, &body.key, own.as_deref())? {
                return Err(NOT_A_MEMBER);
            }
            is_newer(conn, NAME, [&body.key], body.version)
        };
        // Asked first on a plain read, so what is refused or known never takes the write lock.
        if !newer(&self.conn)? {
            return Ok(false);
        }
        record.verify()?;
        let tx = write(&mut self.conn)?;
        if !newer(&tx)? {
            return Ok(false);
        }
        store_name(&tx, record)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(true)
    }

    /// Checks and keeps a vouch as `apply_participant_name` does a name. Its signer must be the
    /// founder or an admitter now; whether it counts is asked again on every read.
    pub fn apply_vouch(
        &mut self,
        record: &VouchRecord,
        from: &iroh::EndpointId,
    ) -> Result<bool, &'static str> {
        let body = &record.body;
        let newer = |conn: &Connection| {
            let own = stored_own_key(conn)?;
            let fleet = handed_over(conn, &body.network, from, own.as_deref())?;
            if !may_vouch(&fleet, &body.signer) {
                return Err(NOT_AN_ADMITTER);
            }
            for key in [&body.signer, &body.subject] {
                if !accepted(conn, key, own.as_deref())? {
                    return Err(NOT_A_MEMBER);
                }
            }
            is_newer(conn, VOUCH, [&body.signer, &body.subject], body.version)
        };
        if !newer(&self.conn)? {
            return Ok(false);
        }
        record.verify()?;
        let tx = write(&mut self.conn)?;
        if !newer(&tx)? {
            return Ok(false);
        }
        store_vouch(&tx, record)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(true)
    }

    /// This computer and every accepted member, by key.
    pub fn participants(&self) -> Result<Vec<Participant>, &'static str> {
        let fleet = network(&self.conn)?;
        let keys = self.network_members()?;
        let names: HashMap<String, String> =
            pairs(&self.conn, "SELECT key, name FROM participant_names", [])?;
        // The founder first, then the admitters as the record lists them.
        let mut vouches = Vec::new();
        for signer in std::iter::once(&fleet.body.founder).chain(&fleet.body.admitters) {
            if keys.contains(signer) {
                let given: HashMap<String, String> = pairs(
                    &self.conn,
                    "SELECT subject, name FROM vouches WHERE signer = ?1 AND name IS NOT NULL",
                    [signer],
                )?;
                vouches.push((signer, given));
            }
        }
        let shown: Vec<_> = keys
            .iter()
            .map(|key| names.get(key).map(|name| compared(name)))
            .collect();
        let named = counts(shown.iter().flatten());
        let short = counts(keys.iter().map(|key| fingerprint(key)));
        Ok(keys
            .iter()
            .zip(&shown)
            .map(|(key, shown)| {
                let name = names.get(key);
                let same_fingerprint = short[fingerprint(key)] > 1;
                Participant {
                    fingerprint: if same_fingerprint {
                        key
                    } else {
                        fingerprint(key)
                    }
                    .to_owned(),
                    same_fingerprint,
                    vouched_by: vouches
                        .iter()
                        .find(|(_, given)| name.is_some() && given.get(key) == name)
                        .map(|(signer, _)| (*signer).clone()),
                    duplicate_name: shown.as_ref().is_some_and(|shown| named[shown] > 1),
                    name: name.cloned(),
                    key: key.clone(),
                }
            })
            .collect())
    }
}

const NAME: &str = "FROM participant_names WHERE key = ?1";
const VOUCH: &str = "FROM vouches WHERE signer = ?1 AND subject = ?2";

fn write(conn: &mut Connection) -> Result<Transaction<'_>, &'static str> {
    conn.transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| WRITE)
}

/// The network's record and this computer's key in it, when `key` is that key and still a member's.
fn signer(conn: &Connection, key: &iroh::SecretKey) -> Result<(FleetRecord, String), &'static str> {
    let fleet = network(conn)?;
    let own = own_key(conn)?;
    if key.public().to_string() != own {
        return Err("that is not this computer's key");
    }
    if !accepted(conn, &own, Some(&own))? {
        return Err(NOT_A_MEMBER);
    }
    Ok((fleet, own))
}

fn may_vouch(fleet: &FleetRecord, key: &str) -> bool {
    fleet.body.founder == key || fleet.body.admitters.iter().any(|admitter| admitter == key)
}

/// This network's record, when what was handed over names it and a member did the handing.
fn handed_over(
    conn: &Connection,
    named: &str,
    from: &iroh::EndpointId,
    own: Option<&str>,
) -> Result<FleetRecord, &'static str> {
    let fleet = network(conn)?;
    if fleet.body.id != named {
        return Err("not this network's record");
    }
    if !accepted(conn, &from.to_string(), own)? {
        return Err(NOT_A_MEMBER);
    }
    Ok(fleet)
}

/// Above the last one, and, while the clock only goes forward, above every version this computer
/// signed before its store was lost.
fn next_version(held: Option<u64>, now: f64) -> u64 {
    held.unwrap_or(0)
        .saturating_add(1)
        .max((now * 1000.0).floor() as u64)
}

fn held<T: serde::de::DeserializeOwned>(
    conn: &Connection,
    of: &str,
    keys: impl rusqlite::Params,
) -> Result<Option<T>, &'static str> {
    conn.query_row(&format!("SELECT record {of}"), keys, |row| {
        row.get::<_, String>(0)
    })
    .optional()
    .map_err(|_| READ)?
    .map(|text| serde_json::from_str(&text).map_err(|_| READ))
    .transpose()
}

fn is_newer(
    conn: &Connection,
    of: &str,
    keys: impl rusqlite::Params,
    version: u64,
) -> Result<bool, &'static str> {
    let held: Option<i64> = conn
        .query_row(&format!("SELECT version {of}"), keys, |row| row.get(0))
        .optional()
        .map_err(|_| READ)?;
    // One past the store's numbers is refused by `verify`, which comes next.
    Ok(held.is_none_or(|held| i64::try_from(version).is_ok_and(|version| version > held)))
}

fn store_name(conn: &Connection, record: &NameRecord) -> Result<(), &'static str> {
    let body = &record.body;
    conn.execute(
        "INSERT OR REPLACE INTO participant_names (key, version, name, record) VALUES (?1, ?2, ?3, ?4)",
        params![body.key, body.version as i64, body.name, text(record)?],
    )
    .map(drop)
    .map_err(|_| WRITE)
}

fn store_vouch(conn: &Connection, record: &VouchRecord) -> Result<(), &'static str> {
    let body = &record.body;
    conn.execute(
        "INSERT OR REPLACE INTO vouches (signer, subject, version, name, record) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![body.signer, body.subject, body.version as i64, body.name, text(record)?],
    )
    .map(drop)
    .map_err(|_| WRITE)
}

fn text(record: &impl serde::Serialize) -> Result<String, &'static str> {
    serde_json::to_string(record).map_err(|_| WRITE)
}

fn pairs(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<HashMap<String, String>, &'static str> {
    conn.prepare(sql)
        .and_then(|mut stmt| {
            stmt.query_map(params, |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
        })
        .map_err(|_| READ)
}

fn counts<T: std::hash::Hash + Eq>(items: impl Iterator<Item = T>) -> HashMap<T, usize> {
    let mut counts = HashMap::new();
    for item in items {
        *counts.entry(item).or_default() += 1;
    }
    counts
}

/// Drops a computer's name and the vouches by and for it, with its other rows. A moderator's removal
/// keeps the rows, and `accepted` leaves them out of every answer.
pub(super) fn forget(conn: &Connection, key: &str) -> Result<(), &'static str> {
    conn.execute("DELETE FROM participant_names WHERE key = ?1", [key])
        .and_then(|_| {
            conn.execute(
                "DELETE FROM vouches WHERE signer = ?1 OR subject = ?1",
                [key],
            )
        })
        .map(drop)
        .map_err(|_| WRITE)
}
