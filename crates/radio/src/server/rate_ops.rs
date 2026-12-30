use super::*;
use radio_client::NetworkRate;
use radio_link::{
    fleet::{self, FleetBody},
    fleet_db::FleetDb,
    wire::ROOM_STORE,
};

/// A signed rate as the room store takes it.
pub(super) fn rooms_rate(rate: fleet::Rate) -> radio_rooms::Rate {
    radio_rooms::Rate {
        minute: rate.minute,
        day: rate.day,
    }
}

/// The rate `which` reads from a network's own store.
pub(super) fn stored_rate(
    members: &Mutex<FleetDb>,
    which: fn(&FleetBody) -> fleet::Rate,
) -> Result<radio_rooms::Rate, &'static str> {
    let members = members.lock().map_err(|_| ROOM_STORE)?;
    rate_in(&members, which)
}

/// The rate `which` reads from a network's store, opened.
pub(super) fn rate_in(
    members: &FleetDb,
    which: fn(&FleetBody) -> fleet::Rate,
) -> Result<radio_rooms::Rate, &'static str> {
    let record = members.fleet().map_err(|_| ROOM_STORE)?;
    Ok(rooms_rate(record.map_or(fleet::Rate::DEFAULT, |record| {
        which(&record.body)
    })))
}

impl Server {
    /// The rate this computer's own writes into a network's rooms are held to here: the default for a
    /// network that has no store on this computer.
    pub(super) fn network_own_rate(&self, id: &str) -> Result<radio_rooms::Rate, String> {
        let record = match self.network_store_file(id) {
            Ok(path) => FleetDb::open_reader(&path)?.fleet()?,
            _ => None,
        };
        Ok(rooms_rate(
            record.map_or(fleet::Rate::DEFAULT, |record| record.body.rate()),
        ))
    }

    /// Answers a network's rate, first setting it when `minute` and `day` are given.
    pub(super) fn network_rate(
        &mut self,
        id: &str,
        minute: Option<u32>,
        day: Option<u32>,
    ) -> Result<Response, String> {
        let mut network = self.require_member_network(id)?;
        if network.scope == "personal" {
            return Err("the personal network has no rate".into());
        }
        let record = match (minute, day) {
            (None, None) => self.network_store(id)?.fleet()?.ok_or("no such network")?,
            (Some(minute), Some(day)) => self.set_network_rate(id, fleet::Rate { minute, day })?,
            _ => return Err("a rate needs both minute and day".into()),
        };
        let rate = record.body.rate();
        network.version = Some(record.body.version);
        network.rate = Some(NetworkRate {
            minute: rate.minute,
            day: rate.day,
        });
        Ok(Response {
            network: Some(network),
            ..success()
        })
    }

    fn set_network_rate(
        &mut self,
        id: &str,
        rate: fleet::Rate,
    ) -> Result<fleet::FleetRecord, String> {
        self.check_relay_change(id)?;
        let _guard = self.relay_guard(id, false)?;
        let (mut db, key) = self.network_store_and_key(id)?;
        let before = db.fleet()?;
        let record = db.set_rate(&key, rate)?;
        drop(db);
        if before.as_ref() != Some(&record)
            && let Ok(sync) = self.network_sync()
        {
            network_links::start_network_push(&sync, id, &record);
        }
        Ok(record)
    }
}
