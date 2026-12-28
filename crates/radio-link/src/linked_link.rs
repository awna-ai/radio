//! Links between networks, over one network's link: an ask to link goes to this network's founder,
//! and each network linked with this one shows its record here. A computer that is a member of both
//! brings the other network's record and hands it to every member it can reach. One that was off
//! reads what it lacks from the founder, or from two admitters or moderators when the founder can't
//! be asked, and hands over what they lack. What is kept is the store's to decide: see
//! `FleetDb::take_link_ask` and `FleetDb::apply_linked`.
use crate::{
    EndpointId,
    admit::Admission,
    fleet_db::FleetDb,
    link::{IDLE, Link, Peer},
    link_ask::{LinkedCopy, Place},
    moderation_link::Allowance,
    wire::{self, Answer, Request},
};
use std::{
    net::SocketAddr,
    sync::{Mutex, PoisonError},
    time::Duration,
};
use tokio::time::Instant;

/// The most asks to link one member may make in a day, and as many it may take back. Refused ones
/// count.
pub const ASKS: usize = 10;
pub(crate) const ASK_WINDOW: Duration = Duration::from_secs(24 * 60 * 60);
/// The most copies one member may hand over in `COPY_WINDOW`. Refused and known ones count.
pub const COPIES: usize = 60;
pub(crate) const COPY_WINDOW: Duration = Duration::from_secs(60);
/// The most copies one member may ask about in one `Limits::catch_up`: a round's, twice.
pub const READS: usize = 16;
/// The longest one member is asked in a round, so a slow one can't hold up the others for long.
const ROUND_MAX: Duration = Duration::from_secs(60);
/// How many others a member asks while the founder is off.
const IN_THE_FOUNDERS_PLACE: usize = 2;
const BUSY: &str = "the fleet store is busy";
const NOT_NEWER: &str = "not a newer copy";

/// What each member may still ask of this computer.
#[derive(Default)]
pub(crate) struct Allowances {
    pub(crate) asks: Allowance,
    pub(crate) taken_back: Allowance,
    pub(crate) copies: Allowance,
    pub(crate) reads: Allowance,
}

/// What a member answers about its copy of one linked network's record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Held {
    /// It has a newer one, not checked yet.
    Newer(Box<LinkedCopy>),
    /// It has the same one, or its network has no such link.
    Same,
    /// It has an older one, or none, and takes the asker's.
    Older,
}

/// The answer to an accepted member of this network; none when the id or entry it names is
/// malformed, which spends nothing. A refusal says no more than that nothing was kept.
pub(crate) fn answer(
    admission: &dyn Admission,
    allowances: &Allowances,
    from: &EndpointId,
    catch_up: Duration,
    request: Request,
) -> Option<Answer> {
    let refused = |reason: &str| Answer::Refused {
        reason: reason.into(),
    };
    let kept = |kept| {
        if kept {
            Answer::Ok
        } else {
            refused(wire::NOT_KEPT)
        }
    };
    let now = Instant::now();
    let (allowance, window, most) = match &request {
        Request::LinkAsk { .. } => (&allowances.asks, ASK_WINDOW, ASKS),
        Request::LinkAskBack { network } if wire::hex64(network) => {
            (&allowances.taken_back, ASK_WINDOW, ASKS)
        }
        Request::LinkedCopy { .. } => (&allowances.copies, COPY_WINDOW, COPIES),
        Request::Linked { entry, .. } if wire::hex64(entry) => (&allowances.reads, catch_up, READS),
        _ => return None,
    };
    // Counted before the store looks: a refused or a known one costs work too.
    if !allowance.take(*from, now, window, most) {
        return Some(refused(wire::BUSY));
    }
    Some(match request {
        Request::LinkAsk { ask } => kept(admission.link_ask(from, &ask)),
        Request::LinkAskBack { network } => kept(admission.link_ask_back(from, &network)),
        Request::LinkedCopy { copy } => kept(admission.linked_copy(&copy)),
        Request::Linked { entry, place } => match admission.linked(&entry, place)? {
            Held::Newer(copy) => Answer::LinkedCopy { copy },
            Held::Older => Answer::LinkedOlder {},
            Held::Same => Answer::Ok,
        },
        _ => return None,
    })
}

/// How `db`'s copy for `entry` compares with one at `place`, for a member that asked.
pub(crate) fn held(db: &FleetDb, entry: &str, place: Option<Place>) -> Result<Held, &'static str> {
    let linked = db
        .fleet()?
        .is_some_and(|fleet| fleet.body.links.iter().any(|link| link == entry));
    if !linked {
        return Ok(Held::Same);
    }
    let copy = db.linked_copy(entry)?;
    let own = copy.as_ref().map(LinkedCopy::place);
    Ok(match copy {
        Some(copy) if own > place => Held::Newer(Box::new(copy)),
        _ if own < place => Held::Older,
        _ => Held::Same,
    })
}

/// Shows `to`, the store of one network, the record of another whose store is `from`, when each has
/// named the other. Gives the copy when it is new there, for the other members. The two locks
/// are never held together.
pub(crate) fn bring(
    from: &Mutex<FleetDb>,
    to: &Mutex<FleetDb>,
) -> Result<Option<LinkedCopy>, &'static str> {
    let other = to.lock().map_err(|_| BUSY)?.other_side()?;
    if other.links.is_empty() {
        return Ok(None);
    }
    let Some(copy) = from.lock().map_err(|_| BUSY)?.copy_for(&other)? else {
        return Ok(None);
    };
    let new = to.lock().map_err(|_| BUSY)?.apply_linked(&copy)?;
    Ok(new.then_some(copy))
}

/// Compares the copies of every linked network's record with the founder, or with the first two
/// admitters or moderators that answer in its place: one may keep back that a link ended. The founder
/// compares with all of them: what a member brought while the founder was off may be held by them
/// alone. A round may be cut off, so the founder begins after `last`, the one it was done with last.
pub(crate) async fn round(link: &Link, db: &Mutex<FleetDb>, last: &Mutex<Option<EndpointId>>) {
    let own = link.id();
    let Some((founder, mut order)) = db.lock().ok().and_then(|db| {
        let body = db.fleet().ok().flatten()?.body;
        if body.links.is_empty() {
            return None;
        }
        let peers = db.network_peers(&own).ok()?;
        let keys = std::iter::once(&body.founder)
            .chain(&body.admitters)
            .chain(&body.moderators);
        let order = crate::node::ask_order(keys, &own, &peers);
        Some((crate::fleet::public_key(&body.founder)?, order))
    }) else {
        return;
    };
    let done = || last.lock().unwrap_or_else(PoisonError::into_inner);
    if founder == own {
        crate::node::begin_after(&mut order, *done());
    }
    let mut answered = 0;
    for (key, addrs) in order {
        let compared = tokio::time::timeout(ROUND_MAX, compare(link, db, key, &addrs)).await;
        // Only now, so one that was cut off goes first in the next round.
        *done() = Some(key);
        answered += usize::from(matches!(compared, Ok(Ok(()))));
        if enough(own == founder, key == founder, answered) {
            return;
        }
    }
}

/// Whether a round may stop: never the founder's own. `founder` is whether it answered last; it is
/// asked first.
fn enough(own: bool, founder: bool, answered: usize) -> bool {
    !own && answered == if founder { 1 } else { IN_THE_FOUNDERS_PLACE }
}

async fn compare(
    link: &Link,
    db: &Mutex<FleetDb>,
    key: EndpointId,
    addrs: &[SocketAddr],
) -> Result<(), &'static str> {
    // A pooled connection would hold one of the member's inbound places between rounds.
    let peer = link.dial(key, addrs).await?;
    let result = compare_each(db, &peer).await;
    peer.connection().close(IDLE.into(), &[]);
    result
}

/// Keeps what a member answered with. An error when that isn't a newer copy for `entry`.
fn keep_newer(db: &Mutex<FleetDb>, entry: &str, copy: &LinkedCopy) -> Result<(), &'static str> {
    if copy.entry() != entry || !db.lock().map_err(|_| BUSY)?.apply_linked(copy)? {
        return Err(NOT_NEWER);
    }
    Ok(())
}

/// Compares every copy. An error when one it got wasn't sound, so that the next member is asked.
async fn compare_each(db: &Mutex<FleetDb>, peer: &Peer) -> Result<(), &'static str> {
    let read = |entry: &str| db.lock().map_err(|_| BUSY)?.linked_copy(entry);
    let fleet = db.lock().map_err(|_| BUSY)?.fleet()?;
    let mut sound = Ok(());
    for entry in fleet.map(|fleet| fleet.body.links).unwrap_or_default() {
        let place = read(&entry)?.map(|copy| copy.place());
        match peer.ask_linked(&entry, place).await? {
            Held::Newer(copy) => sound = sound.and(keep_newer(db, &entry, &copy)),
            Held::Older => {
                if let Some(copy) = read(&entry)? {
                    let _ = peer.send_linked(&copy).await;
                }
            }
            Held::Same => {}
        }
    }
    sound
}

#[cfg(test)]
#[path = "linked_link_tests.rs"]
mod tests;
