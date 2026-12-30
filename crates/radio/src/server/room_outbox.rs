use super::room_push::Failure;
use radio_link::{
    EndpointId,
    wire::{
        BAD_POST, NO_ROOM, ROOM_STORE, RoomPost, RoomStatusEdit, valid_room_post,
        valid_room_status_edit,
    },
};
use radio_rooms::{Over, QueuedKind, RoomStore};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

/// The most writes one home is sent in a cycle into the network's own rooms, and into those shared with
/// each linked one; each is read on its own, so a full queue to one home, or for one of the two, never
/// hides another's.
const PER_HOME: usize = 100;

/// One queued write on its way to the room's home.
pub(super) enum Outgoing<'a> {
    Post(&'a RoomPost),
    Status(&'a RoomStatusEdit),
}

#[derive(Default)]
pub(super) struct Outbox {
    failures: HashMap<EndpointId, Failure>,
    /// Shared rooms whose home, one of the person's own computers, takes nothing into them for now.
    rooms: HashMap<(EndpointId, String), Failure>,
}

/// The homes one worker sends to: those of the rooms of one network.
pub(super) struct Homes<'a> {
    pub(super) network: &'a str,
    /// How long one home may keep the worker, when the homes are other people's computers; the
    /// person's own have no such limit.
    pub(super) turn: Option<Duration>,
    /// The networks whose link with this one counts here, asked again before each write into a room
    /// shared with one.
    pub(super) links: &'a dyn Fn() -> Vec<String>,
    /// Whether the link with one of them is known not to count here; an error where it can't be read.
    pub(super) stopped: &'a dyn Fn(&str) -> Result<bool, &'static str>,
}

impl Outbox {
    /// Sends each home what waits for it, answering whether another step must follow at once. Other
    /// people's homes are taken connected first, and the step ends at the first one that cannot be
    /// reached, so a computer that is off never holds back a write to another.
    pub(super) fn step(
        &mut self,
        store: &mut RoomStore,
        homes: &Homes<'_>,
        now: f64,
        mut clock: impl FnMut() -> Instant,
        mut send: impl FnMut(EndpointId, Outgoing<'_>) -> Result<Option<u64>, &'static str>,
        mut connected: impl FnMut(&EndpointId) -> bool,
    ) -> Result<bool, String> {
        let started = clock();
        store.expire_outbox(now)?;
        // Of a link that can't be read now, what waits just waits.
        for other in store.waiting_links(homes.network)? {
            if (homes.stopped)(&other) == Ok(true) {
                store.hold_stopped(homes.network, &other, now)?;
            }
        }
        let strangers = homes.turn.is_some();
        let mut queues: Vec<(EndpointId, Vec<radio_rooms::Queued>)> = Vec::new();
        let mut indices = HashMap::new();
        let links = (homes.links)();
        let over = Over {
            network: homes.network,
            links: &links,
        };
        for row in store.waiting(over, PER_HOME)? {
            let Ok(key) = row.home_key.parse::<EndpointId>() else {
                store.refuse_queued(&row.post_id, now)?;
                continue;
            };
            let index = *indices.entry(key).or_insert_with(|| {
                queues.push((key, Vec::new()));
                queues.len() - 1
            });
            queues[index].1.push(row);
        }
        if strangers {
            queues.sort_by_cached_key(|(key, _)| !connected(key));
        }
        for (key, rows) in queues {
            let reached = connected(&key);
            if self.failures.get(&key).is_some_and(|failure| {
                clock() < failure.next && (!reached || (strangers && failure.tried_connected))
            }) {
                continue;
            }
            let turn_started = clock();
            let mut stopped = HashSet::new();
            for mut row in rows {
                if homes
                    .turn
                    .is_some_and(|turn| clock().saturating_duration_since(turn_started) >= turn)
                {
                    break;
                }
                // The rows were read before the earlier sends; the person may have held one since.
                if !store.is_waiting(&row.post_id)? {
                    continue;
                }
                // Nor does one into a shared room go once the link stopped counting: it waits for the
                // next step, and those behind it wait with it, so they stay in order.
                if let Some(other) = &row.shared_with
                    && (stopped.contains(&row.room) || !(homes.links)().contains(other))
                {
                    stopped.insert(row.room);
                    continue;
                }
                // A rate, space or records that a home of the person's has for such a room alone keep
                // back none of their other rooms.
                let alone = !strangers && row.shared_with.is_some();
                let of_room = (key, row.room.clone());
                if alone && self.rooms.get(&of_room).is_some_and(|it| clock() < it.next) {
                    stopped.insert(row.room);
                    continue;
                }
                if strangers || alone {
                    store.person_elsewhere(&mut row.author, &row.author_host)?;
                }
                let at = now + clock().saturating_duration_since(started).as_secs_f64();
                if at - row.queued_at > 86400.0 {
                    store.refuse_queued(&row.post_id, at)?;
                    continue;
                }
                let post_id = row.post_id.clone();
                // A clock stepped back after queueing must not send a time the home calls the future.
                let sent = (row.queued_at.min(at) * 1000.0) as u64;
                let attempt = (at * 1000.0) as u64;
                let numbered = row.kind != QueuedKind::StatusClear;
                let answer = if row.kind == QueuedKind::Post {
                    let post = RoomPost {
                        room: row.room,
                        id: row.post_id,
                        author_kind: row.author.kind,
                        author: row.author.name,
                        body: row.body,
                        sent,
                        at: attempt,
                        quote: row.quote,
                    };
                    if !valid_room_post(&post) {
                        store.refuse_queued(&post_id, at)?;
                        continue;
                    }
                    send(key, Outgoing::Post(&post))
                } else {
                    let set = row.kind == QueuedKind::StatusSet;
                    let edit = RoomStatusEdit {
                        room: row.room,
                        id: row.post_id,
                        author_kind: row.author.kind,
                        author: row.author.name,
                        key: row.status_key.unwrap_or_default(),
                        line: set.then_some(row.body),
                        expires: row
                            .expires_at
                            .filter(|_| set)
                            .map(|expires| (expires * 1000.0) as u64),
                        sent,
                        at: attempt,
                    };
                    if !valid_room_status_edit(&edit) {
                        store.refuse_queued(&post_id, at)?;
                        continue;
                    }
                    send(key, Outgoing::Status(&edit))
                };
                let answered = clock();
                let answered_at = now + answered.saturating_duration_since(started).as_secs_f64();
                match answer {
                    Ok(Some(seq)) if i64::try_from(seq).is_err() => {
                        store.refuse_queued(&post_id, answered_at)?
                    }
                    Ok(Some(seq)) => {
                        store.delivered(&post_id, seq, answered_at)?;
                        self.failures.remove(&key);
                        self.rooms.remove(&of_room);
                    }
                    // Only a clear may leave no event; a post or a set answered so is refused.
                    Ok(None) if numbered => store.refuse_queued(&post_id, answered_at)?,
                    Ok(None) => {
                        store.applied(&post_id)?;
                        self.failures.remove(&key);
                        self.rooms.remove(&of_room);
                    }
                    Err(BAD_POST | NO_ROOM) => store.refuse_queued(&post_id, answered_at)?,
                    Err(ROOM_STORE) if alone => {
                        let failure = Failure::advance(self.rooms.get(&of_room), answered);
                        stopped.insert(of_room.1.clone());
                        self.rooms.insert(of_room, failure);
                    }
                    Err(_) => {
                        let before = self.failures.get(&key);
                        // Connecting again is worth one early turn, not one each time.
                        let early = before.is_some_and(|before| answered < before.next);
                        let mut failure = Failure::advance(before, answered);
                        failure.tried_connected = early || connected(&key);
                        self.failures.insert(key, failure);
                        if strangers && !reached {
                            return Ok(true);
                        }
                        break;
                    }
                }
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use radio_rooms::{Author, CachedPush, Message, MessageKind};
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };
    const NOW: f64 = 4_000_000.0;
    /// The person's own computers.
    const OWN: Homes<'_> = Homes {
        network: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        turn: None,
        links: &Vec::new,
        stopped: &|_| Err("the fleet store is busy"),
    };
    /// Other people's, on the same network.
    const STRANGERS: Homes<'_> = Homes {
        turn: Some(Duration::from_secs(10)),
        ..OWN
    };
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            Self(std::env::temp_dir().join(format!(
                "radio-outgoing-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )))
        }
        fn store(&self) -> RoomStore {
            let mut store = RoomStore::open(&self.0.join("rooms.db")).unwrap();
            let push = CachedPush {
                room: "garden".into(),
                title: "Garden".into(),
                created: NOW,
                after: 0,
                from_start: true,
                messages: vec![Message {
                    seq: 1,
                    kind: MessageKind::Post,
                    author_host: "home".into(),
                    author: Author::human("member"),
                    body: "Earlier".into(),
                    sent_at: NOW,
                    delivered_at: None,
                }],
                status: vec![],
                quotes: Default::default(),
            };
            store
                .cache_push(&"b".repeat(64), "home", &key().to_string(), &push, NOW)
                .unwrap();
            store
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn key() -> EndpointId {
        radio_link::SecretKey::from_bytes(&[71; 32]).public()
    }
    fn queue(store: &mut RoomStore, id: u32, now: f64) {
        store
            .queue_post(
                "garden",
                "member",
                &Author::human("member"),
                "A post",
                &format!("{id:032x}"),
                now,
            )
            .unwrap();
    }
    /// Adapts a post-only sender; a status edit reaching it fails the test.
    fn posts(
        mut send: impl FnMut(EndpointId, &RoomPost) -> Result<u64, &'static str>,
    ) -> impl FnMut(EndpointId, Outgoing<'_>) -> Result<Option<u64>, &'static str> {
        move |key, outgoing| match outgoing {
            Outgoing::Post(post) => send(key, post).map(Some),
            Outgoing::Status(_) => panic!("only posts were queued"),
        }
    }
    fn frozen() -> impl FnMut() -> Instant {
        let at = Instant::now();
        move || at
    }

    #[test]
    fn posts_expiring_during_earlier_sends_never_reach_the_sender() {
        let files = Fixture::new();
        let mut store = files.store();
        queue(&mut store, 1, NOW);
        queue(&mut store, 2, NOW - 86399.0);
        let start = Instant::now();
        let clock = std::cell::Cell::new(start);
        let mut sent = 0;
        Outbox::default()
            .step(
                &mut store,
                &OWN,
                NOW,
                || clock.get(),
                posts(|_, _| {
                    sent += 1;
                    clock.set(start + Duration::from_secs(2));
                    Ok(10 + sent)
                }),
                |_| false,
            )
            .unwrap();
        assert_eq!(
            sent, 1,
            "a post that expires behind an earlier send must not be sent"
        );
        assert_eq!(
            store.outbox("garden").unwrap()[1].failed_at,
            Some(NOW + 2.0)
        );
    }

    #[test]
    fn a_slow_failure_gets_its_full_backoff_after_the_answer() {
        let files = Fixture::new();
        let mut store = files.store();
        queue(&mut store, 1, NOW);
        let start = Instant::now();
        let clock = std::cell::Cell::new(start);
        let mut worker = Outbox::default();
        worker
            .step(
                &mut store,
                &OWN,
                NOW,
                || clock.get(),
                posts(|_, _| {
                    clock.set(start + Duration::from_secs(45));
                    Err("temporary failure")
                }),
                |_| false,
            )
            .unwrap();
        assert_eq!(
            worker.failures[&key()].next,
            start + Duration::from_secs(75),
            "a slow send must get thirty seconds of backoff after it fails"
        );
    }

    #[test]
    fn later_attempts_refresh_the_clock_but_keep_the_original_sent_time() {
        let files = Fixture::new();
        let mut store = files.store();
        queue(&mut store, 1, NOW);
        queue(&mut store, 2, NOW);
        let start = Instant::now();
        let clock = std::cell::Cell::new(start);
        let mut attempts = vec![];
        Outbox::default()
            .step(
                &mut store,
                &OWN,
                NOW,
                || clock.get(),
                posts(|_, post| {
                    attempts.push((post.sent, post.at));
                    clock.set(start + Duration::from_secs(180));
                    Ok(10 + attempts.len() as u64)
                }),
                |_| false,
            )
            .unwrap();
        assert_eq!(
            attempts,
            [
                ((NOW * 1000.0) as u64, (NOW * 1000.0) as u64),
                ((NOW * 1000.0) as u64, ((NOW + 180.0) * 1000.0) as u64)
            ],
            "each attempt needs a fresh clock while the original sent time stays fixed"
        );
    }

    #[test]
    fn queued_posts_reach_only_the_bound_home_in_order() {
        let files = Fixture::new();
        let mut store = files.store();
        queue(&mut store, 2, NOW - 2.0);
        queue(&mut store, 1, NOW - 1.0);
        let mut sent = vec![];
        Outbox::default()
            .step(
                &mut store,
                &OWN,
                NOW,
                frozen(),
                posts(|to, post| {
                    assert_eq!(to, key());
                    assert_eq!(post.at, (NOW * 1000.0) as u64);
                    sent.push((post.id.clone(), post.sent));
                    Ok(10 + sent.len() as u64)
                }),
                |_| false,
            )
            .unwrap();
        assert_eq!(
            sent,
            vec![
                (format!("{:032x}", 2), ((NOW - 2.0) * 1000.0) as u64),
                (format!("{:032x}", 1), ((NOW - 1.0) * 1000.0) as u64)
            ],
            "posts must be sent in queue order with their original times"
        );
        assert_eq!(
            store
                .outbox("garden")
                .unwrap()
                .iter()
                .map(|row| row.seq)
                .collect::<Vec<_>>(),
            [Some(11), Some(12)]
        );
    }
    #[test]
    fn transport_failure_holds_the_home_until_backoff_or_connection() {
        let files = Fixture::new();
        let mut store = files.store();
        queue(&mut store, 1, NOW);
        queue(&mut store, 2, NOW);
        let clock = Instant::now();
        let mut worker = Outbox::default();
        let mut sent = vec![];
        worker
            .step(
                &mut store,
                &OWN,
                NOW,
                || clock,
                posts(|_, post| {
                    sent.push(post.id.clone());
                    Err("the computer did not answer")
                }),
                |_| false,
            )
            .unwrap();
        assert_eq!(
            sent,
            [format!("{:032x}", 1)],
            "a transport failure must stop later posts to that home"
        );
        worker
            .step(
                &mut store,
                &OWN,
                NOW + 1.0,
                || clock + Duration::from_secs(1),
                posts(|_, _| panic!("backoff must hold")),
                |_| false,
            )
            .unwrap();
        worker
            .step(
                &mut store,
                &OWN,
                NOW + 2.0,
                || clock + Duration::from_secs(2),
                posts(|_, post| {
                    sent.push(post.id.clone());
                    Ok(10 + sent.len() as u64)
                }),
                |_| true,
            )
            .unwrap();
        assert_eq!(
            sent,
            [
                format!("{:032x}", 1),
                format!("{:032x}", 1),
                format!("{:032x}", 2)
            ]
        );
        assert!(store.waiting(OWN.network, 1000).unwrap().is_empty());
    }
    #[test]
    fn a_refused_post_is_never_retried_and_does_not_hold_the_next() {
        let files = Fixture::new();
        let mut store = files.store();
        queue(&mut store, 1, NOW);
        queue(&mut store, 2, NOW);
        let mut sent = vec![];
        let mut worker = Outbox::default();
        worker
            .step(
                &mut store,
                &OWN,
                NOW,
                frozen(),
                posts(|_, post| {
                    sent.push(post.id.clone());
                    if sent.len() == 1 {
                        Err(BAD_POST)
                    } else {
                        Ok(3)
                    }
                }),
                |_| false,
            )
            .unwrap();
        assert_eq!(
            sent.len(),
            2,
            "a permanent refusal must pass over only that post"
        );
        let rows = store.outbox("garden").unwrap();
        assert_eq!(rows[0].failed_at, Some(NOW));
        assert_eq!(rows[1].seq, Some(3));
        worker
            .step(
                &mut store,
                &OWN,
                NOW + 1.0,
                frozen(),
                posts(|_, _| panic!("a refused post must not be retried")),
                |_| true,
            )
            .unwrap();
    }
    #[test]
    fn a_full_home_does_not_starve_another_home() {
        let files = Fixture::new();
        let mut store = files.store();
        for id in 0..1000 {
            queue(&mut store, id, NOW);
        }
        let other = radio_link::SecretKey::from_bytes(&[72; 32]).public();
        let push = CachedPush {
            room: "porch".into(),
            title: "Porch".into(),
            created: NOW,
            after: 0,
            from_start: true,
            messages: vec![Message {
                seq: 1,
                kind: MessageKind::Post,
                author_host: "other".into(),
                author: Author::human("member"),
                body: "Earlier".into(),
                sent_at: NOW,
                delivered_at: None,
            }],
            status: vec![],
            quotes: Default::default(),
        };
        store
            .cache_push(&"b".repeat(64), "other", &other.to_string(), &push, NOW)
            .unwrap();
        store
            .queue_post(
                "porch",
                "member",
                &Author::human("member"),
                "A post",
                &format!("{:032x}", 5000),
                NOW,
            )
            .unwrap();
        let mut reached = vec![];
        Outbox::default()
            .step(
                &mut store,
                &OWN,
                NOW,
                frozen(),
                posts(|to, _| {
                    reached.push(to);
                    if to == other {
                        Ok(1)
                    } else {
                        Err("the link stopped")
                    }
                }),
                |_| false,
            )
            .unwrap();
        assert!(
            reached.contains(&other),
            "a home holding a full queue must not keep another home's posts from being sent"
        );
    }
    #[test]
    fn an_out_of_range_number_refuses_only_that_post() {
        let files = Fixture::new();
        let mut store = files.store();
        queue(&mut store, 1, NOW);
        queue(&mut store, 2, NOW);
        let mut answers = vec![u64::MAX, 3].into_iter();
        Outbox::default()
            .step(
                &mut store,
                &OWN,
                NOW,
                frozen(),
                posts(|_, _| Ok(answers.next().unwrap())),
                |_| false,
            )
            .expect("one bad answer must not stop the step");
        let rows = store.outbox("garden").unwrap();
        assert_eq!(
            rows[0].failed_at,
            Some(NOW),
            "an unstorable number refuses the post"
        );
        assert_eq!(rows[1].seq, Some(3), "the next post is still sent");
    }
    #[test]
    fn a_post_the_link_would_refuse_is_never_sent() {
        let files = Fixture::new();
        let mut store = files.store();
        queue(&mut store, 1, NOW);
        queue(&mut store, 2, NOW);
        rusqlite::Connection::open(files.0.join("rooms.db"))
            .unwrap()
            .execute(
                "UPDATE outbox SET author = ?1 WHERE post_id = ?2",
                rusqlite::params!["é".repeat(33), format!("{:032x}", 1)],
            )
            .unwrap();
        let mut sent = vec![];
        Outbox::default()
            .step(
                &mut store,
                &OWN,
                NOW,
                frozen(),
                posts(|_, post| {
                    sent.push(post.id.clone());
                    Ok(3)
                }),
                |_| false,
            )
            .unwrap();
        assert_eq!(
            sent,
            vec![format!("{:032x}", 2)],
            "only the valid post is sent"
        );
        assert_eq!(store.outbox("garden").unwrap()[0].failed_at, Some(NOW));
    }
    #[test]
    fn a_post_queued_ahead_of_a_stepped_back_clock_is_sent_with_the_send_time() {
        let files = Fixture::new();
        let mut store = files.store();
        queue(&mut store, 1, NOW + 600.0);
        let mut times = vec![];
        Outbox::default()
            .step(
                &mut store,
                &OWN,
                NOW,
                frozen(),
                posts(|_, post| {
                    times.push((post.sent, post.at));
                    Ok(3)
                }),
                |_| false,
            )
            .unwrap();
        assert_eq!(times, vec![((NOW * 1000.0) as u64, (NOW * 1000.0) as u64)]);
    }
    #[test]
    fn each_step_clears_posts_whose_room_lost_its_cache() {
        let files = Fixture::new();
        let mut store = files.store();
        queue(&mut store, 1, NOW);
        rusqlite::Connection::open(files.0.join("rooms.db"))
            .unwrap()
            .execute("DELETE FROM room_cache", [])
            .unwrap();
        Outbox::default()
            .step(&mut store, &OWN, NOW, frozen(), posts(|_, _| Ok(3)), |_| {
                false
            })
            .unwrap();
        assert!(
            store.outbox("garden").unwrap().is_empty(),
            "the step must clear a post whose room is no longer cached"
        );
    }
    #[test]
    fn a_write_held_during_an_earlier_send_is_not_sent() {
        let files = Fixture::new();
        let mut store = files.store();
        for id in 1..=2 {
            let (author, id) = (Author::member("helper", "juniper"), format!("{id:032x}"));
            store
                .queue_post("garden", "member", &author, "A post", &id, NOW)
                .unwrap();
        }
        let mut person = RoomStore::open(&files.0.join("rooms.db")).unwrap();
        let mut sent = vec![];
        Outbox::default()
            .step(
                &mut store,
                &STRANGERS,
                NOW,
                frozen(),
                posts(|_, post| {
                    person.hold_queued(OWN.network, NOW).unwrap();
                    sent.push(post.id.clone());
                    Ok(3)
                }),
                |_| true,
            )
            .unwrap();
        assert_eq!(sent, [format!("{:032x}", 1)]);
        let held = store.held_list(None).unwrap();
        assert_eq!(held.len(), 1, "the one that left is held no longer");
        assert_eq!(held[0].id, format!("{:032x}", 2));
    }
    #[test]
    fn a_missing_room_is_a_permanent_refusal() {
        let files = Fixture::new();
        let mut store = files.store();
        queue(&mut store, 1, NOW);
        Outbox::default()
            .step(
                &mut store,
                &OWN,
                NOW,
                frozen(),
                posts(|_, _| Err(NO_ROOM)),
                |_| false,
            )
            .unwrap();
        assert_eq!(
            store.outbox("garden").unwrap()[0].failed_at,
            Some(NOW),
            "a missing home room must not be retried"
        );
    }
    #[test]
    fn an_invalid_home_key_refuses_its_posts_without_sending() {
        let files = Fixture::new();
        let mut store = files.store();
        queue(&mut store, 1, NOW);
        rusqlite::Connection::open(files.0.join("rooms.db"))
            .unwrap()
            .execute_batch(
                "PRAGMA ignore_check_constraints = ON; UPDATE room_cache SET home_key = 'invalid';",
            )
            .unwrap();
        Outbox::default()
            .step(
                &mut store,
                &OWN,
                NOW,
                frozen(),
                posts(|_, _| panic!("an invalid key must not be dialed")),
                |_| false,
            )
            .unwrap();
        assert_eq!(
            store.outbox("garden").unwrap()[0].failed_at,
            Some(NOW),
            "an invalid home key must refuse its posts"
        );
    }
    #[test]
    fn the_cap_counts_a_home_across_its_rooms() {
        let files = Fixture::new();
        let mut store = files.store();
        let mut push = CachedPush {
            room: "shed".into(),
            title: "Shed".into(),
            created: NOW,
            after: 0,
            from_start: true,
            messages: store.tail("garden", 1).unwrap(),
            status: vec![],
            quotes: Default::default(),
        };
        push.messages[0].author_host = "home".into();
        let home = key().to_string();
        store
            .cache_push(&"b".repeat(64), "home", &home, &push, NOW)
            .unwrap();
        for id in 1..=60 {
            queue(&mut store, id, NOW);
            let (author, post) = (Author::human("member"), format!("{:032x}", 1000 + id));
            store
                .queue_post("shed", "member", &author, "A post", &post, NOW)
                .unwrap();
        }
        let mut sent = 0;
        Outbox::default()
            .step(
                &mut store,
                &OWN,
                NOW,
                frozen(),
                posts(|_, _| {
                    sent += 1;
                    Ok(10 + sent)
                }),
                |_| false,
            )
            .unwrap();
        assert_eq!(
            sent, 100,
            "one home sends at most a hundred posts a cycle, whatever its rooms"
        );
    }
    #[test]
    fn each_home_sends_at_most_a_hundred_posts_per_cycle() {
        let files = Fixture::new();
        let mut store = files.store();
        for id in 1..=101 {
            queue(&mut store, id, NOW);
        }
        let other = radio_link::SecretKey::from_bytes(&[72; 32]).public();
        let push = CachedPush {
            room: "orchard".into(),
            title: "Orchard".into(),
            created: NOW,
            after: 0,
            from_start: true,
            messages: store.tail("garden", 1).unwrap(),
            status: vec![],
            quotes: Default::default(),
        };
        store
            .cache_push(
                &"b".repeat(64),
                "other-home",
                &other.to_string(),
                &push,
                NOW,
            )
            .unwrap();
        store
            .queue_post(
                "orchard",
                "member",
                &Author::human("member"),
                "Another post",
                &format!("{:032x}", 102),
                NOW,
            )
            .unwrap();
        let mut sent = vec![];
        Outbox::default()
            .step(
                &mut store,
                &OWN,
                NOW,
                frozen(),
                posts(|key, _| {
                    sent.push(key);
                    Ok(10 + sent.len() as u64)
                }),
                |_| false,
            )
            .unwrap();
        assert_eq!(
            sent.iter().filter(|to| **to == key()).count(),
            100,
            "a home must send at most a hundred posts per cycle"
        );
        assert_eq!(
            sent.last(),
            Some(&other),
            "another home must still send in first-seen order"
        );
        assert_eq!(store.waiting(OWN.network, 1000).unwrap().len(), 1);
    }
    #[test]
    fn outbox_backoff_doubles_to_five_minutes_then_resets_after_success() {
        let files = Fixture::new();
        let mut store = files.store();
        queue(&mut store, 1, NOW);
        let mut worker = Outbox::default();
        let clock = Instant::now();
        let mut elapsed = 0;
        for seconds in [30, 60, 120, 240, 300, 300] {
            worker
                .step(
                    &mut store,
                    &OWN,
                    NOW,
                    || clock + Duration::from_secs(elapsed),
                    posts(|_, _| Err("temporary failure")),
                    |_| false,
                )
                .unwrap();
            let failure = worker
                .failures
                .get(&key())
                .expect("a transport failure must record backoff");
            assert_eq!(failure.delay, Duration::from_secs(seconds));
            assert_eq!(failure.next, clock + Duration::from_secs(elapsed + seconds));
            elapsed += seconds;
        }
        worker
            .step(
                &mut store,
                &OWN,
                NOW,
                || clock + Duration::from_secs(elapsed),
                posts(|_, _| Ok(2)),
                |_| false,
            )
            .unwrap();
        assert!(
            worker.failures.is_empty(),
            "success clears the home's failure history"
        );
    }
    #[test]
    fn posts_older_than_a_day_never_reach_the_sender() {
        let files = Fixture::new();
        let mut store = files.store();
        queue(&mut store, 1, NOW - 25.0 * 3600.0);
        Outbox::default()
            .step(
                &mut store,
                &OWN,
                NOW,
                frozen(),
                posts(|_, _| panic!("expired posts must not be sent")),
                |_| false,
            )
            .unwrap();
        assert_eq!(
            store.outbox("garden").unwrap()[0].failed_at,
            Some(NOW),
            "the worker must expire posts before sending"
        );
    }

    fn queue_status(store: &mut RoomStore, id: u32, line: Option<&str>) {
        let by = Author::member("helper", "member");
        let post_id = format!("{id:032x}");
        match line {
            Some(line) => store.queue_status_set(
                "garden",
                "member",
                &by,
                "work",
                line,
                Some(NOW + 600.0),
                &post_id,
                NOW,
            ),
            None => store.queue_status_clear("garden", "member", &by, "work", &post_id, NOW),
        }
        .unwrap();
    }

    #[test]
    fn status_edits_share_the_post_queue_and_an_eventless_answer_removes_them() {
        let files = Fixture::new();
        let mut store = files.store();
        queue_status(&mut store, 1, Some("Ready"));
        queue(&mut store, 2, NOW);
        queue_status(&mut store, 3, None);
        let mut sent = vec![];
        Outbox::default()
            .step(
                &mut store,
                &OWN,
                NOW,
                frozen(),
                |to, outgoing| {
                    assert_eq!(to, key());
                    match outgoing {
                        Outgoing::Post(post) => {
                            sent.push(format!("post {}", post.id));
                            Ok(Some(5))
                        }
                        Outgoing::Status(edit) => {
                            assert_eq!(edit.key, "work");
                            assert_eq!(edit.author, "member");
                            sent.push(format!(
                                "status {} {:?} {:?}",
                                edit.id, edit.line, edit.expires
                            ));
                            Ok(edit.line.as_ref().map(|_| 4))
                        }
                    }
                },
                |_| false,
            )
            .unwrap();
        assert_eq!(
            sent,
            [
                format!(
                    "status {:032x} Some(\"Ready\") Some({})",
                    1,
                    ((NOW + 600.0) * 1000.0) as u64
                ),
                format!("post {:032x}", 2),
                format!("status {:032x} None None", 3),
            ],
            "every kind goes to the home in queue order, with its own shape"
        );
        let left: Vec<_> = store
            .outbox("garden")
            .unwrap()
            .into_iter()
            .map(|row| (row.post_id, row.seq))
            .collect();
        assert_eq!(
            left,
            [
                (format!("{:032x}", 1), Some(4)),
                (format!("{:032x}", 2), Some(5))
            ],
            "numbered edits wait for the push; a clear with no event is gone"
        );
    }

    #[test]
    fn a_failed_status_edit_holds_the_post_behind_it_and_a_refused_one_does_not() {
        let files = Fixture::new();
        let mut store = files.store();
        queue_status(&mut store, 1, Some("Ready"));
        queue(&mut store, 2, NOW);
        let mut outbox = Outbox::default();
        let mut posts = 0;
        outbox
            .step(
                &mut store,
                &OWN,
                NOW,
                frozen(),
                |_, outgoing| match outgoing {
                    Outgoing::Status(_) => Err("temporary failure"),
                    Outgoing::Post(_) => {
                        posts += 1;
                        Ok(Some(5))
                    }
                },
                |_| false,
            )
            .unwrap();
        assert_eq!(posts, 0, "a later post must wait behind a failed edit");
        outbox
            .step(
                &mut store,
                &OWN,
                NOW,
                frozen(),
                |_, outgoing| match outgoing {
                    Outgoing::Status(_) => Err(BAD_POST),
                    Outgoing::Post(_) => {
                        posts += 1;
                        Ok(Some(5))
                    }
                },
                |_| true,
            )
            .unwrap();
        assert_eq!(posts, 1, "a refused edit must not hold the post behind it");
        let rows = store.outbox("garden").unwrap();
        assert!(rows[0].failed_at.is_some(), "a refused edit is unreachable");
        assert_eq!(rows[1].seq, Some(5));
    }

    #[test]
    fn a_set_answered_with_no_event_is_refused() {
        let files = Fixture::new();
        let mut store = files.store();
        queue_status(&mut store, 1, Some("Ready"));
        Outbox::default()
            .step(&mut store, &OWN, NOW, frozen(), |_, _| Ok(None), |_| false)
            .unwrap();
        let rows = store.outbox("garden").unwrap();
        assert_eq!(rows.len(), 1, "a set the home did not number is kept");
        assert!(rows[0].failed_at.is_some(), "and shown as unreachable");
    }

    /// Caches the room `room` of the home `home`, whose only message is `garden`'s.
    fn cache_from(store: &mut RoomStore, room: &str, home: EndpointId, network: &str) {
        let push = CachedPush {
            room: room.into(),
            title: "Room".into(),
            created: NOW,
            after: 0,
            from_start: true,
            messages: store.tail("garden", 1).unwrap(),
            status: vec![],
            quotes: Default::default(),
        };
        store
            .cache_push(network, "other-home", &home.to_string(), &push, NOW)
            .unwrap();
        let author = Author::member("helper", "juniper");
        let id = format!("{:032x}", 500 + room.len());
        store
            .queue_post(room, "member", &author, "A post", &id, NOW)
            .unwrap();
    }

    #[test]
    fn a_step_sends_only_its_own_networks_writes() {
        let files = Fixture::new();
        let mut store = files.store();
        let other = radio_link::SecretKey::from_bytes(&[72; 32]).public();
        cache_from(&mut store, "orchard", other, &"c".repeat(64));
        for (network, home) in [(OWN.network, key()), (&"c".repeat(64), other)] {
            queue(&mut store, u32::from(home == other), NOW);
            let mut sent = vec![];
            let homes = Homes { network, ..OWN };
            Outbox::default()
                .step(
                    &mut store,
                    &homes,
                    NOW,
                    frozen(),
                    posts(|to, _| {
                        sent.push(to);
                        Ok(10)
                    }),
                    |_| true,
                )
                .unwrap();
            assert_eq!(sent, [home]);
        }
    }

    /// A copy of a room of `other`'s that the garden's home shares with [`OWN`]'s network, with two posts
    /// that wait and one more behind them for a room of that network alone.
    fn shared_queue(store: &mut RoomStore, other: &str) {
        let own = radio_link::SecretKey::from_bytes(&[74; 32]).public();
        let keys = vec![key().to_string(), own.to_string()];
        let push = radio_rooms::ParticipantPush {
            batch: radio_rooms::Batch {
                room: "porch".into(),
                title: "Porch".into(),
                created: NOW,
                after: 0,
                from_start: true,
                messages: vec![],
                status: vec![],
                quotes: Default::default(),
            },
            after: 0,
            keys,
            shared: Some(radio_rooms::SharedRoom {
                network: other.into(),
                theirs: true,
                ended: vec![],
            }),
        };
        let rate = radio_rooms::Rate { minute: 9, day: 99 };
        let (own, home) = (own.to_string(), key().to_string());
        store
            .cache_participant_push(OWN.network, &own, "home", &home, &push, |_| None, rate, NOW)
            .unwrap();
        let author = Author::member("helper", "juniper");
        for id in [1, 2] {
            let id = format!("{id:032x}");
            store
                .queue_post("porch", "member", &author, "A post", &id, NOW)
                .unwrap();
        }
        queue(store, 3, NOW);
    }

    /// What can't be read may be a link that still counts, so nothing is held for it.
    #[test]
    fn a_shared_rooms_writes_wait_while_its_link_can_not_be_read() {
        let files = Fixture::new();
        let mut store = files.store();
        let other = "c".repeat(64);
        shared_queue(&mut store, &other);
        // Whether the link counts each time it is asked; it doesn't after the last.
        let counts = std::cell::RefCell::new(std::collections::VecDeque::new());
        let links = || {
            let counted = counts.borrow_mut().pop_front() == Some(true);
            counted.then(|| other.clone()).into_iter().collect()
        };
        let homes = Homes {
            links: &links,
            ..STRANGERS
        };
        let mut worker = Outbox::default();
        let mut step = |asked: &[bool]| {
            counts.replace(asked.iter().copied().collect());
            let mut sent = vec![];
            worker
                .step(
                    &mut store,
                    &homes,
                    NOW,
                    frozen(),
                    posts(|_, post| {
                        sent.push(post.room.clone());
                        Ok(10)
                    }),
                    |_| true,
                )
                .unwrap();
            sent
        };
        // It counts again before the second of them, which must not go ahead of the first.
        assert_eq!(step(&[true, false, true]), ["garden"]);
        assert_eq!(step(&[]), [""; 0]);
        // It stops counting after the first of them went.
        assert_eq!(step(&[true, true]), ["porch"]);
        assert_eq!(step(&[true; 9]), ["porch"], "neither sent nor given up");
        let rows = store.outbox("porch").unwrap();
        assert!(rows.iter().all(|row| row.seq == Some(10)));
    }

    /// A rate holds in a shared room and in none of the person's own.
    #[test]
    fn a_shared_room_that_takes_nothing_now_holds_back_none_of_the_persons_own() {
        let files = Fixture::new();
        let mut store = files.store();
        let other = "c".repeat(64);
        shared_queue(&mut store, &other);
        let author = Author::member("helper", "juniper");
        for n in 10..10 + PER_HOME {
            let id = format!("{n:032x}");
            store
                .queue_post("porch", "member", &author, "More", &id, NOW)
                .unwrap();
        }
        queue(&mut store, 9_000, NOW);
        let links = || vec![other.clone()];
        let homes = Homes {
            links: &links,
            ..OWN
        };
        let start = Instant::now();
        let mut worker = Outbox::default();
        let mut step = |after: u64, takes: bool| {
            let mut sent = vec![];
            worker
                .step(
                    &mut store,
                    &homes,
                    NOW,
                    || start + Duration::from_secs(after),
                    posts(|_, post| {
                        sent.push(post.room.clone());
                        match post.room.as_str() {
                            "porch" if !takes => Err(ROOM_STORE),
                            _ => Ok(10),
                        }
                    }),
                    |_| true,
                )
                .unwrap();
            sent
        };
        assert_eq!(step(0, false), ["porch", "garden", "garden"]);
        assert_eq!(step(1, true), [""; 0], "it is not asked again at once");
        assert_eq!(step(3_600, true), vec!["porch"; PER_HOME]);
    }

    #[test]
    fn what_members_queued_for_a_shared_room_is_held_once_its_link_stopped() {
        let files = Fixture::new();
        let mut store = files.store();
        let other = "c".repeat(64);
        shared_queue(&mut store, &other);
        let id = format!("{:032x}", 4);
        let person = Author::human("member");
        store
            .queue_post("porch", "member", &person, "Mine", &id, NOW)
            .unwrap();
        let counts = std::cell::Cell::new(false);
        let links = || counts.get().then(|| other.clone()).into_iter().collect();
        let stopped = |asked: &str| {
            assert_eq!(asked, other);
            Ok(!counts.get())
        };
        let homes = Homes {
            links: &links,
            stopped: &stopped,
            ..STRANGERS
        };
        let mut step = || {
            let mut sent = vec![];
            Outbox::default()
                .step(
                    &mut store,
                    &homes,
                    NOW,
                    frozen(),
                    posts(|_, post| {
                        sent.push((post.room.clone(), post.author_kind.clone()));
                        Ok(10)
                    }),
                    |_| true,
                )
                .unwrap();
            (sent, store.held_list(None).unwrap().len())
        };
        let went = |room: &str| vec![(room.to_owned(), "person".to_owned())];
        assert_eq!(step(), (went("garden"), 2), "no other room's is held");
        // The person's own waited; what is held needs their word, whatever counts now.
        counts.set(true);
        assert_eq!(step(), (went("porch"), 2));
    }

    #[test]
    fn another_persons_home_that_is_off_never_holds_back_a_connected_one() {
        let files = Fixture::new();
        let mut store = files.store();
        queue(&mut store, 1, NOW);
        let there = radio_link::SecretKey::from_bytes(&[72; 32]).public();
        let off = radio_link::SecretKey::from_bytes(&[73; 32]).public();
        cache_from(&mut store, "shed", off, OWN.network);
        cache_from(&mut store, "orchard", there, OWN.network);
        let sent = std::cell::RefCell::new(vec![]);
        let mut worker = Outbox::default();
        let mut step = |worker: &mut Outbox| {
            worker
                .step(
                    &mut store,
                    &STRANGERS,
                    NOW,
                    frozen(),
                    posts(|to, _| {
                        sent.borrow_mut().push(to);
                        if to == there {
                            Ok(10)
                        } else {
                            Err("the computer did not answer")
                        }
                    }),
                    |to| *to == there,
                )
                .unwrap()
        };
        assert!(step(&mut worker), "one failed dial, then the pushes again");
        assert_eq!(*sent.borrow(), [there, key()], "connected first");
        assert!(step(&mut worker));
        assert_eq!(*sent.borrow(), [there, key(), off]);
        assert!(!step(&mut worker), "both back off");
        assert_eq!(sent.borrow().len(), 3);
    }

    #[test]
    fn another_persons_connected_home_that_keeps_failing_backs_off() {
        let start = Instant::now();
        for (homes, expected) in [(&STRANGERS, 1), (&OWN, 5)] {
            let files = Fixture::new();
            let mut store = files.store();
            queue(&mut store, 1, NOW);
            let mut worker = Outbox::default();
            let mut sent = 0;
            for second in 0..5 {
                let more = worker
                    .step(
                        &mut store,
                        homes,
                        NOW,
                        || start + Duration::from_secs(second),
                        posts(|_, _| {
                            sent += 1;
                            Err("temporary failure")
                        }),
                        |_| true,
                    )
                    .unwrap();
                assert!(!more, "a connected home cost no dial");
            }
            assert_eq!(sent, expected);
        }
    }

    #[test]
    fn another_persons_home_that_comes_back_gets_one_early_turn() {
        let files = Fixture::new();
        let mut store = files.store();
        queue(&mut store, 1, NOW);
        let start = Instant::now();
        let mut worker = Outbox::default();
        let sent = std::cell::Cell::new(0);
        // Off, back within the backoff, and failing still.
        for (second, connected, expected) in [(0, false, 1), (1, true, 2), (2, true, 2)] {
            worker
                .step(
                    &mut store,
                    &STRANGERS,
                    NOW,
                    || start + Duration::from_secs(second),
                    posts(|_, _| {
                        sent.set(sent.get() + 1);
                        Err("temporary failure")
                    }),
                    |_| connected,
                )
                .unwrap();
            assert_eq!(sent.get(), expected, "at second {second}");
        }
    }

    #[test]
    fn another_persons_slow_home_keeps_only_its_turn() {
        for (homes, expected) in [(&STRANGERS, 2), (&OWN, 4)] {
            let files = Fixture::new();
            let mut store = files.store();
            for id in 1..=4 {
                queue(&mut store, id, NOW);
            }
            let start = Instant::now();
            let clock = std::cell::Cell::new(start);
            let mut sent = 0;
            Outbox::default()
                .step(
                    &mut store,
                    homes,
                    NOW,
                    || clock.get(),
                    posts(|_, _| {
                        sent += 1;
                        clock.set(clock.get() + Duration::from_secs(6));
                        Ok(10 + sent)
                    }),
                    |_| true,
                )
                .unwrap();
            assert_eq!(sent, expected);
        }
    }

    #[test]
    fn the_person_here_reaches_another_persons_home_as_a_person() {
        for (homes, expected) in [
            (
                &STRANGERS,
                [
                    ("person", "wren"),
                    ("person", "person"),
                    ("person", "person"),
                ],
            ),
            (
                &OWN,
                [("human", "wren"), ("human", "member"), ("human", "older")],
            ),
        ] {
            let files = Fixture::new();
            let mut store = files.store();
            // This computer was `older` before it was `member`, and an app may still say so.
            store.ensure_room("older", "older", "Room", NOW).unwrap();
            for (n, name) in ["wren", "member", "older"].into_iter().enumerate() {
                let id = format!("{n:032x}");
                store
                    .queue_post("garden", "member", &Author::human(name), "Hi", &id, NOW)
                    .unwrap();
            }
            let mut sent = vec![];
            Outbox::default()
                .step(
                    &mut store,
                    homes,
                    NOW,
                    frozen(),
                    posts(|_, post| {
                        sent.push((post.author_kind.clone(), post.author.clone()));
                        Ok(10 + sent.len() as u64)
                    }),
                    |_| true,
                )
                .unwrap();
            let sent: Vec<_> = sent.iter().map(|(k, n)| (k.as_str(), n.as_str())).collect();
            assert_eq!(sent, expected, "a computer's own name never leaves with it");
        }
    }
}
