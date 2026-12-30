//! Which mutes have an effect in a room. The records are in the network's store and the room's home
//! and secret in the rooms store. Asked at every read and write and kept nowhere, so the order a
//! record and a message arrive in changes nothing. For a room that came through a linked network, whose
//! own network's store this computer may not have, the rooms store has the records its home handed over.
use super::*;
use radio_link::fleet_db::FleetDb;

pub(super) struct ModeratedRoom {
    /// What a moderation record calls it.
    pub name: String,
    pub secret: String,
    pub home: String,
    /// The secret both sides have of a room shared with a linked network.
    pub linked: Option<String>,
    /// The network the room belongs to, for one that came through the linked one: what counts there is
    /// what its home handed over.
    handed: Option<String>,
}

impl ModeratedRoom {
    pub fn new(
        network: &str,
        home: &str,
        room: &str,
        secret: String,
        shared_with: Option<&str>,
    ) -> Self {
        Self {
            name: radio_link::moderation::room_name(&secret, network, home, room),
            linked: shared_with.map(|other| radio_link::moderation::linked_secret(&secret, other)),
            secret,
            home: home.to_owned(),
            handed: None,
        }
    }

    /// Which of these numbers have a standing hide, whatever its message hash.
    pub fn hidden_numbers(
        &self,
        rooms: &RoomStore,
        members: &FleetDb,
        room: &str,
        seqs: &[u64],
    ) -> Result<Vec<u64>, String> {
        match self.handed {
            Some(_) => rooms.handed_numbers(room, Some(seqs)),
            None => Ok(members.hidden_numbers(&self.name, seqs)?),
        }
    }

    /// Every number with a standing hide.
    pub fn all_hidden_numbers(
        &self,
        rooms: &RoomStore,
        members: &FleetDb,
        room: &str,
    ) -> Result<Vec<u64>, String> {
        match self.handed {
            Some(_) => rooms.handed_numbers(room, None),
            None => Ok(members.all_hidden_numbers(&self.name)?),
        }
    }

    /// Whether a standing hide names this exact message under this number.
    pub fn hides(
        &self,
        rooms: &RoomStore,
        members: &FleetDb,
        room: &str,
        seq: u64,
        message: &str,
    ) -> Result<bool, String> {
        match self.handed {
            Some(_) => rooms.handed_hides(room, seq, message),
            None => Ok(members.hides(&self.name, seq, message)?),
        }
    }

    /// Whom a standing mute counts against, and the number after which their messages don't count.
    fn mutes(
        &self,
        rooms: &RoomStore,
        members: &FleetDb,
        room: &str,
    ) -> Result<Vec<(String, u64)>, String> {
        let Some(network) = &self.handed else {
            let by_hash = match self.linked {
                Some(_) => members.linked_mutes(&self.name)?,
                None => vec![],
            };
            let subjects = by_hash.iter().map(|(subject, _)| subject.as_str());
            let people = self.linked_people(rooms, members, room, subjects)?;
            let linked = by_hash
                .iter()
                .filter_map(|(subject, after)| Some((people.get(subject)?.clone(), *after)));
            return Ok(earliest(
                members.mutes(&self.name)?.into_iter().chain(linked),
            ));
        };
        let moderators = linked_moderators(members, network)?;
        // As in a network's own store: never against the founder, and against a moderator only the
        // founder's. Once the link has ended nobody here knows who they are.
        let counts = |subject: &String, signer: &String| {
            moderators.first() != Some(subject)
                && (moderators.first() == Some(signer) || !moderators.contains(subject))
        };
        let mutes = rooms.handed_mutes(room)?.into_iter();
        Ok(earliest(
            mutes
                .filter(|mute| counts(&mute.subject, &mute.signer))
                .map(|mute| (mute.subject, mute.after)),
        ))
    }

    /// `linked_people` of this room.
    pub fn linked_people<'a>(
        &self,
        rooms: &RoomStore,
        members: &FleetDb,
        room: &str,
        subjects: impl IntoIterator<Item = &'a str>,
    ) -> Result<HashMap<String, String>, String> {
        let Some(secret) = &self.linked else {
            return Ok(HashMap::new());
        };
        let theirs = self.handed.is_some();
        linked_people(rooms, members, room, (secret, &self.name), theirs, subjects)
    }

    /// What a mute calls `computer` when it is none of this network's, whose store `members` is, and this room is
    /// shared with a linked one.
    pub fn linked_subject(
        &self,
        members: &FleetDb,
        computer: &str,
    ) -> Result<Option<String>, String> {
        let Some(secret) = &self.linked else {
            return Ok(None);
        };
        let subject = || radio_link::moderation::linked_subject(secret, &self.name, computer);
        Ok((!members.knows(computer)?).then(subject))
    }
}

/// Each key once, with the first of its numbers.
fn earliest(mutes: impl Iterator<Item = (String, u64)>) -> Vec<(String, u64)> {
    let mut first = std::collections::BTreeMap::new();
    for (key, after) in mutes {
        let kept = first.entry(key).or_insert(after);
        *kept = after.min(*kept);
    }
    first.into_iter().collect()
}

/// Whom the `subjects` of mutes by hash fit, by hash, among all who ever were in `room`. Such a mute is only for
/// members of the linked network: `theirs` says that `members` is that one's store, and not the one of the
/// room's own network. So a hash of the founder's key, or of any other member's there, fits nobody.
/// `secret` is the one both sides have, and `name` what records call the room.
pub(super) fn linked_people<'a>(
    rooms: &RoomStore,
    members: &FleetDb,
    room: &str,
    (secret, name): (&str, &str),
    theirs: bool,
    subjects: impl IntoIterator<Item = &'a str>,
) -> Result<HashMap<String, String>, String> {
    let subjects: HashSet<&str> = subjects.into_iter().collect();
    let mut people = HashMap::new();
    if subjects.is_empty() {
        return Ok(people);
    }
    for key in rooms.everyone(room)? {
        let subject = radio_link::moderation::linked_subject(secret, name, &key);
        if subjects.contains(subject.as_str()) && members.knows(&key)? == theirs {
            people.insert(subject, key);
        }
    }
    Ok(people)
}

/// The founder and then the moderators of `network` in the newest record this computer holds of it, as one
/// linked with the network whose store `members` is; none when it holds none.
pub(super) fn linked_moderators(
    members: &FleetDb,
    network: &str,
) -> Result<Vec<String>, &'static str> {
    let mut linked = members.linked_networks()?.into_iter();
    let record = linked.find_map(|link| link.record.filter(|record| record.body.id == network));
    Ok(record.map_or(vec![], |record| {
        let body = record.body;
        std::iter::once(body.founder)
            .chain(body.moderators)
            .collect()
    }))
}

/// None for a room not held, for a copy whose secret has not come yet, as no record can name it, and for
/// one that came through a linked network while its home has handed over no record.
fn moderated_room(
    rooms: &RoomStore,
    network: &str,
    own: &str,
    room: &str,
) -> Result<Option<ModeratedRoom>, String> {
    let Some(home) = rooms.room_home(network, own, room)? else {
        return Ok(None);
    };
    let shared = rooms.shared_with(room)?;
    let Some(secret) = rooms.held_secret(network, room)? else {
        return Ok(None);
    };
    if let Some((other, true)) = shared {
        // The secret such a copy has is the one made for its side.
        return Ok(rooms.handed_name(room)?.map(|name| ModeratedRoom {
            name,
            linked: Some(secret.clone()),
            secret,
            home,
            handed: Some(other),
        }));
    }
    let other = shared.map(|(other, _)| other);
    Ok(Some(ModeratedRoom::new(
        network,
        &home,
        room,
        secret,
        other.as_deref(),
    )))
}

/// The room's identity without needing this computer's key file.
pub(super) fn room_for_records(
    rooms: &RoomStore,
    members: &FleetDb,
    network: &str,
    room: &str,
) -> Result<Option<ModeratedRoom>, String> {
    let own = rooms.everyone(room)?.into_iter().next();
    let own = match own {
        Some(own) => Some(own),
        None => members.own_network_key()?,
    };
    let Some(own) = own else { return Ok(None) };
    moderated_room(rooms, network, &own, room)
}

/// Whether `subject` may not write into `room`, one of `network`, whose store is `members`.
pub(super) fn is_muted(
    rooms: &RoomStore,
    members: &FleetDb,
    network: &str,
    room: &str,
    subject: &str,
) -> Result<bool, String> {
    let Some(room_id) = room_for_records(rooms, members, network, room)? else {
        return Ok(false);
    };
    if room_id.handed.is_none() {
        if members.muted(&room_id.name, subject)? {
            return Ok(true);
        }
        return Ok(match room_id.linked_subject(members, subject)? {
            Some(linked) => members.linked_muted(&room_id.name, &linked)?,
            None => false,
        });
    }
    let mutes = room_id.mutes(rooms, members, room)?;
    Ok(mutes.iter().any(|(key, _)| key == subject))
}

/// Each muted participant of `room`, one removed since included, and the number after which their
/// messages are left out. A key that was never in the room is dropped, so a moderator who mutes
/// made-up ones can't slow a read.
pub(super) fn room_mutes(
    rooms: &RoomStore,
    members: &FleetDb,
    network: &str,
    room: &str,
) -> Result<Vec<(String, u64)>, String> {
    let everyone = rooms.everyone(room)?;
    let Some(room_id) = room_for_records(rooms, members, network, room)? else {
        return Ok(Vec::new());
    };
    let mut mutes = room_id.mutes(rooms, members, room)?;
    if !mutes.is_empty() {
        let everyone: std::collections::HashSet<_> = everyone.into_iter().collect();
        mutes.retain(|(key, _)| everyone.contains(key));
    }
    Ok(mutes)
}

impl Server {
    /// The network of `room` and its records; none for the person's own rooms and a missing store.
    pub(super) fn moderation_store(
        &mut self,
        room: &str,
    ) -> Result<Option<(String, FleetDb)>, String> {
        let Some(network) = self.others_network(room)? else {
            return Ok(None);
        };
        Ok(self
            .moderation_members(&network)?
            .map(|members| (network, members)))
    }

    pub(super) fn moderation_members(&self, network: &str) -> Result<Option<FleetDb>, String> {
        let Some(index) = &self.fleet_db_path else {
            return Ok(None);
        };
        let path = radio_link::fleet_db::network_store_path(index, network)?;
        match fs::symlink_metadata(&path) {
            // The personal network's store is the index itself.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let index =
                    FleetDb::open_reader(index).or_else(|_| FleetDb::open_existing(index))?;
                let personal = index.personal_network()?;
                return Ok(personal.filter(|row| row.id == network).map(|_| index));
            }
            Err(_) => return Err("fleet.db could not be opened".into()),
            Ok(_) => {}
        }
        let members = FleetDb::open_reader(&path).or_else(|_| FleetDb::open_existing(&path))?;
        Ok(Some(members))
    }

    pub(super) fn removed_network(
        &self,
        row: &radio_link::fleet_db::Network,
    ) -> Result<bool, String> {
        if row.state != "member" || row.scope == radio_link::fleet_db::Scope::Personal {
            return Ok(false);
        }
        self.moderation_members(&row.id)?
            .map(|members| members.removed_here().map_err(String::from))
            .unwrap_or(Ok(false))
    }

    /// Refuses this computer's own write into a room it is muted in.
    pub(super) fn require_unmuted(&mut self, room: &str) -> Result<(), String> {
        let Some((network, members)) = self.moderation_store(room)? else {
            return Ok(());
        };
        if members.fleet()?.is_none() {
            return Ok(());
        }
        let own = if self.store.is_cached(room)? {
            self.linking_key(&network)?.public().to_string()
        } else {
            let everyone = self.store.everyone(room)?;
            let Some(own) = everyone.into_iter().next() else {
                return Ok(());
            };
            own
        };
        if is_muted(&self.store, &members, &network, room, &own)? {
            return Err(radio_rooms::MUTED.into());
        }
        Ok(())
    }
}
