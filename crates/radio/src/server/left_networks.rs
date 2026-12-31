//! What is still here of a network that has no row any more: the rooms and the keys of a personal
//! network this computer left, and the id of one forgotten while it was external. Each can keep the
//! person out of a network that is theirs, so they may delete them, all of a network's together.
use super::marks::MarkAsk;
use super::*;
use radio_client::LeftNetwork;
use std::collections::BTreeMap;

const LEFT_MOVED: &str = "what is left of that network changed while you were asked; ask again";
/// The most room titles the alert names; it counts the rest.
const TITLES_MAX: usize = 5;

impl Server {
    pub(super) fn network_left_list(
        &mut self,
        after: Option<&str>,
        limit: Option<u32>,
    ) -> Result<Response, String> {
        let limit = name_ops::page(limit)?;
        self.prune_removed_later()?;
        let listed = self
            .left_networks()?
            .into_values()
            .filter(|left| after.is_none_or(|after| left.network.as_str() > after))
            .take(limit)
            .collect();
        Ok(Response {
            left_networks: Some(listed),
            ..success()
        })
    }

    /// Everything kept here of the networks that have no row, by id. Reading it makes no index.
    fn left_networks(&mut self) -> Result<BTreeMap<String, LeftNetwork>, String> {
        fn of<'a>(
            left: &'a mut BTreeMap<String, LeftNetwork>,
            network: &str,
        ) -> &'a mut LeftNetwork {
            left.entry(network.to_owned())
                .or_insert_with(|| LeftNetwork {
                    network: network.to_owned(),
                    rooms: 0,
                    keys: false,
                    external: false,
                })
        }
        let mut left = BTreeMap::new();
        for (network, rooms) in self.store.rooms_by_network()? {
            of(&mut left, &network).rooms = rooms;
        }
        if self.no_index() {
            return Ok(left);
        }
        let db = self.fleet_db()?;
        for network in db.left_personals()? {
            of(&mut left, &network).keys = true;
        }
        for network in db.forgotten_externals()? {
            of(&mut left, &network).external = true;
        }
        for row in db.networks()? {
            left.remove(&row.id);
        }
        for row in db.later_personals()? {
            left.remove(&row.id);
        }
        Ok(left)
    }

    /// The question that asks for what is left of `network` to be deleted.
    pub(super) fn left_ask(&mut self, network: &str) -> Result<MarkAsk, String> {
        if !radio_rooms::is_network_id(network) {
            return Err("not a network".into());
        }
        if !self.no_index() {
            self.fleet_db()?.require_no_row(network)?;
        }
        let left = self
            .left_networks()?
            .remove(network)
            .ok_or("no such network")?;
        let mut lines = vec![format!("Network: {network}")];
        lines.extend(self.rooms_to_delete(network, left.rooms)?);
        if left.external {
            lines.push(
                "It was external here. Joined again it is not, and what agents write there no longer waits \
                 for you because of that."
                    .into(),
            );
        }
        if left.keys {
            lines.push("The keys that tell it from another network with this id go too.".into());
        }
        lines.push("Any network with this id can then be joined here.".into());
        Ok(MarkAsk {
            about: format!("left {network}"),
            ask: Ask {
                confirm_label: "Delete".into(),
                header: "Delete what is left of a network?".into(),
                message: lines.join("\n"),
            },
            members: None,
            moved: LEFT_MOVED,
        })
    }

    /// What a question says of the `rooms` of a network that go with it.
    pub(super) fn rooms_to_delete(&self, network: &str, rooms: u64) -> Result<Vec<String>, String> {
        // The count of messages also shows that a room changed while the person was asked.
        let messages = self.store.messages_in(network)?;
        let mut lines = vec![
            format!("Rooms to delete: {rooms}"),
            format!("Messages in them: {messages}"),
        ];
        if rooms > 0 {
            // A title may be somebody else's text: each stays on the one line, in its quotes, and the
            // rooms homed here come first.
            let mut titles = self
                .store
                .titles_in(network, TITLES_MAX)?
                .iter()
                .map(|title| in_quotes(title))
                .collect::<Vec<_>>()
                .join(", ");
            if rooms > TITLES_MAX as u64 {
                titles.push_str(&format!(" and {} more", rooms - TITLES_MAX as u64));
            }
            lines.push(format!("Titles: {titles}"));
            lines.push("Deleted rooms can't be brought back.".into());
        }
        Ok(lines)
    }

    /// Deletes all that is left of `network` and answers what that was. With the rooms
    /// gone there is nothing for another network under the id to be given.
    pub(super) fn delete_left(&mut self, network: &str) -> Result<Response, String> {
        let left = self
            .left_networks()?
            .remove(network)
            .ok_or("no such network")?;
        if self.no_index() {
            self.store.delete_network_rooms(network)?;
        } else {
            drop(self.fleet_db()?);
            let fleet = self
                .fleet_db
                .as_ref()
                .ok_or("the link is not set up")?
                .clone();
            let store = &mut self.store;
            fleet
                .lock()
                .map_err(|_| "fleet.db could not be read")?
                .drop_left(network, || store.delete_network_rooms(network).map(|_| ()))?;
        }
        Ok(Response {
            left_networks: Some(vec![left]),
            ..success()
        })
    }
}
