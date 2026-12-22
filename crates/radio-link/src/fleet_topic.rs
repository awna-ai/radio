use crate::{
    EndpointId,
    fleet_db::{FleetDb, State},
    link::Link,
    topic::{self, ReceiveBar, Received, TopicMembers, TopicMessage},
};
use futures_lite::StreamExt;
use iroh::{EndpointAddr, TransportAddr, address_lookup::memory::MemoryLookup};
use iroh_gossip::{Gossip, api::GossipSender};
use std::{
    collections::{HashMap, HashSet},
    hash::{BuildHasher, RandomState},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use tokio::task::JoinHandle;

/// The most computers the topic is given to dial at once, counting the neighbours it has.
/// Gossip keeps five neighbours, so more first contacts would only push others out.
pub(crate) const FIRST_CONTACTS: usize = 5;

/// An accepted computer the topic could dial.
pub(crate) struct Contact {
    id: EndpointId,
    has_address: bool,
}

struct Subscription {
    fleet: String,
    sender: GossipSender,
    receiver: JoinHandle<()>,
    neighbors: Arc<Mutex<HashSet<EndpointId>>>,
}

pub(crate) struct FleetTopic {
    pub(crate) gossip: Gossip,
    pub(crate) lookup: MemoryLookup,
    db: Mutex<Option<Arc<Mutex<FleetDb>>>>,
    members: Arc<Mutex<TopicMembers>>,
    bar: Arc<Mutex<ReceiveBar>>,
    subscription: Mutex<Option<Subscription>>,
    subscribing: tokio::sync::Mutex<()>,
    /// The computers given as first contacts since the last time all of them had been.
    tried: Mutex<HashSet<EndpointId>>,
    closed: AtomicBool,
    fetches: Mutex<HashMap<EndpointId, Fetching>>,
    fetch_generation: AtomicU64,
    fetches_started: AtomicU64,
    fetches_finished: AtomicU64,
}

impl FleetTopic {
    pub(crate) fn new(gossip: Gossip, lookup: MemoryLookup) -> Self {
        Self {
            gossip,
            lookup,
            db: Mutex::new(None),
            members: Arc::new(Mutex::new(TopicMembers::default())),
            bar: Arc::new(Mutex::new(ReceiveBar::new())),
            subscription: Mutex::new(None),
            subscribing: tokio::sync::Mutex::new(()),
            tried: Mutex::new(HashSet::new()),
            closed: AtomicBool::new(false),
            fetches: Mutex::new(HashMap::new()),
            fetch_generation: AtomicU64::new(0),
            fetches_started: AtomicU64::new(0),
            fetches_finished: AtomicU64::new(0),
        }
    }

    pub(crate) fn configure(&self, db: Arc<Mutex<FleetDb>>) {
        *self.db.lock().unwrap() = Some(db);
    }

    pub(crate) fn db(&self) -> Option<Arc<Mutex<FleetDb>>> {
        self.db.lock().ok()?.clone()
    }

    pub(crate) fn want_fetch(
        self: &Arc<Self>,
        link: &Link,
        db: Arc<Mutex<FleetDb>>,
        id: EndpointId,
    ) {
        let attempt = {
            let Ok(db) = db.lock() else { return };
            if db.fetch_wanted(&id).ok().flatten().is_none() {
                return;
            }
            let mut fetches = self.fetches.lock().unwrap();
            if self.closed.load(Ordering::Acquire)
                || !claim_fetch(&mut fetches, id, crate::node::now())
            {
                return;
            }
            FetchAttempt {
                id,
                generation: self.fetch_generation.load(Ordering::Relaxed),
            }
        };
        self.fetches_started.fetch_add(1, Ordering::Relaxed);
        let (topic, link) = (self.clone(), link.clone());
        tokio::spawn(async move {
            let held = crate::join::fetch(&link, &db, &id).await;
            let mut fetches = topic.fetches.lock().unwrap();
            attempt.finish(
                &mut fetches,
                topic.fetch_generation.load(Ordering::Relaxed),
                (!held).then(crate::node::now),
            );
            topic.fetches_finished.fetch_add(1, Ordering::Relaxed);
        });
    }

    pub(crate) fn fetch_counts(&self) -> (u64, u64) {
        (
            self.fetches_started.load(Ordering::Relaxed),
            self.fetches_finished.load(Ordering::Relaxed),
        )
    }

    pub(crate) fn refresh(
        &self,
        db: &Mutex<FleetDb>,
        own: EndpointId,
    ) -> Result<Vec<Contact>, &'static str> {
        let db = db.lock().map_err(|_| "the fleet store is busy")?;
        let computers = db.computers()?;
        let mut members = self.members.lock().unwrap();
        let mut accepted = HashSet::new();
        let mut listed = HashSet::new();
        let mut contacts = Vec::new();
        for computer in computers
            .into_iter()
            .filter(|c| matches!(c.state, State::Accepted | State::Pending | State::Blocked))
        {
            let key: EndpointId = computer.key.parse().map_err(|_| "not a computer key")?;
            if key != own {
                listed.insert(key);
                if computer.state == State::Accepted {
                    contacts.push(Contact {
                        id: key,
                        has_address: !computer.addrs.is_empty(),
                    });
                    self.lookup.set_endpoint_info(EndpointAddr::from_parts(
                        key,
                        computer.addrs.into_iter().map(TransportAddr::Ip),
                    ));
                    accepted.insert(key);
                }
            }
        }
        for key in members.accepted.difference(&accepted) {
            self.lookup.remove_endpoint_info(*key);
        }
        *members = TopicMembers { accepted, listed };
        Ok(contacts)
    }

    pub(crate) async fn sync(&self, link: &Link) -> Result<(), &'static str> {
        let _subscribing = self.subscribing.lock().await;
        if self.closed.load(Ordering::Acquire) {
            return Err("the link stopped");
        }
        let Some(db) = self.db() else { return Ok(()) };
        let fleet = db.lock().map_err(|_| "the fleet store is busy")?.fleet()?;
        let Some(fleet) = fleet else {
            self.clear();
            return Ok(());
        };
        let mut contacts = self.refresh(&db, link.id())?;
        let inviter = db
            .lock()
            .map_err(|_| "the fleet store is busy")?
            .inviter()?;
        let sender = self
            .subscription
            .lock()
            .unwrap()
            .as_ref()
            .filter(|s| s.fleet == fleet.body.id)
            .map(|s| s.sender.clone());
        if let Some(sender) = sender {
            let neighbors = self.neighbors();
            contacts.retain(|contact| !neighbors.contains(&contact.id));
            let wanted = FIRST_CONTACTS.saturating_sub(neighbors.len());
            let first = first_contacts(contacts, inviter, wanted, &mut self.tried.lock().unwrap());
            sender
                .join_peers(first)
                .await
                .map_err(|_| "the fleet topic stopped")?;
            return Ok(());
        }
        self.drop_subscription();
        let first = {
            let mut tried = self.tried.lock().unwrap();
            tried.clear();
            first_contacts(contacts, inviter, FIRST_CONTACTS, &mut tried)
        };
        let topic = self
            .gossip
            .subscribe(topic::topic_id(&fleet.body.id), first)
            .await
            .map_err(|_| "the fleet topic could not be joined")?;
        let (sender, mut receiver) = topic.split();
        let mut subscription = self.subscription.lock().unwrap();
        if self.closed.load(Ordering::Acquire)
            || db
                .lock()
                .map_err(|_| "the fleet store is busy")?
                .fleet()?
                .as_ref()
                .map(|f| &f.body.id)
                != Some(&fleet.body.id)
        {
            return Ok(());
        }
        let (link, bar, members) = (link.clone(), self.bar.clone(), self.members.clone());
        let neighbors = Arc::new(Mutex::new(HashSet::new()));
        let seen_neighbors = neighbors.clone();
        let fleet_id = fleet.body.id.clone();
        let task = tokio::spawn(async move {
            while let Some(event) = receiver.next().await {
                *seen_neighbors.lock().unwrap() = receiver.neighbors().collect();
                let message = match event {
                    Ok(iroh_gossip::api::Event::Received(message)) => message,
                    Ok(iroh_gossip::api::Event::Lagged) => {
                        // Lost removals and leaves are covered by their direct sends and announcements by the next one; an introduction sent only on the topic comes with the next catch-up.
                        continue;
                    }
                    _ => continue,
                };
                if topic::precheck(
                    &message.content,
                    &fleet_id,
                    &members,
                    &bar,
                    crate::node::now(),
                )
                .is_err()
                {
                    continue;
                }
                let applied = {
                    let (Ok(mut db), Ok(mut bar)) = (db.lock(), bar.lock()) else {
                        continue;
                    };
                    topic::receive(
                        &mut db,
                        &mut bar,
                        &link.id(),
                        link.name(),
                        &message.content,
                        crate::node::now(),
                    )
                };
                if let Ok(Received::Record(applied)) = applied {
                    crate::join::effects(&link, &db, &applied);
                }
            }
        });
        *subscription = Some(Subscription {
            fleet: fleet.body.id,
            sender,
            receiver: task,
            neighbors,
        });
        Ok(())
    }

    pub(crate) fn accepted(&self) -> Vec<EndpointId> {
        self.members
            .lock()
            .unwrap()
            .accepted
            .iter()
            .copied()
            .collect()
    }

    pub(crate) fn neighbors(&self) -> Vec<EndpointId> {
        self.subscription
            .lock()
            .unwrap()
            .as_ref()
            .map(|s| s.neighbors.lock().unwrap().iter().copied().collect())
            .unwrap_or_default()
    }

    pub(crate) async fn broadcast(&self, message: &TopicMessage) -> Result<(), &'static str> {
        let bytes = message.encode()?;
        let sender = self
            .subscription
            .lock()
            .unwrap()
            .as_ref()
            .map(|s| s.sender.clone())
            .ok_or("not in a fleet topic")?;
        sender
            .broadcast(bytes.into())
            .await
            .map_err(|_| "the fleet topic stopped")
    }

    fn drop_subscription(&self) {
        if let Some(subscription) = self.subscription.lock().unwrap().take() {
            subscription.receiver.abort();
        }
    }

    pub(crate) fn clear(&self) {
        {
            let mut fetches = self.fetches.lock().unwrap();
            self.fetch_generation.fetch_add(1, Ordering::Relaxed);
            fetches.clear();
        }
        self.drop_subscription();
        let mut members = self.members.lock().unwrap();
        members.listed.clear();
        for key in members.accepted.drain() {
            self.lookup.remove_endpoint_info(key);
        }
    }

    pub(crate) async fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.clear();
        let _ = self.gossip.shutdown().await;
    }
}

/// Picks at most `wanted` computers for the topic to dial.
///
/// The inviter and the computers with an address go first: those not tried yet, the inviter
/// ahead of the others, and the rest in a random order. No computer is picked a second time
/// before every one of them has been picked once, so a fleet that is mostly asleep is worked
/// through and not guessed at. A computer with no address only fills a place left over, since
/// a dial to it can succeed only over a path the endpoint already knows.
fn first_contacts(
    mut contacts: Vec<Contact>,
    inviter: Option<EndpointId>,
    wanted: usize,
    tried: &mut HashSet<EndpointId>,
) -> Vec<EndpointId> {
    let is_inviter = |contact: &Contact| Some(contact.id) == inviter;
    let reachable = |contact: &Contact| contact.has_address || is_inviter(contact);
    // Keyed at random, so no computer can choose a key that is picked more often.
    let order = RandomState::new();
    contacts.sort_by_cached_key(|contact| {
        (
            !reachable(contact),
            tried.contains(&contact.id),
            !is_inviter(contact),
            order.hash_one(contact.id),
        )
    });
    let untried = contacts
        .iter()
        .filter(|contact| reachable(contact) && !tried.contains(&contact.id))
        .count();
    contacts.truncate(wanted);
    let picked: Vec<_> = contacts.into_iter().map(|contact| contact.id).collect();
    if untried <= wanted {
        // Everyone has been picked, so any place left over opens the next round.
        tried.clear();
        tried.extend(&picked[untried..]);
    } else {
        tried.extend(&picked);
    }
    picked
}

/// The minimum pause after a computer-record fetch fails.
const FETCH_RETRY_AFTER: f64 = 60.0;

enum Fetching {
    InFlight,
    FailedAt(f64),
}

struct FetchAttempt {
    id: EndpointId,
    generation: u64,
}

impl FetchAttempt {
    fn finish(
        self,
        fetches: &mut HashMap<EndpointId, Fetching>,
        generation: u64,
        failed_at: Option<f64>,
    ) {
        if self.generation == generation
            && matches!(fetches.get(&self.id), Some(Fetching::InFlight))
        {
            if let Some(now) = failed_at {
                fetches.insert(self.id, Fetching::FailedAt(now));
            } else {
                fetches.remove(&self.id);
            }
        }
    }
}

fn claim_fetch(fetches: &mut HashMap<EndpointId, Fetching>, id: EndpointId, now: f64) -> bool {
    match fetches.get(&id) {
        Some(Fetching::InFlight) => return false,
        Some(Fetching::FailedAt(last)) if now - last < FETCH_RETRY_AFTER => return false,
        _ => {}
    }
    fetches.insert(id, Fetching::InFlight);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contacts(n: usize, has_address: bool) -> Vec<Contact> {
        (0..n)
            .map(|_| Contact {
                id: crate::SecretKey::generate().public(),
                has_address,
            })
            .collect()
    }
    fn copy(contacts: &[Contact]) -> Vec<Contact> {
        contacts
            .iter()
            .map(|c| Contact {
                id: c.id,
                has_address: c.has_address,
            })
            .collect()
    }

    #[test]
    fn the_inviter_is_the_first_contact_even_with_no_address() {
        let mut fleet = contacts(50, true);
        fleet.extend(contacts(1, false));
        let inviter = fleet[50].id;
        let picked = first_contacts(fleet, Some(inviter), 5, &mut HashSet::new());
        assert_eq!(picked.len(), 5);
        assert_eq!(picked[0], inviter);
    }

    #[test]
    fn computers_with_an_address_are_picked_before_those_without() {
        let known = contacts(3, true);
        let mut fleet = contacts(50, false);
        fleet.extend(copy(&known));
        let mut tried = HashSet::new();
        // Every pick holds the three, however many of the others were tried.
        for _ in 0..4 {
            let picked = first_contacts(copy(&fleet), None, 5, &mut tried);
            assert_eq!(picked.len(), 5);
            assert!(known.iter().all(|c| picked[..3].contains(&c.id)));
        }
    }

    #[test]
    fn every_computer_is_picked_once_before_any_is_picked_again() {
        for size in [20, 23] {
            let fleet = contacts(size, true);
            let inviter = fleet[7].id;
            let mut tried = HashSet::new();
            let picked: Vec<_> = (0..size)
                .flat_map(|_| first_contacts(copy(&fleet), Some(inviter), 5, &mut tried))
                .collect();
            // Read as one list, each run of `size` holds the whole fleet, the inviter first.
            for round in picked.chunks(size) {
                assert_eq!(round.iter().collect::<HashSet<_>>().len(), size);
                assert_eq!(round[0], inviter);
            }
        }
    }

    #[test]
    fn the_first_pick_differs_from_one_computer_to_the_next() {
        let fleet = contacts(3000, true);
        let picks: HashSet<_> = (0..20)
            .flat_map(|_| first_contacts(copy(&fleet), None, 5, &mut HashSet::new()))
            .collect();
        assert!(
            picks.len() > 80,
            "{} of 100 picks were distinct",
            picks.len()
        );
    }

    #[test]
    fn a_small_fleet_is_picked_whole_every_time() {
        let fleet = contacts(4, true);
        let mut tried = HashSet::new();
        for _ in 0..3 {
            assert_eq!(first_contacts(copy(&fleet), None, 5, &mut tried).len(), 4);
        }
        assert!(first_contacts(fleet, None, 0, &mut tried).is_empty());
    }

    #[test]
    fn a_second_fetch_is_not_started_while_one_is_in_flight() {
        let mut fetches = HashMap::new();
        let id = crate::SecretKey::generate().public();
        assert!(claim_fetch(&mut fetches, id, 1000.0));
        assert!(!claim_fetch(&mut fetches, id, 1000.0));
    }

    #[test]
    fn a_failed_fetch_waits_for_the_back_off() {
        let mut fetches = HashMap::new();
        let id = crate::SecretKey::generate().public();
        fetches.insert(id, Fetching::FailedAt(1000.0));
        assert!(!claim_fetch(&mut fetches, id, 1059.0));
        assert!(claim_fetch(&mut fetches, id, 1000.0 + FETCH_RETRY_AFTER));
    }
    fn old_completion_keeps_a_new_fetch(failed_at: Option<f64>) {
        let mut fetches = HashMap::new();
        let id = crate::SecretKey::generate().public();
        assert!(claim_fetch(&mut fetches, id, 1000.0));
        let old = FetchAttempt { id, generation: 0 };
        fetches.clear();
        assert!(claim_fetch(&mut fetches, id, 1001.0));
        old.finish(&mut fetches, 1, failed_at);
        assert!(matches!(fetches.get(&id), Some(Fetching::InFlight)));
        assert!(!claim_fetch(&mut fetches, id, 1002.0));
    }

    #[test]
    fn an_old_success_does_not_clear_a_new_fetch() {
        old_completion_keeps_a_new_fetch(None);
    }

    #[test]
    fn an_old_failure_does_not_back_off_a_new_fetch() {
        old_completion_keeps_a_new_fetch(Some(1002.0));
    }
}
