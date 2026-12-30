//! What is asked before anything of a room shared with a linked network goes over a link, or is taken
//! from one (SECURITY N7): whether the link between its two networks counts on this computer now, and
//! whether each computer a push names is a member of either.
use super::{link_ops::Marks, rate_ops::rate_in};
use radio_link::{
    EndpointId,
    admit::Standing,
    fleet::FleetBody,
    fleet_db::FleetDb,
    member_card::MemberCard,
    participant::{Participant, Record},
    wire::{BAD_POST, NO_ROOM, ROOM_STORE},
};
use radio_rooms::{ParticipantPush, RoomStore};
use std::{collections::HashSet, path::PathBuf, sync::Mutex};

/// This computer's own marks and stores, read anew each time: what counts may change at any moment.
#[derive(Clone)]
pub(super) struct SharedLinks {
    index_path: PathBuf,
}

/// One link that counts here, as the network whose link carries a room sees the members of the other.
/// Read before that network's store is locked: its link waits for that lock too.
struct Counting {
    /// The link's entry, under which that store keeps the other network's cards.
    entry: String,
    /// This computer's own store of the other one, when it is in that too.
    theirs: Option<FleetDb>,
    at: f64,
}

/// The two networks of a shared room, to say which of them somebody in it is from (SECURITY N12). Only
/// what this computer's own stores show counts, never the word of the room's home.
pub(super) struct Sides {
    /// The room's network as this computer has it, whose store the answers about the room read.
    network: String,
    other: String,
    /// This computer's own store of the other one, when it is in that too.
    pub(super) theirs: Option<FleetDb>,
    /// Whether it is known to be in the room's network alone, and not only that the other's store can't
    /// be read.
    alone: bool,
    /// The link's entry, under which the room's network keeps the other one's cards, while the link counts.
    entry: Option<String>,
    at: f64,
    /// Everyone who has had a place in the room.
    pub(super) people: Vec<String>,
}

/// How a computer of a shared room is known.
enum Shown {
    /// By the member list of the network whose link carries the room, or as the other one's founder.
    Member,
    Card(Box<MemberCard>),
    /// No card shows it, and this computer knows of no removal.
    Unproven,
    /// Either network removed it, or it left.
    Removed,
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
        FleetDb::open_reader(&self.index_path).or_else(|_| FleetDb::open_existing(&self.index_path))
    }

    /// Whether this computer signs that somebody is a member of `network`: while a link of it counts
    /// here, and never on a shared computer (N8). What can't be read signs nothing.
    pub(super) fn signs(&self, network: &str) -> bool {
        let signs = || {
            let index = self.index()?;
            Ok::<_, &str>(!self.marks(&index).all_counting(network)?.is_empty())
        };
        signs().unwrap_or(false)
    }

    /// [`Self::signs`] for the personal network that `index` has now.
    pub(super) fn signs_personal(&self, index: &Mutex<FleetDb>) -> bool {
        let id = || index.lock().ok()?.personal_network().ok()?;
        id().is_some_and(|network| self.signs(&network.id))
    }

    fn marks<'a>(&'a self, index: &'a FleetDb) -> Marks<'a> {
        Marks {
            index,
            index_path: &self.index_path,
        }
    }

    /// The networks linked with `network`, whose store is `members`, whose shared rooms this computer
    /// sends over its link: it is in both, and the link counts. What can't be read sends none.
    pub(super) fn sent_with(&self, members: &Mutex<FleetDb>, network: &str) -> Vec<String> {
        self.linked(members, network, true)
    }

    /// The networks whose link with `network`, whose store is `members`, counts here, whether this
    /// computer is in them or not. What can't be read counts none.
    pub(super) fn counted(&self, members: &Mutex<FleetDb>, network: &str) -> Vec<String> {
        self.linked(members, network, false)
    }

    /// Whether a room of `network` shared with `other` is read only here: their link doesn't count, or
    /// the room is `homed` here and this computer is not in both. Answers an error where that can't be
    /// read, so that nobody takes it for a link that ended.
    pub(super) fn stopped(
        &self,
        network: &str,
        other: &str,
        homed: bool,
    ) -> Result<bool, &'static str> {
        let index = self.index()?;
        let marks = self.marks(&index);
        Ok(homed && marks.own_store(other)?.is_none() || !marks.counts(network, other)?)
    }

    fn linked(&self, members: &Mutex<FleetDb>, network: &str, in_both: bool) -> Vec<String> {
        let counting = || {
            let linked = members.lock().map_err(|_| ROOM_STORE)?.linked_networks()?;
            if linked.is_empty() {
                return Ok(vec![]);
            }
            let index = self.index()?;
            let marks = self.marks(&index);
            let mut others = vec![];
            for other in marks.all_counting(network)? {
                if !in_both || marks.own_store(&other)?.is_some() {
                    others.push(other);
                }
            }
            Ok::<_, &str>(others)
        };
        counting().unwrap_or_default()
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
        let counting = self.counting(network, &other)?;
        Ok(standing == Standing::Accepted && counting.is_some_and(|it| it.theirs.is_some()))
    }

    /// Asks the moderation records that count in `room`, one reached over `network`'s link: those of the
    /// network it belongs to, whichever of its two that is. None when they are the other one's and can't
    /// be read, so whoever asks waits.
    pub(super) fn records<T>(
        &self,
        store: &RoomStore,
        members: &Mutex<FleetDb>,
        network: &str,
        room: &str,
        ask: impl FnOnce(&FleetDb, &str) -> Result<T, String>,
    ) -> Result<Option<T>, String> {
        let row = store.room(room)?;
        let Some(row) = row.filter(|row| row.shared_with.as_deref() == Some(network)) else {
            return ask(&*members.lock().map_err(|_| ROOM_STORE)?, network).map(Some);
        };
        let theirs = || self.marks(&self.index()?).own_store(&row.network);
        let theirs = theirs().ok().flatten();
        Ok(theirs.and_then(|theirs| ask(&theirs, &row.network).ok()))
    }

    /// Refuses, as a missing room, what `from` writes over `network`'s link into a shared room homed here,
    /// unless it is in the room and a member of that network, the other hasn't removed it, the link counts,
    /// and this computer is in both. Answers the other network's rate; none for a room that isn't shared.
    /// Who is not in the room is refused before any other store is opened for them.
    pub(super) fn require_writer(
        &self,
        store: &RoomStore,
        members: &Mutex<FleetDb>,
        network: &str,
        room: &str,
        from: &EndpointId,
    ) -> Result<Option<radio_rooms::Rate>, &'static str> {
        let other = store.shared_room(network, room).map_err(|_| ROOM_STORE)?;
        let Some(other) = other else {
            return Ok(None);
        };
        let here = members.lock().map_err(|_| ROOM_STORE)?.standing(from);
        let inside = store.is_participant(room, &from.to_string());
        if here.map_err(|_| ROOM_STORE)? != Standing::Accepted || !inside.map_err(|_| ROOM_STORE)? {
            return Err(NO_ROOM);
        }
        // A link whose store can't be read reads as one that doesn't count, which would refuse for good.
        let index = self.index().map_err(|_| ROOM_STORE)?;
        let theirs = self.marks(&index).own_store(&other);
        let theirs = theirs.map_err(|_| ROOM_STORE)?.ok_or(NO_ROOM)?;
        let counting = self.counting(network, &other).map_err(|_| ROOM_STORE)?;
        counting.ok_or(NO_ROOM)?;
        if theirs.standing(from).map_err(|_| ROOM_STORE)? == Standing::Refused {
            return Err(NO_ROOM);
        }
        rate_in(&theirs, FleetBody::rate).map(Some)
    }

    /// The two networks of a room of `network` shared with `other`, with these `people` in it. A store
    /// that can't be read shows nobody: the room is still there to read.
    pub(super) fn sides(&self, network: &str, other: &str, people: Vec<String>) -> Sides {
        let index = self.index().ok();
        let marks = index.as_ref().map(|index| self.marks(index));
        let read = marks.map(|marks| (marks.own_store(other), marks.entry(network, other)));
        let (theirs, entry) = read.unwrap_or((Err(ROOM_STORE), Ok(None)));
        let alone = matches!(theirs, Ok(None));
        let (theirs, entry) = (theirs.ok().flatten(), entry.ok().flatten());
        Sides {
            network: network.to_owned(),
            other: other.to_owned(),
            theirs,
            alone,
            entry,
            // Without a clock no card counts.
            at: super::now().unwrap_or_default(),
            people,
        }
    }

    fn counting(&self, network: &str, other: &str) -> Result<Option<Counting>, &'static str> {
        let index = self.index()?;
        let marks = self.marks(&index);
        let Some(entry) = marks.entry(network, other)? else {
            return Ok(None);
        };
        Ok(Some(Counting {
            entry,
            theirs: marks.own_store(other)?,
            at: super::now().map_err(|_| ROOM_STORE)?,
        }))
    }

    /// Makes `push`, one of a shared room, ready to go over `network`'s link, and gives the cards that
    /// show its members who is in it from the other network. None while it can't go: this computer is
    /// not in both, the link doesn't count, or a card is still to be signed.
    pub(super) fn ready(
        &self,
        push: &mut ParticipantPush,
        members: &Mutex<FleetDb>,
        network: &str,
        own: &EndpointId,
    ) -> Result<Option<Vec<MemberCard>>, &'static str> {
        let Some(shared) = &push.shared else {
            return Ok(Some(vec![]));
        };
        let counting = self.counting(network, &shared.network)?;
        let Some(counting) = counting.filter(|it| it.theirs.is_some()) else {
            return Ok(None);
        };
        let members = members.lock().map_err(|_| ROOM_STORE)?;
        let own = own.to_string();
        let (mut cards, mut ended) = (vec![], vec![]);
        for key in push.named() {
            if key == own {
                continue;
            }
            match counting.shown(&members, key)? {
                Shown::Member => {}
                Shown::Card(card) => cards.push(*card),
                Shown::Unproven => return Ok(None),
                Shown::Removed => ended.push(key.to_owned()),
            }
        }
        if let Some(shared) = &mut push.shared {
            shared.ended = ended;
        }
        Ok(Some(cards))
    }

    /// The names to hand along with `cards`, those that go with `push` over `network`'s link: of the people
    /// it names whom the cards show, and of the other network's founder, whom none does. Nobody else's:
    /// whoever is in both networks under one key is not told on. What can't be read names nobody, since
    /// the room goes without names too.
    pub(super) fn names(
        &self,
        push: &ParticipantPush,
        cards: &[MemberCard],
        members: &Mutex<FleetDb>,
    ) -> Vec<Record> {
        let Some(shared) = &push.shared else {
            return vec![];
        };
        let names = || {
            let index = self.index()?;
            let theirs = self.marks(&index).own_store(&shared.network)?;
            let theirs = theirs.ok_or(ROOM_STORE)?;
            let founder = theirs.fleet()?.ok_or(ROOM_STORE)?.body.founder;
            // Of a key the room's network has, or removed, it says nothing.
            let known = {
                let members = members.lock().map_err(|_| ROOM_STORE)?;
                standing(&members, &founder)? != Standing::Unknown
            };
            let carded: HashSet<&str> = cards.iter().map(|card| &*card.body.subject).collect();
            let shown = |key: &&str| carded.contains(key) || *key == founder && !known;
            let keys = push.named().into_iter().filter(shown).map(str::to_owned);
            theirs.names_to_show(&keys.collect::<Vec<_>>())
        };
        names().unwrap_or_default()
    }

    /// Refuses a push of a shared room from its home, `from`, unless the link between the room's two
    /// networks counts here and each computer it names is a member of either. Of one its home says is
    /// none any more, and that nothing here shows, only the place in the room is kept.
    pub(super) fn require_shown(
        &self,
        push: &mut ParticipantPush,
        members: &Mutex<FleetDb>,
        network: &str,
        own: &str,
        from: &str,
    ) -> Result<(), &'static str> {
        let Some(shared) = &push.shared else {
            return Ok(());
        };
        let counting = self.counting(network, &shared.network)?.ok_or(BAD_POST)?;
        let members = members.lock().map_err(|_| ROOM_STORE)?;
        let mut ended = vec![];
        for key in push.named() {
            if key == own || key == from || counting.shown(&members, key)?.holds() {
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
    /// link counts here and that message's author is still shown. For a message this computer, `own`, has
    /// not from `home` it says nothing, so that nobody else learns which rooms are here.
    pub(super) fn require_held(
        &self,
        store: &RoomStore,
        members: &Mutex<FleetDb>,
        network: &str,
        (own, home): (&str, &str),
        (room, seq): (&str, Option<u64>),
    ) -> Result<(), &'static str> {
        let other = store.shared_room(network, room).map_err(|_| ROOM_STORE)?;
        let Some(other) = other else {
            return Ok(());
        };
        let author = match seq {
            Some(seq) => {
                let held = store.numbered(network, own, room, seq);
                let held = held.map_err(|_| ROOM_STORE)?;
                let Some(held) = held.filter(|held| held.home == home) else {
                    return Ok(());
                };
                // This computer has no row of its own key, and what it wrote needs no showing.
                Some(held.author).filter(|author| author != home && author != own)
            }
            None => None,
        };
        let counting = self.counting(network, &other)?.ok_or(NO_ROOM)?;
        let Some(author) = author else { return Ok(()) };
        let members = members.lock().map_err(|_| ROOM_STORE)?;
        if counting.shown(&members, &author)?.holds() {
            Ok(())
        } else {
            Err(BAD_POST)
        }
    }
}

impl Sides {
    /// What the room's network, whose store is `members`, was told of those of `keys` that are the other
    /// one's: the names they signed there, and who vouches for them. Nothing where this computer is in
    /// that one too, as its own store says more, nor while the link doesn't count.
    pub(super) fn told(&self, members: &FleetDb, keys: &[String]) -> Vec<Participant> {
        match &self.entry {
            Some(entry) if self.alone => members
                .linked_participants(entry, keys, self.at)
                .unwrap_or_default(),
            _ => vec![],
        }
    }

    /// Which of the two networks `key` is a member of, or was, as far as this computer knows. `members` is
    /// the store of the room's network. None when it can't tell. A removal says least: a network can remove
    /// a key that never was its member.
    pub(super) fn network_of(
        &self,
        members: &FleetDb,
        key: &str,
    ) -> Result<Option<&str>, &'static str> {
        let known = |db: &FleetDb| {
            let own = db.own_network_key()?.as_deref() == Some(key);
            Ok::<_, &str>(if own {
                Standing::Accepted
            } else {
                standing(db, key)?
            })
        };
        let ours = known(members)?;
        let theirs = self.theirs.as_ref().map(known);
        let theirs = theirs.and_then(Result::ok).unwrap_or(Standing::Unknown);
        let (one, other) = (Some(&*self.network), Some(&*self.other));
        if ours == Standing::Accepted {
            return Ok(one);
        }
        // A card outlasts a removal; what this computer knows of one counts at once.
        let carded = || match &self.entry {
            Some(entry) if theirs == Standing::Unknown => {
                members.linked_member(entry, key, self.at)
            }
            _ => Ok(false),
        };
        if theirs == Standing::Accepted || carded()? {
            return Ok(other);
        }
        Ok(match (ours, theirs) {
            (Standing::Refused, Standing::Unknown) => one,
            (Standing::Unknown, Standing::Refused) => other,
            _ => None,
        })
    }
}

impl Shown {
    fn holds(&self) -> bool {
        matches!(self, Self::Member | Self::Card(_))
    }
}

impl Counting {
    /// How `key` is known, where `members` is the store of the network whose link carries the room. What
    /// this computer knows of a removal counts at once, whatever a card says.
    fn shown(&self, members: &FleetDb, key: &str) -> Result<Shown, &'static str> {
        let here = standing(members, key)?;
        let there = match &self.theirs {
            Some(theirs) => standing(theirs, key)?,
            None => Standing::Unknown,
        };
        Ok(match (here, there) {
            (Standing::Accepted, _) => Shown::Member,
            (Standing::Refused, _) | (_, Standing::Refused) => Shown::Removed,
            (Standing::Unknown, _) => match members.linked_card(&self.entry, key, self.at)? {
                Some(card) => Shown::Card(Box::new(card)),
                None if members.linked_member(&self.entry, key, self.at)? => Shown::Member,
                None => Shown::Unproven,
            },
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
