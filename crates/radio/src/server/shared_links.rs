//! What is asked before anything of a room shared with a linked network goes over a link, or is taken
//! from one (SECURITY N7): whether the link between its two networks counts on this computer now, and
//! whether each computer a push names is a member of either.
use super::link_ops::Marks;
use radio_link::{
    EndpointId,
    admit::Standing,
    fleet_db::FleetDb,
    member_card::MemberCard,
    wire::{BAD_POST, NO_ROOM, ROOM_STORE},
};
use radio_rooms::{ParticipantPush, RoomStore};
use std::{path::PathBuf, sync::Mutex};

/// This computer's own marks and stores, read anew each time: what counts may change at any moment.
#[derive(Clone)]
pub(super) struct SharedLinks {
    index_path: PathBuf,
}

/// One link that counts here, as one of its two networks sees the members of the other.
struct Counting<'a> {
    /// The link's entry, under which `members` keeps the other network's cards.
    entry: String,
    /// The store of the network whose link carries the room.
    members: &'a FleetDb,
    /// This computer's own store of the other one, when it is in that too.
    theirs: Option<FleetDb>,
    at: f64,
}

/// How a computer of a shared room is known.
enum Shown {
    /// By the member list of the network whose link carries the room, or as the other one's founder.
    Member,
    Card(Box<MemberCard>),
    /// No card shows it, though it is a member of the other network as far as this computer knows.
    Waits,
    Not,
}

impl SharedLinks {
    pub(super) fn new(index_path: PathBuf) -> Self {
        Self { index_path }
    }

    /// For what is no shared room's, which never reads them.
    #[cfg(test)]
    pub(super) fn none() -> Self {
        Self::new(PathBuf::new())
    }

    fn index(&self) -> Result<FleetDb, &'static str> {
        FleetDb::open_existing(&self.index_path)
    }

    /// Whether this computer signs that somebody is a member of `network`: while a link of it counts
    /// here, and never on a shared computer (N8). What can't be read signs nothing.
    pub(super) fn signs(&self, network: &str) -> bool {
        let signs = || {
            let index = self.index()?;
            let marks = self.marks(&index);
            marks.any_counts(network)
        };
        signs().unwrap_or(false)
    }

    fn marks<'a>(&'a self, index: &'a FleetDb) -> Marks<'a> {
        Marks {
            index,
            index_path: &self.index_path,
        }
    }

    /// Whether the link between `network` and `other` counts here now.
    fn counts(&self, network: &str, other: &str) -> Result<bool, &'static str> {
        let index = self.index()?;
        Ok(self.marks(&index).entry(network, other)?.is_some())
    }

    /// Whether what belongs to `room` may go to `member` over `network`'s link: a shared room's only while
    /// its link counts, and only to those in `network`, as the others are reached over their own.
    pub(super) fn carries(
        &self,
        store: &RoomStore,
        members: &Mutex<FleetDb>,
        network: &str,
        room: &str,
        member: &EndpointId,
    ) -> Result<bool, String> {
        let Some(other) = store.shared_room(network, room)? else {
            return Ok(true);
        };
        let standing = members.lock().map_err(|_| ROOM_STORE)?.standing(member)?;
        Ok(standing == Standing::Accepted && self.counts(network, &other)?)
    }

    fn counting<'a>(
        &self,
        members: &'a FleetDb,
        network: &str,
        other: &str,
    ) -> Result<Option<Counting<'a>>, &'static str> {
        let index = self.index()?;
        let marks = self.marks(&index);
        let Some(entry) = marks.entry(network, other)? else {
            return Ok(None);
        };
        Ok(Some(Counting {
            entry,
            members,
            theirs: marks.own_store(other)?,
            at: super::now().map_err(|_| ROOM_STORE)?,
        }))
    }

    /// Makes `push`, one of a shared room for `member`, ready to go over `network`'s link, and gives the
    /// cards that show `member` who is in it from the other network. None while it can't go: `member` is
    /// not in that network, the link doesn't count, or a card is still to be signed.
    pub(super) fn ready(
        &self,
        push: &mut ParticipantPush,
        members: &FleetDb,
        network: &str,
        own: &EndpointId,
        member: &str,
    ) -> Result<Option<Vec<MemberCard>>, &'static str> {
        let Some(shared) = &push.shared else {
            return Ok(Some(vec![]));
        };
        if standing(members, member)? != Standing::Accepted {
            return Ok(None);
        }
        let Some(counting) = self.counting(members, network, &shared.network)? else {
            return Ok(None);
        };
        let own = own.to_string();
        let (mut cards, mut ended) = (vec![], vec![]);
        for key in push.named() {
            if key == own {
                continue;
            }
            match counting.shown(key)? {
                Shown::Member => {}
                Shown::Card(card) => cards.push(*card),
                Shown::Waits => return Ok(None),
                Shown::Not => ended.push(key.to_owned()),
            }
        }
        if let Some(shared) = &mut push.shared {
            shared.ended = ended;
        }
        Ok(Some(cards))
    }

    /// Refuses a push of a shared room from its home, `from`, unless the link between the room's two
    /// networks counts here and each computer it names is a member of either. Of one its home says is
    /// none any more, and that nothing here shows, only the place in the room is kept.
    pub(super) fn require_shown(
        &self,
        push: &mut ParticipantPush,
        members: &FleetDb,
        network: &str,
        own: &str,
        from: &str,
    ) -> Result<(), &'static str> {
        let Some(shared) = &push.shared else {
            return Ok(());
        };
        let counting = self
            .counting(members, network, &shared.network)?
            .ok_or(BAD_POST)?;
        let mut ended = vec![];
        for key in push.named() {
            if key == own || key == from || counting.shown(key)?.holds() {
                continue;
            }
            if !shared.ended.iter().any(|ended| ended == key) {
                return Err(BAD_POST);
            }
            ended.push(key.to_owned());
        }
        // A line nobody is named for would be shown on the home's word alone. The lines come whole with
        // each push, so it is here once it has a name.
        push.batch.status.retain(|line| {
            line.set_by_key
                .as_ref()
                .is_some_and(|key| !ended.contains(key))
        });
        if let Some(shared) = &mut push.shared {
            shared.ended = ended;
        }
        Ok(())
    }

    /// Refuses what a shared room's home sends for a room held here, or for its message `seq`, unless the
    /// link counts here and that message's author is still shown.
    pub(super) fn require_held(
        &self,
        store: &RoomStore,
        members: &FleetDb,
        network: &str,
        home: &str,
        (room, seq): (&str, Option<u64>),
    ) -> Result<(), &'static str> {
        let other = store.shared_room(network, room).map_err(|_| ROOM_STORE)?;
        let Some(other) = other else {
            return Ok(());
        };
        let counting = self.counting(members, network, &other)?.ok_or(NO_ROOM)?;
        let Some(seq) = seq else { return Ok(()) };
        let held = store
            .numbered(network, home, room, seq)
            .map_err(|_| ROOM_STORE)?;
        match held {
            Some(held) if held.author != home && !counting.shown(&held.author)?.holds() => {
                Err(BAD_POST)
            }
            _ => Ok(()),
        }
    }
}

impl Shown {
    fn holds(&self) -> bool {
        matches!(self, Self::Member | Self::Card(_))
    }
}

impl Counting<'_> {
    /// How `key` is known. What this computer knows of a removal counts at once, whatever a card says.
    fn shown(&self, key: &str) -> Result<Shown, &'static str> {
        let here = standing(self.members, key)?;
        let there = match &self.theirs {
            Some(theirs) => standing(theirs, key)?,
            None => Standing::Unknown,
        };
        Ok(match (here, there) {
            (Standing::Accepted, _) => Shown::Member,
            (Standing::Refused, _) | (_, Standing::Refused) => Shown::Not,
            (Standing::Unknown, there) => {
                match self.members.linked_card(&self.entry, key, self.at)? {
                    Some(card) => Shown::Card(Box::new(card)),
                    None if self.members.linked_member(&self.entry, key, self.at)? => Shown::Member,
                    None if there == Standing::Accepted => Shown::Waits,
                    None => Shown::Not,
                }
            }
        })
    }
}

fn standing(db: &FleetDb, key: &str) -> Result<Standing, &'static str> {
    match key.parse::<EndpointId>() {
        Ok(key) => db.standing(&key),
        Err(_) => Ok(Standing::Unknown),
    }
}

#[cfg(test)]
#[path = "shared_links_tests.rs"]
pub(super) mod tests;
