//! Links between networks, over one network's link: an ask to link goes to this network's founder,
//! and each network linked with this one shows its record here. A computer that is a member of both
//! brings the other network's record and hands it to every member it can reach. One that was off
//! reads what it lacks from the founder, or from two admitters or moderators when the founder can't
//! be asked, and hands over what they lack. Such a computer also has the founder or an admitter of
//! one network sign who its members are, and hands that to members of the other. What is kept is the
//! store's to decide: see `FleetDb::take_link_ask`, `FleetDb::apply_linked` and
//! `FleetDb::apply_member_cards`. The home of a shared room hands on what those members are called too
//! (`FleetDb::apply_linked_names`). In the personal network each compares with the neighbour of its
//! catch-up round instead (`crate::catch_up_link`).
use crate::{
    EndpointId,
    admit::Admission,
    fleet_db::FleetDb,
    link::{IDLE, Link, Peer},
    link_ask::{LinkedCopy, Place},
    member_card::{CARDS_MAX, MemberCard, counting},
    moderation_link::Allowance,
    participant::{NAMES_MAX, Record},
    wire::{self, Answer, Request},
};
use std::{
    collections::HashSet,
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
/// The most copies one member may ask about in one `Limits::catch_up`, or half a catch-up round on the
/// personal link: a round's, twice.
pub const READS: usize = 16;
/// The most times one member may have cards signed in one `Limits::catch_up`: two thousand members.
pub const CARD_ASKS: usize = 16;
/// The most messages of cards one member may hand over in `COPY_WINDOW`. Refused and known ones count.
pub const CARD_PUSHES: usize = 20;
/// The same for messages of names.
pub const NAME_PUSHES: usize = 20;
/// The longest one member is asked in a round, so a slow one can't hold up the others for long.
const ROUND_MAX: Duration = Duration::from_secs(60);
/// The longest all of them are asked for cards. Whoever waits for the cards waits longer, so that those
/// signed by then are not lost.
const GATHER_MAX: Duration = Duration::from_secs(100);
const _: () = assert!(GATHER_MAX.as_secs() + 10 <= crate::node::WAIT.as_secs());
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
    card_asks: Allowance,
    cards: Allowance,
    names: Allowance,
}

impl Allowances {
    /// Whether to sign cards for `keys`, which `from` asked for; none when no Radio asks for those,
    /// which spends nothing.
    pub(crate) fn signs(
        &self,
        from: &EndpointId,
        catch_up: Duration,
        keys: &[String],
    ) -> Option<bool> {
        let sound =
            (1..=CARDS_MAX).contains(&keys.len()) && keys.iter().all(|key| wire::hex64(key));
        sound.then(|| {
            self.card_asks
                .take(*from, Instant::now(), catch_up, CARD_ASKS)
        })
    }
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
        Request::MemberCards { cards } if (1..=CARDS_MAX).contains(&cards.len()) => {
            (&allowances.cards, COPY_WINDOW, CARD_PUSHES)
        }
        Request::LinkedNames { records } if (1..=NAMES_MAX).contains(&records.len()) => {
            (&allowances.names, COPY_WINDOW, NAME_PUSHES)
        }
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
        Request::MemberCards { cards } => kept(admission.member_cards(&cards)),
        Request::LinkedNames { records } => kept(admission.linked_names(&records)),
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
pub fn bring(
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
pub(crate) async fn compare_each(db: &Mutex<FleetDb>, peer: &Peer) -> Result<(), &'static str> {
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

/// Has a card signed for each of `keys`, members of this network, by the first who will of this
/// computer, the founder and the admitters. Gives the cards there are: none for a key that nobody it
/// can reach knows as a member's.
pub(crate) async fn gather(
    link: &Link,
    db: &Mutex<FleetDb>,
    key: &crate::SecretKey,
    mut keys: Vec<String>,
    now: f64,
) -> Result<Vec<MemberCard>, &'static str> {
    let own = link.id();
    let (entry, founder, order) = {
        let db = db.lock().map_err(|_| BUSY)?;
        let body = db.fleet()?.ok_or("not in a fleet")?.body;
        let peers = db.peers(&own)?;
        let signers = std::iter::once(&body.founder).chain(&body.admitters);
        let order = crate::node::ask_order(signers, &own, &peers);
        (body.link_entry(), body.founder, order)
    };
    keys.sort();
    keys.dedup();
    // The network's record names the founder: nobody signs a card for it.
    keys.retain(|key| *key != founder);
    let mut cards = Vec::new();
    for some in keys.chunks(CARDS_MAX) {
        // An error is that this computer may not sign, or that no link stands.
        let signed = db
            .lock()
            .map_err(|_| BUSY)?
            .sign_member_cards(key, some, now);
        cards.extend(signed.unwrap_or_default());
        tokio::task::yield_now().await;
    }
    let ends = Instant::now() + GATHER_MAX;
    for (signer, addrs) in order {
        let signed: HashSet<&String> = cards.iter().map(|card| &card.body.subject).collect();
        keys.retain(|key| !signed.contains(key));
        if keys.is_empty() || Instant::now() >= ends {
            break;
        }
        let mut got = Vec::new();
        let asked = ask_each(link, signer, &addrs, &keys, &mut got);
        let until = ends.min(Instant::now() + ROUND_MAX);
        let _ = tokio::time::timeout_at(until, asked).await;
        got.retain(|card| sound(card, &entry, now));
        cards.extend(got);
    }
    Ok(cards)
}

/// Whether the other network would take this card. It takes none from a signer whose clock is far off,
/// and then the next one is asked.
fn sound(card: &MemberCard, entry: &str, now: f64) -> bool {
    card.body.entry == entry && counting(now).contains(&card.body.at) && card.verify().is_ok()
}

/// Whether `cards` are what `signer` may answer when it was asked about `keys`.
pub(crate) fn answers(cards: &[MemberCard], signer: &EndpointId, keys: &[String]) -> bool {
    let signer = signer.to_string();
    cards.len() <= keys.len()
        && cards
            .iter()
            .all(|card| card.body.signer == signer && keys.contains(&card.body.subject))
}

async fn ask_each(
    link: &Link,
    signer: EndpointId,
    addrs: &[SocketAddr],
    keys: &[String],
    cards: &mut Vec<MemberCard>,
) -> Result<(), &'static str> {
    let peer = link.peer(signer, addrs).await?;
    for some in keys.chunks(CARDS_MAX) {
        cards.extend(peer.member_cards_for(some).await?);
    }
    Ok(())
}

/// Hands `cards` to one member. True when it now holds them all, or later ones.
pub(crate) async fn hand_cards(peer: &Peer, cards: &[MemberCard]) -> bool {
    let mut kept = true;
    for some in cards.chunks(CARDS_MAX) {
        match peer.send_member_cards(some).await {
            Ok(()) => {}
            // The next ones may still be taken.
            Err(wire::NOT_KEPT) => kept = false,
            Err(_) => return false,
        }
    }
    kept
}

/// Hands `names` to one member. True when it refused none; an error when it stopped answering.
pub(crate) async fn hand_names(peer: &Peer, names: &[Record]) -> Result<bool, &'static str> {
    let mut kept = true;
    for some in names.chunks(NAMES_MAX) {
        match peer.send_linked_names(some).await {
            Ok(()) => {}
            // The next ones may still be taken.
            Err(wire::NOT_KEPT) => kept = false,
            Err(wire::BUSY) => return Ok(false),
            Err(error) => return Err(error),
        }
    }
    Ok(kept)
}

#[cfg(test)]
#[path = "linked_link_tests.rs"]
mod tests;
