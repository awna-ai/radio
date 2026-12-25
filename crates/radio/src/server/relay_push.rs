use super::*;
use radio_link::{
    fleet_db::{FleetDb, RelayBackoff, Scope, network_store_path},
    relay_client::RelayTransport,
};

type Wake = Arc<(Mutex<bool>, Condvar)>;

impl Server {
    #[cfg(test)]
    pub(crate) fn with_relay_push(mut self, tick: Duration, backoff: RelayBackoff) -> Self {
        self.relay_push_tick = tick;
        self.relay_push_backoff = backoff;
        self
    }

    pub(super) fn start_relay_pusher(&self) -> Option<std::thread::JoinHandle<()>> {
        let worker = Pusher {
            fleet_db: self.fleet_db_path.clone()?,
            link_dir: self.link_dir.clone()?,
            transport: self.relay_transport.clone(),
            stopping: self.stopping.clone(),
            changes: self.relay_changes.clone(),
            wake: self.relay_push_wake.clone(),
            tick: self.relay_push_tick,
            backoff: self.relay_push_backoff,
            log: self.log.clone(),
        };
        match std::thread::Builder::new().spawn(move || worker.run()) {
            Ok(handle) => Some(handle),
            Err(_) => {
                self.log.event("relay", "pusher not started", &[]);
                None
            }
        }
    }
}

pub(super) fn wake_after_answer(wake: &Wake, answer: &Response) {
    if answer.ok
        && (answer.network.is_some()
            || answer
                .room_network
                .as_deref()
                .is_some_and(|id| id != "local")
            || answer
                .networks
                .as_ref()
                .is_some_and(|rows| !rows.is_empty()))
    {
        let mut pending = wake.0.lock().unwrap_or_else(|poison| poison.into_inner());
        *pending = true;
        wake.1.notify_one();
    }
}

struct Pusher {
    fleet_db: PathBuf,
    link_dir: PathBuf,
    transport: Arc<dyn RelayTransport>,
    stopping: Arc<AtomicBool>,
    changes: Arc<Mutex<relay_ops::RelayChanges>>,
    wake: Wake,
    tick: Duration,
    backoff: RelayBackoff,
    log: Log,
}

impl Pusher {
    fn run(self) {
        while !self.stopping.load(Ordering::SeqCst) {
            let wait = self.pass();
            let pending = self
                .wake
                .0
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let (mut pending, _) = self
                .wake
                .1
                .wait_timeout_while(pending, wait, |pending| {
                    !*pending && !self.stopping.load(Ordering::SeqCst)
                })
                .unwrap_or_else(|poison| poison.into_inner());
            *pending = false;
        }
    }

    fn pass(&self) -> Duration {
        if !fs::symlink_metadata(&self.link_dir).is_ok_and(|metadata| metadata.is_dir())
            || !fs::symlink_metadata(&self.fleet_db).is_ok_and(|metadata| metadata.is_file())
        {
            return self.tick;
        }
        let networks = match FleetDb::open_existing(&self.fleet_db).and_then(|db| db.networks()) {
            Ok(networks) => networks,
            Err(_) => {
                self.log.event("relay", "network list unavailable", &[]);
                return self.tick;
            }
        };
        let mut next_at: Option<f64> = None;
        for network in networks {
            if self.stopping.load(Ordering::SeqCst) {
                break;
            }
            if network.scope == Scope::Personal || network.state != "member" {
                continue;
            }
            match self.push_network(&network.id) {
                Ok(Some(next)) => next_at = Some(next_at.map_or(next, |old| old.min(next))),
                Ok(None) => {}
                Err(_) => self.log.event(
                    "relay",
                    "push failed",
                    &[("network", Field::Text(&network.id))],
                ),
            }
        }
        match (next_at, now()) {
            (Some(next), Ok(now)) => Duration::from_secs_f64((next - now).max(0.0)).min(self.tick),
            _ => self.tick,
        }
    }

    fn push_network(&self, id: &str) -> Result<Option<f64>, &'static str> {
        let path = network_store_path(&self.fleet_db, id)?;
        if !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
            return Err("the network store is unavailable");
        }
        let db = FleetDb::open_existing(&path)?;
        let now = now().map_err(|_| "not a time")?;
        if db.relay_push_due(now)?.is_empty() && db.relay_out_due(now)?.is_empty() {
            return next_push_at(&db);
        }
        drop(db);
        let Ok(_guard) = relay_ops::RelayGuard::take(self.changes.clone(), id, false) else {
            return Ok(None);
        };
        let index = FleetDb::open_existing(&self.fleet_db)?;
        let network = index
            .networks()?
            .into_iter()
            .find(|network| network.id == id);
        if !network
            .is_some_and(|network| network.scope != Scope::Personal && network.state == "member")
            || !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file())
        {
            return Ok(None);
        }
        let mut db = FleetDb::open_existing(&path)?;
        let mut pass = radio_link::relay_push::push_marked(
            &mut db,
            &index,
            id,
            self.transport.as_ref(),
            now,
            now + self.tick.as_secs_f64(),
            &mut radio_link::relay_push::jitter,
            self.backoff,
        )?;
        let due = db.relay_out_due(now)?;
        if !due.is_empty() {
            match radio_link::key::load_network_key(&self.link_dir, id) {
                Ok(key) => {
                    let out = radio_link::relay_push::push_out_marked(
                        &mut db,
                        &index,
                        id,
                        &key,
                        self.transport.as_ref(),
                        now,
                        now + self.tick.as_secs_f64(),
                        &mut radio_link::relay_push::jitter,
                        self.backoff,
                    )?;
                    pass.held += out.held;
                    pass.unregistered += out.unregistered;
                }
                Err(_) => {
                    self.log.event(
                        "relay",
                        "the network key is unavailable",
                        &[("network", Field::Text(id))],
                    );
                    for sent in due {
                        db.relay_out_hold(&sent.relay, now + self.tick.as_secs_f64())?;
                    }
                }
            }
        }
        if pass.held > 0 {
            self.log.event(
                "relay",
                "an unmarked relay is held",
                &[("network", Field::Text(id))],
            );
        }
        if pass.unregistered > 0 {
            self.log.event(
                "relay",
                "a relay no longer holds the network",
                &[("network", Field::Text(id))],
            );
        }
        next_push_at(&db)
    }
}

fn next_push_at(db: &FleetDb) -> Result<Option<f64>, &'static str> {
    Ok(match (db.relay_push_next_at()?, db.relay_out_next_at()?) {
        (Some(records), Some(out)) => Some(records.min(out)),
        (records, out) => records.or(out),
    })
}

#[cfg(test)]
#[path = "relay_out_tests.rs"]
mod out_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tests::{Fixture, room_network_server};
    use std::sync::atomic::AtomicUsize;

    struct CountingRelay(AtomicUsize);
    impl RelayTransport for CountingRelay {
        fn send(
            &self,
            _: radio_link::relay_client::RelayMethod,
            url: &str,
            body: Vec<u8>,
        ) -> Result<(u16, Vec<u8>), &'static str> {
            self.0.fetch_add(1, Ordering::SeqCst);
            if url.ends_with("/out") {
                let list: radio_link::relay_out::OutList = serde_json::from_slice(&body).unwrap();
                assert_eq!(list.body.out.len(), 1);
                return Ok((
                    200,
                    serde_json::to_vec(&serde_json::json!({"version":list.body.version})).unwrap(),
                ));
            }
            Ok((200, br#"{"registered":true}"#.to_vec()))
        }
    }

    #[test]
    fn stale_candidate_is_not_pushed_after_leaving() {
        let fixture = Fixture::new();
        let mut server = room_network_server(&fixture);
        let id = server
            .dispatch(
                serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"}),
            )
            .unwrap()
            .network
            .unwrap()
            .id;
        let (mut db, founder) = server.network_store_and_key(&id).unwrap();
        let record = db
            .relay_record(&founder, vec!["https://relay.example".into()], vec![])
            .unwrap();
        db.store_record(&record).unwrap();
        let record = db.bumped_record(&founder, 1).unwrap();
        db.store_record(&record).unwrap();
        let candidates = server.fleet_db().unwrap().networks().unwrap();
        assert_eq!(candidates[0].state, "member");
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_leave","network":id}))
            .unwrap();
        let transport = Arc::new(CountingRelay(AtomicUsize::new(0)));
        let worker = Pusher {
            fleet_db: server.fleet_db_path.clone().unwrap(),
            link_dir: server.link_dir.clone().unwrap(),
            transport: transport.clone(),
            stopping: server.stopping.clone(),
            changes: server.relay_changes.clone(),
            wake: server.relay_push_wake.clone(),
            tick: server.relay_push_tick,
            backoff: server.relay_push_backoff,
            log: server.log.clone(),
        };
        worker.push_network(&candidates[0].id).unwrap();
        assert_eq!(transport.0.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn recovery_founder_push_holds_an_unmarked_relay_until_it_is_marked() {
        use radio_link::{SecretKey, fleet, membership};
        const RELAY: &str = "https://relay.example/";
        let fixture = Fixture::new();
        let mut server = room_network_server(&fixture);
        let folder = server
            .fleet_db_path
            .as_ref()
            .unwrap()
            .parent()
            .unwrap()
            .to_owned();
        let id = server
            .dispatch(
                serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"}),
            )
            .unwrap()
            .network
            .unwrap()
            .id;
        let (mut db, member) = server.network_store_and_key(&id).unwrap();
        db.forget().unwrap();
        let founder = SecretKey::generate();
        let recovery_path = folder.join("source-recovery.key");
        let mut source = FleetDb::open(&folder.join("source.db")).unwrap();
        source
            .found_network(&founder, &id, "orchard", &recovery_path)
            .unwrap();
        let record = source
            .relay_record(&founder, vec![RELAY.into()], vec![])
            .unwrap();
        source.store_record(&record).unwrap();
        let now = now().unwrap();
        let (code, _) = source
            .create_network_code(&founder, None, None, None, now)
            .unwrap();
        let consent =
            membership::consent(&member, &id, &founder.public().to_string(), "cedar", &[]);
        source
            .admit_network(
                &founder,
                "garden",
                &code,
                &member.public(),
                "cedar",
                &[],
                &consent,
                now,
            )
            .unwrap();
        source.admit_accept(&founder, "cedar", now).unwrap();
        let membership::NetworkJoinAnswer::Admitted { view } = source
            .admit_network(
                &founder,
                "garden",
                &code,
                &member.public(),
                "cedar",
                &[],
                &consent,
                now,
            )
            .unwrap()
        else {
            panic!("the computer was not admitted");
        };
        db.joined_network(&member.public(), &code, &view, now)
            .unwrap();
        let recovery: SecretKey = fs::read_to_string(&recovery_path)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let mut body = record.body;
        body.epoch += 1;
        body.founder = member.public().to_string();
        db.store_record(&fleet::sign(body, fleet::Signer::Recovery, &recovery))
            .unwrap();
        assert!(db.recovery_founder().unwrap());
        db.moderate(
            &member,
            radio_link::moderation::Act::Remove {
                subject: founder.public().to_string(),
            },
        )
        .unwrap();
        assert!(db.relay_out_due(now).unwrap().is_empty());
        assert_eq!(db.relay_out_next_at().unwrap(), None);
        assert!(db.relay_push_next_at().unwrap().is_some());
        let transport = Arc::new(CountingRelay(AtomicUsize::new(0)));
        let worker = Pusher {
            fleet_db: server.fleet_db_path.clone().unwrap(),
            link_dir: server.link_dir.clone().unwrap(),
            transport: transport.clone(),
            stopping: server.stopping.clone(),
            changes: server.relay_changes.clone(),
            wake: server.relay_push_wake.clone(),
            tick: server.relay_push_tick,
            backoff: server.relay_push_backoff,
            log: server.log.clone(),
        };
        let next = worker.push_network(&id).unwrap();
        assert_eq!(transport.0.load(Ordering::SeqCst), 0);
        let next = next.unwrap();
        assert!(next > now);
        assert!(db.relay_push_due(now).unwrap().is_empty());
        server.fleet_db().unwrap().mark_relay(RELAY, now).unwrap();
        db.relay_push_hold(RELAY, 0.0).unwrap();
        db.relay_out_hold(RELAY, 0.0).unwrap();
        worker.push_network(&id).unwrap();
        assert_eq!(transport.0.load(Ordering::SeqCst), 2);
        assert!(db.relay_push_due(next).unwrap().is_empty());
        assert!(db.relay_out_due(next).unwrap().is_empty());
    }
}
