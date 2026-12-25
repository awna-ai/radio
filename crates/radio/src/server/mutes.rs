//! Which mutes have an effect in a room. The records are in the network's store and the room's home
//! and secret in the rooms store. Asked at every read and write and kept nowhere, so the order a
//! record and a message arrive in changes nothing.
use super::*;
use radio_link::fleet_db::FleetDb;

pub(super) struct ModeratedRoom {
    /// What a moderation record calls it.
    pub name: String,
    pub secret: String,
}

impl ModeratedRoom {
    pub fn new(network: &str, home: &str, room: &str, secret: String) -> Self {
        Self {
            name: radio_link::moderation::room_name(&secret, network, home, room),
            secret,
        }
    }
}

/// None for a room not held, and for a copy whose secret has not come yet: no record can name it.
fn moderated_room(
    rooms: &RoomStore,
    network: &str,
    own: &str,
    room: &str,
) -> Result<Option<ModeratedRoom>, String> {
    let Some(home) = rooms.room_home(network, own, room)? else {
        return Ok(None);
    };
    let Some(secret) = rooms.held_secret(network, room)? else {
        return Ok(None);
    };
    Ok(Some(ModeratedRoom::new(network, &home, room, secret)))
}

/// Whether `subject` may not write into `room`. `own` is this computer's key in the network.
pub(super) fn is_muted(
    rooms: &RoomStore,
    members: &FleetDb,
    network: &str,
    own: &str,
    room: &str,
    subject: &str,
) -> Result<bool, String> {
    let Some(room_id) = moderated_room(rooms, network, own, room)? else {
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
    let Some(home) = everyone.first() else {
        return Ok(Vec::new());
    };
    let Some(room_id) = moderated_room(rooms, network, home, room)? else {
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
    /// The network of `room` and its store; none for the person's own
    /// networks and a missing store. Kept stores, including a left network's, must be readable.
    fn mute_store(&mut self, room: &str) -> Result<Option<(String, FleetDb)>, String> {
        let Some(network) = self.others_network(room)? else {
            return Ok(None);
        };
        let Some(index) = &self.fleet_db_path else {
            return Ok(None);
        };
        let path = radio_link::fleet_db::network_store_path(index, &network)?;
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("fleet.db could not be opened".into()),
            Ok(_) => {}
        }
        let members = FleetDb::open_reader(&path).or_else(|_| FleetDb::open_existing(&path))?;
        if members.fleet()?.is_none() {
            return Err("fleet.db could not be read".into());
        }
        Ok(Some((network, members)))
    }

    /// [`room_mutes`] of a room on this computer.
    pub(super) fn mutes(&mut self, room: &str) -> Result<Vec<(String, u64)>, String> {
        let Some((network, members)) = self.mute_store(room)? else {
            return Ok(Vec::new());
        };
        room_mutes(&self.store, &members, &network, room)
    }

    /// Refuses this computer's own write into a room it is muted in.
    pub(super) fn require_unmuted(&mut self, room: &str) -> Result<(), String> {
        let Some((network, members)) = self.mute_store(room)? else {
            return Ok(());
        };
        let own = if self.store.is_cached(room)? {
            radio_link::key::load_network_key(
                self.link_dir.as_deref().ok_or("the link is not set up")?,
                &network,
            )?
            .public()
            .to_string()
        } else {
            let everyone = self.store.everyone(room)?;
            let Some(own) = everyone.into_iter().next() else {
                return Ok(());
            };
            own
        };
        if is_muted(&self.store, &members, &network, &own, room, &own)? {
            return Err(radio_rooms::MUTED.into());
        }
        Ok(())
    }
}
