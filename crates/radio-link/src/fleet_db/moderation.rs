//! The moderation records this computer keeps for one network: see `crate::moderation`.
//! Every record that passes is kept beside the others for its target: an undo names one record, so
//! what holds must be the same whichever of them a computer hears first.
use super::*;
use crate::moderation::{
    self, Act, LINKED, ModerationBody, ModerationRecord, PAGE_MAX, Page, Target,
};

/// How many hidden messages and undos by one signer this computer keeps, and as many removals and
/// mutes counted apart, so a flood of messages to hide never costs a moderator the removal that
/// ends it.
pub const MODERATION_PER_SIGNER: i64 = 1_000;
/// How many signers at both caps this computer keeps records for, the founder aside.
pub const MODERATION_SIGNERS: i64 = ROLE_MAX as i64;
/// The most records in a network by everyone but the founder, who has their own caps only.
pub const MODERATION_MAX: i64 = MODERATION_SIGNERS * 2 * MODERATION_PER_SIGNER;

const NOTHING_UNDID: &str = "(acts.kind = 'remove' OR NOT EXISTS (
    SELECT 1 FROM moderation AS undo WHERE undo.kind = 'lift' AND undo.room = ''
        AND undo.target = acts.id AND NOT (acts.kind = 'mute' AND undo.signer = acts.target)))";

/// Against the network record held now, an act counts unless it targets the founder,
/// or targets a moderator without the founder signing it.
const EFFECTIVE_ACT: &str = "acts.target IS NOT (SELECT json_extract(record, '$.body.founder') FROM fleet)
    AND (acts.signer = (SELECT json_extract(record, '$.body.founder') FROM fleet)
        OR acts.target NOT IN (SELECT value FROM fleet, json_each(fleet.record, '$.body.moderators')))";

/// Whether a network removal counts against the record held now; `key` is an SQL
/// expression from this crate, never a value from outside.
pub(super) fn removed(key: &str) -> String {
    format!(
        "(EXISTS (SELECT 1 FROM moderation AS acts
        WHERE kind = 'remove' AND room = '' AND target = {key} AND {EFFECTIVE_ACT})
        OR EXISTS (SELECT 1 FROM out_notice AS notice WHERE one = 1 AND notice.key = {key}
            AND notice.key IS NOT (SELECT json_extract(record, '$.body.founder') FROM fleet)
            AND notice.founder IS (SELECT json_extract(record, '$.body.founder') FROM fleet)
            AND (notice.key NOT IN (SELECT value FROM fleet, json_each(fleet.record, '$.body.moderators'))
                OR (notice.epoch, notice.record) >=
                   ((SELECT json_extract(record, '$.body.epoch') FROM fleet),
                    (SELECT json_extract(record, '$.body.version') FROM fleet)))))"
    )
}

const HIDDEN_NUMBERS: &str = "SELECT value FROM json_each(?2) AS numbers WHERE EXISTS (
    SELECT 1 FROM moderation AS acts WHERE kind = 'hide' AND room = ?1
        AND target = CAST(numbers.value AS TEXT)";

const ALL_HIDDEN_NUMBERS: &str = "SELECT DISTINCT target FROM moderation AS acts
    WHERE kind = 'hide' AND room = ?1";

const HIDDEN_MESSAGE: &str = "SELECT 1 FROM moderation AS acts
    WHERE kind = 'hide' AND room = ?1 AND target = ?2";

const MUTE_SUBJECT: &str = "SELECT 1 FROM moderation AS acts
    WHERE kind = 'mute' AND room = ?1 AND target = ?2";

const ROOM_ACTS: &str = "SELECT seq, record, 0 FROM moderation AS acts
    WHERE kind IN ('hide', 'mute') AND room = ?1 AND seq > ?2";

/// Those that somebody undid, in the place of the undo.
const ROOM_UNDONE: &str = "UNION ALL
    SELECT undo.seq, acts.record, 1 FROM moderation AS undo JOIN moderation AS acts ON acts.id = undo.target
    WHERE undo.kind = 'lift' AND undo.room = '' AND undo.seq > ?2
        AND acts.kind IN ('hide', 'mute') AND acts.room = ?1";

/// What happened in one room, in the order this computer kept it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoomModeration {
    /// The hides and mutes that stand.
    pub records: Vec<ModerationRecord>,
    /// Those that were undone.
    pub undone: Vec<ModerationRecord>,
    /// The place to go on from.
    pub through: u64,
    /// Whether there is more after it.
    pub more: bool,
}

impl FleetDb {
    /// One removal that counts here, the current founder's first, then the oldest kept.
    pub fn removal_notice(&self, key: &str) -> Result<Option<ModerationRecord>, &'static str> {
        if !network_store(&self.conn)? {
            return Ok(None);
        }
        let sql = format!(
            "SELECT record FROM moderation AS acts
            WHERE kind = 'remove' AND room = '' AND target = ?1 AND {EFFECTIVE_ACT}
            ORDER BY signer = (SELECT json_extract(record, '$.body.founder') FROM fleet) DESC, seq
            LIMIT 1"
        );
        Ok(records(&self.conn, &sql, [key])?.into_iter().next())
    }

    /// Keeps the founder's notice only when it counts against this computer now.
    pub fn take_relay_notice(
        &mut self,
        notice: &crate::relay_out::Notice,
    ) -> Result<bool, &'static str> {
        if check_relay_notice(&self.conn, notice)?.is_none() {
            return Ok(false);
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let Some((own, founder)) = check_relay_notice(&tx, notice)? else {
            return Ok(false);
        };
        let was_out = gone(&tx, &own)?;
        tx.execute(
            "INSERT INTO out_notice (one, key, founder, epoch, record) VALUES (1, ?1, ?2, ?3, ?4)
            ON CONFLICT(one) DO UPDATE SET key = excluded.key, founder = excluded.founder,
                epoch = excluded.epoch, record = excluded.record",
            params![own, founder, notice.epoch as i64, notice.record as i64],
        )
        .map_err(|_| WRITE)?;
        let is_out = gone(&tx, &own)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(!was_out && is_out)
    }

    /// Takes a refusal's record only when it removes this computer's stored key.
    pub fn take_notice(
        &mut self,
        record: &ModerationRecord,
        from: &iroh::EndpointId,
    ) -> Result<bool, &'static str> {
        let own = stored_own_key(&self.conn)?;
        if !matches!(&record.body.act, Act::Remove { subject } if Some(subject) == own.as_ref()) {
            return Err("not a removal of this computer");
        }
        self.apply_moderation(record, from)
    }

    /// For a network's own store: whether this computer is out, even after its membership was cleared.
    pub fn removed_here(&self) -> Result<bool, &'static str> {
        let index: bool = self
            .conn
            .query_row("SELECT EXISTS(SELECT 1 FROM networks)", [], |row| {
                row.get(0)
            })
            .map_err(|_| READ)?;
        if index {
            return Ok(false);
        }
        if load_fleet(&self.conn)?.is_none() {
            return Ok(true);
        }
        stored_own_key(&self.conn)?
            .map(|own| gone(&self.conn, &own))
            .unwrap_or(Ok(false))
    }

    /// Signs an act with this computer's own network key and keeps it, or answers its own record of
    /// the same act that stands. Another signer's is no answer: a computer where that signer is past
    /// their cap holds none, and a moderator could use that to keep the others from acting.
    pub fn moderate(
        &mut self,
        key: &iroh::SecretKey,
        act: Act,
    ) -> Result<ModerationRecord, &'static str> {
        let own = self.moderation_key(key)?;
        let fleet = network(&self.conn)?;
        let body = ModerationBody::new(fleet.body.id.clone(), own.clone(), act)?;
        if let Some(reason) = refusal(&self.conn, &fleet, &body, Some(&own))? {
            return Err(reason);
        }
        if let Some(record) = self.moderation_signed(&own, &body.act)? {
            return Ok(record);
        }
        let record = moderation::sign(body, key);
        self.keep_moderation(&record, &key.public(), Some(&own))?;
        Ok(record)
    }

    /// Undoes a hide or a mute: one signed undo for each record of it that stands here, whoever
    /// signed it, the oldest first. Past this signer's cap, or the network's, the rest still stand.
    pub fn undo_moderation(
        &mut self,
        key: &iroh::SecretKey,
        target: &Target,
    ) -> Result<Vec<ModerationRecord>, &'static str> {
        if !matches!(target.kind, "hide" | "mute") {
            return Err("only a hidden message or a mute can be undone");
        }
        let own = self.moderation_key(key)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let fleet = network(&tx)?;
        let undone = standing(&tx, target)?;
        let mut undos = Vec::new();
        for record in &undone {
            let act = Act::Lift {
                record: record.id(),
            };
            undos.push(ModerationBody::new(
                fleet.body.id.clone(),
                own.clone(),
                act,
            )?);
        }
        let first = undos.first().ok_or("nothing to undo")?;
        if let Some(reason) = refusal(&tx, &fleet, first, Some(&own))? {
            return Err(reason);
        }
        if target.kind == "mute" && target.name == own {
            return Err("nobody undoes their own mute");
        }
        undos.truncate(room_left(&tx, &fleet, first)?);
        let undos: Vec<_> = undos
            .into_iter()
            .map(|body| moderation::sign(body, key))
            .collect();
        for undo in &undos {
            insert(&tx, undo, &undo.id())?;
        }
        tx.commit().map_err(|_| WRITE)?;
        Ok(undos)
    }

    /// Checks a record that `from`, a member, handed over and keeps it. False when this computer
    /// holds that record: the one handed over is then not checked further, its signature included,
    /// so pass on the one kept, never that one. `from` is the key the link authenticated, never one
    /// read from a message.
    pub fn apply_moderation(
        &mut self,
        record: &ModerationRecord,
        from: &iroh::EndpointId,
    ) -> Result<bool, &'static str> {
        let own = stored_own_key(&self.conn)?;
        self.keep_moderation(record, from, own.as_deref())
    }

    /// Checks and keeps what it can of the records `from` answered a catch-up with. A refused one is
    /// left out, since two honest computers may hold different records; only a store that fails stops it.
    /// True when a removal was newly kept.
    pub fn apply_moderation_page(
        &mut self,
        records: &[ModerationRecord],
        from: &iroh::EndpointId,
    ) -> Result<bool, &'static str> {
        let mut removed = false;
        for record in records {
            match self.apply_moderation(record, from) {
                Ok(true) => removed |= matches!(record.body.act, Act::Remove { .. }),
                Err(error @ (READ | WRITE)) => return Err(error),
                _ => {}
            }
        }
        Ok(removed)
    }

    /// The records kept after place `after`, at most `PAGE_MAX`. A place this store has not reached
    /// is read as 0: the asker knew it before it was put back from a copy.
    pub fn moderation_page(&self, after: u64) -> Result<Page, &'static str> {
        self.moderation_page_for(after, true)
    }

    /// The same, without the mutes of linked networks' members for an asker that can't read one.
    pub fn moderation_page_for(
        &self,
        after: u64,
        linked_mutes: bool,
    ) -> Result<Page, &'static str> {
        let newest: i64 = self
            .conn
            .query_row("SELECT COALESCE(MAX(seq), 0) FROM moderation", [], |row| {
                row.get(0)
            })
            .map_err(|_| READ)?;
        let after = i64::try_from(after)
            .ok()
            .filter(|after| *after <= newest)
            .unwrap_or(0);
        let mut kept: Vec<(i64, String)> = self
            .conn
            .prepare(
                "SELECT seq, record FROM moderation WHERE seq > ?1 AND (?3 OR NOT instr(target, ?4) = 1)
                ORDER BY seq LIMIT ?2",
            )
            .and_then(|mut stmt| {
                stmt.query_map(params![after, PAGE_MAX as i64 + 1, linked_mutes, LINKED], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect()
            })
            .map_err(|_| READ)?;
        let more = kept.len() > PAGE_MAX;
        kept.truncate(PAGE_MAX);
        Ok(Page {
            through: kept.last().map_or(after, |(seq, _)| *seq) as u64,
            records: kept
                .iter()
                .map(|(_, text)| serde_json::from_str(text).map_err(|_| READ))
                .collect::<Result<_, _>>()?,
            more,
        })
    }

    /// Who moderates here now, the founder first: each named one whose computer is accepted.
    pub fn moderators(&self) -> Result<Vec<String>, &'static str> {
        let own = stored_own_key(&self.conn)?;
        let body = network(&self.conn)?.body;
        let mut keys = vec![];
        for key in std::iter::once(body.founder).chain(body.moderators) {
            if accepted(&self.conn, &key, own.as_deref())? {
                keys.push(key);
            }
        }
        Ok(keys)
    }

    /// What was hidden, muted or undone in the room of this name and kept here after place `after`, at most
    /// `most` of them.
    pub fn room_moderation(
        &self,
        room: &str,
        after: u64,
        most: usize,
    ) -> Result<RoomModeration, &'static str> {
        let tx = self.conn.unchecked_transaction().map_err(|_| READ)?;
        let newest: i64 = tx
            .query_row("SELECT COALESCE(MAX(seq), 0) FROM moderation", [], |row| {
                row.get(0)
            })
            .map_err(|_| READ)?;
        let sql = format!(
            "{ROOM_ACTS} AND {NOTHING_UNDID} {ROOM_UNDONE} AND NOT {NOTHING_UNDID} ORDER BY 1 LIMIT ?3"
        );
        let mut kept: Vec<(i64, String, bool)> = tx
            .prepare_cached(&sql)
            .and_then(|mut stmt| {
                let after = i64::try_from(after).unwrap_or(i64::MAX);
                stmt.query_map(params![room, after, most as i64 + 1], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })?
                .collect()
            })
            .map_err(|_| READ)?;
        let mut page = RoomModeration {
            through: newest as u64,
            more: kept.len() > most,
            ..Default::default()
        };
        kept.truncate(most);
        if let (Some((seq, ..)), true) = (kept.last(), page.more) {
            page.through = *seq as u64;
        }
        for (_, text, undone) in kept {
            let record = serde_json::from_str(&text).map_err(|_| READ)?;
            if undone {
                page.undone.push(record);
            } else {
                page.records.push(record);
            }
        }
        Ok(page)
    }

    /// Who may sign, as the check here sees it: the founder and each moderator, and whether each is
    /// an accepted computer. A record refused before this changed may be taken after.
    pub(crate) fn moderation_signers(
        &self,
        own: &iroh::EndpointId,
    ) -> Result<Vec<(String, bool)>, &'static str> {
        let (own, body) = (own.to_string(), network(&self.conn)?.body);
        std::iter::once(body.founder)
            .chain(body.moderators)
            .map(|key| Ok((key.clone(), accepted(&self.conn, &key, Some(&own))?)))
            .collect()
    }

    /// The records kept, in the order this computer kept them.
    pub fn moderation(&self) -> Result<Vec<ModerationRecord>, &'static str> {
        records(&self.conn, "SELECT record FROM moderation ORDER BY seq", [])
    }

    /// The record of `act` by `signer` that stands here: what `moderate` answers with in place of a
    /// new one.
    pub fn moderation_signed(
        &self,
        signer: &str,
        act: &Act,
    ) -> Result<Option<ModerationRecord>, &'static str> {
        Ok(standing(&self.conn, &act.target())?
            .into_iter()
            // A hide made for another message under the same number hides nothing.
            .find(|record| {
                record.body.signer == signer
                    && (!matches!(act, Act::Hide { .. }) || record.body.act == *act)
            }))
    }

    /// Which of these numbers have a standing hide in this room, whatever its message hash.
    pub fn hidden_numbers(&self, room: &str, seqs: &[u64]) -> Result<Vec<u64>, &'static str> {
        let seqs: Vec<_> = seqs.iter().map(u64::to_string).collect();
        let seqs = serde_json::to_string(&seqs).map_err(|_| READ)?;
        self.conn
            .prepare_cached(&format!("{HIDDEN_NUMBERS} AND {NOTHING_UNDID})"))
            .and_then(|mut stmt| {
                stmt.query_map(params![room, seqs], |row| row.get::<_, String>(0))?
                    .map(|number| number?.parse().map_err(|_| rusqlite::Error::InvalidQuery))
                    .collect()
            })
            .map_err(|_| READ)
    }

    /// Every number with a standing hide in this room, in ascending order.
    pub fn all_hidden_numbers(&self, room: &str) -> Result<Vec<u64>, &'static str> {
        let mut numbers: Vec<u64> = self
            .conn
            .prepare_cached(&format!("{ALL_HIDDEN_NUMBERS} AND {NOTHING_UNDID}"))
            .and_then(|mut stmt| {
                stmt.query_map([room], |row| row.get::<_, String>(0))?
                    .map(|number| number?.parse().map_err(|_| rusqlite::Error::InvalidQuery))
                    .collect()
            })
            .map_err(|_| READ)?;
        numbers.sort_unstable();
        Ok(numbers)
    }

    /// Whether a standing hide names this exact message under this number.
    pub fn hides(&self, room: &str, seq: u64, message: &str) -> Result<bool, &'static str> {
        self.conn
            .prepare_cached(&format!(
                "SELECT EXISTS({HIDDEN_MESSAGE} AND {NOTHING_UNDID}
                    AND json_extract(record, '$.body.act.message') = ?3)"
            ))
            .and_then(|mut stmt| {
                stmt.query_row(params![room, seq.to_string(), message], |row| row.get(0))
            })
            .map_err(|_| READ)
    }

    /// Muted participants and the number after which their messages do not count.
    pub fn mutes(&self, room: &str) -> Result<Vec<(String, u64)>, &'static str> {
        let mutes = self.mutes_as("target, '', MIN(after)", room, false, "GROUP BY target")?;
        Ok(mutes
            .into_iter()
            .map(|(target, _, after)| (target, after))
            .collect())
    }

    /// Each standing mute of somebody of the linked network: the `linked_subject` in the record, its signer, and
    /// the number after which their messages do not count. Whom it fits, and whether its signer may mute them, is
    /// for the reader to find out: a signer can write any hash.
    pub fn linked_mutes(&self, room: &str) -> Result<Vec<(String, String, u64)>, &'static str> {
        let mut mutes = self.mutes_as("target, signer, after", room, true, "")?;
        for (subject, ..) in &mut mutes {
            subject.drain(..LINKED.len());
        }
        Ok(mutes)
    }

    fn mutes_as(
        &self,
        columns: &str,
        room: &str,
        linked: bool,
        group: &str,
    ) -> Result<Vec<(String, String, u64)>, &'static str> {
        if load_fleet(&self.conn)?.is_none() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT {columns} FROM moderation AS acts
            WHERE kind = 'mute' AND room = ?1 AND {EFFECTIVE_ACT}
                AND {NOTHING_UNDID} AND (instr(target, ?2) = 1) = ?3
            {group} ORDER BY target"
        );
        self.conn
            .prepare(&sql)
            .and_then(|mut stmt| {
                stmt.query_map(params![room, LINKED, linked], |row| {
                    let after: i64 = row.get(2)?;
                    let after = u64::try_from(after)
                        .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(2, after))?;
                    Ok((row.get(0)?, row.get(1)?, after))
                })?
                .collect()
            })
            .map_err(|_| READ)
    }

    /// Whether a mute of this subject has an effect in this room.
    pub fn muted(&self, room: &str, subject: &str) -> Result<bool, &'static str> {
        if load_fleet(&self.conn)?.is_none() {
            return Ok(false);
        }
        self.conn
            .query_row(
                &format!("SELECT EXISTS({MUTE_SUBJECT} AND {EFFECTIVE_ACT} AND {NOTHING_UNDID})"),
                params![room, subject],
                |row| row.get(0),
            )
            .map_err(|_| READ)
    }

    /// Whether `key` is or was one of this network's, as far as this computer has heard: its own, the
    /// founder's, a moderator's or another computer's. A moderator's removal alone says nothing of that, since
    /// it can name any key.
    pub fn knows(&self, key: &str) -> Result<bool, &'static str> {
        if stored_own_key(&self.conn)?.as_deref() == Some(key) {
            return Ok(true);
        }
        let named = load_fleet(&self.conn)?.is_some_and(|fleet| {
            fleet.body.founder == key || fleet.body.moderators.iter().any(|named| named == key)
        });
        crate::fleet::public_key(key).ok_or("not a computer key")?;
        Ok(named
            || self
                .conn
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM computers WHERE key = ?1 AND state = 'accepted')
                        OR EXISTS(SELECT 1 FROM tombstones WHERE key = ?1)",
                )
                .and_then(|mut stmt| stmt.query_row([key], |row| row.get(0)))
                .map_err(|_| READ)?)
    }

    /// How many records of what is done to `target` stand here.
    pub fn moderation_standing(&self, target: &Target) -> Result<usize, &'static str> {
        standing(&self.conn, target).map(|records| records.len())
    }

    /// This computer's own network key as text, when `key` is it.
    fn moderation_key(&self, key: &iroh::SecretKey) -> Result<String, &'static str> {
        let own = key.public().to_string();
        if stored_own_key(&self.conn)?.is_some_and(|stored| stored != own) {
            return Err("that is not this computer's key");
        }
        Ok(own)
    }

    fn keep_moderation(
        &mut self,
        record: &ModerationRecord,
        from: &iroh::EndpointId,
        own: Option<&str>,
    ) -> Result<bool, &'static str> {
        let id = record.id();
        // Asked first on a plain read, so what is refused or known never takes the write lock, and
        // the signature before the counts, which cost more on a full table.
        let Some(fleet) = check(&self.conn, record, &id, from, own)? else {
            return Ok(false);
        };
        record.verify()?;
        room_left(&self.conn, &fleet, &record.body)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let Some(fleet) = check(&tx, record, &id, from, own)? else {
            return Ok(false);
        };
        room_left(&tx, &fleet, &record.body)?;
        insert(&tx, record, &id)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(true)
    }
}

fn check_relay_notice(
    conn: &Connection,
    notice: &crate::relay_out::Notice,
) -> Result<Option<(String, String)>, &'static str> {
    let fleet = network(conn)?;
    let own = stored_own_key(conn)?.ok_or("this computer has no stored key")?;
    let body = fleet.body;
    if notice.network != body.id || own == body.founder {
        return Err("not a notice for this computer");
    }
    notice.verify(&own, &body.founder)?;
    if body.moderators.contains(&own) && (body.epoch, body.version) > (notice.epoch, notice.record)
    {
        return Ok(None);
    }
    let held: Option<(String, i64, i64)> = conn
        .query_row(
            "SELECT founder, epoch, record FROM out_notice WHERE one = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|_| READ)?;
    if held.is_some_and(|(founder, epoch, record)| {
        founder == body.founder && (epoch, record) >= (notice.epoch as i64, notice.record as i64)
    }) {
        return Ok(None);
    }
    Ok(Some((own, body.founder)))
}

/// The record of the network this store is for.
pub(super) fn network(conn: &Connection) -> Result<FleetRecord, &'static str> {
    if !network_store(conn)? {
        return Err("not a network store");
    }
    load_fleet(conn)?.ok_or(READ)
}

/// Everything but the signature and the caps: the network's record when the record handed over is
/// to be kept, none when it is held already. Keys are compared as text; `verify` takes only the one
/// lowercase spelling of each.
fn check(
    conn: &Connection,
    record: &ModerationRecord,
    id: &str,
    from: &iroh::EndpointId,
    own: Option<&str>,
) -> Result<Option<FleetRecord>, &'static str> {
    let fleet = network(conn)?;
    if record.body.network != fleet.body.id {
        return Err("not this network's record");
    }
    let from = from.to_string();
    if !accepted(conn, &from, own)? {
        return Err("not a member");
    }
    let held: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM moderation WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )
        .map_err(|_| READ)?;
    if held {
        return Ok(None);
    }
    // The founder's own computer took the record under the moderators of that time, so it is
    // believed for a signer who no longer is one and for a subject who has become one since.
    // Nothing in a record proves when it was signed, so nobody else is.
    let founder = fleet.body.founder.as_str();
    if (from != founder || record.body.act.subject() == Some(founder))
        && let Some(reason) = refusal(conn, &fleet, &record.body, own)?
    {
        return Err(reason);
    }
    Ok(Some(fleet))
}

/// Why the signer may not do this under the network's record held now, if so. An undo is not
/// refused for what it names, which may not be here yet: `standing` leaves an undo of a removal, of
/// an undo or of its signer's own mute out, so every computer keeps the same records whichever came first.
fn refusal(
    conn: &Connection,
    fleet: &FleetRecord,
    body: &ModerationBody,
    own: Option<&str>,
) -> Result<Option<&'static str>, &'static str> {
    let founder = fleet.body.founder.as_str();
    let named = |key: &str| fleet.body.moderators.iter().any(|named| named == key);
    let subject = body.act.subject();
    if subject == Some(founder) {
        return Ok(Some("the founder can't be moderated"));
    }
    if !(body.signer == founder || named(&body.signer)) || !accepted(conn, &body.signer, own)? {
        return Ok(Some("only a moderator does that"));
    }
    if body.signer != founder && subject.is_some_and(named) {
        return Ok(Some("only the founder does that to a moderator"));
    }
    Ok(None)
}

/// How many more records like this one its signer may leave here; an error when none.
fn room_left(
    conn: &Connection,
    fleet: &FleetRecord,
    body: &ModerationBody,
) -> Result<usize, &'static str> {
    let founder = &fleet.body.founder;
    let (by_signer, by_others): (i64, i64) = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM moderation WHERE signer = ?1 AND (kind IN ('hide', 'lift')) = (?2 IN ('hide', 'lift'))), (SELECT COUNT(*) FROM moderation) - (SELECT COUNT(*) FROM moderation WHERE signer = ?3)",
            params![body.signer, body.act.target().kind, founder],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|_| READ)?;
    let mut left = MODERATION_PER_SIGNER - by_signer;
    if left <= 0 {
        return Err("too many moderation records from that computer");
    }
    if &body.signer != founder {
        left = left.min(MODERATION_MAX - by_others);
    }
    usize::try_from(left)
        .ok()
        .filter(|left| *left > 0)
        .ok_or("too many moderation records")
}

fn insert(conn: &Connection, record: &ModerationRecord, id: &str) -> Result<(), &'static str> {
    let ModerationBody { signer, act, .. } = &record.body;
    let Target { kind, room, name } = act.target();
    let text = serde_json::to_string(record).map_err(|_| WRITE)?;
    let after = match act {
        Act::Mute { after, .. } | Act::MuteLinked { after, .. } => Some(*after as i64),
        _ => None,
    };
    conn.execute(
        "INSERT INTO moderation (id, kind, room, target, signer, record, after) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![id, kind, room, name, signer, text, after],
    )
    .map(drop)
    .map_err(|_| WRITE)
}

/// The records of what is done to `target` that nothing undid, in the order they were kept. Nothing
/// undoes a removal, nor a mute for the one it mutes, though an undo that tries is kept.
pub(super) fn standing(
    conn: &Connection,
    target: &Target,
) -> Result<Vec<ModerationRecord>, &'static str> {
    records(
        conn,
        &format!(
            "SELECT record FROM moderation AS acts WHERE kind = ?1 AND room = ?2 AND target = ?3
            AND {NOTHING_UNDID} ORDER BY seq"
        ),
        params![target.kind, target.room, target.name],
    )
}

fn records(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<ModerationRecord>, &'static str> {
    conn.prepare(sql)
        .and_then(|mut stmt| {
            stmt.query_map(params, |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(|_| READ)?
        .iter()
        .map(|text| serde_json::from_str(text).map_err(|_| READ))
        .collect()
}

/// Whether `key` is this computer or an accepted one, and not removed.
pub(super) fn accepted(
    conn: &Connection,
    key: &str,
    own: Option<&str>,
) -> Result<bool, &'static str> {
    Ok(!gone(conn, key)?
        && (own == Some(key)
            || find_computer(conn, key)?.is_some_and(|computer| computer.state == State::Accepted)))
}

/// This computer's key, which a store from before version 14 may not name.
pub(super) fn stored_own_key(conn: &Connection) -> Result<Option<String>, &'static str> {
    conn.query_row("SELECT own_key FROM local WHERE one = 1", [], |row| {
        row.get(0)
    })
    .optional()
    .map(Option::flatten)
    .map_err(|_| READ)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subject_lookup_searches_the_target_index() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE moderation (unused);")
            .unwrap();
        conn.execute_batch(SCHEMA_26).unwrap();
        conn.execute_batch(SCHEMA_28).unwrap();
        conn.execute_batch(SCHEMA_1).unwrap();
        conn.execute_batch("CREATE TABLE computers (key TEXT)")
            .unwrap();
        let mute = format!("SELECT EXISTS({MUTE_SUBJECT} AND {EFFECTIVE_ACT} AND {NOTHING_UNDID})");
        let mutes = format!(
            "SELECT target, MIN(after) FROM moderation AS acts WHERE kind = 'mute' AND room = ?1 AND {EFFECTIVE_ACT} AND {NOTHING_UNDID} GROUP BY target ORDER BY target"
        );
        let removal = format!("SELECT {}", removed("?1"));
        let column = format!("SELECT {} FROM computers", removed("computers.key"));
        for (sql, values) in [
            (
                format!("{ALL_HIDDEN_NUMBERS} AND {NOTHING_UNDID}"),
                vec!["room"],
            ),
            (mute, vec!["room", "subject"]),
            (mutes, vec!["room"]),
            (removal, vec!["subject"]),
            (column, vec![]),
            (
                format!("{HIDDEN_NUMBERS} AND {NOTHING_UNDID})"),
                vec!["room", "[\"1\"]"],
            ),
            (
                format!(
                    "SELECT EXISTS({HIDDEN_MESSAGE} AND {NOTHING_UNDID}
                    AND json_extract(record, '$.body.act.message') = ?3)"
                ),
                vec!["room", "1", "message"],
            ),
        ] {
            let rows: Vec<(i64, i64, String)> = conn
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .unwrap()
                .query(rusqlite::params_from_iter(values))
                .unwrap()
                .mapped(|row| Ok((row.get(0)?, row.get(1)?, row.get(3)?)))
                .collect::<Result<_, _>>()
                .unwrap();
            for (_, parent, detail) in &rows {
                if detail.contains(" fleet") || detail.contains("json_each") {
                    let mut parent = *parent;
                    while let Some((_, next, detail)) = rows.iter().find(|(id, _, _)| *id == parent)
                    {
                        if detail.contains("SUBQUERY") {
                            assert!(!detail.contains("CORRELATED"), "{sql}: {rows:?}");
                            break;
                        }
                        parent = *next;
                    }
                }
            }
            let plan: Vec<_> = rows.iter().map(|(_, _, detail)| detail).collect();
            if sql.contains("FROM out_notice") {
                assert!(
                    plan.iter()
                        .any(|step| step.starts_with("SEARCH notice USING INTEGER PRIMARY KEY")),
                    "{plan:?}"
                );
            }
            let search =
                if sql.starts_with("SELECT target,") || sql.starts_with("SELECT DISTINCT target") {
                    "USING INDEX moderation_target (kind=? AND room=?)"
                } else {
                    "USING INDEX moderation_target (kind=? AND room=? AND target=?)"
                };
            assert!(
                plan.iter()
                    .any(|step| step.starts_with("SEARCH acts ") && step.contains(search)),
                "{plan:?}"
            );
        }
    }

    #[test]
    fn a_removal_reads_the_network_record_only_for_its_target() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE moderation (unused);")
            .unwrap();
        conn.execute_batch(SCHEMA_26).unwrap();
        conn.execute_batch(SCHEMA_28).unwrap();
        conn.execute_batch(SCHEMA_1).unwrap();
        conn.execute("INSERT INTO fleet VALUES (1, 'not json')", [])
            .unwrap();
        let sql = format!("SELECT {}", removed("?1"));
        let removed = |key: &str| conn.query_row(&sql, [key], |row| row.get::<_, bool>(0));
        assert!(!removed("maple").unwrap());
        conn.execute(
            "INSERT INTO moderation (id, kind, room, target, signer, record)
            VALUES ('one', 'remove', '', 'cedar', 'birch', '{}')",
            [],
        )
        .unwrap();
        assert!(!removed("maple").unwrap());
        assert!(removed("cedar").is_err());
        conn.execute("DELETE FROM moderation", []).unwrap();
        conn.execute(
            "INSERT INTO out_notice VALUES (1, 'wren', 'birch', 0, 1)",
            [],
        )
        .unwrap();
        assert!(!removed("maple").unwrap());
        assert!(removed("wren").is_err());
    }
}
