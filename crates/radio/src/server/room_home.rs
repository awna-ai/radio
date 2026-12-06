use radio_link::{
    fleet_db::FleetDb,
    room::{Incoming, RoomHome},
    wire::{BAD_POST, NO_ROOM, ROOM_STORE},
};
use radio_rooms::{Author, MESSAGE_INVALID, POST_REUSED, RoomStore};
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

impl RoomHome for Home {
    fn post(&self, incoming: &Incoming<'_>) -> Result<u64, &'static str> {
        let network = {
            let fleet = self.fleet.lock().map_err(|_| ROOM_STORE)?;
            if fleet.shared_computer().map_err(|_| ROOM_STORE)? {
                return Err(NO_ROOM);
            }
            let row = fleet
                .personal_network()
                .map_err(|_| ROOM_STORE)?
                .ok_or(NO_ROOM)?;
            if row.state != "member" || incoming.network != row.id {
                return Err(NO_ROOM);
            }
            row.id
        };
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
            .map_err(|error| match error.as_str() {
                "no such room" => NO_ROOM,
                MESSAGE_INVALID | POST_REUSED | "not a name" | "not a member kind"
                | "not a time" => BAD_POST,
                _ => ROOM_STORE,
            });
        if result.is_ok()
            && let Some(wake) = &self.wake
        {
            let _ = wake.try_send(());
        }
        result
    }
}
