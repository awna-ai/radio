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
        if db.relay_push_due(now)?.is_empty() {
            return db.relay_push_next_at();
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
        let unregistered = radio_link::relay_push::push_once(
            &mut db,
            id,
            self.transport.as_ref(),
            now,
            &mut radio_link::relay_push::jitter,
            self.backoff,
        )?;
        if unregistered > 0 {
            self.log.event(
                "relay",
                "a relay no longer holds the network",
                &[("network", Field::Text(id))],
            );
        }
        db.relay_push_next_at()
    }
}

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
            _: &str,
            _: Vec<u8>,
        ) -> Result<(u16, Vec<u8>), &'static str> {
            self.0.fetch_add(1, Ordering::SeqCst);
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
}
