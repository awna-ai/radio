use super::{
    rate_ops::stored_rate,
    room_home::{LinkStore, OfPersonal, require_standing},
    shared_links::SharedLinks,
};
use radio_link::{
    fleet::FleetBody,
    fleet_db::FleetDb,
    moderation::{Act, ModerationRecord},
    room::{
        Cached, IncomingCheck, IncomingLifted, IncomingModeration, IncomingPush, IncomingSecret,
        RoomCache,
    },
    wire::{BAD_POST, NO_ROOM, NOT_KEPT, Proof, ROOM_HELD, ROOM_STORE, RoomPush},
};
use radio_rooms::{
    Author, CachedPush, Handed, HandedAct, MESSAGE_INVALID, Message, MessageKind, ParticipantPush,
    RoomStore, SECRET_DIFFERS, SharedRoom, StatusLine, Text,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub(super) struct Cache {
    store: Mutex<RoomStore>,
    host: String,
    fleet: Arc<Mutex<FleetDb>>,
    shared: OfPersonal<NetworkCache>,
    path: PathBuf,
    links: SharedLinks,
}

impl Cache {
    pub(super) fn open(
        path: &Path,
        host: String,
        fleet: Arc<Mutex<FleetDb>>,
        links: SharedLinks,
    ) -> Result<Self, String> {
        Ok(Self {
            store: Mutex::new(RoomStore::open(path)?),
            host,
            fleet,
            shared: OfPersonal::default(),
            path: path.to_owned(),
            links,
        })
    }

    /// The personal network's id, when it is `named` and this computer is in it.
    fn network(&self, named: &str) -> Result<String, &'static str> {
        let fleet = self.fleet.lock().map_err(|_| ROOM_STORE)?;
        let row = fleet
            .personal_network()
            .map_err(|_| ROOM_STORE)?
            .ok_or(NO_ROOM)?;
        if row.state != "member" || row.id != named {
            return Err(NO_ROOM);
        }
        Ok(row.id)
    }

    /// What takes the secret of `room`, its hides and its mutes: only of one shared with a linked network.
    /// None for the person's own rooms, which have none of them, as for a room that isn't here.
    fn of_shared(
        &self,
        network: &str,
        room: &str,
    ) -> Result<Option<Arc<NetworkCache>>, &'static str> {
        let network = self.network(network)?;
        let held = {
            let store = self.store.lock().map_err(|_| ROOM_STORE)?;
            store.shared_room(&network, room).map_err(|_| ROOM_STORE)?
        };
        held.map(|_| self.shared(&network)).transpose()
    }

    /// What takes a push of a room shared with a linked network, as over any other network's link. A
    /// shared computer takes none (SECURITY N8), and says so of that room alone.
    fn shared(&self, network: &str) -> Result<Arc<NetworkCache>, &'static str> {
        let shared_computer = self.fleet.lock().map_err(|_| ROOM_STORE)?.shared_computer();
        if shared_computer.map_err(|_| ROOM_STORE)? {
            return Err(BAD_POST);
        }
        self.shared.get(&self.fleet, network, |own| {
            NetworkCache::open(
                &self.path,
                self.fleet.clone(),
                self.fleet.clone(),
                network.to_owned(),
                (own.to_owned(), self.host.clone()),
                self.links.clone(),
            )
        })
    }
}

impl RoomCache for Cache {
    fn moderation(&self, incoming: &IncomingModeration<'_>) -> Result<(), &'static str> {
        self.of_shared(incoming.network, &incoming.moderation.room)?
            .ok_or(NO_ROOM)?
            .moderation(incoming)
    }

    fn check(&self, incoming: &IncomingCheck<'_>) -> Result<Proof, &'static str> {
        self.of_shared(incoming.network, &incoming.check.room)?
            .ok_or(NO_ROOM)?
            .check(incoming)
    }

    fn lifted(&self, incoming: &IncomingLifted<'_>) -> Result<(), &'static str> {
        match self.of_shared(incoming.network, &incoming.message.room)? {
            Some(cache) => cache.lifted(incoming),
            // As when it has the room and no stand-in there, so nobody learns which it has.
            None => Ok(()),
        }
    }

    fn secret(&self, incoming: &IncomingSecret<'_>) -> Result<(), &'static str> {
        self.of_shared(incoming.network, &incoming.secret.room)?
            .ok_or(NO_ROOM)?
            .secret(incoming)
    }

    fn push(&self, incoming: &IncomingPush<'_>) -> Result<Cached, &'static str> {
        let network = self.network(incoming.network)?;
        if incoming.push.shared.is_some() {
            return self.shared(&network)?.push(incoming);
        }
        let push = batch(incoming.push, false)?;
        self.store
            .lock()
            .map_err(|_| ROOM_STORE)?
            .cache_push(
                &network,
                incoming.from_name,
                &incoming.from.to_string(),
                &push,
                super::now().map_err(|_| ROOM_STORE)?,
            )
            .map(|through| Cached {
                through,
                participants: None,
            })
            .map_err(|error| refusal(&error))
    }
}

/// The room cache a network link serves: rooms of that one network, each filled by its home alone.
pub(super) struct NetworkCache {
    store: Mutex<LinkStore>,
    /// The index of this computer's networks.
    index: Arc<Mutex<FleetDb>>,
    /// The network's own store, for its rate and the names its members go by.
    members: Arc<Mutex<FleetDb>>,
    network: String,
    /// This computer's key in the network, and its name.
    own: (String, String),
    links: SharedLinks,
}

impl NetworkCache {
    pub(super) fn open(
        path: &Path,
        index: Arc<Mutex<FleetDb>>,
        members: Arc<Mutex<FleetDb>>,
        network: String,
        own: (String, String),
        links: SharedLinks,
    ) -> Self {
        Self {
            store: Mutex::new(LinkStore::new(path, None)),
            index,
            members,
            network,
            own,
            links,
        }
    }

    /// Refuses what `from` sends for a room held here, or for its message `seq`, when the room is a
    /// shared one that takes nothing now.
    fn require_held(
        &self,
        store: &RoomStore,
        from: &str,
        room: &str,
        seq: Option<u64>,
    ) -> Result<(), &'static str> {
        self.links.require_held(
            store,
            &self.members,
            &self.network,
            (&self.own.0, from),
            (room, seq),
        )
    }

    /// The names this computer knows the authors by; the home never says a computer's name.
    fn names(&self, push: &RoomPush) -> Result<HashMap<String, String>, &'static str> {
        let members = self.members.lock().map_err(|_| ROOM_STORE)?;
        let mut names = HashMap::from([self.own.clone()]);
        for message in &push.messages {
            let key = &message.author_host;
            if !names.contains_key(key)
                && let Some(name) = members.computer(key).ok().and_then(|it| it.name)
            {
                names.insert(key.clone(), name);
            }
        }
        Ok(names)
    }
}

impl NetworkCache {
    fn require_member(
        &self,
        network: &str,
        from: &radio_link::EndpointId,
    ) -> Result<(), &'static str> {
        let member = self
            .index
            .lock()
            .map_err(|_| ROOM_STORE)?
            .network(&self.network)
            .is_ok_and(|row| row.state == "member");
        if !member || network != self.network {
            return Err(NO_ROOM);
        }
        require_standing(&self.members, from)
    }
}

/// Those of one message's records that this computer is to keep for a room.
struct Sorted {
    /// What the records call the room; none when there is none and there was none.
    name: Option<String>,
    acts: Vec<Handed>,
    /// Whether each signer moderates in the network's record held here, and each mute by hash fits somebody.
    known: bool,
}

/// Checks `records`, handed over by the home of `room`, one of `network`: each is a hide or a mute that says
/// that network and the one name the room has had here, signed by the founder or a moderator of now, which
/// `moderators` are. `people` are those whom the mutes by hash fit, and are kept by key. What is held already isn't checked again.
fn sort(
    store: &RoomStore,
    network: &str,
    room: &str,
    moderators: &[String],
    people: &HashMap<String, String>,
    records: &[ModerationRecord],
) -> Result<Sorted, &'static str> {
    let mut sorted = Sorted {
        name: store.handed_name(room).map_err(|_| ROOM_STORE)?,
        acts: vec![],
        known: true,
    };
    for record in records {
        let body = &record.body;
        let (name, act) = match body.act.clone() {
            Act::Hide { room, seq, message } => (room, Some(HandedAct::Hide { seq, message })),
            Act::Mute {
                room,
                subject,
                after,
            } => (room, Some(HandedAct::Mute { subject, after })),
            Act::MuteLinked {
                room,
                subject,
                after,
            } => {
                let subject = people.get(&subject).cloned();
                (
                    room,
                    subject.map(|subject| HandedAct::Mute { subject, after }),
                )
            }
            Act::Remove { .. } | Act::Lift { .. } => return Err(BAD_POST),
        };
        if body.network != network || *sorted.name.get_or_insert_with(|| name.clone()) != name {
            return Err(BAD_POST);
        }
        let id = record.id();
        if store.knows_handed(room, &id).map_err(|_| ROOM_STORE)? {
            continue;
        }
        if !moderators.contains(&body.signer) {
            sorted.known = false;
            continue;
        }
        record.verify().map_err(|_| BAD_POST)?;
        let Some(act) = act else {
            sorted.known = false;
            continue;
        };
        let signer = body.signer.clone();
        sorted.acts.push(Handed { id, signer, act });
    }
    Ok(sorted)
}

impl RoomCache for NetworkCache {
    fn moderation(&self, incoming: &IncomingModeration<'_>) -> Result<(), &'static str> {
        self.require_member(incoming.network, &incoming.from)?;
        let mut held = self.store.lock().map_err(|_| ROOM_STORE)?;
        let store = held.get()?;
        let (home, handed) = (incoming.from.to_string(), incoming.moderation);
        let room = handed.room.as_str();
        // One answer for every room it doesn't hold from the sender as another network's.
        let takes = store.takes_handed(&self.network, &home, room);
        if !takes.map_err(|_| ROOM_STORE)? {
            return Err(NO_ROOM);
        }
        self.require_held(store, &home, room, None)?;
        let other = store.shared_room(&self.network, room);
        let other = other.map_err(|_| ROOM_STORE)?.ok_or(NO_ROOM)?;
        let secret = store.held_secret(&self.network, room);
        let secret = secret.map_err(|_| ROOM_STORE)?.unwrap_or_default();
        let by_hash = || {
            handed.records.iter().filter_map(|it| match &it.body.act {
                Act::MuteLinked { room, subject, .. } => Some((room.as_str(), subject.as_str())),
                _ => None,
            })
        };
        // All the records have one name for the room, or none is kept.
        let name = by_hash().next().map_or("", |(name, _)| name);
        let (moderators, people) = {
            let members = self.members.lock().map_err(|_| ROOM_STORE)?;
            let subjects = by_hash().map(|(_, subject)| subject);
            let named = (secret.as_str(), name);
            (
                super::mutes::linked_moderators(&members, &other).map_err(|_| ROOM_STORE)?,
                super::mutes::linked_people(store, room, named, subjects)
                    .map_err(|_| ROOM_STORE)?,
            )
        };
        let sorted = sort(store, &other, room, &moderators, &people, &handed.records)?;
        if let Some(name) = &sorted.name {
            store
                .keep_handed(room, name, &sorted.acts, &handed.undone)
                .map_err(|_| ROOM_STORE)?;
        }
        sorted.known.then_some(()).ok_or(NOT_KEPT)
    }

    fn check(&self, incoming: &IncomingCheck<'_>) -> Result<Proof, &'static str> {
        self.require_member(incoming.network, &incoming.from)?;
        let mut held = self.store.lock().map_err(|_| ROOM_STORE)?;
        let store = held.get()?;
        let check = incoming.check;
        let member = incoming.from.to_string();
        let secret = store
            .check_secret(&self.network, &check.home, &check.room, &member)
            .map_err(|_| ROOM_STORE)?
            .ok_or(NO_ROOM)?;
        let proof = |by: &str, to: &str| {
            radio_link::room_check::proof(&secret, &self.network, &check.home, &check.room, by, to)
        };
        let differs = check.proof != proof(&member, &self.own.0);
        store
            .checked(&check.room, &member, differs)
            .map_err(|_| ROOM_STORE)?;
        Ok(proof(&self.own.0, &member))
    }

    fn lifted(&self, incoming: &IncomingLifted<'_>) -> Result<(), &'static str> {
        self.require_member(incoming.network, &incoming.from)?;
        let rate = stored_rate(&self.members, FleetBody::highest_rate)?;
        let message = incoming.message;
        let text =
            match super::quotes::from_wire(message.quote.as_deref(), &message.author_kind, true) {
                Some(quote) => Text::Quote(quote),
                None => Text::Said(&message.body),
            };
        let mut held = self.store.lock().map_err(|_| ROOM_STORE)?;
        let store = held.get()?;
        let from = incoming.from.to_string();
        self.require_held(store, &from, &message.room, Some(message.seq))?;
        store
            .replace_stand_in(
                &self.network,
                &from,
                &message.room,
                message.seq,
                &Author::member(&message.author_kind, &message.author),
                text,
                super::hides::is_stand_in,
                rate,
                super::now().map_err(|_| ROOM_STORE)?,
            )
            .map_err(|error| refusal(&error))
    }

    fn secret(&self, incoming: &IncomingSecret<'_>) -> Result<(), &'static str> {
        self.require_member(incoming.network, &incoming.from)?;
        let mut held = self.store.lock().map_err(|_| ROOM_STORE)?;
        let store = held.get()?;
        let home = incoming.from.to_string();
        self.require_held(store, &home, &incoming.secret.room, None)?;
        let removed = store.keep_removed(
            &self.network,
            &home,
            &self.own.0,
            &incoming.secret.room,
            &incoming.secret.removed,
        );
        // A copy put back from an older store may know fewer places than the list names. Refusing
        // the list doesn't hold back the secret; failing to store it does.
        let kept = if matches!(&removed, Err(error) if error != MESSAGE_INVALID) {
            removed
        } else {
            removed.and(store.keep_secret(
                &self.network,
                &home,
                &incoming.secret.room,
                &incoming.secret.secret,
            ))
        };
        kept.map_err(|error| match error.as_str() {
            "no such room" => NO_ROOM,
            SECRET_DIFFERS | MESSAGE_INVALID => BAD_POST,
            _ => ROOM_STORE,
        })
    }

    fn push(&self, incoming: &IncomingPush<'_>) -> Result<Cached, &'static str> {
        self.require_member(incoming.network, &incoming.from)?;
        let people = incoming.push.participants.as_ref().ok_or(BAD_POST)?;
        let mut push = ParticipantPush {
            batch: batch(incoming.push, true)?,
            after: people.after,
            keys: people.keys.clone(),
            shared: incoming.push.shared.as_ref().map(|shared| SharedRoom {
                network: shared.network.clone(),
                theirs: shared.theirs,
                ended: shared.ended.clone(),
            }),
        };
        let from = incoming.from.to_string();
        self.links
            .require_shown(&mut push, &self.members, &self.network, &self.own.0, &from)
            .map_err(|reason| {
                if reason == BAD_POST {
                    reason
                } else {
                    ROOM_STORE
                }
            })?;
        let names = self.names(incoming.push)?;
        let rate = stored_rate(&self.members, FleetBody::highest_rate)?;
        self.store
            .lock()
            .map_err(|_| ROOM_STORE)?
            .get()?
            .cache_participant_push(
                &self.network,
                &self.own.0,
                incoming.from_name,
                &from,
                &push,
                |key| names.get(key).cloned(),
                rate,
                super::now().map_err(|_| ROOM_STORE)?,
            )
            .map(|held| Cached {
                through: held.through,
                participants: Some(held.participants),
            })
            // Another network's member never learns that a room it may not fill is held here.
            .map_err(|error| match refusal(&error) {
                ROOM_HELD => BAD_POST,
                other => other,
            })
    }
}

/// A push's room, messages and status as the store takes them. A message whose quote this computer
/// would not serve is kept without it: refusing the push would hold back the room's other messages.
fn batch(push: &RoomPush, others: bool) -> Result<CachedPush, &'static str> {
    let quotes = (push.messages.iter())
        .filter_map(|message| {
            super::quotes::from_wire(message.quote.as_deref(), &message.author_kind, others)
                .map(|quote| (message.seq, quote.to_owned()))
        })
        .collect();
    let messages = push
        .messages
        .iter()
        .map(|message| {
            let kind = match message.kind.as_str() {
                "post" => MessageKind::Post,
                "status_set" => MessageKind::StatusSet,
                "status_clear" => MessageKind::StatusClear,
                _ => return Err(BAD_POST),
            };
            Ok(Message {
                seq: message.seq,
                kind,
                author_host: message.author_host.clone(),
                author: Author::member(&message.author_kind, &message.author),
                body: message.body.clone(),
                sent_at: seconds(message.sent_at),
                delivered_at: message.delivered_at.map(seconds),
            })
        })
        .collect::<Result<Vec<_>, &'static str>>()?;
    Ok(CachedPush {
        room: push.room.clone(),
        title: push.title.clone(),
        created: seconds(push.created),
        after: push.after,
        from_start: push.from_start,
        messages,
        quotes,
        status: push
            .status
            .iter()
            .map(|line| StatusLine {
                key: line.key.clone(),
                line: line.line.clone(),
                set_by: Author::member(&line.set_by_kind, &line.set_by),
                set_at: seconds(line.set_at),
                expires_at: line.expires_at.map(seconds),
                set_by_key: line.set_by_key.clone(),
            })
            .collect(),
    })
}

/// The wire refusal for a store error on a push.
fn refusal(error: &str) -> &'static str {
    match error {
        radio_rooms::ROOM_HELD | "no such room" => ROOM_HELD,
        MESSAGE_INVALID
        | "not a name"
        | "not a member kind"
        | "not a time"
        | "not a status key"
        | "the status line is empty or too long"
        | "the room has too much status"
        | "not a room id"
        | "the room needs a title"
        | "the expiry is not in the future" => BAD_POST,
        _ => ROOM_STORE,
    }
}

fn seconds(at: u64) -> f64 {
    at as f64 / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use radio_link::wire::{BAD_POST, ROOM_HELD, ROOM_STORE};
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    const ONE: Cached = Cached {
        through: 1,
        participants: None,
    };

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            Self(std::env::temp_dir().join(format!(
                "radio-cache-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )))
        }
        fn fleet(&self) -> Arc<Mutex<FleetDb>> {
            Arc::new(Mutex::new(FleetDb::open(&self.0.join("fleet.db")).unwrap()))
        }
        fn rooms(&self) -> PathBuf {
            self.0.join("rooms.db")
        }
        fn found(&self, fleet: &Arc<Mutex<FleetDb>>) -> String {
            let mut fleet = fleet.lock().unwrap();
            fleet
                .found(
                    &radio_link::SecretKey::generate(),
                    "garden",
                    &self.0.join("link"),
                )
                .unwrap();
            fleet.personal_network().unwrap().unwrap().id
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn cached_room_pushes_bind_admission_and_require_current_personal_membership() {
        let fixture = Fixture::new();
        let fleet = fixture.fleet();
        let cache = Cache::open(
            &fixture.rooms(),
            "aspen".into(),
            fleet.clone(),
            SharedLinks::none(),
        )
        .unwrap();
        let push = crate::server::tests::pushed_room();
        let from = radio_link::SecretKey::from_bytes(&[71; 32]).public();
        let wrong = "ab".repeat(32);
        let mut incoming = IncomingPush {
            from,
            from_name: "birch",
            network: &wrong,
            push: &push,
        };
        assert_eq!(
            cache.push(&incoming),
            Err(NO_ROOM),
            "a missing personal row is refused"
        );
        let network = fixture.found(&fleet);
        assert_eq!(
            cache.push(&incoming),
            Err(NO_ROOM),
            "a different personal network is refused"
        );
        incoming.network = &network;
        assert_eq!(
            cache.push(&incoming),
            Ok(ONE),
            "an admitted home populates the member cache"
        );
        let store = RoomStore::open(&fixture.rooms()).unwrap();
        let row = store.room("garden").unwrap().unwrap();
        assert_eq!(row.home, "birch");
        assert_eq!(row.network, network);
        let conn = rusqlite::Connection::open(fixture.0.join("fleet.db")).unwrap();
        conn.execute("UPDATE networks SET state='left' WHERE id=?1", [&network])
            .unwrap();
        assert_eq!(
            cache.push(&incoming),
            Err(NO_ROOM),
            "a left personal row is refused"
        );
    }

    #[test]
    fn cached_room_pushes_map_cleaning_held_and_store_failures() {
        let fixture = Fixture::new();
        let fleet = fixture.fleet();
        let network = fixture.found(&fleet);
        let cache =
            Cache::open(&fixture.rooms(), "aspen".into(), fleet, SharedLinks::none()).unwrap();
        let from = radio_link::SecretKey::from_bytes(&[71; 32]).public();
        let mut push = crate::server::tests::pushed_room();
        push.messages[0].body = " ".into();
        assert_eq!(
            cache.push(&IncomingPush {
                from,
                from_name: "birch",
                network: &network,
                push: &push
            }),
            Err(BAD_POST),
            "store cleaning maps to bad_post"
        );
        let mut store = RoomStore::open(&fixture.rooms()).unwrap();
        assert!(store.room("garden").unwrap().is_none());
        push.messages[0].body = "A message".into();
        store
            .create_room(
                "garden",
                "test-host",
                "Garden",
                crate::server::now().unwrap(),
                &network,
            )
            .unwrap();
        assert_eq!(
            cache.push(&IncomingPush {
                from,
                from_name: "birch",
                network: &network,
                push: &push
            }),
            Err(ROOM_HELD)
        );
        push.room = "orchard".into();
        rusqlite::Connection::open(fixture.rooms())
            .unwrap()
            .execute_batch("DROP TABLE room_cache")
            .unwrap();
        assert_eq!(
            cache.push(&IncomingPush {
                from,
                from_name: "birch",
                network: &network,
                push: &push
            }),
            Err(ROOM_STORE)
        );
    }

    #[test]
    fn a_full_network_asks_a_rooms_home_to_try_again() {
        assert_eq!(refusal(radio_rooms::ROOMS_FULL), ROOM_STORE);
    }

    /// The four requests a network's link takes of a room, as `from` sends them over the personal one.
    fn of_a_room(cache: &Cache, network: &str, room: &str) -> [Result<(), &'static str>; 4] {
        let from = radio_link::SecretKey::from_bytes(&[71; 32]).public();
        let (home, room) = (from.to_string(), room.to_owned());
        let secret = radio_link::wire::RoomSecret {
            room: room.clone(),
            secret: "cd".repeat(32),
            removed: vec![],
        };
        let message = radio_link::wire::LiftedMessage {
            room: room.clone(),
            seq: 1,
            author_kind: "human".into(),
            author: "Ada".into(),
            body: "Hello".into(),
            quote: None,
        };
        let moderation = radio_link::wire::SharedModeration {
            room: room.clone(),
            records: vec![],
            undone: vec!["ab".repeat(32)],
        };
        let check = radio_link::wire::RoomCheck {
            room,
            home,
            proof: Proof("ef".repeat(32)),
        };
        [
            cache.secret(&IncomingSecret {
                from,
                network,
                secret: &secret,
            }),
            cache.lifted(&IncomingLifted {
                from,
                network,
                message: &message,
            }),
            cache.moderation(&IncomingModeration {
                from,
                network,
                moderation: &moderation,
            }),
            cache
                .check(&IncomingCheck {
                    from,
                    network,
                    check: &check,
                })
                .map(|_| ()),
        ]
    }

    #[test]
    fn a_persons_own_room_takes_no_secret_and_nothing_of_a_hide() {
        let fixture = Fixture::new();
        let fleet = fixture.fleet();
        let network = fixture.found(&fleet);
        let links = SharedLinks::none();
        let cache = Cache::open(&fixture.rooms(), "aspen".into(), fleet.clone(), links).unwrap();
        let push = crate::server::tests::pushed_room();
        let from = radio_link::SecretKey::from_bytes(&[71; 32]).public();
        let pushed = cache.push(&IncomingPush {
            from,
            from_name: "birch",
            network: &network,
            push: &push,
        });
        assert_eq!(pushed, Ok(ONE));
        // A lifted message is answered as one with nothing to replace, whichever room it names.
        let refused = [Err(NO_ROOM), Ok(()), Err(NO_ROOM), Err(NO_ROOM)];
        assert_eq!(of_a_room(&cache, &network, &push.room), refused);
        assert_eq!(of_a_room(&cache, &network, "nowhere"), refused);
        let elsewhere = of_a_room(&cache, &"ab".repeat(32), &push.room);
        assert_eq!(elsewhere, [Err(NO_ROOM); 4]);
        let store = RoomStore::open(&fixture.rooms()).unwrap();
        assert_eq!(store.held_secret(&network, &push.room), Ok(None));
        let kept = store.tail(&push.room, 1).unwrap();
        assert_eq!(kept[0].body, push.messages[0].body);
    }

    #[test]
    fn a_shared_computer_applies_its_personal_room_cache() {
        let fixture = Fixture::new();
        let fleet = fixture.fleet();
        let network = fixture.found(&fleet);
        fleet.lock().unwrap().set_shared_computer(true).unwrap();
        let cache =
            Cache::open(&fixture.rooms(), "aspen".into(), fleet, SharedLinks::none()).unwrap();
        let push = crate::server::tests::pushed_room();
        assert_eq!(
            cache.push(&IncomingPush {
                from: radio_link::SecretKey::from_bytes(&[71; 32]).public(),
                from_name: "birch",
                network: &network,
                push: &push
            }),
            Ok(ONE),
            "a shared computer accepts its personal room cache"
        );
        let mut push = push;
        push.room = "porch".into();
        push.participants = Some(radio_link::wire::PushedParticipants {
            after: 0,
            keys: vec![],
        });
        push.shared = Some(radio_link::wire::PushedShare {
            network: "ab".repeat(32),
            theirs: false,
            ended: vec![],
        });
        assert_eq!(
            cache.push(&IncomingPush {
                from: radio_link::SecretKey::from_bytes(&[71; 32]).public(),
                from_name: "birch",
                network: &network,
                push: &push
            }),
            Err(BAD_POST),
            "and no room shared with a linked network, whose others still arrive"
        );
        // One it held from before it was shared takes nothing more either.
        let rooms = rusqlite::Connection::open(fixture.rooms()).unwrap();
        let fixed = "DROP TRIGGER room_share_immutable";
        rooms.execute_batch(fixed).unwrap();
        let shares = "UPDATE rooms SET shared_with = ?1";
        rooms.execute(shares, ["ab".repeat(32)]).unwrap();
        let held = crate::server::tests::pushed_room().room;
        assert_eq!(of_a_room(&cache, &network, &held), [Err(BAD_POST); 4]);
    }
}
