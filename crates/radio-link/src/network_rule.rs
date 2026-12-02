use crate::{
    fleet::FleetRecord,
    membership::{RecordBody, SignedRecord},
};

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

#[cfg(test)]
#[path = "network_rule_tests.rs"]
mod tests;
