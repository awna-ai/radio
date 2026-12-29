//! The personal network's catch-up over the link. About once a minute a computer sends one topic
//! neighbour the digest of what it holds, lists the buckets that differ, and pulls the signed
//! records it lacks. See `crate::catch_up` for what is compared and checked. Before that it takes
//! the network's own record from the neighbour, when that one is newer, and after it the two compare
//! the records of the networks this one links with, unless this is a shared computer.
use crate::{
    EndpointId,
    admit::Admission,
    catch_up::{self, Differing, ENTRIES_PAGE, Reply, WANTED_PAGE},
    fleet_db::{FleetDb, State},
    link::{IDLE, Link, Peer},
    wire::{self, Answer, Request},
};
use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

/// The most pages of a peer's list, and the most keys, one round reads. A bigger difference is
/// worked through over several rounds, each from another bucket on; one bucket past it is read only
/// that far.
const PAGES: usize = 8;
const ENTRIES_ROUND: u64 = (PAGES * ENTRIES_PAGE) as u64;
/// The most requests for records in one round.
const PULLS: usize = 16;
/// The requests one digest opens, for the round above.
const FOLLOW_UPS: usize = PAGES + PULLS;
/// The longest one round takes, so a slow peer can't hold up the next one for long.
const ROUND_MAX: Duration = Duration::from_secs(120);
const BUSY: &str = "the fleet store is busy";

/// About how many records are applied before the link's other work gets a turn.
const AT_ONCE: usize = 16;

/// Which computers sent a digest lately, and how many requests each may still make on it.
#[derive(Default)]
pub(crate) struct Turns {
    open: Mutex<HashMap<EndpointId, (Instant, usize)>>,
}

impl Turns {
    /// Forgets turns no round can still use, then opens one for `key` unless it opened one within
    /// `window`.
    fn open(&self, key: EndpointId, now: Instant, window: Duration) -> bool {
        let Ok(mut open) = self.open.lock() else {
            return false;
        };
        let age = |at: &Instant| now.saturating_duration_since(*at);
        open.retain(|_, (at, _)| age(at) < ROUND_MAX);
        if open.get(&key).is_some_and(|(at, _)| age(at) < window) {
            return false;
        }
        open.insert(key, (now, FOLLOW_UPS));
        true
    }

    /// Spends one request of `key`'s turn, when it has one left. A round that applies many records
    /// lasts longer than the window, so its turn does too.
    fn follow_up(&self, key: &EndpointId, now: Instant) -> bool {
        let Ok(mut open) = self.open.lock() else {
            return false;
        };
        match open.get_mut(key) {
            Some((at, left)) if now.saturating_duration_since(*at) < ROUND_MAX && *left > 0 => {
                *left -= 1;
                true
            }
            _ => false,
        }
    }
}

/// How soon a computer may send another digest: sooner than the shortest pause between two rounds.
pub(crate) fn window(every: Duration) -> Duration {
    every / 2
}

/// The pause before the next round: `every`, give or take a quarter, so computers that started
/// together don't all ask together.
fn pause(every: Duration, random: u64) -> Duration {
    every * 3 / 4 + every.mul_f64((random % 1024) as f64 / 2048.0)
}

fn random() -> u64 {
    let mut bytes = [0; 8];
    // Without it the pause is only less spread out, and the neighbour and bucket are the first.
    let _ = getrandom::fill(&mut bytes);
    u64::from_ne_bytes(bytes)
}

/// The answer to an accepted computer's catch-up request, `None` when the request is malformed or
/// this store has no personal network. A malformed one spends nothing.
pub(crate) fn answer(
    admission: &dyn Admission,
    turns: &Turns,
    own: &EndpointId,
    from: &EndpointId,
    window: Duration,
    request: Request,
) -> Option<Answer> {
    let busy = || Answer::Refused {
        reason: wire::BUSY.into(),
    };
    let now = Instant::now();
    Some(match request {
        Request::CatchUp { digest } => {
            if !turns.open(*from, now, window) {
                return Some(busy());
            }
            Answer::CatchUp {
                differing: admission.catch_up_digest(own)?.against(&digest),
            }
        }
        Request::CatchUpEntries { buckets, after } => {
            if !catch_up::valid_buckets(&buckets)
                || after.as_deref().is_some_and(|key| !wire::hex64(key))
            {
                return None;
            }
            if !turns.follow_up(from, now) {
                return Some(busy());
            }
            let entries = admission.catch_up_entries(own)?;
            Answer::CatchUpEntries {
                entries: catch_up::page(entries, &buckets, after.as_deref()),
            }
        }
        Request::CatchUpRecords { wanted } => {
            if !catch_up::valid_wanted(&wanted) {
                return None;
            }
            if !turns.follow_up(from, now) {
                return Some(busy());
            }
            Answer::CatchUpRecords {
                reply: admission.catch_up_reply(own, &wanted)?,
            }
        }
        _ => return None,
    })
}

/// Compares with one topic neighbour after another, one a round, until the link stops.
pub(crate) async fn run(
    link: &Link,
    db: &Mutex<FleetDb>,
    on_record: Option<&Arc<dyn Fn() + Send + Sync>>,
) {
    loop {
        tokio::time::sleep(pause(link.limits().topic_catch_up, random())).await;
        let Ok((id, addrs)) = neighbour(link, db, random()) else {
            continue;
        };
        // A neighbour that is gone, busy or too old to answer only skips this round. Dropping the
        // connection closes it when the time is up.
        let _ = tokio::time::timeout(ROUND_MAX, round(link, db, on_record, id, &addrs)).await;
        link.catch_up_round_done();
    }
}

async fn round(
    link: &Link,
    db: &Mutex<FleetDb>,
    on_record: Option<&Arc<dyn Fn() + Send + Sync>>,
    id: EndpointId,
    addrs: &[SocketAddr],
) -> Result<(), &'static str> {
    // A pooled connection would hold one of the neighbour's inbound places between rounds.
    let peer = link.dial(id, addrs).await?;
    // First, since who may remove a computer is the record's to say. A computer whose Radio is too old
    // to answer still has the rest.
    let newer = newer_record(link, db, &peer).await;
    if newer == Ok(true)
        && let Some(hook) = on_record
    {
        hook();
    }
    let mut result = exchange(link, db, &peer).await;
    if result.is_ok() && !link.rooms_only() {
        result = crate::linked_link::compare_each(db, &peer).await;
    }
    peer.connection().close(IDLE.into(), &[]);
    result
}

/// One accepted topic neighbour with an address. One without is reached only over a path it
/// opened, and it asks this computer instead.
fn neighbour(
    link: &Link,
    db: &Mutex<FleetDb>,
    random: u64,
) -> Result<(EndpointId, Vec<SocketAddr>), &'static str> {
    let db = db.lock().map_err(|_| BUSY)?;
    let mut found: Vec<_> = link
        .topic_neighbors()
        .into_iter()
        .filter_map(|id| {
            let computer = db.computer(&id.to_string()).ok()?;
            (computer.state == State::Accepted && !computer.addrs.is_empty())
                .then_some((id, computer.addrs))
        })
        .collect();
    if found.is_empty() {
        return Err("no topic neighbour can be asked");
    }
    let at = (random % found.len() as u64) as usize;
    Ok(found.swap_remove(at))
}

/// Takes the neighbour's record of the network when it is newer. Any member may hand it on: its
/// founder signed it, and may be off. Whether it was.
async fn newer_record(link: &Link, db: &Mutex<FleetDb>, peer: &Peer) -> Result<bool, &'static str> {
    let held = db.lock().map_err(|_| BUSY)?.fleet()?;
    let body = held.ok_or("not in a fleet")?.body;
    if let Some(record) = peer.ask_network_version(&body.id, body.version).await?
        && crate::node::store_network_record(db, &record)
    {
        link.refresh_membership(db);
        return Ok(true);
    }
    Ok(false)
}

async fn exchange(link: &Link, db: &Mutex<FleetDb>, peer: &Peer) -> Result<(), &'static str> {
    let own = link.id();
    let digest = db.lock().map_err(|_| BUSY)?.catch_up_digest(&own)?;
    let differing = peer.ask_catch_up(&digest).await?;
    if differing.is_empty() {
        return Ok(());
    }
    let buckets = chosen(&differing, random());
    let mut theirs = Vec::new();
    for _ in 0..PAGES {
        let after = theirs
            .last()
            .map(|entry: &catch_up::Entry| entry.key.clone());
        let page = peer.catch_up_entries(&buckets, after).await?;
        let full = page.len() == ENTRIES_PAGE;
        theirs.extend(page);
        if !full {
            break;
        }
    }
    // Asked again until nothing changes: a full reply leaves some out, and a computer let in by
    // one from a later request is refused until that one is applied.
    let mut asked = Vec::new();
    let mut pulls = 0;
    loop {
        let wanted =
            db.lock()
                .map_err(|_| BUSY)?
                .catch_up_wanted(&own, &theirs, crate::node::now())?;
        if wanted.is_empty() || wanted == asked {
            return Ok(());
        }
        for keys in wanted.chunks(WANTED_PAGE) {
            if pulls == PULLS {
                return Ok(());
            }
            pulls += 1;
            let reply = peer.catch_up_records(keys).await?;
            for part in reply.parts(AT_ONCE) {
                if !apply(link, db, &part)? {
                    return Ok(());
                }
                tokio::task::yield_now().await;
            }
        }
        if wanted.len() < catch_up::RECORDS_MAX {
            let keys: HashSet<&str> = wanted.iter().map(|wanted| wanted.key.as_str()).collect();
            // A change signed by a computer let in just now can be asked for only after it.
            theirs.retain(|entry| {
                keys.contains(entry.key.as_str())
                    || entry
                        .membership
                        .as_ref()
                        .is_some_and(|membership| keys.contains(membership.signer()))
            });
        }
        asked = wanted;
    }
}

/// The buckets to list this round: from a random one on, as many as one round reads by the
/// peer's counts, and always one.
fn chosen(differing: &[Differing], random: u64) -> Vec<u8> {
    let start = (random % differing.len().max(1) as u64) as usize;
    let mut left = ENTRIES_ROUND;
    let mut buckets: Vec<u8> = differing[start..]
        .iter()
        .chain(&differing[..start])
        .enumerate()
        .take_while(|(at, one)| {
            let count = u64::from(one.count);
            let fits = count <= left;
            left = left.saturating_sub(count);
            *at == 0 || fits
        })
        .map(|(_, one)| one.bucket)
        .collect();
    buckets.sort_unstable();
    buckets
}

/// Applies a reply and does what each change asks for. False when it took this computer out.
fn apply(link: &Link, db: &Mutex<FleetDb>, reply: &Reply) -> Result<bool, &'static str> {
    let caught = db.lock().map_err(|_| BUSY)?.apply_catch_up(
        &link.id(),
        link.name(),
        reply,
        crate::node::now(),
    )?;
    Ok(crate::join::caught_up(link, db, &caught.applied))
}

#[cfg(test)]
#[path = "catch_up_link_tests.rs"]
mod tests;
