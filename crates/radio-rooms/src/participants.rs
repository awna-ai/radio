use super::{cache::CACHE_AGE, *};

/// The most participants one push carries.
pub const PARTICIPANTS_BATCH: usize = 128;
/// The kind a person carries on another computer's copy of a room: `human` is only ever the person at this one.
pub const PERSON: &str = "person";

/// A home's push to one participant of a room: participants first, then messages once none is owed.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticipantPush {
    /// The room and its messages. Each message's `author_host` is its author's membership key, and a
    /// status line without a `set_by_key` was set by someone the member is not told of yet.
    pub batch: Batch,
    /// How many participants the member already holds.
    pub after: u64,
    /// The next participants' membership keys, in the order they joined; the home is always the first.
    pub keys: Vec<String>,
    /// The other network of a room that is shared with a linked one.
    pub shared: Option<SharedRoom>,
}

/// A network whose link what is owed goes over, and the networks linked with it whose shared rooms go
/// along. A network alone takes no shared room.
#[derive(Debug, Clone, Copy)]
pub struct Over<'a> {
    pub network: &'a str,
    pub links: &'a [String],
}

impl Over<'_> {
    /// The linked networks in one text, as the queries look them up. Every id is as long as the others.
    pub(super) fn linked(&self) -> String {
        self.links.join(" ")
    }
}

impl<'a> From<&'a str> for Over<'a> {
    fn from(network: &'a str) -> Self {
        Self {
            network,
            links: &[],
        }
    }
}

impl<'a> From<&'a String> for Over<'a> {
    fn from(network: &'a String) -> Self {
        network.as_str().into()
    }
}

/// What a push of a shared room says besides, seen from the network it goes over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedRoom {
    /// The other of the room's two networks.
    pub network: String,
    /// Whether the room belongs to that one, and not to the network the push goes over.
    pub theirs: bool,
    /// Those of this push that neither network shows any more. They keep their places in the room, and
    /// what they wrote is not kept.
    pub ended: Vec<String>,
}

impl ParticipantPush {
    /// Names the home by the key it has in the network the push goes over, `own`, where the room's own
    /// network knows it by `opener`: no network is told the key it has in another.
    pub fn from_home(&mut self, opener: &str, own: &str) {
        let batch = &mut self.batch;
        let authors = batch.messages.iter_mut().map(|it| &mut it.author_host);
        let setters = batch
            .status
            .iter_mut()
            .filter_map(|it| it.set_by_key.as_mut());
        for key in self.keys.iter_mut().chain(authors).chain(setters) {
            if key == opener {
                own.clone_into(key);
            }
        }
    }

    /// Everybody the push names, each once: those it brings, who wrote its messages and who set its
    /// status lines.
    pub fn named(&self) -> std::collections::BTreeSet<&str> {
        let authors = self.batch.messages.iter().map(|it| &it.author_host);
        let setters = self
            .batch
            .status
            .iter()
            .filter_map(|it| it.set_by_key.as_ref());
        self.keys
            .iter()
            .chain(authors)
            .chain(setters)
            .map(String::as_str)
            .collect()
    }
}

/// How much of a room a participant's cache holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Positions {
    /// The last message held.
    pub through: u64,
    /// The number of participants held.
    pub participants: u64,
}

/// The people part of an incoming push, applied with its messages.
pub(super) struct Incoming<'a> {
    pub(super) after: u64,
    pub(super) keys: &'a [String],
    /// This computer's own key: messages come only to a participant.
    pub(super) own: &'a str,
    pub(super) name_of: &'a dyn Fn(&str) -> Option<String>,
    /// The most each author may have written.
    pub(super) rate: Rate,
    pub(super) shared: Option<&'a SharedRoom>,
}

impl Incoming<'_> {
    /// Whether what `key` wrote is left out: neither of a shared room's networks shows who it is.
    pub(super) fn leaves_out(&self, key: &str) -> bool {
        self.shared
            .is_some_and(|shared| shared.ended.iter().any(|ended| ended == key))
    }

    /// Adds this push's participants to `known`, refusing one that is malformed, repeated or past the
    /// cap, a room whose first participant is not its home, and anything written by a non-participant.
    pub(super) fn join(
        &self,
        known: &mut Vec<String>,
        home_key: &str,
        push: &CachedPush,
    ) -> Result<(), String> {
        if self.keys.len() > PARTICIPANTS_BATCH
            || known.len() + self.keys.len() > PARTICIPANTS_MAX as usize
        {
            return Err(MESSAGE_INVALID.into());
        }
        known.extend_from_slice(self.keys);
        let members: HashSet<&str> = known.iter().map(String::as_str).collect();
        let sound = members.len() == known.len()
            && known.first().is_some_and(|first| first == home_key)
            && self.keys.iter().all(|key| is_network_id(key))
            && (push.messages.is_empty() || members.contains(self.own))
            && push.messages.iter().all(|message| {
                members.contains(message.author_host.as_str()) && !message.author.is_human()
            })
            && push.status.iter().all(|line| {
                !line.set_by.is_human()
                    && line
                        .set_by_key
                        .as_ref()
                        .is_none_or(|key| members.contains(key.as_str()))
            });
        if sound {
            Ok(())
        } else {
            Err(MESSAGE_INVALID.into())
        }
    }
}

/// Every participant of the rooms homed at `?2` that go over the link of network `?1` ([`Over`]), with
/// what each already holds. `?4` is the linked networks. `start` is the first message young enough to
/// cache, where a participant that holds none begins. A removed participant is owed nothing, but its
/// place still counts, so its messages keep their author. Who is in a shared room may be of the other
/// network alone: the caller sends each only what goes over a network they are in.
const HOLDINGS: &str = "
    WITH shared AS MATERIALIZED (
        SELECT r.id, r.home, r.title, r.created, r.network, r.shared_with,
            COALESCE((SELECT MAX(seq) FROM messages WHERE room = r.id), 0) AS last_seq,
            (SELECT MAX(position) + 1 FROM room_participants WHERE room = r.id) AS people,
            (SELECT MIN(seq) FROM messages WHERE room = r.id AND sent_at >= ?3) AS start
        FROM rooms r WHERE (r.network = ?1 OR r.shared_with = ?1) AND r.home = ?2
            AND r.network <> 'local'
            AND (r.shared_with IS NULL
                OR instr(?4, CASE r.network WHEN ?1 THEN r.shared_with ELSE r.network END) > 0)
            AND EXISTS(SELECT 1 FROM room_participants WHERE room = r.id)
            AND NOT EXISTS(SELECT 1 FROM room_cache WHERE room = r.id)
    ), holdings AS (
        SELECT shared.*, p.key AS member,
            COALESCE(s.through, 0) AS through, COALESCE(s.participants, 0) AS held
        FROM shared JOIN room_participants p ON p.room = shared.id AND p.removed = 0
            LEFT JOIN room_pushes s ON s.member = p.key AND s.room = shared.id
    ), owed AS (
        SELECT * FROM holdings
        WHERE people > held OR (last_seq > through AND (through > 0 OR start IS NOT NULL))
    )";

impl RoomStore {
    /// Lists, in key order, the participants owed something of the rooms homed here on `network`, except `own`.
    pub fn owed_participants<'a>(
        &self,
        over: impl Into<Over<'a>>,
        home: &str,
        own: &str,
        now: f64,
    ) -> Result<Vec<String>, String> {
        let (over, now) = (over.into(), finite(now)?);
        self.conn
            .prepare_cached(&format!(
                "{HOLDINGS} SELECT DISTINCT member FROM owed WHERE member <> ?5 ORDER BY member"
            ))
            .and_then(|mut stmt| {
                stmt.query_map(
                    params![over.network, home, now - CACHE_AGE, over.linked(), own],
                    |row| row.get(0),
                )?
                .collect()
            })
            .map_err(|_| UNREADABLE.into())
    }

    /// Who has a place in the rooms homed here that are shared with a linked network: the room's network,
    /// the linked one and a participant's key, each once and in order. The key is one of either network's.
    /// Who was taken out counts too: whoever joins later is told of every place.
    pub fn shared_participants(&self, home: &str) -> Result<Vec<(String, String, String)>, String> {
        self.conn
            .prepare_cached(
                "SELECT DISTINCT r.network, r.shared_with, p.key
                FROM rooms r JOIN room_participants p ON p.room = r.id
                WHERE r.home = ?1 AND r.shared_with IS NOT NULL
                    AND NOT EXISTS(SELECT 1 FROM room_cache WHERE room = r.id)
                ORDER BY r.network, r.shared_with, p.key",
            )
            .and_then(|mut stmt| {
                stmt.query_map([home], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                    .collect()
            })
            .map_err(|_| UNREADABLE.into())
    }

    /// Returns the first room after `after_room` (by id) with something still owed to this participant.
    pub fn participant_batch<'a>(
        &self,
        member: &str,
        over: impl Into<Over<'a>>,
        home: &str,
        now: f64,
        max_messages: usize,
        after_room: &str,
    ) -> Result<Option<ParticipantPush>, String> {
        let (over, now) = (over.into(), finite(now)?);
        // One view of the room throughout, so no message comes without its author.
        let _view = self.conn.unchecked_transaction().map_err(|_| UNREADABLE)?;
        let row = self
            .conn
            .prepare_cached(&format!(
                "{HOLDINGS} SELECT id, home, title, created, last_seq, network, shared_with, people, through, held, start
                FROM owed WHERE member = ?5 AND id > ?6 ORDER BY id LIMIT 1"
            ))
            .and_then(|mut stmt| {
                stmt.query_map(
                    params![
                        over.network,
                        home,
                        now - CACHE_AGE,
                        over.linked(),
                        member,
                        after_room
                    ],
                    |row| {
                        let count = |column| {
                            u64::try_from(row.get::<_, i64>(column)?)
                                .map_err(|_| rusqlite::Error::InvalidQuery)
                        };
                        Ok((
                            room_row(row)?,
                            count(7)?,
                            count(8)?,
                            count(9)?,
                            row.get::<_, Option<i64>>(10)?,
                        ))
                    },
                )?
                .next()
                .transpose()
            })
            .map_err(|_| UNREADABLE)?;
        let Some((room, people, through, held, start)) = row else {
            return Ok(None);
        };
        let everyone = places(&self.conn, &room.id)?;
        let own = everyone.first().ok_or(UNREADABLE)?;
        let keys: Vec<String> = everyone
            .iter()
            .skip(held as usize)
            .take(PARTICIPANTS_BATCH)
            .cloned()
            .collect();
        let from_start = through == 0;
        let first = match start {
            Some(start) if from_start => u64::try_from(start).map_err(|_| UNREADABLE)? - 1,
            _ => through,
        };
        // A message is sent only to a member who already holds its author.
        let ready = held + keys.len() as u64 >= people && (!from_start || start.is_some());
        let (after, mut messages) = if ready {
            (first, self.since(&room.id, first, max_messages.min(32))?)
        } else {
            (through, Vec::new())
        };
        let authors: Vec<Option<String>> = self
            .conn
            .prepare_cached(
                "SELECT author_key FROM messages WHERE room = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
            )
            .and_then(|mut stmt| {
                stmt.query_map(
                    params![room.id, after as i64, messages.len() as i64],
                    |row| row.get(0),
                )?
                .collect()
            })
            .map_err(|_| UNREADABLE)?;
        for (message, author) in messages.iter_mut().zip(authors) {
            self.push_author(message, author, own)?;
        }
        let quotes = self.quotes_of(&room.id, &messages)?;
        let mut status = self.status(&room.id, now)?;
        for line in &mut status {
            self.person_elsewhere(&mut line.set_by, &room.home)?;
            // Like a message's author, who set a line is named only to a member who holds them, or
            // is sent them here; unlike a message, the line itself does not wait.
            let setter = line.set_by_key.take().unwrap_or_else(|| own.clone());
            let known = everyone.iter().take(held as usize + keys.len());
            line.set_by_key = known.into_iter().find(|key| **key == setter).cloned();
        }
        let shared = room.shared_with.map(|other| {
            let theirs = other == over.network;
            SharedRoom {
                network: if theirs { room.network } else { other },
                theirs,
                ended: Vec::new(),
            }
        });
        Ok(Some(ParticipantPush {
            batch: Batch {
                room: room.id,
                title: room.title,
                created: room.created,
                after,
                from_start,
                messages,
                quotes,
                status,
            },
            after: held,
            keys,
            shared,
        }))
    }

    /// The other network of a room shared with a linked one, as a room of `network` or one that came
    /// here through it.
    pub fn shared_room(&self, network: &str, room: &str) -> Result<Option<String>, String> {
        Ok(self.room(room)?.and_then(|row| match row.shared_with {
            Some(other) if row.network == network => Some(other),
            Some(other) if other == network => Some(row.network),
            _ => None,
        }))
    }

    /// The other network of a shared room, and whether the room belongs to that one and came here
    /// through the linked one; none for a room that is not shared, or not here.
    pub fn shared_with(&self, room: &str) -> Result<Option<(String, bool)>, String> {
        self.conn
            .prepare_cached(
                "SELECT shared_with, theirs FROM rooms WHERE id = ?1 AND shared_with IS NOT NULL",
            )
            .and_then(|mut stmt| {
                stmt.query_map([room], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .next()
                    .transpose()
            })
            .map_err(|_| UNREADABLE.into())
    }

    /// The key by which a room's own network knows its home, once the room has participants.
    pub fn opener(&self, room: &str) -> Result<Option<String>, String> {
        Ok(places(&self.conn, room)?.into_iter().next())
    }

    /// Records what a participant holds, clamped to what this home has.
    pub fn participant_pushed(
        &mut self,
        member: &str,
        room: &str,
        held: Positions,
    ) -> Result<(), String> {
        let bound = |position: u64| i64::try_from(position).unwrap_or(i64::MAX);
        let updated = self
            .conn
            .prepare_cached(
                "INSERT INTO room_pushes (member, room, through, participants)
                SELECT ?1, id,
                    MIN(?3, COALESCE((SELECT MAX(seq) FROM messages WHERE room = rooms.id), 0)),
                    MIN(?4, (SELECT COUNT(*) FROM room_participants WHERE room = rooms.id))
                FROM rooms WHERE id = ?2
                ON CONFLICT (member, room) DO UPDATE
                    SET secret = CASE WHEN excluded.through < room_pushes.through
                            OR excluded.participants < room_pushes.participants THEN 0 ELSE room_pushes.secret END,
                        through = excluded.through, participants = excluded.participants",
            )
            .and_then(|mut stmt| {
                stmt.execute(params![
                    member,
                    room,
                    bound(held.through),
                    bound(held.participants)
                ])
            })
            .map_err(|_| UNWRITABLE)?;
        if updated == 1 {
            Ok(())
        } else {
            Err("no such room".into())
        }
    }

    /// Applies a home's push to this participant's cache, or answers the positions already held.
    /// `own` is this computer's key in the network, and `name_of` gives the name a member goes by on this
    /// computer; a key without one stands for itself. What is past `rate` is left out.
    #[allow(clippy::too_many_arguments)]
    pub fn cache_participant_push(
        &mut self,
        network: &str,
        own: &str,
        home_name: &str,
        home_key: &str,
        push: &ParticipantPush,
        name_of: impl Fn(&str) -> Option<String>,
        rate: Rate,
        now: f64,
    ) -> Result<Positions, String> {
        let people = Incoming {
            after: push.after,
            keys: &push.keys,
            own,
            name_of: &name_of,
            rate,
            shared: push.shared.as_ref(),
        };
        self.apply_push(network, home_name, home_key, &push.batch, Some(people), now)
    }

    /// Says who wrote a message as another computer is told: by key, and never by a computer's name.
    pub(super) fn push_author(
        &self,
        message: &mut Message,
        author: Option<String>,
        own: &str,
    ) -> Result<(), String> {
        let host = author.unwrap_or_else(|| own.to_owned());
        let host = std::mem::replace(&mut message.author_host, host);
        self.person_elsewhere(&mut message.author, &host)
    }

    /// [`as_person`] for a person who goes by any name this computer has had, `host` among them: an
    /// app may still say an older one, and what was written before a rename does.
    pub fn person_elsewhere(&self, author: &mut Author, host: &str) -> Result<(), String> {
        if author.is_human() && self.was_named(&author.name)? {
            author.name = PERSON.into();
        }
        as_person(author, host);
        Ok(())
    }
}

/// The person at this computer is `human` only here; everywhere else they are a [`PERSON`]. One who
/// gave no name of their own is stored under this computer's, `home`, which never leaves.
pub fn as_person(author: &mut Author, home: &str) {
    if author.is_human() {
        author.kind = PERSON.into();
        if author.name == home {
            author.name = PERSON.into();
        }
    }
}

#[cfg(test)]
#[path = "participants_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "shared_rooms_tests.rs"]
mod shared_tests;
