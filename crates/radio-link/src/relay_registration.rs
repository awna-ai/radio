use super::*;
use crate::{
    fleet::{self, FleetRecord},
    membership::SignedRecord,
    network_rule::{self, NetworkView, Verdict},
    relay_client::RELAY_HISTORY_MAX,
};

impl Network {
    pub(super) fn validate(&self) -> Result<(), String> {
        endpoint_set(self.members.iter()).map_err(|_| FOLDER)?;
        let limits = self.limits();
        if !limits.valid()
            || self.members.len() > limits.members as usize
            || self.out.len() > crate::relay_out::RELAY_OUT_MAX
            || self.out_version > i64::MAX as u64
            || self.out_epoch > i64::MAX as u64
            || self.out_record > i64::MAX as u64
            || (!self.out.is_empty() && self.out_version == 0)
            || self.out.iter().any(|key| fleet::public_key(key).is_none())
            || (!self.notices.is_empty() && self.out_record == 0)
            || self.notices.iter().any(|(key, signature)| {
                !self.out.contains(key) || !crate::relay_out::signature_form(signature)
            })
        {
            return Err(FOLDER.into());
        }
        let members: HashSet<&str> = self.members.iter().map(String::as_str).collect();
        if self.record.as_ref().is_some_and(|record| {
            record.verify().is_err()
                || (!self.members.contains(&record.body.founder)
                    && !self.removed.contains(&record.body.founder))
        }) || self.members.iter().any(|key| self.removed.contains(key))
            || self
                .removed
                .iter()
                .any(|key| fleet::public_key(key).is_none())
            || self.inviters.iter().any(|(key, inviter)| {
                !members.contains(key.as_str()) || fleet::public_key(inviter).is_none()
            })
            || self
                .seen
                .iter()
                .any(|(key, counter)| fleet::public_key(key).is_none() || *counter == 0)
            || self.held.iter().any(|(signer, subject)| {
                fleet::public_key(signer).is_none() || fleet::public_key(subject).is_none()
            })
            || self.held.len() as u64 > network_rule::HELD_MAX
            || self
                .admissions
                .iter()
                .any(|(key, _)| fleet::public_key(key).is_none())
        {
            return Err(FOLDER.into());
        }
        Ok(())
    }

    fn bytes(&mut self, now: u64) -> Result<Vec<u8>, Refusal> {
        self.admissions
            .retain(|(_, at)| now.checked_sub(3600).is_none_or(|cutoff| *at > cutoff));
        self.validate()
            .map_err(|_| Refusal::BadRequest("too many members"))?;
        let bytes = serde_json::to_vec(self).map_err(|_| Refusal::Folder)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(Refusal::BadRequest("too many members"));
        }
        Ok(bytes)
    }

    fn takes_from(&self, entry: &SignedRecord) -> bool {
        self.carries(entry.signer())
            || matches!(&entry.body, crate::membership::RecordBody::Removal { signer, subject, .. }
                if signer == subject && self.members.contains(signer))
    }

    fn apply(&mut self, record: &SignedRecord, verdict: Verdict, now: u64) {
        match verdict {
            Verdict::Add { newcomer, inviter } => {
                self.members.insert(newcomer.clone());
                self.inviters.insert(newcomer, inviter.clone());
                self.admissions.push((inviter, now));
            }
            Verdict::HeldRemoval {
                newcomer: subject, ..
            }
            | Verdict::Remove { subject, .. }
            | Verdict::Tombstone { subject, .. } => {
                self.members.retain(|key| key != &subject);
                self.inviters.remove(&subject);
                self.held.retain(|(_, key)| key != &subject);
                self.removed.insert(subject);
            }
            Verdict::Hold { signer, subject } => {
                self.held.insert((signer, subject));
            }
        }
        self.seen
            .insert((record.signer().to_owned(), record.counter()));
    }
}

struct View<'a> {
    network: &'a Network,
    now: u64,
}
impl NetworkView for View<'_> {
    fn seen(&self, signer: &str, counter: u64) -> Result<bool, &'static str> {
        Ok(self.network.seen.contains(&(signer.into(), counter)))
    }
    fn removed(&self, key: &str) -> Result<bool, &'static str> {
        Ok(self.network.removed.contains(key))
    }
    fn member(&self, key: &str) -> Result<Option<Option<String>>, &'static str> {
        Ok(self.network.members.contains(key).then(|| {
            if self
                .network
                .record
                .as_ref()
                .is_some_and(|record| record.body.founder == key)
            {
                None
            } else {
                self.network.inviters.get(key).cloned()
            }
        }))
    }
    fn blocked(&self, _key: &str) -> Result<bool, &'static str> {
        Ok(false)
    }
    fn admissions_last_hour(&self, signer: &str) -> Result<u64, &'static str> {
        Ok(self
            .network
            .admissions
            .iter()
            .filter(|(key, at)| {
                key == signer && self.now.checked_sub(3600).is_none_or(|cutoff| *at > cutoff)
            })
            .count() as u64)
    }

    fn held_for(&self, subject: &str, inviter: &str) -> Result<Option<String>, &'static str> {
        Ok(self
            .network
            .held
            .iter()
            .find(|(signer, key)| key == subject && (signer == inviter || signer == subject))
            .map(|(signer, _)| signer.clone()))
    }
    fn held_from(&self, signer: &str) -> Result<u64, &'static str> {
        Ok(self
            .network
            .held
            .iter()
            .filter(|(key, _)| key == signer)
            .count() as u64)
    }
    fn held_total(&self) -> Result<u64, &'static str> {
        Ok(self.network.held.len() as u64)
    }
}

impl Registry {
    pub fn update_out(
        &self,
        url: &str,
        network: &str,
        list: &crate::relay_out::OutList,
        now: u64,
    ) -> Result<(crate::relay_client::OutAnswer, Vec<iroh::EndpointId>), Refusal> {
        use crate::relay_client::OutAnswer;
        const FORBIDDEN: &str = "the list is not the founder's";
        list.verify_form().map_err(Refusal::BadRequest)?;
        let founder = {
            let state = self.state.read().map_err(|_| Refusal::Folder)?;
            let record = state
                .data
                .get(network)
                .and_then(|data| data.record.as_ref())
                .ok_or(Refusal::NotFound)?;
            if list.body.network != network || list.body.relay != url {
                return Err(Refusal::Forbidden(FORBIDDEN));
            }
            record.body.founder.clone()
        };
        list.verify_signature(&founder)
            .map_err(|_| Refusal::Forbidden(FORBIDDEN))?;
        endpoint_set(list.body.out.iter())
            .map_err(|_| Refusal::BadRequest("not a list of removed computers"))?;
        let _writer = self.writers.lock().map_err(|_| Refusal::Folder)?;
        let _folder_lock = FolderLock::acquire(&self.folder).map_err(|_| Refusal::Folder)?;
        let mut data = self.registered(network)?;
        if data
            .record
            .as_ref()
            .is_none_or(|record| record.body.founder != founder)
        {
            return Err(Refusal::Forbidden(FORBIDDEN));
        }
        let out: BTreeSet<_> = list.body.out.iter().cloned().collect();
        let notices: BTreeMap<_, _> = list
            .body
            .out
            .iter()
            .cloned()
            .zip(list.body.notices.iter().cloned())
            .collect();
        if list.body.version == data.out_version
            && out == data.out
            && notices == data.notices
            && list.body.epoch == data.out_epoch
            && list.body.record == data.out_record
        {
            return Ok((OutAnswer::Taken(data.out_version), vec![]));
        }
        if list.body.version <= data.out_version {
            return Ok((OutAnswer::NotNewer(data.out_version), vec![]));
        }
        data.out = out;
        data.notices = notices;
        data.out_version = list.body.version;
        data.out_epoch = list.body.epoch;
        data.out_record = list.body.record;
        let bytes = data.bytes(now)?;
        self.write_file(network, &bytes)
            .map_err(|_| Refusal::Folder)?;
        let gone = self.replace_data(network, Some(data))?;
        self.sync_folder()
            .map_err(|_| Refusal::FolderAfterUpdate(gone.clone()))?;
        Ok((OutAnswer::Taken(list.body.version), gone))
    }

    pub fn register(
        &self,
        url: &str,
        token: &str,
        record: &FleetRecord,
        history: &network_rule::RelayHistory,
        proof: &str,
        now: u64,
    ) -> Result<usize, Refusal> {
        if !crate::relay_client::relay_token(token) {
            return Err(Refusal::Forbidden("not a live token"));
        }
        if history.records.is_empty()
            || history.records.len() > network_rule::FLEET_RECORDS_MAX
            || history.records.last() != Some(record)
        {
            return Err(Refusal::BadRequest("the history does not replay"));
        }
        let _writer = self.writers.lock().map_err(|_| Refusal::Folder)?;
        let _folder_lock = FolderLock::acquire(&self.folder).map_err(|_| Refusal::Folder)?;
        let limits = self.live_token_locked(token, now)?;
        if !network_rule::verify_registration_proof(
            &record.body.founder,
            url,
            &record.body.id,
            token,
            proof,
        ) {
            return Err(Refusal::Forbidden("the registration is not the founder's"));
        }
        record.verify().map_err(Refusal::BadRequest)?;
        if !record.body.relays.iter().any(|relay| relay == url) {
            return Err(Refusal::Forbidden("the record does not name this relay"));
        }
        let id = &record.body.id;
        let exists = !matches!(
            try_open_at(&self.folder, &format!("{id}.json"), libc::O_RDONLY),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound
        );
        if exists
            || self
                .state
                .read()
                .map_err(|_| Refusal::Folder)?
                .networks
                .contains_key(id)
        {
            return Err(Refusal::Conflict);
        }
        if history.history.len() > RELAY_HISTORY_MAX {
            return Err(Refusal::BadRequest("the history is too long"));
        }
        let replayed =
            network_rule::replay(&history.records, &history.history).map_err(|phrase| {
                Refusal::BadRequest(if phrase == "the signer is not accepted here" {
                    phrase
                } else {
                    "the history does not replay"
                })
            })?;
        if replayed.members.len() > limits.members as usize {
            return Err(Refusal::Forbidden("the network is full"));
        }
        let mut network = Network {
            limits: Some(limits),
            members: replayed.members,
            inviters: replayed.inviters,
            held: replayed.held,
            removed: replayed.removed,
            seen: replayed.seen,
            record: Some(record.clone()),
            ..Network::default()
        };
        let bytes = network.bytes(now)?;
        let members = network.members.len();
        self.spend_token_locked(token, now).map_err(token_refusal)?;
        self.write_file(id, &bytes).map_err(|_| Refusal::Folder)?;
        self.replace_data(id, Some(network))?;
        self.sync_folder().map_err(|_| Refusal::Folder)?;
        Ok(members)
    }

    pub fn apply_records(
        &self,
        network: &str,
        records: &[SignedRecord],
        now: u64,
    ) -> Result<(Vec<RecordOutcome>, Vec<iroh::EndpointId>), Refusal> {
        if records.len() > 256 {
            return Err(Refusal::BadRequest("too many records"));
        }
        let prechecked: Vec<_> = records
            .iter()
            .map(|entry| {
                entry.verify().and_then(|()| {
                    if entry.fleet() == network {
                        Ok(())
                    } else {
                        Err("the record is for another fleet")
                    }
                })
            })
            .collect();
        if prechecked.iter().all(Result::is_err) {
            return Ok((
                prechecked
                    .into_iter()
                    .map(|result| RecordOutcome::Refused(result.unwrap_err()))
                    .collect(),
                vec![],
            ));
        }
        {
            let state = self.state.read().map_err(|_| Refusal::Folder)?;
            let data = state
                .data
                .get(network)
                .filter(|data| data.record.is_some())
                .ok_or(Refusal::NotFound)?;
            // Every state-changing verdict needs a member signer when it applies.
            // The first record that could apply must therefore have a member signer
            // before the batch; batches with one still allow introduction chains.
            // Seen records never change state: check_verified answers seen first,
            // and seen only grows.
            if !records.iter().zip(&prechecked).any(|(entry, result)| {
                result.is_ok()
                    && data.takes_from(entry)
                    && !data
                        .seen
                        .contains(&(entry.signer().to_owned(), entry.counter()))
            }) {
                return Ok((
                    prechecked
                        .into_iter()
                        .zip(records)
                        .map(|(result, entry)| {
                            let seen = data
                                .seen
                                .contains(&(entry.signer().to_owned(), entry.counter()));
                            match (result, seen) {
                                (Err(phrase), _) => RecordOutcome::Refused(phrase),
                                (Ok(()), true) => RecordOutcome::Already,
                                (Ok(()), false) => {
                                    RecordOutcome::Refused("the signer is not accepted here")
                                }
                            }
                        })
                        .collect(),
                    vec![],
                ));
            }
        }
        let _writer = self.writers.lock().map_err(|_| Refusal::Folder)?;
        let _folder_lock = FolderLock::acquire(&self.folder).map_err(|_| Refusal::Folder)?;
        let mut data = self.registered(network)?;
        let record = data.record.clone().ok_or(Refusal::NotFound)?;
        let mut outcomes = Vec::with_capacity(records.len());
        let mut changed = false;
        for (entry, precheck) in records.iter().zip(prechecked) {
            if let Err(phrase) = precheck {
                outcomes.push(RecordOutcome::Refused(phrase));
                continue;
            }
            if !data
                .seen
                .contains(&(entry.signer().to_owned(), entry.counter()))
                && !data.takes_from(entry)
            {
                outcomes.push(RecordOutcome::Refused("the signer is not accepted here"));
                continue;
            }
            match network_rule::relay_verdict(
                &record,
                entry,
                &View {
                    network: &data,
                    now,
                },
                true,
            ) {
                Ok(Verdict::Add { .. }) if data.members.len() >= data.limits().members as usize => {
                    outcomes.push(RecordOutcome::Refused("the network is full"));
                }
                Ok(verdict) => {
                    data.apply(entry, verdict, now);
                    changed = true;
                    outcomes.push(RecordOutcome::Applied);
                }
                Err("the record was already seen") => outcomes.push(RecordOutcome::Already),
                Err(phrase) => outcomes.push(RecordOutcome::Refused(phrase)),
            }
        }
        let gone = if changed {
            let bytes = data.bytes(now)?;
            self.write_file(network, &bytes)
                .map_err(|_| Refusal::Folder)?;
            let gone = self.replace_data(network, Some(data))?;
            self.sync_folder()
                .map_err(|_| Refusal::FolderAfterUpdate(gone.clone()))?;
            gone
        } else {
            vec![]
        };
        Ok((outcomes, gone))
    }

    pub fn update_record(
        &self,
        url: &str,
        network: &str,
        record: &FleetRecord,
        now: u64,
    ) -> Result<(bool, Vec<iroh::EndpointId>), Refusal> {
        record.verify().map_err(Refusal::BadRequest)?;
        if record.body.id != network {
            return Err(Refusal::BadRequest("the fleet record is for another fleet"));
        }
        let _writer = self.writers.lock().map_err(|_| Refusal::Folder)?;
        let _folder_lock = FolderLock::acquire(&self.folder).map_err(|_| Refusal::Folder)?;
        let mut data = self.registered(network)?;
        fleet::accept(data.record.as_ref(), record).map_err(Refusal::BadRequest)?;
        let registered = record.body.relays.iter().any(|relay| relay == url);
        let gone = if registered {
            if data.removed.contains(&record.body.founder) {
                return Err(Refusal::BadRequest("the record names a removed computer"));
            }
            if !data.members.contains(&record.body.founder) {
                let limit = data.limits().members as usize;
                // Only a recovery names another founder. The one it replaced is gone or a thief,
                // so on a full relay their place goes to the new one.
                if data.members.len() >= limit
                    && let Some(old) = &data.record
                {
                    data.members.remove(&old.body.founder);
                }
                if data.members.len() >= limit {
                    return Err(Refusal::Forbidden("the network is full"));
                }
                data.members.insert(record.body.founder.clone());
            }
            data.inviters.remove(&record.body.founder);
            if data
                .record
                .as_ref()
                .is_some_and(|old| old.body.founder != record.body.founder)
            {
                data.out.clear();
                data.notices.clear();
                data.out_version = 0;
                data.out_epoch = 0;
                data.out_record = 0;
            }
            data.record = Some(record.clone());
            let bytes = data.bytes(now)?;
            self.write_file(network, &bytes)
                .map_err(|_| Refusal::Folder)?;
            self.replace_data(network, Some(data))?
        } else {
            unlink_at(&self.folder, &format!("{network}.json")).map_err(|_| Refusal::Folder)?;
            self.replace_data(network, None)?
        };
        self.sync_folder()
            .map_err(|_| Refusal::FolderAfterUpdate(gone.clone()))?;
        Ok((registered, gone))
    }

    fn registered(&self, id: &str) -> Result<Network, Refusal> {
        self.state
            .read()
            .map_err(|_| Refusal::Folder)?
            .data
            .get(id)
            .filter(|data| data.record.is_some())
            .cloned()
            .ok_or(Refusal::NotFound)
    }

    fn replace_data(
        &self,
        id: &str,
        data: Option<Network>,
    ) -> Result<Vec<iroh::EndpointId>, Refusal> {
        let members = data
            .as_ref()
            .map(Network::carried)
            .transpose()
            .map_err(|_| Refusal::Folder)?;
        let mut state = self.state.write().map_err(|_| Refusal::Folder)?;
        let before = state.networks.get(id).cloned().unwrap_or_default();
        if let Some(data) = &data {
            state
                .budget(id, data.limits())
                .map_err(|_| Refusal::Folder)?;
        }
        state.replace(id, members);
        if let Some(data) = data {
            state.data.insert(id.into(), data);
        }
        let mut gone: Vec<_> = before
            .into_iter()
            .filter(|key| {
                state
                    .networks
                    .get(id)
                    .is_none_or(|members| !members.contains(key))
            })
            .collect();
        gone.sort();
        Ok(gone)
    }

    fn live_token_locked(&self, token: &str, now: u64) -> Result<Limits, Refusal> {
        if !crate::relay_client::relay_token(token) {
            return Err(Refusal::Forbidden("not a live token"));
        }
        let tokens = self.load_tokens().map_err(|_| Refusal::Folder)?;
        let hash = token_hash(token);
        tokens
            .tokens
            .iter()
            .find(|entry| entry.hash == hash && entry.expires > now)
            .map(|entry| entry.limits.unwrap_or(Limits::DEFAULT))
            .ok_or(Refusal::Forbidden("not a live token"))
    }
}
fn token_refusal(error: String) -> Refusal {
    if error == "not a live token" {
        Refusal::Forbidden("not a live token")
    } else {
        Refusal::Folder
    }
}
