use super::*;
use radio_client::{NetworkInfo, RelayToken};
use radio_link::{
    fleet::{FleetRecord, RELAY_WEIGHT_MAX},
    fleet_db::{FleetDb, network_store_path},
    network_rule::RelayHistory,
    relay_client::RelayTransport,
};

const STILL_RUNNING: &str = "a relay change for this network is still running";

impl Server {
    pub(super) fn network_relay_known(
        &mut self,
        url: Option<String>,
        known: Option<bool>,
        now: f64,
    ) -> Result<Response, String> {
        if url.is_none() && known.is_some() {
            return Err("known needs a url".into());
        }
        if url
            .as_deref()
            .is_some_and(|url| !radio_link::code::relay_name(url))
        {
            return Err("not a relay address".into());
        }
        let mut db = self.fleet_db()?;
        let action = match (url, known) {
            (None, None) => "listed",
            (None, Some(_)) => return Err("known needs a url".into()),
            (Some(url), Some(false)) => {
                db.unmark_relay(&url)?;
                "unmarked"
            }
            (Some(url), _) => {
                db.mark_relay(&url, now)?;
                "marked"
            }
        };
        let known_relays = db.known_relays()?;
        drop(db);
        self.log.event("network_relay_known", action, &[]);
        Ok(Response {
            known_relays: Some(known_relays),
            ..success()
        })
    }

    pub(super) fn check_relay_change(&self, id: &str) -> Result<(), String> {
        if self
            .relay_changes
            .lock()
            .map_err(|_| STILL_RUNNING)?
            .held
            .contains(id)
        {
            return Err(STILL_RUNNING.into());
        }
        Ok(())
    }

    fn relay_network(&mut self, id: &str) -> Result<NetworkInfo, String> {
        let network = self.require_member_network(id)?;
        if network.scope == "personal" {
            return Err("the personal network has no relays".into());
        }
        Ok(network)
    }

    pub(super) fn relay_guard(&self, id: &str, counted: bool) -> Result<RelayGuard, String> {
        RelayGuard::take(self.relay_changes.clone(), id, counted).map_err(String::from)
    }

    pub(super) fn network_relay_list(&mut self, id: &str) -> Result<Response, String> {
        let mut network = self.relay_network(id)?;
        let db = self.network_store(id)?;
        let record = db.fleet()?.ok_or("no such network")?;
        network.relay_weights = Some(relay_weights(&record));
        network.relays = Some(record.body.relays);
        Ok(Response {
            network: Some(network),
            ..success()
        })
    }

    pub(super) fn network_relay_add(
        &mut self,
        id: &str,
        url: String,
        token: RelayToken,
        weight: Option<u16>,
    ) -> Result<Response, String> {
        if !radio_link::relay_client::relay_token(token.as_str()) {
            return Err("not a relay token".into());
        }
        let network = self.relay_network(id)?;
        // Held from before the record is read: a link may be signed in the background meanwhile.
        let guard = self.relay_guard(id, true)?;
        let (db, key) = self.network_store_and_key(id)?;
        let current = db.fleet()?.ok_or("no such network")?;
        if key.public().to_string() != current.body.founder {
            return Err("only the founder changes the network's record".into());
        }
        if !radio_link::code::relay_name(&url) {
            return Err("not a relay address".into());
        }
        let weight = weight.unwrap_or(1);
        check_weight(weight)?;
        let mut weights = relay_weights(&current);
        let mut relays = current.body.relays;
        if relays.contains(&url) {
            return Err("that relay is already in the network's record".into());
        }
        let mut proposed_relays = relays.clone();
        proposed_relays.push(url.clone());
        if matches!(
            radio_link::endpoint::NetworkRelays::unpinned(&proposed_relays),
            Err(radio_link::endpoint::RELAY_TWICE)
        ) {
            return Err("that relay is already in the network's record".into());
        }
        if relays.len() >= 8 {
            return Err("a network names at most 8 relays".into());
        }
        relays.push(url.clone());
        weights.push(weight);
        let record = db.relay_record(&key, relays, weights)?;
        let history = db.relay_history()?;
        let proof = radio_link::network_rule::registration_proof(&key, &url, id, token.as_str());
        radio_link::relay_client::check_registration(token.as_str(), &record, &history, &proof)?;
        let path = network_store_path(
            self.fleet_db_path
                .as_deref()
                .ok_or("the link is not set up")?,
            id,
        )?;
        self.pending_relay = Some(WaitingRelay {
            url,
            record,
            network,
            transport: self.relay_transport.clone(),
            _guard: guard,
            sync: self.network_sync()?,
            change: RelayChange::Add {
                token,
                history,
                proof,
                path,
            },
        });
        Ok(success())
    }

    pub(super) fn network_relay_weight(
        &mut self,
        id: &str,
        url: String,
        weight: u16,
    ) -> Result<Response, String> {
        let mut network = self.relay_network(id)?;
        self.check_relay_change(id)?;
        let (mut db, key) = self.network_store_and_key(id)?;
        let current = db.fleet()?.ok_or("no such network")?;
        if key.public().to_string() != current.body.founder {
            return Err("only the founder changes the network's record".into());
        }
        if !radio_link::code::relay_name(&url) {
            return Err("not a relay address".into());
        }
        check_weight(weight)?;
        let index = current
            .body
            .relays
            .iter()
            .position(|value| value == &url)
            .ok_or("that relay is not in the network's record")?;
        let _guard = self.relay_guard(id, false)?;
        let changed = current.body.relay_weight(index) != weight;
        let record = if !changed {
            current
        } else {
            let mut weights = relay_weights(&current);
            weights[index] = weight;
            let record = db.relay_record(&key, current.body.relays, weights)?;
            db.store_record(&record)?;
            record
        };
        drop(db);
        if changed {
            if let Ok(sync) = self.network_sync() {
                network_links::start_network_push(&sync, id, &record);
            }
            self.sync_network_links();
        }
        network.version = Some(record.body.version);
        network.relay_weights = Some(relay_weights(&record));
        network.relays = Some(record.body.relays);
        Ok(Response {
            network: Some(network),
            ..success()
        })
    }

    pub(super) fn network_relay_remove(
        &mut self,
        id: &str,
        url: String,
    ) -> Result<Response, String> {
        let network = self.relay_network(id)?;
        self.check_relay_change(id)?;
        let (mut db, key) = self.network_store_and_key(id)?;
        let current = db.fleet()?.ok_or("no such network")?;
        if key.public().to_string() != current.body.founder {
            return Err("only the founder changes the network's record".into());
        }
        if !radio_link::code::relay_name(&url) {
            return Err("not a relay address".into());
        }
        let guard = self.relay_guard(id, true)?;
        let record = if let Some(index) = current.body.relays.iter().position(|value| value == &url)
        {
            let mut weights = relay_weights(&current);
            let mut relays = current.body.relays;
            relays.remove(index);
            weights.remove(index);
            db.relay_record(&key, relays, weights)?
        } else {
            // A registration whose answer was lost may hold the next version already.
            db.bumped_record(&key, 2)?
        };
        let recovery = db.recovery_before(&record)?;
        let sync = self.network_sync()?;
        db.store_record(&record)?;
        drop(db);
        network_links::start_network_push(&sync, id, &record);
        self.pending_relay = Some(WaitingRelay {
            url,
            record,
            network,
            transport: self.relay_transport.clone(),
            _guard: guard,
            sync,
            change: RelayChange::Remove { recovery },
        });
        Ok(success())
    }
}

fn check_weight(weight: u16) -> Result<(), &'static str> {
    if !(1..=RELAY_WEIGHT_MAX).contains(&weight) {
        return Err("not a relay weight; 1 to 100");
    }
    Ok(())
}

fn relay_weights(record: &FleetRecord) -> Vec<u16> {
    (0..record.body.relays.len())
        .map(|index| record.body.relay_weight(index))
        .collect()
}

enum RelayChange {
    Add {
        token: RelayToken,
        history: RelayHistory,
        proof: String,
        path: PathBuf,
    },
    Remove {
        recovery: Option<FleetRecord>,
    },
}

pub(super) struct WaitingRelay {
    url: String,
    record: FleetRecord,
    network: NetworkInfo,
    transport: Arc<dyn RelayTransport>,
    change: RelayChange,
    sync: network_links::NetworkSync,
    _guard: RelayGuard,
}

impl WaitingRelay {
    pub(super) fn run(mut self) -> Result<Response, String> {
        let relay_told = match &self.change {
            RelayChange::Add {
                token,
                history,
                proof,
                path,
            } => {
                radio_link::relay_client::register(
                    self.transport.as_ref(),
                    &self.url,
                    token.as_str(),
                    &self.record,
                    history,
                    proof,
                )?;
                if !std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file()) {
                    return Err("no such network".into());
                }
                let mut db = FleetDb::open(path)?;
                db.store_record(&self.record)?;
                drop(db);
                network_links::start_network_push(&self.sync, &self.record.body.id, &self.record);
                if let Err(error) = self.sync.run() {
                    self.sync
                        .log
                        .event("network", "sync_off", &[("error", Field::Text(error))]);
                }
                None
            }
            RelayChange::Remove { recovery } => Some(matches!(
                radio_link::relay_client::update(
                    self.transport.as_ref(),
                    &self.url,
                    &self.record,
                    recovery.as_ref()
                ),
                Ok(false)
            )),
        };
        self.network.version = Some(self.record.body.version);
        self.network.relay_weights = Some(relay_weights(&self.record));
        self.network.relays = Some(self.record.body.relays.clone());
        Ok(Response {
            network: Some(self.network),
            relay_told,
            ..success()
        })
    }
}

#[derive(Default)]
pub(super) struct RelayChanges {
    pub(super) held: HashSet<String>,
    counted: usize,
}

pub(super) struct RelayGuard {
    counted: bool,
    id: String,
    changes: Arc<Mutex<RelayChanges>>,
}
impl RelayGuard {
    pub(super) fn take(
        changes: Arc<Mutex<RelayChanges>>,
        id: &str,
        counted: bool,
    ) -> Result<Self, &'static str> {
        let mut held = changes.lock().map_err(|_| STILL_RUNNING)?;
        if held.held.contains(id) {
            return Err(STILL_RUNNING);
        }
        if counted && held.counted >= 4 {
            return Err("too many relay changes at once; try again");
        }
        held.held.insert(id.to_owned());
        if counted {
            held.counted += 1;
        }
        drop(held);
        Ok(Self {
            counted,
            id: id.to_owned(),
            changes,
        })
    }
}

impl Drop for RelayGuard {
    fn drop(&mut self) {
        if let Ok(mut changes) = self.changes.lock() {
            changes.held.remove(&self.id);
            if self.counted {
                changes.counted -= 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_relay_workers_count_toward_the_global_cap() {
        let changes = Arc::new(Mutex::new(RelayChanges::default()));
        let uncounted: Vec<_> = (0..6)
            .map(|i| RelayGuard::take(changes.clone(), &format!("background-{i}"), false).unwrap())
            .collect();
        let mut workers: Vec<_> = (0..4)
            .map(|i| RelayGuard::take(changes.clone(), &format!("worker-{i}"), true).unwrap())
            .collect();
        assert_eq!(
            RelayGuard::take(changes.clone(), "fifth", true).err(),
            Some("too many relay changes at once; try again")
        );
        let local = RelayGuard::take(changes.clone(), "local-change", false).unwrap();
        assert_eq!(
            RelayGuard::take(changes.clone(), "local-change", true).err(),
            Some(STILL_RUNNING)
        );
        assert_eq!(
            RelayGuard::take(changes.clone(), "worker-0", false).err(),
            Some(STILL_RUNNING)
        );
        workers.pop();
        let fifth = RelayGuard::take(changes.clone(), "fifth", true).unwrap();
        drop((uncounted, workers, local, fifth));
        let held = changes.lock().unwrap();
        assert!(held.held.is_empty());
        assert_eq!(held.counted, 0);
    }
}
