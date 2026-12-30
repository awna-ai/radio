use super::{rate_ops::stored_rate, shared_links::SharedLinks};
use radio_link::{
    admit::Standing,
    fleet::FleetBody,
    fleet_db::FleetDb,
    room::{Incoming, IncomingStatus, RoomHome},
    wire::{BAD_POST, NO_ROOM, ROOM_STORE, RoomPost, RoomStatusEdit},
};
use radio_rooms::{
    Author, HIDDEN, HOMED_ELSEWHERE, HUMAN, MESSAGE_INVALID, OWNED, POST_REUSED, RoomStore,
    StatusEdit, Text,
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc::SyncSender},
    time::{Duration, Instant},
};

pub(super) fn require_standing(
    members: &Mutex<FleetDb>,
    from: &radio_link::EndpointId,
) -> Result<(), &'static str> {
    if members
        .lock()
        .map_err(|_| ROOM_STORE)?
        .standing(from)
        .map_err(|_| ROOM_STORE)?
        == Standing::Refused
    {
        return Err(NO_ROOM);
    }
    Ok(())
}

pub(super) struct Home {
    store: Mutex<RoomStore>,
    host: String,
    fleet: Arc<Mutex<FleetDb>>,
    wake: Option<SyncSender<()>>,
    shared: OfPersonal<NetworkHome>,
    path: PathBuf,
    links: SharedLinks,
}

/// What serves the rooms the personal network shares with a linked one, made at its first use for the
/// personal network of that moment.
pub(super) struct OfPersonal<T>(Mutex<Option<(NetworkAndKey, Arc<T>)>>);

/// A network's id, and this computer's key there.
type NetworkAndKey = (String, String);

impl<T> Default for OfPersonal<T> {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}

impl<T> OfPersonal<T> {
    pub(super) fn get(
        &self,
        fleet: &Mutex<FleetDb>,
        network: &str,
        make: impl FnOnce(&str) -> T,
    ) -> Result<Arc<T>, &'static str> {
        let own = (fleet.lock().map_err(|_| ROOM_STORE)?)
            .own_network_key()
            .map_err(|_| ROOM_STORE)?
            .ok_or(ROOM_STORE)?;
        let at = (network.to_owned(), own);
        let mut kept = self.0.lock().map_err(|_| ROOM_STORE)?;
        if let Some((of, serves)) = &*kept
            && *of == at
        {
            return Ok(serves.clone());
        }
        let serves = Arc::new(make(&at.1));
        *kept = Some((at, serves.clone()));
        Ok(serves)
    }
}

impl Home {
    pub(super) fn open(
        path: &Path,
        host: String,
        fleet: Arc<Mutex<FleetDb>>,
        wake: Option<SyncSender<()>>,
        links: SharedLinks,
    ) -> Result<Self, String> {
        Ok(Self {
            store: Mutex::new(RoomStore::open(path)?),
            host,
            fleet,
            wake,
            shared: OfPersonal::default(),
            path: path.to_owned(),
            links,
        })
    }

    /// What takes a write of `from` into `room` when it is shared with a linked network: then only its
    /// participants write there, as over any other network's link, and to anyone else it isn't there.
    fn shared(
        &self,
        network: &str,
        room: &str,
        from: &radio_link::EndpointId,
    ) -> Result<Option<Arc<NetworkHome>>, &'static str> {
        let store = self.store.lock().map_err(|_| ROOM_STORE)?;
        if (store.shared_room(network, room).map_err(|_| ROOM_STORE)?).is_none() {
            return Ok(None);
        }
        let inside = store.is_participant(room, &from.to_string());
        drop(store);
        if !inside.map_err(|_| ROOM_STORE)? {
            return Err(NO_ROOM);
        }
        let make = |own: &str| {
            // With no worker to wake, what it says goes to a channel nobody reads.
            let wake = (self.wake.clone()).unwrap_or_else(|| std::sync::mpsc::sync_channel(1).0);
            NetworkHome::open(
                LinkStore::new(&self.path, None),
                self.host.clone(),
                network.to_owned(),
                own.to_owned(),
                wake,
                self.fleet.clone(),
                self.links.clone(),
            )
        };
        self.shared.get(&self.fleet, network, make).map(Some)
    }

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
        match self.shared(&network, &post.room, &incoming.from) {
            Ok(Some(shared)) => return shared.post(incoming),
            Ok(None) => {}
            // A quote is refused first, as in a room that isn't there.
            Err(NO_ROOM) => return text(post, false).and(Err(NO_ROOM)),
            Err(reason) => return Err(reason),
        }
        let text = text(post, false)?;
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
                text,
                post.sent as f64 / 1000.0,
                now,
            )
            .map_err(|error| refusal(&error));
        self.woken(result)
    }

    fn status(&self, incoming: &IncomingStatus<'_>) -> Result<Option<u64>, &'static str> {
        let network = self.network(incoming.network)?;
        let edit = incoming.edit;
        if let Some(shared) = self.shared(&network, &edit.room, &incoming.from)? {
            return shared.status(incoming);
        }
        let author = Author::member(&edit.author_kind, &edit.author);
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
                change(edit),
                now,
            )
            .map_err(|error| refusal(&error));
        self.woken(result)
    }
}

/// What a post says. One whose quote this computer would not serve is refused, so its sender sees
/// that it did not arrive.
fn text(post: &RoomPost, others: bool) -> Result<Text<'_>, &'static str> {
    let Some(quote) = post.quote.as_deref() else {
        return Ok(Text::Said(&post.body));
    };
    super::quotes::from_wire(Some(quote), &post.author_kind, others)
        .map(Text::Quote)
        .ok_or(BAD_POST)
}

/// What a status edit asks of the store.
fn change(edit: &RoomStatusEdit) -> StatusEdit {
    match &edit.line {
        Some(line) => StatusEdit::Set {
            key: edit.key.clone(),
            line: line.clone(),
            expires_at: edit.expires.map(|at| at as f64 / 1000.0),
        },
        None => StatusEdit::Clear {
            key: edit.key.clone(),
        },
    }
}

/// The room store as a network link uses it. One that would not open is opened again at its next use,
/// so the link needs no restart; until then every room answers a fault that is worth a retry. It is
/// tried at most once every few seconds, since opening it takes its write lock for whoever asks.
pub(super) struct LinkStore {
    path: PathBuf,
    store: Option<RoomStore>,
    failed: Option<Instant>,
}

const REOPEN: Duration = Duration::from_secs(5);

impl LinkStore {
    /// The store at `path`: `store` when it is open, else opened at its first use.
    pub(super) fn new(path: &Path, store: Option<RoomStore>) -> Self {
        Self {
            path: path.to_owned(),
            store,
            failed: None,
        }
    }

    pub(super) fn get(&mut self) -> Result<&mut RoomStore, &'static str> {
        self.get_at(Instant::now)
    }

    fn get_at(&mut self, clock: impl Fn() -> Instant) -> Result<&mut RoomStore, &'static str> {
        if self.store.is_none() {
            if self
                .failed
                .is_some_and(|at| clock().saturating_duration_since(at) < REOPEN)
            {
                return Err(ROOM_STORE);
            }
            match RoomStore::open(&self.path) {
                Ok(store) => self.store = Some(store),
                // Counted from the end: a locked store takes seconds to say so.
                Err(_) => self.failed = Some(clock()),
            }
        }
        self.store.as_mut().ok_or(ROOM_STORE)
    }
}

/// The room home a network link serves: rooms of that one network, homed here, and those shared with it
/// take posts and status edits from their participants only. Any other answers `no_room`, so nobody
/// else learns a room exists.
pub(super) struct NetworkHome {
    store: Mutex<LinkStore>,
    host: String,
    network: String,
    /// This computer's key in the network: a room's first participant.
    opener: String,
    /// Wakes the worker that pushes this network's rooms to their participants.
    wake: SyncSender<()>,
    /// The network's own store, for membership and the rate its founder set.
    members: Arc<Mutex<FleetDb>>,
    /// Which rooms shared with a linked network take what comes over this one's link.
    links: SharedLinks,
}

impl NetworkHome {
    pub(super) fn open(
        store: LinkStore,
        host: String,
        network: String,
        opener: String,
        wake: SyncSender<()>,
        members: Arc<Mutex<FleetDb>>,
        links: SharedLinks,
    ) -> Self {
        Self {
            store: Mutex::new(store),
            host,
            network,
            opener,
            wake,
            members,
            links,
        }
    }

    /// The rate `from` writes into `room` at: in a shared one the lower of its two networks', since a
    /// computer of either leaves out what is past its own. Refuses who may not write there.
    fn writer_rate(
        &self,
        store: &RoomStore,
        room: &str,
        from: &radio_link::EndpointId,
    ) -> Result<radio_rooms::Rate, &'static str> {
        let links = &self.links;
        let ours = stored_rate(&self.members, FleetBody::rate)?;
        let theirs = links.require_writer(store, &self.members, &self.network, room, from)?;
        Ok(theirs.map_or(ours, |theirs| ours.lower(theirs)))
    }

    fn is_muted(&self, store: &RoomStore, room: &str, subject: &str) -> Result<bool, &'static str> {
        let (links, network) = (&self.links, &self.network);
        let muted = links.records(store, &self.members, network, room, |members, own| {
            super::mutes::is_muted(store, members, own, room, subject)
        });
        muted.ok().flatten().ok_or(ROOM_STORE)
    }

    /// Refuses a removed sender, another network, or an author reserved for this computer or a hidden message.
    fn admit(
        &self,
        arrived_on: &str,
        from: &radio_link::EndpointId,
        author_kind: &str,
    ) -> Result<(), &'static str> {
        if self
            .members
            .lock()
            .map_err(|_| ROOM_STORE)?
            .standing(&self.opener.parse().map_err(|_| ROOM_STORE)?)
            .map_err(|_| ROOM_STORE)?
            == Standing::Refused
        {
            return Err(ROOM_STORE);
        }
        if arrived_on != self.network {
            return Err(NO_ROOM);
        }
        require_standing(&self.members, from)?;
        if author_kind == HUMAN || author_kind == HIDDEN {
            return Err(BAD_POST);
        }
        Ok(())
    }
}

impl RoomHome for NetworkHome {
    fn post(&self, incoming: &Incoming<'_>) -> Result<u64, &'static str> {
        let post = incoming.post;
        self.admit(incoming.network, &incoming.from, &post.author_kind)?;
        let text = text(post, true)?;
        let author = Author::member(&post.author_kind, &post.author);
        let now = super::now().map_err(|_| ROOM_STORE)?;
        let mut store = self.store.lock().map_err(|_| ROOM_STORE)?;
        let store = store.get()?;
        let rate = self.writer_rate(store, &post.room, &incoming.from)?;
        let muted = self.is_muted(store, &post.room, &incoming.from.to_string())?;
        let seq = store
            .post_from_participant(
                &post.room,
                &self.network,
                &self.host,
                &incoming.from.to_string(),
                &post.id,
                incoming.from_name,
                &author,
                text,
                post.sent as f64 / 1000.0,
                now,
                &self.opener,
                rate,
                muted,
            )
            .map_err(|error| refusal(&error))?;
        let _ = self.wake.try_send(());
        Ok(seq)
    }

    fn status(&self, incoming: &IncomingStatus<'_>) -> Result<Option<u64>, &'static str> {
        let edit = incoming.edit;
        self.admit(incoming.network, &incoming.from, &edit.author_kind)?;
        let author = Author::member(&edit.author_kind, &edit.author);
        let now = super::now().map_err(|_| ROOM_STORE)?;
        let mut store = self.store.lock().map_err(|_| ROOM_STORE)?;
        let store = store.get()?;
        let rate = self.writer_rate(store, &edit.room, &incoming.from)?;
        let muted = self.is_muted(store, &edit.room, &incoming.from.to_string())?;
        let seq = store
            .status_from_participant(
                &edit.room,
                &self.network,
                &self.host,
                &incoming.from.to_string(),
                &edit.id,
                incoming.from_name,
                &author,
                change(edit),
                now,
                &self.opener,
                rate,
                muted,
            )
            .map_err(|error| refusal(&error))?;
        let _ = self.wake.try_send(());
        Ok(seq)
    }
}

/// The wire refusal for a store error on a member's room write. Only a store fault, or a write past
/// its sender's rate, is worth a retry; anything the home will refuse again must not hold the
/// member's queue behind it.
fn refusal(error: &str) -> &'static str {
    match error {
        "no such room" | HOMED_ELSEWHERE => NO_ROOM,
        MESSAGE_INVALID
        | POST_REUSED
        | radio_rooms::MUTED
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
    fn a_store_that_did_not_open_is_tried_again_after_a_few_seconds() {
        let folder = std::env::temp_dir().join(format!(
            "radio-link-store-{}",
            radio_link::SecretKey::generate().public()
        ));
        let path = folder.join("rooms.db");
        std::fs::create_dir_all(&path).unwrap();
        let mut store = LinkStore::new(&path, None);
        let failed = Instant::now();
        assert_eq!(store.get_at(|| failed).err(), Some(ROOM_STORE));
        // Opening it again takes this long to fail.
        let clock = std::cell::Cell::new(failed + REOPEN);
        let slow = || clock.replace(failed + REOPEN * 2);
        assert_eq!(store.get_at(slow).err(), Some(ROOM_STORE));
        std::fs::remove_dir(&path).unwrap();
        let early = failed + REOPEN * 3 - Duration::from_millis(1);
        assert_eq!(store.get_at(|| early).err(), Some(ROOM_STORE));
        assert!(!path.exists(), "asking again soon does not touch the store");
        assert!(store.get_at(|| failed + REOPEN * 3).is_ok());
        assert!(store.get_at(|| failed).is_ok(), "an open store stays open");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn only_a_store_fault_or_a_reached_bound_is_retried() {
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
            ("a moderator muted this computer in that room", BAD_POST),
            (radio_rooms::RATE_REACHED, ROOM_STORE),
            (radio_rooms::ROOMS_FULL, ROOM_STORE),
        ] {
            assert_eq!(refusal(error), wire, "{error}");
        }
    }
}
