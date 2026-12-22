//! The store's side of the personal network's catch-up: see `crate::catch_up`.
use super::*;
use crate::catch_up::{BYTES_MAX, CaughtUp, Digest, Entry, Membership, RECORDS_MAX, Reply, Wanted};

const SECTIONS: &str = "a shared computer takes no app sections";

/// Whose signed record is kept for each key.
struct Kept {
    /// The inviter of each key with a kept introduction.
    introductions: HashMap<String, String>,
    removals: HashSet<String>,
}
impl Kept {
    fn load(conn: &Connection) -> Result<Self, &'static str> {
        let mut kept = Self {
            introductions: HashMap::new(),
            removals: HashSet::new(),
        };
        for row in kept_rows(conn)? {
            kept.add(row.subject, row.introduction, row.signer);
        }
        Ok(kept)
    }
    fn add(&mut self, subject: String, introduction: bool, signer: String) {
        if introduction {
            self.introductions.entry(subject).or_insert(signer);
        } else {
            self.removals.insert(subject);
        }
    }
    fn note(&mut self, record: &SignedRecord) {
        let (subject, introduction) = match &record.body {
            RecordBody::Introduction { newcomer, .. } => (newcomer, true),
            RecordBody::Removal { subject, .. } => (subject, false),
        };
        self.add(subject.clone(), introduction, record.signer().into());
    }
}

struct KeptRow {
    seq: i64,
    subject: String,
    introduction: bool,
    signer: String,
    counter: u64,
}

/// Every applied membership record, in the order it was kept. Held removals are left out: they
/// have removed no one yet.
fn kept_rows(conn: &Connection) -> Result<Vec<KeptRow>, &'static str> {
    conn.prepare(
        "SELECT seq, subject, kind = 'introduction', signer, counter FROM membership_records WHERE held = 0 ORDER BY seq",
    )
    .and_then(|mut stmt| {
        stmt.query_map([], |row| {
            Ok(KeptRow {
                seq: row.get(0)?,
                subject: row.get(1)?,
                introduction: row.get(2)?,
                signer: row.get(3)?,
                counter: row.get::<_, i64>(4)? as u64,
            })
        })?
        .collect()
    })
    .map_err(|_| READ)
}

fn personal(conn: &Connection) -> Result<FleetRecord, &'static str> {
    let fleet = load_fleet(conn)?.ok_or("not in a fleet")?;
    if network_store(conn)? {
        return Err("not a personal fleet");
    }
    Ok(fleet)
}

/// The computer that let `key` in here, when it is a member (this computer included).
fn let_in_by(
    conn: &Connection,
    own: &str,
    key: &str,
) -> Result<Option<Option<String>>, &'static str> {
    if key == own {
        return conn
            .query_row("SELECT invited_by FROM local WHERE one = 1", [], |row| {
                row.get(0)
            })
            .map(Some)
            .map_err(|_| READ);
    }
    Ok(find_computer(conn, key)?.map(|computer| computer.invited_by))
}

/// Whether `signer` had the right to remove `key`, which is already removed here. A tombstone
/// from a join answer has no name, and names the computer that sent the answer, not the signer.
fn removed_by_right(
    conn: &Connection,
    fleet: &FleetRecord,
    kept: &Kept,
    signer: &str,
    key: &str,
) -> Result<bool, &'static str> {
    if signer == key
        || founder_may_remove(conn, fleet, signer)?
        || kept
            .introductions
            .get(key)
            .is_some_and(|by| by.as_str() == signer)
    {
        return Ok(true);
    }
    conn.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM tombstones WHERE key = ?1 AND signer = ?2 AND name IS NOT NULL)",
    )
    .and_then(|mut stmt| stmt.query_row([key, signer], |row| row.get(0)))
    .map_err(|_| READ)
}

/// Whether `apply_removal` would take a removal of `key` by `signer`. `member` is who let the key
/// in, when it is a member.
fn may_remove_here(
    conn: &Connection,
    fleet: &FleetRecord,
    member: &Option<Option<String>>,
    signer: &str,
    key: &str,
) -> Result<bool, &'static str> {
    if signer == key || founder_may_remove(conn, fleet, signer)? {
        return Ok(true);
    }
    Ok(
        find_computer(conn, signer)?.is_some_and(|c| c.state == State::Accepted)
            && member
                .as_ref()
                .is_none_or(|by| by.as_deref() == Some(signer)),
    )
}

/// Whether a record with this counter was applied or held here. A counter no store can hold
/// counts as seen, so nothing asks for it.
fn seen_before(conn: &Connection, signer: &str, counter: u64) -> Result<bool, &'static str> {
    let Ok(counter) = i64::try_from(counter) else {
        return Ok(true);
    };
    conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM records WHERE signer = ?1 AND counter = ?2)")
        .and_then(|mut stmt| stmt.query_row(params![signer, counter], |row| row.get(0)))
        .map_err(|_| READ)
}

/// Whether another record of `signer`'s with this counter is kept here. A signer that left and
/// joined again can use one counter twice, and only one of the two is kept.
fn counter_kept(conn: &Connection, signer: &str, counter: u64) -> Result<bool, &'static str> {
    let Ok(counter) = i64::try_from(counter) else {
        return Ok(true);
    };
    conn.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM membership_records WHERE signer = ?1 AND counter = ?2)",
    )
    .and_then(|mut stmt| stmt.query_row(params![signer, counter], |row| row.get(0)))
    .map_err(|_| READ)
}

/// The introductions this computer would still apply today, by inviter.
struct Introductions<'a> {
    /// Keys the peer's list gives a membership, so an unknown inviter may arrive in one reply.
    listed: HashSet<&'a str>,
    left: HashMap<&'a str, i64>,
}
impl<'a> Introductions<'a> {
    /// Takes one of `signer`'s introductions for today, when one is left.
    fn take(&mut self, conn: &Connection, signer: &'a str, now: f64) -> Result<bool, &'static str> {
        if !self.left.contains_key(signer) {
            let accepted = match find_computer(conn, signer)? {
                Some(computer) => computer.state == State::Accepted,
                None => self.listed.contains(signer) && !tombstoned(conn, signer)?,
            };
            let left = if accepted {
                INTRODUCTIONS_PER_DAY - introductions(conn, signer, now)?
            } else {
                0
            };
            self.left.insert(signer, left);
        }
        let left = self.left.get_mut(signer).ok_or(READ)?;
        *left -= 1;
        Ok(*left >= 0)
    }
}

fn held_here(conn: &Connection, signer: &str, key: &str) -> Result<bool, &'static str> {
    conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM held WHERE signer = ?1 AND subject = ?2)")
        .and_then(|mut stmt| stmt.query_row([signer, key], |row| row.get(0)))
        .map_err(|_| READ)
}

impl FleetDb {
    /// What this computer holds of the personal network, in key order: the signed introduction or
    /// removal it keeps for each key, and the version of each computer record it would serve. A
    /// member or a removal whose signed record is not kept has no membership here.
    pub fn catch_up_entries(&self, own: &iroh::EndpointId) -> Result<Vec<Entry>, &'static str> {
        personal(&self.conn)?;
        let mut entries: BTreeMap<String, Entry> = BTreeMap::new();
        let gone: HashSet<String> = self
            .conn
            .prepare("SELECT key FROM tombstones")
            .and_then(|mut stmt| stmt.query_map([], |row| row.get(0))?.collect())
            .map_err(|_| READ)?;
        for row in kept_rows(&self.conn)? {
            // A removed key's introduction no longer counts.
            if row.introduction && gone.contains(&row.subject) {
                continue;
            }
            let (signer, counter) = (row.signer, row.counter);
            entries.entry(row.subject.clone()).or_insert(Entry {
                key: row.subject,
                membership: Some(if row.introduction {
                    Membership::Introduced { signer, counter }
                } else {
                    Membership::Removed { signer, counter }
                }),
                version: 0,
                sections: false,
            });
        }
        let shared = shared_mark(&self.conn)?;
        // The rows `served_record` and the shared-computer rule would serve, without checking
        // each signature: the reply does that for the few records it sends.
        let versions: Vec<(String, u64, bool)> = self
            .conn
            .prepare(
                "SELECT r.key, r.version, json_extract(r.record, '$.body.apps') != '{}' FROM computer_records r LEFT JOIN computers c ON c.key = r.key
                 WHERE (r.key = ?1 OR (c.state = 'accepted' AND json_extract(r.record, '$.body.name') = c.name))
                   AND (NOT ?2 OR json_extract(r.record, '$.body.apps') = '{}')",
            )
            .and_then(|mut stmt| {
                stmt.query_map(params![own.to_string(), shared], |row| {
                    Ok((row.get(0)?, row.get::<_, i64>(1)? as u64, row.get(2)?))
                })?
                .collect()
            })
            .map_err(|_| READ)?;
        for (key, version, sections) in versions {
            let entry = entries.entry(key.clone()).or_insert(Entry {
                key,
                membership: None,
                version: 0,
                sections: false,
            });
            entry.version = version;
            entry.sections = sections;
        }
        Ok(entries.into_values().collect())
    }

    pub fn catch_up_digest(&self, own: &iroh::EndpointId) -> Result<Digest, &'static str> {
        Ok(Digest::of(&self.catch_up_entries(own)?))
    }

    /// The records of `theirs` this computer lacks and may apply or keep, for at most
    /// `RECORDS_MAX` keys, removals first. A repeated record, an introduction past its inviter's
    /// limit for the day, a change its signer has no right to here and, on a shared computer, a
    /// record with app sections are left out, so they are not sent again every round. The caller
    /// bounds `theirs`.
    pub fn catch_up_wanted(
        &self,
        own: &iroh::EndpointId,
        theirs: &[Entry],
        now: f64,
    ) -> Result<Vec<Wanted>, &'static str> {
        // One read of the store for the whole list: a lookup outside one locks the file each time.
        let conn = &self.conn.unchecked_transaction().map_err(|_| READ)?;
        let fleet = personal(conn)?;
        let own = own.to_string();
        let kept = Kept::load(conn)?;
        let shared = shared_mark(conn)?;
        let mut today = Introductions {
            listed: theirs
                .iter()
                .filter(|entry| entry.membership.is_some())
                .map(|entry| entry.key.as_str())
                .collect(),
            left: HashMap::new(),
        };
        let mut wanted = Vec::new();
        for entry in theirs {
            let key = entry.key.as_str();
            if !wire::hex64(key) {
                continue;
            }
            let mut want = Wanted {
                key: key.into(),
                introduction: false,
                removal: false,
                record: false,
            };
            let gone = tombstoned(conn, key)?;
            let member = let_in_by(conn, &own, key)?;
            match &entry.membership {
                Some(Membership::Introduced { signer, counter })
                    if !gone && !kept.introductions.contains_key(key) =>
                {
                    want.introduction = match &member {
                        Some(by) => {
                            by.as_ref() == Some(signer) && !counter_kept(conn, signer, *counter)?
                        }
                        None => {
                            *signer != own
                                && !seen_before(conn, signer, *counter)?
                                && today.take(conn, signer, now)?
                        }
                    };
                }
                Some(Membership::Removed { signer, counter }) if gone => {
                    want.removal = !kept.removals.contains(key)
                        && !counter_kept(conn, signer, *counter)?
                        && removed_by_right(conn, &fleet, &kept, signer, key)?;
                }
                Some(Membership::Removed { signer, counter }) => {
                    want.removal = *signer != own
                        && !seen_before(conn, signer, *counter)?
                        && may_remove_here(conn, &fleet, &member, signer, key)?;
                    // The introduction goes first: a removal by its inviter is held without it, and
                    // so would be the computers it let in before it was removed.
                    want.introduction =
                        member.is_none() && (want.removal || held_here(conn, signer, key)?);
                }
                _ => {}
            }
            let removed = gone || matches!(entry.membership, Some(Membership::Removed { .. }));
            if entry.version > 0 && !removed && key != own && !(shared && entry.sections) {
                let held: Option<i64> = conn
                    .prepare_cached("SELECT version FROM computer_records WHERE key = ?1")
                    .and_then(|mut stmt| stmt.query_row([key], |row| row.get(0)))
                    .optional()
                    .map_err(|_| READ)?;
                let accepted = match &member {
                    Some(_) => {
                        find_computer(conn, key)?.is_some_and(|c| c.state == State::Accepted)
                    }
                    None => want.introduction,
                };
                want.record = accepted && (held.unwrap_or(0) as u64) < entry.version;
            }
            if want.introduction || want.removal || want.record {
                wanted.push(want);
            }
        }
        wanted.sort_by_key(|want| !want.removal);
        wanted.truncate(RECORDS_MAX);
        Ok(wanted)
    }

    /// The signed records a peer asked for, up to `RECORDS_MAX` of them and `BYTES_MAX` bytes, for
    /// the first `RECORDS_MAX` keys it names. The peer asks again for the rest.
    pub fn catch_up_reply(
        &self,
        own: &iroh::EndpointId,
        wanted: &[Wanted],
    ) -> Result<Reply, &'static str> {
        self.catch_up_reply_within(own, wanted, RECORDS_MAX, BYTES_MAX)
    }

    pub(super) fn catch_up_reply_within(
        &self,
        own: &iroh::EndpointId,
        wanted: &[Wanted],
        records: usize,
        bytes: usize,
    ) -> Result<Reply, &'static str> {
        personal(&self.conn)?;
        let wanted = &wanted[..wanted.len().min(RECORDS_MAX)];
        let by_key: HashMap<&str, &Wanted> = wanted
            .iter()
            .map(|wanted| (wanted.key.as_str(), wanted))
            .collect();
        let mut asked = Vec::new();
        let mut sent = HashSet::new();
        // What each key's records take together: count, then bytes.
        let mut sizes: HashMap<String, (usize, usize)> = HashMap::new();
        let rows = kept_rows(&self.conn)?;
        let removals: HashSet<&str> = rows
            .iter()
            .filter(|row| !row.introduction)
            .map(|row| row.subject.as_str())
            .collect();
        for row in &rows {
            let Some(wanted) = by_key.get(row.subject.as_str()) else {
                continue;
            };
            // The peer may have read the list before the removal was applied here, so a removed
            // computer's introduction goes with its removal, asked for or not, or stays here.
            let wanted = if row.introduction {
                wanted.introduction
                    && (removals.contains(row.subject.as_str())
                        || !tombstoned(&self.conn, &row.subject)?)
            } else {
                wanted.removal || wanted.introduction
            };
            if !wanted || !sent.insert((row.subject.clone(), row.introduction)) {
                continue;
            }
            let text: String = self
                .conn
                .query_row(
                    "SELECT record FROM membership_records WHERE seq = ?1",
                    [row.seq],
                    |row| row.get(0),
                )
                .map_err(|_| READ)?;
            let size = sizes.entry(row.subject.clone()).or_default();
            size.0 += 1;
            size.1 += text.len();
            asked.push((row.subject.as_str(), text));
        }
        let mut remaining = bytes;
        let mut reply = Reply::default();
        // Both of a key's records go or neither does: an introduction without its removal would let
        // the removed computer in until the next round.
        let mut taken = HashSet::new();
        let (mut count, mut full) = (0, false);
        for (key, text) in &asked {
            if !taken.contains(key) {
                let (more, size) = sizes[*key];
                full = full || size > remaining || count + more > records;
                if full {
                    continue;
                }
                count += more;
                remaining -= size;
                taken.insert(key);
            }
            reply
                .membership
                .push(serde_json::from_str(text).map_err(|_| READ)?);
        }
        if full {
            return Ok(reply);
        }
        let shared = shared_mark(&self.conn)?;
        let mut sent = HashSet::new();
        for wanted in wanted.iter().filter(|wanted| wanted.record) {
            let Some(key) = fleet::public_key(&wanted.key) else {
                continue;
            };
            if !sent.insert(&wanted.key) {
                continue;
            }
            let Some(record) = self
                .served_record(own, &key)?
                .filter(|record| !shared || record.body.apps.is_empty())
            else {
                continue;
            };
            let size = serde_json::to_vec(&record).map_err(|_| READ)?.len();
            if size > remaining || reply.membership.len() + reply.computers.len() == records {
                break;
            }
            remaining -= size;
            reply.computers.push(record);
        }
        Ok(reply)
    }

    /// Applies each record of a reply by itself, so a bad one is dropped and the rest still
    /// apply. A membership record goes through `apply`'s checks. A computer record goes through
    /// `apply_computer`'s, and its computer must be accepted; it needs no announcement, because
    /// the computer it describes signed it. Stops when a record takes this computer out.
    pub fn apply_catch_up(
        &mut self,
        node: &iroh::EndpointId,
        own_name: &str,
        reply: &Reply,
        now: f64,
    ) -> Result<CaughtUp, &'static str> {
        personal(&self.conn)?;
        if reply.membership.len() + reply.computers.len() > RECORDS_MAX {
            return Err("the catch-up reply is too large");
        }
        let mut kept = Kept::load(&self.conn)?;
        let mut caught = CaughtUp::default();
        for record in &reply.membership {
            // Checked before the store is locked, so a forged record costs no write lock.
            if let Err(error) = record.verify() {
                caught.dropped.push(error);
                continue;
            }
            match self.keep_known(node, &kept, record) {
                Ok(true) => {
                    kept.note(record);
                    caught.kept += 1;
                    continue;
                }
                Ok(false) => {}
                Err(error) => {
                    caught.dropped.push(error);
                    continue;
                }
            }
            match self.apply(node, own_name, record, now) {
                Ok(applied) => {
                    if applied != Applied::Held {
                        kept.note(record);
                    }
                    if let Applied::Removed(key) = &applied {
                        kept.removals.insert(key.to_string());
                    }
                    let left = applied == Applied::LeftFleet;
                    caught.applied.push(applied);
                    if left {
                        return Ok(caught);
                    }
                }
                Err(error) => caught.dropped.push(error),
            }
        }
        for record in &reply.computers {
            match record
                .verify()
                .and_then(|()| self.apply_caught_up(node, record))
            {
                Ok(()) => caught.computers.push(record.body.key.clone()),
                Err(error) => caught.dropped.push(error),
            }
        }
        Ok(caught)
    }

    /// Keeps the signed form of a change this computer already knows without one: a member it
    /// learned of from its join answer or before stores kept them, let in by that signer, or a
    /// removal by a signer with the right to it. Nothing else changes, and the day's introduction
    /// limit is not touched. False when the record is not such a change. The caller has checked its
    /// signature.
    fn keep_known(
        &mut self,
        node: &iroh::EndpointId,
        kept: &Kept,
        record: &SignedRecord,
    ) -> Result<bool, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let fleet = personal(&tx)?;
        if record.fleet() != fleet.body.id {
            return Ok(false);
        }
        let known = match &record.body {
            RecordBody::Introduction {
                inviter, newcomer, ..
            } => {
                !kept.introductions.contains_key(newcomer)
                    && !tombstoned(&tx, newcomer)?
                    && let_in_by(&tx, &node.to_string(), newcomer)?
                        .flatten()
                        .as_ref()
                        == Some(inviter)
            }
            RecordBody::Removal {
                signer, subject, ..
            } => {
                !kept.removals.contains(subject)
                    && tombstoned(&tx, subject)?
                    && removed_by_right(&tx, &fleet, kept, signer, subject)?
            }
        };
        if !known || counter_kept(&tx, record.signer(), record.counter())? {
            return Ok(false);
        }
        keep_record(&tx, record, false)?;
        // This computer signed it before it left and joined again, which started its counter over.
        if record.signer() == node.to_string() {
            let counter = i64::try_from(record.counter()).map_err(|_| WRITE)?;
            tx.execute(
                "UPDATE local SET next_counter = MAX(next_counter, ?1) WHERE one = 1",
                [counter.checked_add(1).ok_or(WRITE)?],
            )
            .map_err(|_| WRITE)?;
        }
        tx.commit().map_err(|_| WRITE)?;
        Ok(true)
    }

    fn apply_caught_up(
        &mut self,
        node: &iroh::EndpointId,
        record: &ComputerRecord,
    ) -> Result<(), &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        if shared_mark(&tx)? && !record.body.apps.is_empty() {
            return Err(SECTIONS);
        }
        still_accepted(&tx, &record.body.key)?;
        // A newer or older version is fine; another record under the announced one is not.
        if load_announcement(&tx, &record.body.key)?
            .is_some_and(|held| held.version == record.body.version && !held.matches(record))
        {
            return Err("the record is not the one announced");
        }
        apply_computer_record(&tx, node, record)?;
        tx.commit().map_err(|_| WRITE)
    }
}
