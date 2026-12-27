//! A network's names and vouches over its link. A computer hands each one it signs to every member
//! it can reach. One that was off reads what it lacks from the founder, or from an admitter or a
//! moderator when the founder can't be asked. Whoever is read from is handed what the reader signed
//! and that computer lacked, so a name signed while the founder was off still reaches the founder.
//! What is kept is the store's to decide: see `FleetDb::apply_participant`.
use crate::{
    EndpointId,
    fleet_db::{FleetDb, Recipient},
    link::{IDLE, Link, Peer},
    participant::{Page, Record},
    wire,
};
use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

/// The most names and vouches one member may hand over in `moderation_link::PUSH_WINDOW`. Refused
/// and known ones count.
pub const PUSHES: usize = 120;
/// The most pages one round reads from one member, and the most a member is answered in one
/// `Limits::catch_up`. A longer list is read on over the next rounds.
pub const PAGES: usize = 16;
/// The first link minor that knows these requests. An older computer is sent none of them.
const SINCE: u32 = 17;
/// How many others are read from when the founder can't be asked. The first may be the very
/// computer a vouch was taken back from, and could leave that out.
const IN_THE_FOUNDERS_PLACE: usize = 2;
/// The longest one member is read from in a round, so a slow one can't hold up the others for long.
const ROUND_MAX: Duration = Duration::from_secs(120);
/// How many records are applied before the link's other work gets a turn.
const AT_ONCE: usize = 16;
const BUSY: &str = "the fleet store is busy";

/// How far this computer has read each other one's records. Held in memory alone: a restart reads
/// them again, which also finds any that was missed.
#[derive(Default)]
pub(crate) struct Reading(Mutex<Progress>);

#[derive(Default)]
struct Progress {
    /// The epoch and version of the network's record.
    record: (u64, u64),
    /// Who may vouch: the founder and the admitters.
    signers: Vec<String>,
    members: Vec<String>,
    from: HashMap<EndpointId, List>,
    /// Whom this computer was done with last. Only the founder goes by it.
    last: Option<EndpointId>,
}

/// One computer's list, as far as it was read.
#[derive(Default)]
struct List {
    through: u64,
    /// Where to read again from once another member is known here: a record at or after it named a
    /// key that was not a member's.
    refused: Option<u64>,
    /// The signatures of this computer's own records that are in it.
    own: HashSet<String>,
}

impl Reading {
    fn lock(&self) -> MutexGuard<'_, Progress> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Goes back to what was refused for a reason that is gone. A new admitter's vouches may be
    /// anywhere in a list, and so may the records of a member that left and came back, since the
    /// store dropped them when it left.
    fn begin(&self, record: (u64, u64), signers: Vec<String>, members: Vec<String>) {
        let mut progress = self.lock();
        let Progress {
            record: old_record,
            signers: old_signers,
            members: old_members,
            from,
            ..
        } = &mut *progress;
        if *old_signers != signers {
            from.clear();
        }
        if old_members.iter().any(|key| !members.contains(key)) {
            from.values_mut().for_each(|list| list.refused = Some(0));
        }
        // A new record can end a removal too: one whose signer is no longer a moderator, or whose
        // subject is one now.
        if *old_record != record || members.iter().any(|key| !old_members.contains(key)) {
            for list in from.values_mut() {
                list.through = list.refused.take().unwrap_or(list.through);
            }
        }
        (*old_record, *old_signers, *old_members) = (record, signers, members);
    }

    /// Begins after the one that was done last. A round may be cut off, and those at the end would
    /// otherwise never have their turn.
    fn turns(&self, order: &mut [Recipient]) {
        let last = self.lock().last;
        if let Some(at) = order.iter().position(|(key, _)| Some(*key) == last) {
            order.rotate_left(at + 1);
        }
    }

    fn through(&self, from: EndpointId) -> u64 {
        self.lock().from.get(&from).map_or(0, |list| list.through)
    }

    /// Notes a page that was asked for after place `after`. With `unknown`, a record in it named a key
    /// that is not a member's here.
    fn took(&self, from: EndpointId, after: u64, page: &Page, unknown: bool, own: &[Record]) {
        let mut progress = self.lock();
        let list = progress.from.entry(from).or_default();
        list.through = page.through;
        // That computer's store was put back from an older copy, so its list was read from its start
        // and may lack what it held before.
        let put_back = page.through < after;
        if put_back {
            list.own.clear();
        }
        if unknown {
            let start = if put_back { 0 } else { after };
            list.refused = Some(list.refused.map_or(start, |refused| refused.min(start)));
        }
        // Only this computer's own, so another one's list can't grow what is remembered.
        list.own.extend(
            own.iter()
                .filter(|record| page.records.contains(record))
                .map(|record| record.rank().1.to_owned()),
        );
    }

    fn holds(&self, from: EndpointId, record: &Record) -> bool {
        let progress = self.lock();
        let list = progress.from.get(&from);
        list.is_some_and(|list| list.own.contains(record.rank().1))
    }

    fn handed(&self, from: EndpointId, record: &Record) {
        let mut progress = self.lock();
        let list = progress.from.entry(from).or_default();
        list.own.insert(record.rank().1.to_owned());
    }
}

/// Reads on from the founder, or from the first two others that answer in its place. The founder
/// reads from every admitter and moderator, which may have been handed a name while it was off.
pub(crate) async fn round(link: &Link, db: &Mutex<FleetDb>, reading: &Reading) {
    let own = link.id();
    let Some((founder, order)) = db.lock().ok().and_then(|db| {
        let body = db.fleet().ok().flatten()?.body;
        let peers = db.network_peers(&own).ok()?;
        let members = db.network_members().ok()?;
        let founder = crate::fleet::public_key(&body.founder)?;
        let signers: Vec<_> = std::iter::once(body.founder)
            .chain(body.admitters)
            .collect();
        let mut order =
            crate::node::ask_order(signers.iter().chain(&body.moderators), &own, &peers);
        reading.begin((body.epoch, body.version), signers, members);
        if founder == own {
            reading.turns(&mut order);
        }
        Some((founder, order))
    }) else {
        return;
    };
    let mut answered = 0;
    for (key, addrs) in order {
        let read = tokio::time::timeout(ROUND_MAX, read_from(link, db, reading, key, &addrs)).await;
        // Only now, so one that was cut off goes first in the next round.
        reading.lock().last = Some(key);
        answered += usize::from(matches!(read, Ok(Ok(()))));
        let enough = key == founder && answered == 1 || answered == IN_THE_FOUNDERS_PLACE;
        if enough && founder != own {
            return;
        }
    }
}

async fn read_from(
    link: &Link,
    db: &Mutex<FleetDb>,
    reading: &Reading,
    key: EndpointId,
    addrs: &[SocketAddr],
) -> Result<(), &'static str> {
    // A pooled connection would hold one of the member's inbound places between rounds.
    let peer = link.dial(key, addrs).await?;
    let result = exchange(db, reading, &peer).await;
    peer.connection().close(IDLE.into(), &[]);
    result
}

async fn exchange(db: &Mutex<FleetDb>, reading: &Reading, peer: &Peer) -> Result<(), &'static str> {
    if !peer.speaks(SINCE).await? {
        return Err("that computer's Radio is older");
    }
    let own = db.lock().map_err(|_| BUSY)?.own_participant_records()?;
    if !read_pages(db, reading, peer, &own).await? {
        return Ok(());
    }
    // Its whole list was read, so what it lacks is known.
    for record in own
        .iter()
        .filter(|record| !reading.holds(peer.id(), record))
    {
        match peer.send_participant(record).await {
            Ok(()) => reading.handed(peer.id(), record),
            // It may not know a computer the record names yet: the next round offers it again.
            Err(wire::NOT_KEPT) => {}
            Err(_) => break,
        }
    }
    Ok(())
}

/// True when the list was read to its end.
async fn read_pages(
    db: &Mutex<FleetDb>,
    reading: &Reading,
    peer: &Peer,
    own: &[Record],
) -> Result<bool, &'static str> {
    let from = peer.id();
    for _ in 0..PAGES {
        let after = reading.through(from);
        let page = peer.participants_after(after).await?;
        let mut unknown = false;
        for records in page.records.chunks(AT_ONCE) {
            unknown |= db
                .lock()
                .map_err(|_| BUSY)?
                .apply_participant_page(records, &from)?;
            tokio::task::yield_now().await;
        }
        // Only now: a store that failed is asked to take the same page again.
        reading.took(from, after, &page, unknown, own);
        if !page.more {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Hands `records` to one member, in order. True when it now holds them all, or later ones.
pub(crate) async fn hand_over(peer: &Peer, records: &[Record]) -> bool {
    if peer.speaks(SINCE).await != Ok(true) {
        return false;
    }
    let mut kept = true;
    for record in records {
        match peer.send_participant(record).await {
            Ok(()) => {}
            // The next one may still be taken.
            Err(wire::NOT_KEPT) => kept = false,
            Err(_) => return false,
        }
    }
    kept
}

#[cfg(test)]
#[path = "participant_link_tests.rs"]
mod tests;
