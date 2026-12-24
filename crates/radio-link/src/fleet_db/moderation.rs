//! The moderation records this computer keeps for one network: see `crate::moderation`.
use super::*;
use crate::moderation::{self, Act, ModerationBody, ModerationRecord};

/// How many hidden messages by one signer this computer keeps, and as many removals and mutes
/// counted apart, so a flood of messages to hide never costs a moderator the removal that ends it.
pub const MODERATION_PER_SIGNER: i64 = 1_000;
/// How many signers at both caps this computer keeps records for, the founder aside.
pub const MODERATION_SIGNERS: i64 = ROLE_MAX as i64;
/// The most records in a network by everyone but the founder, who has their own caps only.
pub const MODERATION_MAX: i64 = MODERATION_SIGNERS * 2 * MODERATION_PER_SIGNER;

const NOT_A_MODERATOR: &str = "only a moderator does that";

/// What a record that passed the check does to the store.
enum Change {
    /// Its target has a record that stands.
    Known,
    Insert,
    /// Its target has a record by a signer who no longer moderates.
    Replace,
}

impl FleetDb {
    /// Signs an act with this computer's own network key and keeps it. A target with a record that
    /// stands keeps that one, which is the answer.
    pub fn moderate(
        &mut self,
        key: &iroh::SecretKey,
        act: Act,
    ) -> Result<ModerationRecord, &'static str> {
        let own = key.public().to_string();
        if stored_own_key(&self.conn)?.is_some_and(|stored| stored != own) {
            return Err("that is not this computer's key");
        }
        let body = ModerationBody {
            network: self.fleet()?.ok_or("not in a fleet")?.body.id,
            signer: own.clone(),
            act,
        };
        let record = moderation::sign(body, key);
        if self.keep_moderation(&record, &key.public(), Some(&own))? {
            return Ok(record);
        }
        let act = &record.body.act;
        let text: String = self
            .conn
            .query_row(
                "SELECT record FROM moderation WHERE kind = ?1 AND home = ?2 AND room = ?3 AND target = ?4",
                params![act.kind(), act.home(), act.room(), act.target()],
                |row| row.get(0),
            )
            .map_err(|_| READ)?;
        serde_json::from_str(&text).map_err(|_| READ)
    }

    /// Checks a record that `from` handed over and keeps it. False when its target already has one
    /// that stands: the record handed over is then not checked further, its signature included, so
    /// pass on the one kept, never that one. `from` is the key the link authenticated, never one
    /// read from a message.
    pub fn apply_moderation(
        &mut self,
        record: &ModerationRecord,
        from: &iroh::EndpointId,
    ) -> Result<bool, &'static str> {
        let own = stored_own_key(&self.conn)?;
        self.keep_moderation(record, from, own.as_deref())
    }

    /// The records kept, by kind, home, room and target.
    pub fn moderation(&self) -> Result<Vec<ModerationRecord>, &'static str> {
        self.conn
            .prepare("SELECT record FROM moderation ORDER BY kind, home, room, target")
            .and_then(|mut stmt| {
                stmt.query_map([], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()
            })
            .map_err(|_| READ)?
            .iter()
            .map(|text| serde_json::from_str(text).map_err(|_| READ))
            .collect()
    }

    fn keep_moderation(
        &mut self,
        record: &ModerationRecord,
        from: &iroh::EndpointId,
        own: Option<&str>,
    ) -> Result<bool, &'static str> {
        // Asked first on a plain read, so what is refused or known never takes the write lock.
        if let Change::Known = check(&self.conn, record, from, own)? {
            return Ok(false);
        }
        record.verify()?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let sql = match check(&tx, record, from, own)? {
            Change::Known => return Ok(false),
            Change::Insert => {
                "INSERT INTO moderation (kind, home, room, target, signer, record) VALUES (?1, ?2, ?3, ?4, ?5, ?6)"
            }
            Change::Replace => {
                "UPDATE moderation SET signer = ?5, record = ?6 WHERE kind = ?1 AND home = ?2 AND room = ?3 AND target = ?4"
            }
        };
        let ModerationBody { signer, act, .. } = &record.body;
        let text = serde_json::to_string(record).map_err(|_| WRITE)?;
        tx.execute(
            sql,
            params![
                act.kind(),
                act.home(),
                act.room(),
                act.target(),
                signer,
                text
            ],
        )
        .map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(true)
    }
}

/// Everything but the signature. Keys are compared as text; `verify` takes only the one lowercase
/// spelling of each.
fn check(
    conn: &Connection,
    record: &ModerationRecord,
    from: &iroh::EndpointId,
    own: Option<&str>,
) -> Result<Change, &'static str> {
    if !network_store(conn)? {
        return Err("not a network store");
    }
    let fleet = load_fleet(conn)?.ok_or(READ)?;
    let founder = fleet.body.founder.as_str();
    let ModerationBody {
        network,
        signer,
        act,
    } = &record.body;
    if network != &fleet.body.id {
        return Err("not this network's record");
    }
    let from = from.to_string();
    if !accepted(conn, &from, own)? {
        return Err("not a member");
    }
    if act.subject() == Some(founder) {
        return Err("the founder can't be moderated");
    }
    let may_moderate = |key: &str| {
        let named = key == founder || fleet.body.moderators.iter().any(|named| named == key);
        Ok::<_, &'static str>(named && accepted(conn, key, own)?)
    };
    // The founder's own computer took the record while its signer moderated, so it is believed for
    // a signer who no longer does. Nothing in a record proves when it was signed, so nobody else is.
    let moderates = may_moderate(signer)?;
    if !moderates && from != founder {
        return Err(NOT_A_MODERATOR);
    }
    let kept: Option<String> = conn
        .query_row(
            "SELECT signer FROM moderation WHERE kind = ?1 AND home = ?2 AND room = ?3 AND target = ?4",
            params![act.kind(), act.home(), act.room(), act.target()],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| READ)?;
    let change = match &kept {
        None => Change::Insert,
        // Only this computer and those that took it too may hold a former moderator's record, so
        // one that everyone takes goes in its place.
        Some(kept) if moderates && !may_moderate(kept)? => Change::Replace,
        Some(_) => return Ok(Change::Known),
    };
    let (by_signer, by_others): (i64, i64) = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM moderation WHERE signer = ?1 AND (kind = 'hide') = (?2 = 'hide')), (SELECT COUNT(*) FROM moderation) - (SELECT COUNT(*) FROM moderation WHERE signer = ?3)",
            params![signer, act.kind(), founder],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|_| READ)?;
    if by_signer >= MODERATION_PER_SIGNER {
        return Err("too many moderation records from that computer");
    }
    if signer != founder && kept.is_none() && by_others >= MODERATION_MAX {
        return Err("too many moderation records");
    }
    Ok(change)
}

/// Whether `key` is this computer or an accepted one, and not removed.
fn accepted(conn: &Connection, key: &str, own: Option<&str>) -> Result<bool, &'static str> {
    Ok(!tombstoned(conn, key)?
        && (own == Some(key)
            || find_computer(conn, key)?.is_some_and(|computer| computer.state == State::Accepted)))
}

/// This computer's key, which a store from before version 14 may not name.
fn stored_own_key(conn: &Connection) -> Result<Option<String>, &'static str> {
    conn.query_row("SELECT own_key FROM local WHERE one = 1", [], |row| {
        row.get(0)
    })
    .optional()
    .map(Option::flatten)
    .map_err(|_| READ)
}
