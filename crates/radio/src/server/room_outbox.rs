use radio_link::{
    EndpointId,
    wire::{BAD_POST, NO_ROOM, RoomPost, valid_room_post},
};
use radio_rooms::RoomStore;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const FIRST_BACKOFF: Duration = Duration::from_secs(30);
const MAX_BACKOFF: Duration = Duration::from_secs(300);
/// The most posts one home is sent in a cycle; each home is read on its own, so a full queue to
/// one home never hides another home's posts.
const PER_HOME: usize = 100;

#[derive(Default)]
pub(super) struct Outbox {
    failures: HashMap<EndpointId, Failure>,
}
struct Failure {
    delay: Duration,
    next: Instant,
}
impl Outbox {
    pub(super) fn step(
        &mut self,
        store: &mut RoomStore,
        now: f64,
        mut clock: impl FnMut() -> Instant,
        mut send: impl FnMut(EndpointId, &RoomPost) -> Result<u64, &'static str>,
        mut connected: impl FnMut(&EndpointId) -> bool,
    ) -> Result<(), String> {
        let started = clock();
        store.expire_outbox(now)?;
        let mut homes: Vec<(String, Vec<radio_rooms::Queued>)> = Vec::new();
        let mut indices = HashMap::new();
        for row in store.waiting(PER_HOME)? {
            let index = *indices.entry(row.home_key.clone()).or_insert_with(|| {
                homes.push((row.home_key.clone(), Vec::new()));
                homes.len() - 1
            });
            homes[index].1.push(row);
        }
        for (home, rows) in homes {
            let Ok(key) = home.parse::<EndpointId>() else {
                for row in rows {
                    store.refuse_queued(&row.post_id, now)?;
                }
                continue;
            };
            if self
                .failures
                .get(&key)
                .is_some_and(|failure| clock() < failure.next)
                && !connected(&key)
            {
                continue;
            }
            for row in rows {
                let at = now + clock().saturating_duration_since(started).as_secs_f64();
                if at - row.queued_at > 86400.0 {
                    store.refuse_queued(&row.post_id, at)?;
                    continue;
                }
                let post = RoomPost {
                    room: row.room,
                    id: row.post_id,
                    author_kind: row.author.kind,
                    author: row.author.name,
                    body: row.body,
                    // A clock stepped back after queueing must not send a time the home calls the future.
                    sent: (row.queued_at.min(at) * 1000.0) as u64,
                    at: (at * 1000.0) as u64,
                };
                if !valid_room_post(&post) {
                    store.refuse_queued(&post.id, at)?;
                    continue;
                }
                let answer = send(key, &post);
                let answered = clock();
                let answered_at = now + answered.saturating_duration_since(started).as_secs_f64();
                match answer {
                    Ok(seq) if i64::try_from(seq).is_err() => {
                        store.refuse_queued(&post.id, answered_at)?
                    }
                    Ok(seq) => {
                        store.delivered(&post.id, seq, answered_at)?;
                        self.failures.remove(&key);
                    }
                    Err(BAD_POST | NO_ROOM) => store.refuse_queued(&post.id, answered_at)?,
                    Err(_) => {
                        let delay = self.failures.get(&key).map_or(FIRST_BACKOFF, |failure| {
                            (failure.delay * 2).min(MAX_BACKOFF)
                        });
                        self.failures.insert(
                            key,
                            Failure {
                                delay,
                                next: answered + delay,
                            },
                        );
                        break;
                    }
                }
            }
        }
        Ok(())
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
                NOW,
                || clock.get(),
                |_, _| {
                    sent += 1;
                    clock.set(start + Duration::from_secs(2));
                    Ok(10 + sent)
                },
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
                NOW,
                || clock.get(),
                |_, _| {
                    clock.set(start + Duration::from_secs(45));
                    Err("temporary failure")
                },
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
                NOW,
                || clock.get(),
                |_, post| {
                    attempts.push((post.sent, post.at));
                    clock.set(start + Duration::from_secs(180));
                    Ok(10 + attempts.len() as u64)
                },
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
                NOW,
                frozen(),
                |to, post| {
                    assert_eq!(to, key());
                    assert_eq!(post.at, (NOW * 1000.0) as u64);
                    sent.push((post.id.clone(), post.sent));
                    Ok(10 + sent.len() as u64)
                },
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
                NOW,
                || clock,
                |_, post| {
                    sent.push(post.id.clone());
                    Err("the computer did not answer")
                },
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
                NOW + 1.0,
                || clock + Duration::from_secs(1),
                |_, _| panic!("backoff must hold"),
                |_| false,
            )
            .unwrap();
        worker
            .step(
                &mut store,
                NOW + 2.0,
                || clock + Duration::from_secs(2),
                |_, post| {
                    sent.push(post.id.clone());
                    Ok(10 + sent.len() as u64)
                },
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
        assert!(store.waiting(1000).unwrap().is_empty());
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
                NOW,
                frozen(),
                |_, post| {
                    sent.push(post.id.clone());
                    if sent.len() == 1 {
                        Err(BAD_POST)
                    } else {
                        Ok(3)
                    }
                },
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
                NOW + 1.0,
                frozen(),
                |_, _| panic!("a refused post must not be retried"),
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
                NOW,
                frozen(),
                |to, _| {
                    reached.push(to);
                    if to == other {
                        Ok(1)
                    } else {
                        Err("the link stopped")
                    }
                },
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
                NOW,
                frozen(),
                |_, _| Ok(answers.next().unwrap()),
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
                NOW,
                frozen(),
                |_, post| {
                    sent.push(post.id.clone());
                    Ok(3)
                },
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
                NOW,
                frozen(),
                |_, post| {
                    times.push((post.sent, post.at));
                    Ok(3)
                },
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
            .step(&mut store, NOW, frozen(), |_, _| Ok(3), |_| false)
            .unwrap();
        assert!(
            store.outbox("garden").unwrap().is_empty(),
            "the step must clear a post whose room is no longer cached"
        );
    }
    #[test]
    fn a_missing_room_is_a_permanent_refusal() {
        let files = Fixture::new();
        let mut store = files.store();
        queue(&mut store, 1, NOW);
        Outbox::default()
            .step(&mut store, NOW, frozen(), |_, _| Err(NO_ROOM), |_| false)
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
                NOW,
                frozen(),
                |_, _| panic!("an invalid key must not be dialed"),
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
                NOW,
                frozen(),
                |_, _| {
                    sent += 1;
                    Ok(10 + sent)
                },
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
                NOW,
                frozen(),
                |key, _| {
                    sent.push(key);
                    Ok(10 + sent.len() as u64)
                },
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
        assert_eq!(store.waiting(1000).unwrap().len(), 1);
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
                    NOW,
                    || clock + Duration::from_secs(elapsed),
                    |_, _| Err("temporary failure"),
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
                NOW,
                || clock + Duration::from_secs(elapsed),
                |_, _| Ok(2),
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
                NOW,
                frozen(),
                |_, _| panic!("expired posts must not be sent"),
                |_| false,
            )
            .unwrap();
        assert_eq!(
            store.outbox("garden").unwrap()[0].failed_at,
            Some(NOW),
            "the worker must expire posts before sending"
        );
    }
}
