use radio_link::{
    fleet_db::FleetDb,
    room::{Incoming, IncomingStatus, RoomHome},
    wire::{BAD_POST, NO_ROOM, ROOM_STORE},
};
use radio_rooms::{
    Author, HOMED_ELSEWHERE, HUMAN, MESSAGE_INVALID, OWNED, POST_REUSED, RoomStore, StatusEdit,
};
use std::{
    path::Path,
    sync::{Arc, Mutex, mpsc::SyncSender},
};

pub(super) struct Home {
    store: Mutex<RoomStore>,
    host: String,
    fleet: Arc<Mutex<FleetDb>>,
    wake: Option<SyncSender<()>>,
}

impl Home {
    pub(super) fn open(
        path: &Path,
        host: String,
        fleet: Arc<Mutex<FleetDb>>,
        wake: Option<SyncSender<()>>,
    ) -> Result<Self, String> {
        Ok(Self {
            store: Mutex::new(RoomStore::open(path)?),
            host,
            fleet,
            wake,
        })
    }
}

impl Home {
    /// The personal network a member's room write arrived on, when this computer holds rooms in it.
    fn network(&self, arrived_on: &str) -> Result<String, &'static str> {
        let fleet = self.fleet.lock().map_err(|_| ROOM_STORE)?;
        if fleet.shared_computer().map_err(|_| ROOM_STORE)? {
            return Err(NO_ROOM);
        }
        let row = fleet
            .personal_network()
            .map_err(|_| ROOM_STORE)?
            .ok_or(NO_ROOM)?;
        if row.state != "member" || arrived_on != row.id {
            return Err(NO_ROOM);
        }
        Ok(row.id)
    }

    fn woken<T>(&self, result: Result<T, &'static str>) -> Result<T, &'static str> {
        if result.is_ok()
            && let Some(wake) = &self.wake
        {
            let _ = wake.try_send(());
        }
        result
    }
}

impl RoomHome for Home {
    fn post(&self, incoming: &Incoming<'_>) -> Result<u64, &'static str> {
        let network = self.network(incoming.network)?;
        let post = incoming.post;
        let author = Author::member(&post.author_kind, &post.author);
        let now = super::now().map_err(|_| ROOM_STORE)?;
        let result = self
            .store
            .lock()
            .map_err(|_| ROOM_STORE)?
            .post_from_member(
                &post.room,
                &network,
                &self.host,
                &incoming.from.to_string(),
                &post.id,
                incoming.from_name,
                &author,
                &post.body,
                post.sent as f64 / 1000.0,
                now,
            )
            .map_err(|error| refusal(&error));
        self.woken(result)
    }

    fn status(&self, incoming: &IncomingStatus<'_>) -> Result<Option<u64>, &'static str> {
        let network = self.network(incoming.network)?;
        let edit = incoming.edit;
        let author = Author::member(&edit.author_kind, &edit.author);
        let change = match &edit.line {
            Some(line) => StatusEdit::Set {
                key: edit.key.clone(),
                line: line.clone(),
                expires_at: edit.expires.map(|at| at as f64 / 1000.0),
            },
            None => StatusEdit::Clear {
                key: edit.key.clone(),
            },
        };
        let now = super::now().map_err(|_| ROOM_STORE)?;
        let result = self
            .store
            .lock()
            .map_err(|_| ROOM_STORE)?
            .status_from_member(
                &edit.room,
                &network,
                &self.host,
                &incoming.from.to_string(),
                &edit.id,
                incoming.from_name,
                &author,
                change,
                now,
            )
            .map_err(|error| refusal(&error));
        self.woken(result)
    }
}

/// The room home a network link serves: rooms of that one network, homed here, take posts from
/// their participants only. Every other post answers `no_room`, so nobody else learns a room exists.
pub(super) struct NetworkHome {
    store: Mutex<RoomStore>,
    host: String,
    network: String,
    /// This computer's key in the network: a room's first participant.
    opener: String,
    /// Wakes the worker that pushes this network's rooms to their participants.
    wake: SyncSender<()>,
}

impl NetworkHome {
    pub(super) fn open(
        path: &Path,
        host: String,
        network: String,
        opener: String,
        wake: SyncSender<()>,
    ) -> Result<Self, String> {
        Ok(Self {
            store: Mutex::new(RoomStore::open(path)?),
            host,
            network,
            opener,
            wake,
        })
    }
}

impl RoomHome for NetworkHome {
    fn post(&self, incoming: &Incoming<'_>) -> Result<u64, &'static str> {
        if incoming.network != self.network {
            return Err(NO_ROOM);
        }
        let post = incoming.post;
        // Another network's author is never the person at this computer.
        if post.author_kind == HUMAN {
            return Err(BAD_POST);
        }
        let author = Author::member(&post.author_kind, &post.author);
        let now = super::now().map_err(|_| ROOM_STORE)?;
        let seq = self
            .store
            .lock()
            .map_err(|_| ROOM_STORE)?
            .post_from_participant(
                &post.room,
                &self.network,
                &self.host,
                &incoming.from.to_string(),
                &post.id,
                incoming.from_name,
                &author,
                &post.body,
                post.sent as f64 / 1000.0,
                now,
                &self.opener,
            )
            .map_err(|error| refusal(&error))?;
        let _ = self.wake.try_send(());
        Ok(seq)
    }

    /// Status edits on a network room are not taken yet.
    fn status(&self, _incoming: &IncomingStatus<'_>) -> Result<Option<u64>, &'static str> {
        Err(NO_ROOM)
    }
}

/// The wire refusal for a store error on a member's room write. Only a store fault is worth a
/// retry; anything the home will refuse again must not hold the member's queue behind it.
fn refusal(error: &str) -> &'static str {
    match error {
        "no such room" | HOMED_ELSEWHERE => NO_ROOM,
        MESSAGE_INVALID
        | POST_REUSED
        | OWNED
        | "the room has too many messages"
        | "the room has too much status"
        | "not a status key"
        | "the status line is empty or too long"
        | "the expiry is not in the future"
        | "not a name"
        | "not a member kind"
        | "not a time" => BAD_POST,
        _ => ROOM_STORE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_store_fault_is_retried() {
        for (error, wire) in [
            ("no such room", NO_ROOM),
            (HOMED_ELSEWHERE, NO_ROOM),
            (MESSAGE_INVALID, BAD_POST),
            (POST_REUSED, BAD_POST),
            (OWNED, BAD_POST),
            ("the room has too many messages", BAD_POST),
            ("the room has too much status", BAD_POST),
            ("not a status key", BAD_POST),
            ("the status line is empty or too long", BAD_POST),
            ("the expiry is not in the future", BAD_POST),
            ("not a name", BAD_POST),
            ("not a member kind", BAD_POST),
            ("not a time", BAD_POST),
            ("the room store could not be written", ROOM_STORE),
        ] {
            assert_eq!(refusal(error), wire, "{error}");
        }
    }
}
