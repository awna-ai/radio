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
    /// The held status edits among these numbers with one of the caller's line times.
    pub fn status_events(
        &self,
        room: &str,
        seqs: &[u64],
        times: &[f64],
    ) -> Result<Vec<Message>, String> {
        self.conn
            .prepare_cached(
                "SELECT seq, kind, author_host, author_kind, author, body, sent_at, delivered_at
                FROM messages WHERE room = ?1 AND seq IN (SELECT value FROM json_each(?2))
                AND kind = 'status_set'
                ORDER BY seq",
            )
            .and_then(|mut stmt| {
                stmt.query_map(params![room, json_numbers(seqs)], message_row)?
                    .filter(|event| {
                        event
                            .as_ref()
                            .map_or(true, |event| times.contains(&event.sent_at))
                    })
                    .collect()
            })
            .map_err(|_| UNREADABLE.into())
    }

    /// Whether a held message set this line.
    pub fn status_line_has_message(&self, room: &str, line: &StatusLine) -> Result<bool, String> {
        self.conn
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM messages WHERE room = ?1 AND kind = 'status_set' AND sent_at = ?2 AND body = ?3)")
            .and_then(|mut stmt| stmt.query_row(params![room, line.set_at, status_event(&line.key, &line.line)], |row| row.get(0)))
            .map_err(|_| UNREADABLE.into())
    }

    /// Takes out of `lines`, read a moment ago, those one of `keys` set. A copy goes by the held message
    /// that set a line too, whatever its home said of the line; one its home said nothing of, and no
    /// message set, goes as well, while one of `keys` is, was or may be in the room.
    pub fn status_lines_without(
        &self,
        room: &str,
        mut lines: Vec<StatusLine>,
        keys: &[String],
    ) -> Result<Vec<StatusLine>, String> {
        if lines.is_empty() || keys.is_empty() {
            return Ok(lines);
        }
        // Asked after the lines were read, so whoever set one is in it, or in a batch still to come.
        let everyone = self.everyone(room)?;
        // Without a key it was the room's home, its first participant.
        let theirs = |key: Option<String>| {
            key.as_ref()
                .or(everyone.first())
                .is_some_and(|key| keys.contains(key))
        };
        let cached = self.is_cached(room)?;
        // For each line, whether it is theirs, once somebody is known to have set it.
        let mut found: Vec<Option<bool>> = lines
            .iter()
            .map(|line| {
                let told = !cached || line.set_by_key.is_some();
                told.then(|| theirs(line.set_by_key.clone()))
            })
            .collect();
        if cached {
            let set: Vec<_> = lines
                .iter()
                .map(|line| (line.set_at, status_event(&line.key, &line.line)))
                .collect();
            let mut events = self
                .conn
                .prepare_cached("SELECT sent_at, body, author_key FROM messages WHERE room = ?1 AND kind = 'status_set'")
                .map_err(|_| UNREADABLE)?;
            let mut events = events.query([room]).map_err(|_| UNREADABLE)?;
            while let Some(event) = events.next().map_err(|_| UNREADABLE)? {
                let at: f64 = event.get(0).map_err(|_| UNREADABLE)?;
                for ((set_at, body), found) in set.iter().zip(&mut found) {
                    if *set_at == at
                        && event.get_ref(1).ok().and_then(|text| text.as_str().ok())
                            == Some(body.as_str())
                    {
                        let theirs = theirs(event.get(2).map_err(|_| UNREADABLE)?);
                        *found = Some(theirs || *found == Some(true));
                    }
                }
            }
        }
        // A copy's participants come a full batch at a time, so a shorter list is a whole one.
        let unknown =
            everyone.len() >= PARTICIPANTS_BATCH || everyone.iter().any(|key| keys.contains(key));
        let mut found = found.into_iter();
        lines.retain(|_| !found.next().flatten().unwrap_or(unknown));
        Ok(lines)
    }

    /// The computer that wrote each of these messages; one that wrote its own room's is its home.
    pub fn author_keys(
        &self,
        room: &str,
        messages: &[Message],
    ) -> Result<HashMap<u64, String>, String> {
        if messages.is_empty() {
            return Ok(HashMap::new());
        }
        let home = self.home_key(room)?;
        let seqs: Vec<_> = messages.iter().map(|message| message.seq).collect();
        self.conn
            .prepare_cached(
                "SELECT seq, COALESCE(author_key, ?3) FROM messages
                WHERE room = ?1 AND seq IN (SELECT value FROM json_each(?2))
                    AND COALESCE(author_key, ?3) IS NOT NULL",
            )
            .and_then(|mut stmt| {
                stmt.query_map(params![room, json_numbers(&seqs), home], |row| {
                    Ok((row.get::<_, i64>(0)? as u64, row.get(1)?))
                })?
                .collect()
            })
            .map_err(|_| UNREADABLE.into())
    }

    /// The key of the computer a room with participants is homed on, its first one.
    pub fn home_key(&self, room: &str) -> Result<Option<String>, String> {
        self.conn
            .prepare_cached("SELECT key FROM room_participants WHERE room = ?1 AND position = 0")
            .and_then(|mut stmt| stmt.query_row([room], |row| row.get(0)).optional())
            .map_err(|_| UNREADABLE.into())
    }

    /// Checks the local ownership rule against the room's live line, as a local edit would after
    /// dropping expired lines; an expired line is no one's. On another computer's room, `own` is this
    /// computer's key there, and a line the home said who set is judged as that home will: this
    /// computer's only, and there a member's own.
    pub fn require_status_owner(
        &self,
        room: &str,
        key: &str,
        by: &Author,
        own: Option<&str>,
        now: f64,
    ) -> Result<(), String> {
        let mut by = clean_author(by)?;
        if !self.has_live_status(room, key, now)? {
            return Ok(());
        }
        let told: Option<String> = self
            .conn
            .prepare_cached("SELECT set_by_key FROM room_status WHERE room = ?1 AND key = ?2")
            .and_then(|mut stmt| stmt.query_row([room, key], |row| row.get(0)).optional())
            .map_err(|_| UNREADABLE)?
            .flatten();
        let from = own.filter(|_| told.is_some());
        if from.is_some() && by.is_human() {
            by.kind = PERSON.into();
        }
        require_owner(&self.conn, room, key, &by, from)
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
    /// of the same kind and name changes nothing of it. An edit past `rate` answers [`RATE_REACHED`].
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
        rate: Rate,
        muted: bool,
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
            Some((opener, rate, muted)),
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
        people: Option<(&str, Rate, bool)>,
    ) -> Result<Option<u64>, String> {
        // The text its message will hold, before cleaning, which never makes it longer.
        let text = match &edit {
            StatusEdit::Set { key, line, .. } => status_event(key, line).len(),
            StatusEdit::Clear { key } => key.len(),
        };
        let applied = |conn: &Connection| {
            let belongs = match people {
                Some((opener, _, _)) => {
                    require_participant(conn, room, network, home, sender, opener)?
                }
                None => {
                    require_member_room(conn, room, network, home)?;
                    network.to_owned()
                }
            };
            let previous = applied_edit(conn, room, sender, id)?;
            if previous.is_none()
                && let Some((_, rate, muted)) = people
            {
                if muted {
                    return Err(MUTED.into());
                }
                let at = finite(now)?;
                rates::require_edit_rate(conn, sender, rate, at)?;
                // The edits remembered are dropped by age; the messages they left are kept.
                rates::require_rate(conn, network, Some(sender), Counted::Status, text, rate, at)?;
                space::require_space(conn, &belongs)?;
            }
            Ok::<_, String>(previous)
        };
        // A plain read first, so a sender who may not write now never waits for the write lock.
        if people.is_some()
            && let Some(answer) = applied(&self.conn)?
        {
            return Ok(answer);
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        if let Some(answer) = applied(&tx)? {
            return Ok(answer);
        }
        let from = people.map(|_| sender);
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

/// Message numbers as the JSON list a query takes.
pub(super) fn json_numbers(seqs: &[u64]) -> String {
    let seqs: Vec<_> = seqs.iter().map(u64::to_string).collect();
    format!("[{}]", seqs.join(","))
}

/// What a sender's edit was answered, by the identifier its retries carry.
fn applied_edit(
    conn: &Connection,
    room: &str,
    sender: &str,
    id: &str,
) -> Result<Option<Option<u64>>, String> {
    let previous: Option<(String, Option<i64>)> = conn
        .prepare_cached("SELECT room, seq FROM remote_edits WHERE sender = ?1 AND id = ?2")
        .and_then(|mut stmt| {
            stmt.query_map(params![sender, id], |row| Ok((row.get(0)?, row.get(1)?)))?
                .next()
                .transpose()
        })
        .map_err(|_| UNREADABLE)?;
    match previous {
        Some((stored_room, _)) if stored_room != room => Err(POST_REUSED.into()),
        Some((_, seq)) => seq
            .map(|seq| u64::try_from(seq).map_err(|_| UNREADABLE.into()))
            .transpose()
            .map(Some),
        None => Ok(None),
    }
}

#[cfg(test)]
#[path = "remote_status_tests.rs"]
mod tests;
