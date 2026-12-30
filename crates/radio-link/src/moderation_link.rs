//! A network's moderation records over its link. A moderator's computer hands each new record to
//! every member it can reach. One that was off reads what it lacks from the founder, or from a
//! moderator or an admitter when the founder can't be asked. What is kept is the store's to decide:
//! see `FleetDb::apply_moderation`.
use crate::{
    EndpointId,
    fleet_db::FleetDb,
    link::{IDLE, Link, Peer},
    wire,
};
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::time::Instant;

/// The most hides and undos one member may hand over in `PUSH_WINDOW`, and as many removals and
/// mutes counted apart, as the store counts them. Refused and known ones count.
pub const PUSHES: usize = 120;
pub(crate) const PUSH_WINDOW: Duration = Duration::from_secs(60);
/// The most pages one round reads from one member, and the most a member is answered in one
/// `Limits::catch_up`. A longer list is read on over the next rounds.
pub const PAGES: usize = 16;
/// The longest one member is read from in a round, so a slow one can't hold up the others for long.
const ROUND_MAX: Duration = Duration::from_secs(120);
/// How many records are applied before the link's other work gets a turn.
const AT_ONCE: usize = 16;
const BUSY: &str = "the fleet store is busy";

/// What each member may still ask of this computer.
#[derive(Default)]
pub(crate) struct Allowances {
    /// Hides and undos.
    pub(crate) messages: Allowance,
    /// Removals and mutes, so the hides handed over before never use up a removal's place.
    pub(crate) people: Allowance,
    pub(crate) pages: Allowance,
}

/// How many requests each member made in the window its first one opened.
#[derive(Default)]
pub(crate) struct Allowance {
    made: Mutex<HashMap<EndpointId, (Instant, usize)>>,
}

impl Allowance {
    /// Forgets windows that ended, then counts one request of `key`'s unless it had `most`.
    pub(crate) fn take(
        &self,
        key: EndpointId,
        now: Instant,
        window: Duration,
        most: usize,
    ) -> bool {
        let Ok(mut made) = self.made.lock() else {
            return false;
        };
        made.retain(|_, (opened, _)| now.saturating_duration_since(*opened) < window);
        let (_, count) = made.entry(key).or_insert((now, 0));
        let allowed = *count < most;
        *count += usize::from(allowed);
        allowed
    }
}

/// How far this computer has read each other one's records. Held in memory alone: a restart reads
/// them again, which also finds any that was missed.
#[derive(Default)]
pub(crate) struct Reading(Mutex<Progress>);

#[derive(Default)]
struct Progress {
    signers: Vec<(String, bool)>,
    through: HashMap<EndpointId, u64>,
}

impl Reading {
    fn lock(&self) -> MutexGuard<'_, Progress> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts every list again when who may sign has changed: a record refused under the older
    /// `signers` may be taken now.
    fn begin(&self, signers: Vec<(String, bool)>) {
        let mut progress = self.lock();
        if progress.signers != signers {
            *progress = Progress {
                signers,
                through: HashMap::new(),
            };
        }
    }
}

/// Reads on from the founder, or from the first moderator or admitter that answers in its place. The
/// founder reads from every moderator: one that signed while the founder was off may be the only
/// computer that holds the record. Any other reads on past one that is older than
/// [`wire::LINKED_MUTES_SINCE`], which holds none of those mutes.
pub(crate) async fn round(link: &Link, db: &Mutex<FleetDb>, reading: &Reading) {
    let own = link.id();
    let Some((signers, founder, order)) = db.lock().ok().and_then(|db| {
        let body = db.fleet().ok().flatten()?.body;
        let peers = db.network_peers(&own).ok()?;
        let founder = body.founder == own.to_string();
        let keys = std::iter::once(&body.founder)
            .chain(&body.moderators)
            .chain(body.admitters.iter().filter(|_| !founder));
        let order = crate::node::ask_order(keys, &own, &peers);
        Some((db.moderation_signers(&own).ok()?, founder, order))
    }) else {
        return;
    };
    reading.begin(signers);
    for (key, addrs) in order {
        let read = tokio::time::timeout(ROUND_MAX, read_from(link, db, reading, key, &addrs)).await;
        if matches!(read, Ok(Ok(true))) && !founder {
            return;
        }
    }
}

/// Whether this one holds every kind of record there is.
async fn read_from(
    link: &Link,
    db: &Mutex<FleetDb>,
    reading: &Reading,
    key: EndpointId,
    addrs: &[SocketAddr],
) -> Result<bool, &'static str> {
    // A pooled connection would hold one of the member's inbound places between rounds.
    let peer = link.dial(key, addrs).await?;
    let result = read_pages(link, db, reading, &peer).await;
    peer.connection().close(IDLE.into(), &[]);
    result
}

async fn read_pages(
    link: &Link,
    db: &Mutex<FleetDb>,
    reading: &Reading,
    peer: &Peer,
) -> Result<bool, &'static str> {
    let from = peer.id();
    for _ in 0..PAGES {
        let after = reading.lock().through.get(&from).copied().unwrap_or(0);
        let page = peer.moderation_after(after).await?;
        for records in page.records.chunks(AT_ONCE) {
            let applied = db
                .lock()
                .map_err(|_| BUSY)?
                .apply_moderation_page(records, &from);
            if applied != Ok(false) {
                link.refresh_membership(db);
            }
            applied?;
            tokio::task::yield_now().await;
        }
        // Only now: a store that failed is asked to take the same page again.
        reading.lock().through.insert(from, page.through);
        if !page.more {
            break;
        }
    }
    peer.speaks(wire::LINKED_MUTES_SINCE).await
}

/// Hands `records` to one member, in order. True when it now holds them all.
pub(crate) async fn hand_over(
    peer: &Peer,
    records: &[crate::moderation::ModerationRecord],
) -> bool {
    let mut kept = true;
    for record in records {
        match peer.send_moderation(record).await {
            Ok(()) => {}
            // The next one may still be taken.
            Err(wire::NOT_KEPT) => kept = false,
            Err(_) => return false,
        }
    }
    kept
}

#[cfg(test)]
#[path = "moderation_link_tests.rs"]
mod tests;
