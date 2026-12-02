use std::collections::{BTreeMap, BTreeSet};

use crate::{
    fleet::FleetRecord,
    membership::{RecordBody, SignedRecord},
};

/// Separates relay registration signatures from all other signed messages.
pub const REGISTRATION_DOMAIN: &[u8] = b"radio relay registration 1\n";

fn registration_bytes(url: &str, network: &str, token: &str) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let hash = data_encoding::HEXLOWER.encode(&Sha256::digest(token.as_bytes()));
    let mut bytes = REGISTRATION_DOMAIN.to_vec();
    bytes.extend_from_slice(format!("{url}\n{network}\n{hash}").as_bytes());
    bytes
}

/// The founder authorizes this network on this relay using this token.
pub fn registration_proof(
    founder: &iroh::SecretKey,
    url: &str,
    network: &str,
    token: &str,
) -> String {
    data_encoding::HEXLOWER.encode(
        &founder
            .sign(&registration_bytes(url, network, token))
            .to_bytes(),
    )
}

pub fn verify_registration_proof(
    founder: &str,
    url: &str,
    network: &str,
    token: &str,
    proof: &str,
) -> bool {
    let Some(key) = crate::fleet::public_key(founder) else {
        return false;
    };
    if proof.len() != 128 {
        return false;
    }
    let Ok(bytes) = data_encoding::HEXLOWER.decode(proof.as_bytes()) else {
        return false;
    };
    let Ok(bytes) = <[u8; 64]>::try_from(bytes) else {
        return false;
    };
    key.verify(
        &registration_bytes(url, network, token),
        &iroh::Signature::from_bytes(&bytes),
    )
    .is_ok()
}

pub const ADMISSIONS_PER_HOUR: u64 = 1_000;
pub const HELD_PER_SIGNER: u64 = 64;
pub const HELD_MAX: u64 = 1_024;
pub const REMOVE_AUTH: &str = "only its inviter or the founding member removes a computer";

pub trait NetworkView {
    /// (signer, counter) was already applied here.
    fn seen(&self, signer: &str, counter: u64) -> Result<bool, &'static str>;
    /// The key was removed or left. Nothing lifts a tombstone.
    fn removed(&self, key: &str) -> Result<bool, &'static str>;
    /// `Some(inviter)` for an accepted member; `Some(None)` has no recorded inviter.
    /// `None` means the key is not accepted here.
    fn member(&self, key: &str) -> Result<Option<Option<String>>, &'static str>;
    /// This computer's local block; a relay answers false.
    fn blocked(&self, key: &str) -> Result<bool, &'static str>;
    /// Introductions within the last hour; registration replay is exempt.
    fn admissions_last_hour(&self, signer: &str) -> Result<u64, &'static str>;
    /// A held removal signed by the subject or its inviter.
    fn held_for(&self, subject: &str, inviter: &str) -> Result<Option<String>, &'static str>;
    fn held_from(&self, signer: &str) -> Result<u64, &'static str>;
    fn held_total(&self) -> Result<u64, &'static str>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Accept a newcomer introduced by its inviter.
    Add { newcomer: String, inviter: String },
    /// A held removal wins over this introduction and tombstones the newcomer.
    HeldRemoval { newcomer: String, signer: String },
    /// Remove and tombstone an accepted member.
    Remove { subject: String, signer: String },
    /// The founder tombstones a key that is not a member here.
    Tombstone { subject: String, signer: String },
    /// Hold a removal until an introduction proves the signer was the inviter.
    Hold { signer: String, subject: String },
}

/// Checks the network membership rule without changing the caller's state.
pub fn check(
    fleet: &FleetRecord,
    record: &SignedRecord,
    view: &impl NetworkView,
) -> Result<Verdict, &'static str> {
    record.verify()?;
    check_verified(fleet, record, view)
}

/// Checks the membership rule after the caller has verified the record's signature.
pub fn check_verified(
    fleet: &FleetRecord,
    record: &SignedRecord,
    view: &impl NetworkView,
) -> Result<Verdict, &'static str> {
    if record.fleet() != fleet.body.id {
        return Err("the record is for another fleet");
    }
    if view.seen(record.signer(), record.counter())? {
        return Err("the record was already seen");
    }
    match &record.body {
        RecordBody::Introduction {
            inviter,
            newcomer,
            addrs,
            ..
        } => {
            if inviter != &fleet.body.founder && !fleet.body.admitters.contains(inviter) {
                return Err("only the founder or an admitter introduces a computer to a network");
            }
            if view.member(inviter)?.is_none() {
                return Err("the inviter is not accepted here");
            }
            if view.admissions_last_hour(inviter)? >= ADMISSIONS_PER_HOUR {
                return Err("too many admissions from that computer this hour");
            }
            if !addrs.is_empty() {
                return Err("a network join carries no address");
            }
            if view.removed(newcomer)? || view.member(newcomer)?.is_some() {
                return Err("the computer is already known");
            }
            if let Some(signer) = view.held_for(newcomer, inviter)? {
                return Ok(Verdict::HeldRemoval {
                    newcomer: newcomer.clone(),
                    signer,
                });
            }
            Ok(Verdict::Add {
                newcomer: newcomer.clone(),
                inviter: inviter.clone(),
            })
        }
        RecordBody::Removal {
            signer, subject, ..
        } => {
            if view.removed(subject)? {
                return Err("the computer was already removed");
            }
            let founder = &fleet.body.founder;
            let leaving = signer == subject;
            if !leaving
                && ((signer != founder && !fleet.body.admitters.contains(signer))
                    || view.removed(signer)?
                    || (signer != founder && view.member(signer)?.is_none()))
            {
                return Err(REMOVE_AUTH);
            }
            let founder_ok =
                signer == founder && !view.removed(founder)? && !view.blocked(founder)?;
            if !leaving && !founder_ok && view.member(signer)?.is_none() {
                return Err("the signer is not accepted here");
            }
            if let Some(inviter) = view.member(subject)? {
                if !leaving && !founder_ok && inviter.as_deref() != Some(signer) {
                    return Err(REMOVE_AUTH);
                }
                return Ok(Verdict::Remove {
                    subject: subject.clone(),
                    signer: signer.clone(),
                });
            }
            if !leaving && founder_ok {
                return Ok(Verdict::Tombstone {
                    subject: subject.clone(),
                    signer: signer.clone(),
                });
            }
            if view.held_from(signer)? >= HELD_PER_SIGNER {
                return Err("too many held removals from that computer");
            }
            if view.held_total()? >= HELD_MAX {
                return Err("too many held removals");
            }
            Ok(Verdict::Hold {
                signer: signer.clone(),
                subject: subject.clone(),
            })
        }
    }
}

/// The membership state produced by registration replay.
#[derive(Debug, Default)]
pub struct Replayed {
    pub members: BTreeSet<String>,
    pub inviters: BTreeMap<String, String>,
    pub held: BTreeSet<(String, String)>,
    pub removed: BTreeSet<String>,
    pub seen: BTreeSet<(String, u64)>,
}

/// The network record current when this membership record was applied.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryEntry {
    pub under: usize,
    pub record: SignedRecord,
}

/// The stored network chain and its ordered membership history.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayHistory {
    pub records: Vec<FleetRecord>,
    pub history: Vec<HistoryEntry>,
}

pub const FLEET_RECORDS_MAX: usize = 1_024;

/// Verifies every link, including links without membership changes.
pub fn check_chain(records: &[FleetRecord]) -> Result<(), &'static str> {
    if records.is_empty() || records.len() > FLEET_RECORDS_MAX {
        return Err("the history does not replay");
    }
    let mut previous = None;
    for record in records {
        crate::fleet::accept(previous, record)?;
        previous = Some(record);
    }
    Ok(())
}

fn advance(
    state: &mut Replayed,
    previous: &FleetRecord,
    next: &FleetRecord,
) -> Result<(), &'static str> {
    if previous.body.founder != next.body.founder {
        let founder = &next.body.founder;
        if state.removed.contains(founder) {
            return Err("the history does not replay");
        }
        state.members.insert(founder.clone());
        state.inviters.remove(founder);
    }
    Ok(())
}

/// Replays each membership record under the network record current at application.
pub fn replay(records: &[FleetRecord], history: &[HistoryEntry]) -> Result<Replayed, &'static str> {
    check_chain(records)?;
    let mut state = Replayed {
        members: BTreeSet::from([records[0].body.founder.clone()]),
        ..Replayed::default()
    };
    let mut current = 0;
    for tagged in history {
        if tagged.under >= records.len() || tagged.under < current {
            return Err("the history does not replay");
        }
        while current < tagged.under {
            advance(&mut state, &records[current], &records[current + 1])?;
            current += 1;
        }
        let record = &records[current];
        let entry = &tagged.record;
        let verdict = relay_verdict(
            record,
            entry,
            &ReplayView {
                network: &state,
                founder: &record.body.founder,
            },
            false,
        )?;
        match verdict {
            Verdict::Add { newcomer, inviter } => {
                state.members.insert(newcomer.clone());
                state.inviters.insert(newcomer, inviter.clone());
            }
            Verdict::HeldRemoval {
                newcomer: subject, ..
            }
            | Verdict::Remove { subject, .. }
            | Verdict::Tombstone { subject, .. } => {
                state.members.retain(|key| key != &subject);
                state.inviters.remove(&subject);
                state.held.retain(|(_, key)| key != &subject);
                state.removed.insert(subject);
            }
            Verdict::Hold { signer, subject } => {
                state.held.insert((signer, subject));
            }
        }
        state
            .seen
            .insert((entry.signer().to_owned(), entry.counter()));
    }
    while current + 1 < records.len() {
        advance(&mut state, &records[current], &records[current + 1])?;
        current += 1;
    }
    Ok(state)
}

struct ReplayView<'a> {
    network: &'a Replayed,
    founder: &'a str,
}
impl NetworkView for ReplayView<'_> {
    fn seen(&self, signer: &str, counter: u64) -> Result<bool, &'static str> {
        Ok(self.network.seen.contains(&(signer.into(), counter)))
    }
    fn removed(&self, key: &str) -> Result<bool, &'static str> {
        Ok(self.network.removed.contains(key))
    }
    fn member(&self, key: &str) -> Result<Option<Option<String>>, &'static str> {
        Ok(self.network.members.contains(key).then(|| {
            if self.founder == key {
                None
            } else {
                self.network.inviters.get(key).cloned()
            }
        }))
    }
    fn blocked(&self, _key: &str) -> Result<bool, &'static str> {
        Ok(false)
    }
    fn admissions_last_hour(&self, _signer: &str) -> Result<u64, &'static str> {
        Ok(0)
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

/// Checks the relay membership rule, refusing a hold from a stranger.
pub fn relay_verdict(
    record: &FleetRecord,
    entry: &SignedRecord,
    view: &impl NetworkView,
    verified: bool,
) -> Result<Verdict, &'static str> {
    let verdict = if verified {
        check_verified(record, entry, view)
    } else {
        check(record, entry, view)
    }?;
    if let Verdict::Hold { signer, .. } = &verdict
        && view.member(signer)?.is_none()
    {
        return Err("the signer is not accepted here");
    }
    Ok(verdict)
}

#[cfg(test)]
#[path = "network_rule_tests.rs"]
mod tests;
