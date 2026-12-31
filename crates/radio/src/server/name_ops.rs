//! The name this computer shows in a network, its vouches for the others' names, and the list an app
//! shows them from. What may be signed, and which vouch counts, is the network store's to say.
use super::{
    shared_links::{SharedLinks, Sides},
    *,
};
use radio_client::{NetworkParticipant, Participant};
use radio_link::{
    fleet_db::FleetDb,
    participant::{Record, compared, fingerprint},
};
use std::collections::{BTreeSet, HashMap, HashSet};

pub(super) const PERSONAL: &str = "the personal network's computers go by their own names";
/// The most participants in one answer.
pub(super) const PAGE_MAX: usize = 1000;

/// How many a page holds: what was asked for, or the most.
pub(super) fn page(limit: Option<u32>) -> Result<usize, String> {
    let limit = limit.map_or(PAGE_MAX, |limit| limit as usize);
    if !(1..=PAGE_MAX).contains(&limit) {
        return Err("not a limit".into());
    }
    Ok(limit)
}

impl Server {
    pub(super) fn network_name_set(
        &mut self,
        id: &str,
        name: &str,
        now: f64,
    ) -> Result<Response, String> {
        self.sign_participant(id, None, |db, key| {
            let (record, new) = db.set_participant_name(key, name, now)?;
            Ok(new.then_some(Record::Name(record)))
        })
    }

    /// Without a `name`, takes this computer's vouch back.
    pub(super) fn network_vouch(
        &mut self,
        id: &str,
        computer: &str,
        name: Option<&str>,
        now: f64,
    ) -> Result<Response, String> {
        self.sign_participant(id, Some(computer), |db, key| {
            computer_id(computer).map_err(|_| moderation_ops::NOT_COMPUTER_KEY)?;
            let (record, new) = db.vouch(key, computer, name, now)?;
            Ok(new.then_some(Record::Vouch(record)))
        })
    }

    /// A network this computer left, or was removed from, still has its rooms to read, so who is in
    /// them can still be asked.
    pub(super) fn network_participant_list(
        &mut self,
        id: &str,
        after: Option<&str>,
        limit: Option<u32>,
    ) -> Result<Response, String> {
        if self.require_network(id)?.scope == "personal" {
            return Err(PERSONAL.into());
        }
        let limit = page(limit)?;
        // Every name in the network is compared for the flags, so it is the answer that is a page.
        let mut listed = listed(&self.network_store(id)?, None)?;
        listed.retain(|one| after.is_none_or(|after| one.computer.as_str() > after));
        listed.truncate(limit);
        Ok(Response {
            network_participants: Some(listed),
            ..success()
        })
    }

    /// Signs one record with this computer's key in the network, hands it on when it is a new one,
    /// and answers whom it is about: `computer`, or this computer itself. One already signed is not
    /// handed over again: that would only use up what the members take from this computer in a minute.
    fn sign_participant(
        &mut self,
        id: &str,
        computer: Option<&str>,
        sign: impl FnOnce(&mut FleetDb, &radio_link::SecretKey) -> Result<Option<Record>, &'static str>,
    ) -> Result<Response, String> {
        if self.require_member_network(id)?.scope == "personal" {
            return Err(PERSONAL.into());
        }
        let (mut db, key) = self.network_store_and_key(id)?;
        let records = Vec::from_iter(sign(&mut db, &key)?);
        self.pass_on(id, records);
        let participant = listed(&db, None)?.into_iter().find(|one| match computer {
            Some(computer) => one.computer == computer,
            None => one.own,
        });
        Ok(Response {
            network_participant: participant,
            ..success()
        })
    }

    /// Hands on the name a computer asked with, once it is let in. A name that can't be read, or
    /// handed on, now goes with a later catch-up: the computer is let in either way.
    pub(super) fn pass_on_name(&mut self, id: &str, computer: &str) {
        let name = self
            .network_store(id)
            .and_then(|store| Ok(store.participant_name(computer)?));
        if let Ok(Some(name)) = name {
            self.pass_on(id, vec![Record::Name(name)]);
        }
    }

    /// Whom a message or a status line nobody signed for belongs to: a room homed here is this
    /// computer's own. Nobody, in another's: its home did not say.
    pub(super) fn home_member(
        &self,
        room: &str,
        members: &FleetDb,
    ) -> Result<Option<String>, String> {
        if self.store.is_cached(room)? {
            return Ok(None);
        }
        Ok(match self.store.home_key(room)? {
            Some(key) => Some(key),
            None => members.own_network_key()?,
        })
    }

    /// What an answer calls this computer in a room that belongs there (SECURITY N12): none in the
    /// person's own rooms, where it goes by its own name.
    pub(super) fn own_name_in(&mut self, belongs: Belongs) -> Result<Option<String>, String> {
        if !self.others(belongs)? {
            return Ok(None);
        }
        let members = self.moderation_members(belongs.network).ok().flatten();
        Ok(Some(own_name(members.as_ref())))
    }

    /// Who the computers in a room are, in the order given. Nothing when that can't be read: the
    /// change it is answered with is already made.
    pub(super) fn room_participants(
        &mut self,
        room: &str,
        keys: &[String],
    ) -> Option<Vec<NetworkParticipant>> {
        let (_, members) = self.moderation_store(room).ok()??;
        let sides = self.sides(room).ok()?;
        named(&members, keys, sides.as_ref()).ok()
    }

    /// The two networks of a room shared with a linked one; none for any other room.
    pub(super) fn sides(&self, room: &str) -> Result<Option<Sides>, String> {
        let Some(row) = self.store.room(room)? else {
            return Ok(None);
        };
        let (Some(other), Some(index)) = (row.shared_with, &self.fleet_db_path) else {
            return Ok(None);
        };
        let people = self.store.everyone(room)?;
        Ok(Some(SharedLinks::new(index.clone()).sides(
            &row.network,
            &other,
            people,
        )))
    }

    /// Refuses a change to a line someone else set, as its home would: in another computer's room
    /// this computer changes only the lines it set there.
    pub(super) fn require_status_owner(
        &mut self,
        room: &str,
        key: &str,
        author: &Author,
        now: f64,
    ) -> Result<(), String> {
        let own = if self.store.is_cached(room)? {
            match self.moderation_store(room)? {
                Some((_, members)) => members.own_network_key()?,
                None => None,
            }
        } else {
            None
        };
        self.store
            .require_status_owner(room, key, author, own.as_deref(), now)
    }
}

/// What the answers about one room call the computers its messages are from.
pub(super) struct Hosts {
    /// This computer's name in the room's network; none where it goes by its own.
    pub(super) own_name: Option<String>,
    /// Its key there, where that is known.
    pub(super) own_key: Option<String>,
    /// Every name it has had outside that network; none where it goes by its own.
    pub(super) own_names: HashSet<String>,
}

impl Hosts {
    /// The computer a message by `author` is from, kept under the name `host`. Another computer may
    /// have a name of this one's, and an old post in a room kept here may lack its author's key.
    pub(super) fn of(&self, host: String, author: Option<&String>) -> String {
        let others = author.is_some_and(|author| {
            let own = self.own_key.as_ref();
            own.is_some_and(|own| own != author)
        });
        if !others && self.own_names.contains(&host) {
            self.own(host)
        } else {
            host
        }
    }

    /// This computer, kept under the name `host`.
    pub(super) fn own(&self, host: String) -> String {
        self.own_name.clone().unwrap_or(host)
    }
}

/// This computer's name in the network of `db`, made from its key there. A store that can't say the
/// key, as after a removal took it, leaves a word that is never this computer's name.
pub(super) fn own_name(db: Option<&FleetDb>) -> String {
    db.and_then(|db| db.own_network_key().ok().flatten())
        .map_or_else(
            || "this-computer".to_owned(),
            |key| radio_link::wire::short_name(&key),
        )
}

/// What an answer says of each of these computers, by its key.
pub(super) fn shown<'a>(
    db: &FleetDb,
    keys: impl Iterator<Item = &'a String>,
    sides: Option<&Sides>,
) -> Result<HashMap<String, Participant>, &'static str> {
    let keys: Vec<_> = keys.collect::<BTreeSet<_>>().into_iter().cloned().collect();
    Ok(named(db, &keys, sides)?
        .into_iter()
        .map(|one| (one.computer, one.participant))
        .collect())
}

/// These computers as the network knows them now, in the order given. One that is no member any more
/// has its fingerprint and no name, and is told apart from a member whose key starts the same.
/// Every name in the network is compared for the flags, so an answer asks once for all it shows. In a
/// room of two networks, whose `sides` these are, each is said to be of its own, with the name it has
/// there, and the names of the room's people are compared across both. Of the other network this computer
/// asks its own store of it, or, when it isn't in that one, what the room's home handed over of it.
pub(super) fn named(
    db: &FleetDb,
    keys: &[String],
    sides: Option<&Sides>,
) -> Result<Vec<NetworkParticipant>, &'static str> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let members = by_key(listed(db, Some(keys))?);
    // What can't be read there names nobody: the room itself can be read.
    let mut theirs = match sides {
        Some(Sides {
            theirs: Some(theirs),
            ..
        }) => by_key(listed(theirs, Some(keys)).unwrap_or_default()),
        // Without a store of its own, as many as are asked about or in the room are compared.
        Some(sides) => {
            let asked: BTreeSet<_> = keys.iter().chain(&sides.people).cloned().collect();
            let told = sides.told(db, &asked.into_iter().collect::<Vec<_>>());
            let told = told.into_iter();
            told.map(|one| (one.key.clone(), participant(one)))
                .collect()
        }
        None => HashMap::new(),
    };
    theirs.retain(|key, _| !members.contains_key(key));
    let own = db.own_network_key()?;
    // A copy has no place for this computer itself.
    let people = sides.map_or(&[][..], |sides| &sides.people);
    let people: BTreeSet<&String> = people.iter().chain(&own).collect();
    let [ours, others] = [&members, &theirs].map(|side| -> HashSet<String> {
        people.iter().filter_map(|key| name_in(side, key)).collect()
    });
    let listed = members.keys().chain(theirs.keys());
    let everyone: BTreeSet<&String> = listed.chain(people).chain(keys).collect();
    let mut starts: HashMap<&str, usize> = HashMap::new();
    for key in everyone {
        *starts.entry(fingerprint(key)).or_default() += 1;
    }
    keys.iter()
        .map(|key| {
            let same_fingerprint = starts[fingerprint(key)] > 1;
            let fingerprint = if same_fingerprint {
                key
            } else {
                fingerprint(key)
            };
            let member = members.get(key).or_else(|| theirs.get(key));
            let across = name_in(&members, key).is_some_and(|name| others.contains(&name))
                || name_in(&theirs, key).is_some_and(|name| ours.contains(&name));
            let network = match sides {
                Some(sides) => sides.network_of(db, key)?,
                None => None,
            };
            Ok(NetworkParticipant {
                computer: key.clone(),
                own: own.as_ref() == Some(key),
                participant: Participant {
                    fingerprint: fingerprint.to_owned(),
                    same_fingerprint,
                    name: member.and_then(|one| one.name.clone()),
                    vouched_by: member.and_then(|one| one.vouched_by.clone()),
                    duplicate_name: across || member.is_some_and(|one| one.duplicate_name),
                    network: network.map(str::to_owned),
                },
            })
        })
        .collect()
}

fn by_key(listed: Vec<NetworkParticipant>) -> HashMap<String, Participant> {
    let pairs = listed.into_iter();
    pairs.map(|one| (one.computer, one.participant)).collect()
}

/// The name `key` has in one network, as names are compared.
fn name_in(network: &HashMap<String, Participant>, key: &String) -> Option<String> {
    network.get(key)?.name.as_deref().map(compared)
}

/// Everyone in this network whose name [`named`] compares.
pub(super) fn members(db: &FleetDb) -> Result<Vec<String>, &'static str> {
    let listed = listed(db, Some(&[]))?.into_iter();
    Ok(listed.map(|one| one.computer).collect())
}

/// Nobody, once a removal took the network's record and members off this computer, nor in the personal
/// network, whose computers sign no name for one another. With `vouched`, only those keys come with a
/// vouch.
fn listed(
    db: &FleetDb,
    vouched: Option<&[String]>,
) -> Result<Vec<NetworkParticipant>, &'static str> {
    if db.fleet()?.is_none() || db.personal_network()?.is_some() {
        return Ok(Vec::new());
    }
    let own = db.own_network_key()?;
    let participants = match vouched {
        Some(keys) => db.participants_for(keys)?,
        None => db.participants()?,
    };
    let participants = participants.into_iter().map(|one| NetworkParticipant {
        own: own.as_ref() == Some(&one.key),
        computer: one.key.clone(),
        participant: participant(one),
    });
    Ok(participants.collect())
}

pub(super) fn participant(one: radio_link::participant::Participant) -> Participant {
    Participant {
        fingerprint: one.fingerprint,
        same_fingerprint: one.same_fingerprint,
        name: one.name,
        vouched_by: one.vouched_by,
        duplicate_name: one.duplicate_name,
        network: None,
    }
}
