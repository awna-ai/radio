//! Which mutes have an effect in a room. The records are in the network's store and the room's home
//! and secret in the rooms store. Asked at every read and write and kept nowhere, so the order a
//! record and a message arrive in changes nothing.
use super::*;
use radio_link::fleet_db::FleetDb;

pub(super) struct ModeratedRoom {
    /// What a moderation record calls it.
    pub name: String,
    pub secret: String,
    pub home: String,
    /// The secret both sides have of a room shared with a linked network.
    pub linked: Option<String>,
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
        }
    }
}

/// None for a room not held, for a copy whose secret has not come yet, as no record can name it, and
/// for one that came through a linked network, whose own moderators have no say in it.
fn moderated_room(
    rooms: &RoomStore,
    network: &str,
    own: &str,
    room: &str,
) -> Result<Option<ModeratedRoom>, String> {
    let Some(home) = rooms.room_home(network, own, room)? else {
        return Ok(None);
    };
    let other = match rooms.shared_with(room)? {
        Some((_, true)) => return Ok(None),
        shared => shared.map(|(other, _)| other),
    };
    let Some(secret) = rooms.held_secret(network, room)? else {
        return Ok(None);
    };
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
    Ok(members.muted(&room_id.name, subject)?)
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
    let mut mutes = members.mutes(&room_id.name)?;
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
