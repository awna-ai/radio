use super::*;

/// A status change submitted by a room member.
pub enum StatusEdit {
    /// Sets a status line with an optional expiry.
    Set {
        /// The status key.
        key: String,
        /// The status line.
        line: String,
        /// When the line expires, in seconds since the epoch.
        expires_at: Option<f64>,
    },
    /// Clears a status key.
    Clear {
        /// The status key.
        key: String,
    },
}

impl RoomStore {
    /// Checks the local ownership rule against the room's live line, as a local edit would after
    /// dropping expired lines; an expired line is no one's.
    pub fn require_status_owner(
        &self,
        room: &str,
        key: &str,
        by: &Author,
        now: f64,
    ) -> Result<(), String> {
        let by = clean_author(by)?;
        if self.has_live_status(room, key, now)? {
            require_owner(&self.conn, room, key, &by, None)
        } else {
            Ok(())
        }
    }

    /// Whether the room shows a line under `key` that has not expired.
    pub fn has_live_status(&self, room: &str, key: &str, now: f64) -> Result<bool, String> {
        let now = finite(now)?;
        self.conn
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM room_status WHERE room = ?1 AND key = ?2 AND (expires_at IS NULL OR expires_at > ?3))")
            .and_then(|mut stmt| stmt.query_row(params![room, key, now], |row| row.get(0)))
            .map_err(|_| UNREADABLE.into())
    }

    /// Applies a member's status change at its home and remembers retries.
    ///
    /// The answer is the change's event number, or none for a clear that found no line. A retry
    /// by the same sender and identifier answers the first answer and changes nothing.
    #[allow(clippy::too_many_arguments)]
    pub fn status_from_member(
        &mut self,
        room: &str,
        network: &str,
        home: &str,
        sender: &str,
        id: &str,
        author_host: &str,
        by: &Author,
        edit: StatusEdit,
        now: f64,
    ) -> Result<Option<u64>, String> {
        self.status_from_remote(
            room,
            network,
            home,
            sender,
            id,
            author_host,
            by,
            edit,
            now,
            None,
        )
    }

    /// [`Self::status_from_member`] for a room with participants: the sender must be one of them,
    /// or, while none is stored, the room's opener. Anything else answers `no such room`. A line
    /// belongs to the computer that set it as well as to the member, so another computer's member
    /// of the same kind and name changes nothing of it.
    #[allow(clippy::too_many_arguments)]
    pub fn status_from_participant(
        &mut self,
        room: &str,
        network: &str,
        home: &str,
        sender: &str,
        id: &str,
        author_host: &str,
        by: &Author,
        edit: StatusEdit,
        now: f64,
        opener: &str,
    ) -> Result<Option<u64>, String> {
        self.status_from_remote(
            room,
            network,
            home,
            sender,
            id,
            author_host,
            by,
            edit,
            now,
            Some(opener),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn status_from_remote(
        &mut self,
        room: &str,
        network: &str,
        home: &str,
        sender: &str,
        id: &str,
        author_host: &str,
        by: &Author,
        edit: StatusEdit,
        now: f64,
        opener: Option<&str>,
    ) -> Result<Option<u64>, String> {
        if let Some(opener) = opener {
            // A plain read first, so a sender who may not write never waits for the write lock.
            require_participant(&self.conn, room, network, home, sender, opener)?;
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        require_member_room(&tx, room, network, home)?;
        if let Some(opener) = opener {
            require_participant(&tx, room, network, home, sender, opener)?;
        }
        let from = opener.map(|_| sender);
        let previous: Option<(String, Option<i64>)> = tx
            .prepare_cached("SELECT room, seq FROM remote_edits WHERE sender = ?1 AND id = ?2")
            .and_then(|mut stmt| {
                let mut rows =
                    stmt.query_map(params![sender, id], |row| Ok((row.get(0)?, row.get(1)?)))?;
                rows.next().transpose()
            })
            .map_err(|_| UNREADABLE)?;
        if let Some((stored_room, seq)) = previous {
            if stored_room != room {
                return Err(POST_REUSED.into());
            }
            return seq
                .map(|seq| u64::try_from(seq).map_err(|_| UNREADABLE.into()))
                .transpose();
        }
        let seq = match edit {
            StatusEdit::Set {
                key,
                line,
                expires_at,
            } => {
                let (author_host, status) =
                    prepare_status_set(&key, &line, author_host, by, expires_at, now)?;
                Some(apply_status_set(
                    &tx,
                    room,
                    &key,
                    &status.line,
                    &author_host,
                    &status.set_by,
                    from,
                    status.expires_at,
                    status.set_at,
                )?)
            }
            StatusEdit::Clear { key } => {
                let (author_host, by, now) = prepare_status_clear(&key, author_host, by, now)?;
                apply_status_clear(&tx, room, &key, &author_host, &by, from, now)?
            }
        };
        let now = finite(now)?;
        let stored = seq.map(i64::try_from).transpose().map_err(|_| UNWRITABLE)?;
        tx.prepare_cached("INSERT INTO remote_edits (sender, id, room, seq, received_at) VALUES (?1, ?2, ?3, ?4, ?5)")
            .and_then(|mut stmt| stmt.execute(params![sender, id, room, stored, now]))
            .map_err(|_| UNWRITABLE)?;
        tx.prepare_cached("DELETE FROM remote_edits WHERE received_at < ?1")
            .and_then(|mut stmt| stmt.execute([now - 48.0 * 3600.0]))
            .map_err(|_| UNWRITABLE)?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(seq)
    }
}

#[cfg(test)]
#[path = "remote_status_tests.rs"]
mod tests;
