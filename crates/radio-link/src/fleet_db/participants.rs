//! The names and vouches this computer keeps for one network: see `crate::participant`.
use super::linked::linkable;
use super::moderation::{accepted, network, stored_own_key};
use super::*;
use crate::participant::{
    self, NameBody, NameRecord, PAGE_MAX, Page, Participant, Record, VouchBody, VouchRecord,
    compared, fingerprint,
};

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

/// A name for each key, held as what that key says of itself, and a vouch for each signer and key;
/// the newest of each. `seq` is the order this computer took them in: a record that replaces another
/// takes a new place, and a place is never used again, so whoever read up to one reads on from it.
/// A row goes with its computer; what a former admitter signed stays, and `participants` leaves it
/// out. No Radio wrote a record into the tables before, so none is carried over.
pub(super) const SCHEMA_32: &str = "
DROP TABLE participant_names;
DROP TABLE vouches;
CREATE TABLE IF NOT EXISTS participant_records (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    signer TEXT NOT NULL CHECK (length(signer) = 64),
    subject TEXT NOT NULL CHECK (length(subject) = 64),
    version INTEGER NOT NULL CHECK (version >= 1),
    name TEXT CHECK (name IS NOT NULL OR signer <> subject),
    signature TEXT NOT NULL,
    record TEXT NOT NULL,
    UNIQUE (signer, subject)
) STRICT;
";

/// The name a computer that waits to be let in signed, apart from the members' until it is one: those
/// are passed on.
pub(super) const SCHEMA_37: &str = "
CREATE TABLE IF NOT EXISTS join_names (
    key TEXT PRIMARY KEY CHECK (length(key) = 64),
    record TEXT NOT NULL
) STRICT;
";

const NOT_A_MEMBER: &str = "not a member";
pub(super) const NOT_AN_ADMITTER: &str = "only the founder or an admitter does that";

/// The names these members (`?1`, a JSON list) signed for themselves. Asked for key by key, here and
/// below: a scan would go over every vouch as well, a thousand for each of up to 64 admitters.
pub(super) const NAMES: &str = "SELECT signer, name FROM json_each(?1) AS member
    CROSS JOIN participant_records ON signer = member.value AND subject = member.value";
/// The names `?1` vouched for, of these participants (`?2`, a JSON list).
pub(super) const VOUCHES: &str = "SELECT subject, name FROM json_each(?2) AS member
    CROSS JOIN participant_records ON signer = ?1 AND subject = member.value
    WHERE subject <> signer AND name IS NOT NULL";

pub(super) fn as_json(keys: &[String]) -> Result<String, &'static str> {
    serde_json::to_string(keys).map_err(|_| READ)
}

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
        let held = held_name(&tx, &own)?;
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
        store(&tx, &Record::Name(record.clone()))?;
        tx.commit().map_err(|_| WRITE)?;
        Ok((record, true))
    }

    /// Keeps the name a computer that waits to be let in here signed for this network. The first one it
    /// sends stays, so a name the person who lets it in has read is not replaced under them; an ask that
    /// came without one can still add one. False when none was kept: it doesn't wait here, it sent one
    /// before, or this is no name of its own.
    pub fn keep_join_name(
        &mut self,
        newcomer: &iroh::EndpointId,
        record: &NameRecord,
    ) -> Result<bool, &'static str> {
        let key = newcomer.to_string();
        if record.body.key != key
            || record.body.network != network(&self.conn)?.body.id
            || record.verify().is_err()
        {
            return Ok(false);
        }
        let kept = self
            .conn
            .execute(
                "INSERT OR IGNORE INTO join_names SELECT key, ?2 FROM join_requests
                 JOIN computers USING (key) WHERE key = ?1 AND state = 'pending'",
                params![key, serde_json::to_string(record).map_err(|_| WRITE)?],
            )
            .map_err(|_| WRITE)?;
        Ok(kept == 1)
    }

    /// The computers that asked to be let in here and are not in, by key: each with its fingerprint and
    /// the name it asked with. One that waits is compared with the members and with the others that
    /// wait, one refused here with those too: so whoever refuses an impostor sees the real one unmarked.
    /// Nobody vouches for one yet.
    pub fn waiting_participants(&self) -> Result<HashMap<String, Participant>, &'static str> {
        let asked: Vec<(String, Option<String>, bool)> = self
            .conn
            .prepare(&format!(
                "SELECT key, record, state = 'blocked' FROM join_requests JOIN computers USING (key)
                 LEFT JOIN join_names USING (key)
                 WHERE state IN ('pending', 'blocked') AND NOT {}",
                super::moderation::removed("computers.key")
            ))
            .and_then(|mut stmt| {
                stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                    .collect()
            })
            .map_err(|_| READ)?;
        if asked.is_empty() {
            return Ok(HashMap::new());
        }
        let mut keys = self.network_members()?;
        let mut names: HashMap<String, String> = pairs(&self.conn, NAMES, [as_json(&keys)?])?;
        let mut shown = HashMap::new();
        for refused in [false, true] {
            let mut these = HashSet::new();
            for (key, record, _) in asked.iter().filter(|(_, _, is)| *is == refused) {
                if let Some(record) = record {
                    let record: NameRecord = serde_json::from_str(record).map_err(|_| READ)?;
                    names.insert(key.clone(), record.body.name);
                }
                keys.push(key.clone());
                these.insert(key);
            }
            let compared = side_by_side(&keys, &names).into_iter();
            shown.extend(
                compared
                    .filter(|one| these.contains(&one.key))
                    .map(|one| (one.key.clone(), one)),
            );
        }
        Ok(shown)
    }

    /// The name a member signed, as it is passed on.
    pub fn participant_name(&self, key: &str) -> Result<Option<NameRecord>, &'static str> {
        held_name(&self.conn, key)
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
        let shown = held_name(&tx, subject)?;
        if name.is_some() && shown.as_ref().map(|record| record.body.name.as_str()) != name {
            return Err("that computer shows another name");
        }
        let held = match held(&tx, &own, subject)? {
            Some(Record::Vouch(record)) => Some(record),
            _ => None,
        };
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
        store(&tx, &Record::Vouch(record.clone()))?;
        tx.commit().map_err(|_| WRITE)?;
        Ok((record, true))
    }

    /// Checks a name or a vouch that `from`, a member, handed over, and keeps it when it is newer than
    /// the one held. It may be another member's, or this computer's own from before its store was put
    /// back: the signature says whose. `from` is the key the link authenticated, never one read from a
    /// message. A vouch's signer must be the founder or an admitter now; whether it counts is asked
    /// again on every read.
    pub fn apply_participant(
        &mut self,
        record: &Record,
        from: &iroh::EndpointId,
    ) -> Result<bool, &'static str> {
        let newer = |conn: &Connection| {
            let own = stored_own_key(conn)?;
            let fleet = handed_over(conn, record.network(), from, own.as_deref())?;
            if matches!(record, Record::Vouch(_)) && !may_vouch(&fleet, record.signer()) {
                return Err(NOT_AN_ADMITTER);
            }
            for key in [record.signer(), record.subject()] {
                if !accepted(conn, key, own.as_deref())? {
                    return Err(NOT_A_MEMBER);
                }
            }
            is_newer(conn, record)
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
        store(&tx, record)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(true)
    }

    /// Checks and keeps what it can of the records `from` answered a catch-up with; only a store that
    /// fails stops it. True when one was left out because a key it names is not a member's here,
    /// which may be so only until this computer hears of that member.
    pub fn apply_participant_page(
        &mut self,
        records: &[Record],
        from: &iroh::EndpointId,
    ) -> Result<bool, &'static str> {
        let mut unknown = false;
        for record in records {
            match self.apply_participant(record, from) {
                Err(error @ (READ | WRITE)) => return Err(error),
                applied => unknown |= applied == Err(NOT_A_MEMBER),
            }
        }
        Ok(unknown)
    }

    /// The records taken after place `after`, at most `PAGE_MAX`. A place this store has not reached
    /// is read as 0: the asker knew it before it was put back from a copy.
    pub fn participant_page(&self, after: u64) -> Result<Page, &'static str> {
        // Not the last row's: that one may have gone with its computer.
        let newest: i64 = self
            .conn
            .query_row(
                "SELECT seq FROM sqlite_sequence WHERE name = 'participant_records'",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| READ)?
            .unwrap_or(0);
        let after = i64::try_from(after)
            .ok()
            .filter(|after| *after <= newest)
            .unwrap_or(0);
        let mut kept = records(
            &self.conn,
            "SELECT seq, record FROM participant_records WHERE seq > ?1 ORDER BY seq LIMIT ?2",
            params![after, PAGE_MAX as i64 + 1],
        )?;
        let more = kept.len() > PAGE_MAX;
        kept.truncate(PAGE_MAX);
        Ok(Page {
            through: kept.last().map_or(after, |(seq, _)| *seq) as u64,
            records: kept.into_iter().map(|(_, record)| record).collect(),
            more,
        })
    }

    /// The name and the vouches this computer signed, as far as another member would take them now.
    pub fn own_participant_records(&self) -> Result<Vec<Record>, &'static str> {
        let fleet = network(&self.conn)?;
        let own = own_key(&self.conn)?;
        let signed = records(
            &self.conn,
            "SELECT seq, record FROM participant_records WHERE signer = ?1 ORDER BY seq",
            [&own],
        )?;
        let mut own_records = Vec::new();
        for (_, record) in signed {
            let may_sign = matches!(record, Record::Name(_)) || may_vouch(&fleet, &own);
            if may_sign && accepted(&self.conn, record.subject(), Some(&own))? {
                own_records.push(record);
            }
        }
        Ok(own_records)
    }

    /// This computer and every accepted member, by key.
    pub fn participants(&self) -> Result<Vec<Participant>, &'static str> {
        self.participants_vouched(None)
    }

    /// [`Self::participants`], with vouches looked up for `keys` alone: the founder and each admitter
    /// may have signed one for every member, and an answer about a few needs only theirs.
    pub fn participants_for(&self, keys: &[String]) -> Result<Vec<Participant>, &'static str> {
        self.participants_vouched(Some(keys))
    }

    fn participants_vouched(
        &self,
        among: Option<&[String]>,
    ) -> Result<Vec<Participant>, &'static str> {
        let fleet = network(&self.conn)?;
        let keys = self.network_members()?;
        let names: HashMap<String, String> = pairs(&self.conn, NAMES, [as_json(&keys)?])?;
        let among = match among {
            Some(keys) => as_json(keys)?,
            None => as_json(&keys)?,
        };
        // The founder first, then the admitters as the record lists them.
        let mut vouches = Vec::new();
        for signer in std::iter::once(&fleet.body.founder).chain(&fleet.body.admitters) {
            if keys.contains(signer) {
                let given: HashMap<String, String> =
                    pairs(&self.conn, VOUCHES, params![signer, among])?;
                vouches.push((signer, given));
            }
        }
        let mut participants = side_by_side(&keys, &names);
        for one in &mut participants {
            one.vouched_by = vouches
                .iter()
                .find(|(_, given)| one.name.is_some() && given.get(&one.key) == one.name.as_ref())
                .map(|(signer, _)| (*signer).clone());
        }
        Ok(participants)
    }
}

/// These computers under these names, each compared with all the others, in the order given.
pub(super) fn side_by_side(keys: &[String], names: &HashMap<String, String>) -> Vec<Participant> {
    let shown: Vec<_> = keys
        .iter()
        .map(|key| names.get(key).map(|name| compared(name)))
        .collect();
    let named = counts(shown.iter().flatten());
    let short = counts(keys.iter().map(|key| fingerprint(key)));
    keys.iter()
        .zip(&shown)
        .map(|(key, shown)| {
            let same_fingerprint = short[fingerprint(key)] > 1;
            Participant {
                fingerprint: if same_fingerprint {
                    key
                } else {
                    fingerprint(key)
                }
                .to_owned(),
                same_fingerprint,
                name: names.get(key).cloned(),
                vouched_by: None,
                duplicate_name: shown.as_ref().is_some_and(|shown| named[shown] > 1),
                key: key.clone(),
            }
        })
        .collect()
}

/// The network's record and this computer's key in it, when `key` is that key and still a member's.
pub(super) fn signer(
    conn: &Connection,
    key: &iroh::SecretKey,
) -> Result<(FleetRecord, String), &'static str> {
    network(conn)?;
    member_signer(conn, key)
}

/// The same in the personal network too, whose founder signs who is a member as any other does.
pub(super) fn member_signer(
    conn: &Connection,
    key: &iroh::SecretKey,
) -> Result<(FleetRecord, String), &'static str> {
    let fleet = linkable(conn)?;
    let own = own_key(conn)?;
    if key.public().to_string() != own {
        return Err("that is not this computer's key");
    }
    if !accepted(conn, &own, Some(&own))? {
        return Err(NOT_A_MEMBER);
    }
    Ok((fleet, own))
}

pub(super) fn may_vouch(fleet: &FleetRecord, key: &str) -> bool {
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
        .max(participant::version_at(now))
}

pub(super) fn held(
    conn: &Connection,
    signer: &str,
    subject: &str,
) -> Result<Option<Record>, &'static str> {
    let kept = records(
        conn,
        "SELECT seq, record FROM participant_records WHERE signer = ?1 AND subject = ?2",
        [signer, subject],
    )?;
    Ok(kept.into_iter().next().map(|(_, record)| record))
}

pub(super) fn held_name(conn: &Connection, key: &str) -> Result<Option<NameRecord>, &'static str> {
    Ok(match held(conn, key, key)? {
        Some(Record::Name(record)) => Some(record),
        _ => None,
    })
}

/// Records and their places.
fn records(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<(i64, Record)>, &'static str> {
    conn.prepare(sql)
        .and_then(|mut stmt| {
            stmt.query_map(params, |row| Ok((row.get(0)?, row.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(|_| READ)?
        .into_iter()
        .map(|(seq, text)| Ok((seq, serde_json::from_str(&text).map_err(|_| READ)?)))
        .collect()
}

fn is_newer(conn: &Connection, record: &Record) -> Result<bool, &'static str> {
    let held: Option<(i64, String)> = conn
        .query_row(
            "SELECT version, signature FROM participant_records WHERE signer = ?1 AND subject = ?2",
            [record.signer(), record.subject()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|_| READ)?;
    let (version, signature) = record.rank();
    // One past the store's numbers is refused by `verify`, which comes next.
    Ok(held.is_none_or(|(held, by)| {
        i64::try_from(version).is_ok_and(|version| (version, signature) > (held, by.as_str()))
    }))
}

fn store(conn: &Connection, record: &Record) -> Result<(), &'static str> {
    let (version, signature) = record.rank();
    let name = match record {
        Record::Name(record) => Some(&record.body.name),
        Record::Vouch(record) => record.body.name.as_ref(),
    };
    let text = serde_json::to_string(record).map_err(|_| WRITE)?;
    conn.execute(
        "INSERT OR REPLACE INTO participant_records
            (signer, subject, version, name, signature, record) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            record.signer(),
            record.subject(),
            version as i64,
            name,
            signature,
            text
        ],
    )
    .map(drop)
    .map_err(|_| WRITE)
}

pub(super) fn pairs(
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

/// Makes the name a computer asked with a member's, once it is let in.
pub(super) fn admit_name(conn: &Connection, key: &str) -> Result<(), &'static str> {
    let kept: Option<String> = conn
        .query_row(
            "DELETE FROM join_names WHERE key = ?1 RETURNING record",
            [key],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| WRITE)?;
    if let Some(kept) = kept {
        let record = Record::Name(serde_json::from_str(&kept).map_err(|_| READ)?);
        if is_newer(conn, &record)? {
            store(conn, &record)?;
        }
    }
    Ok(())
}

/// Drops a computer's name and the vouches by and for it, with its other rows. A moderator's removal
/// keeps the rows, which no read here shows; `participant_page` still passes them on, and a reader
/// that knows of the removal refuses them.
pub(super) fn forget(conn: &Connection, key: &str) -> Result<(), &'static str> {
    conn.execute(
        "DELETE FROM participant_records WHERE ?1 IN (signer, subject)",
        [key],
    )
    .map(drop)
    .map_err(|_| WRITE)
}
