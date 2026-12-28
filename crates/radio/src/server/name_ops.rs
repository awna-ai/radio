//! The name this computer shows in a network, its vouches for the others' names, and the list an app
//! shows them from. What may be signed, and which vouch counts, is the network store's to say.
use super::*;
use radio_client::{NetworkParticipant, Participant};
use radio_link::{fleet_db::FleetDb, participant::Record};

const PERSONAL: &str = "the personal network's computers go by their own names";
/// The most participants in one answer.
pub(super) const PAGE_MAX: usize = 1000;

/// How many a page holds: what was asked for, or the most.
pub(super) fn page(limit: Option<u32>) -> Result<usize, String> {
    let limit = limit.map_or(PAGE_MAX, |limit| limit as usize);
    if !(1..=PAGE_MAX).contains(&limit) {
        return Err("not a limit".into());
    }
    Ok(limit)
}

impl Server {
    pub(super) fn network_name_set(
        &mut self,
        id: &str,
        name: &str,
        now: f64,
    ) -> Result<Response, String> {
        self.sign_participant(id, None, |db, key| {
            let (record, new) = db.set_participant_name(key, name, now)?;
            Ok(new.then_some(Record::Name(record)))
        })
    }

    /// Without a `name`, takes this computer's vouch back.
    pub(super) fn network_vouch(
        &mut self,
        id: &str,
        computer: &str,
        name: Option<&str>,
        now: f64,
    ) -> Result<Response, String> {
        self.sign_participant(id, Some(computer), |db, key| {
            computer_id(computer).map_err(|_| moderation_ops::NOT_COMPUTER_KEY)?;
            let (record, new) = db.vouch(key, computer, name, now)?;
            Ok(new.then_some(Record::Vouch(record)))
        })
    }

    /// A network this computer left, or was removed from, still has its rooms to read, so who is in
    /// them can still be asked.
    pub(super) fn network_participant_list(
        &mut self,
        id: &str,
        after: Option<&str>,
        limit: Option<u32>,
    ) -> Result<Response, String> {
        if self.require_network(id)?.scope == "personal" {
            return Err(PERSONAL.into());
        }
        let limit = page(limit)?;
        // Every name in the network is compared for the flags, so it is the answer that is a page.
        let mut listed = listed(&self.network_store(id)?)?;
        listed.retain(|one| after.is_none_or(|after| one.computer.as_str() > after));
        listed.truncate(limit);
        Ok(Response {
            network_participants: Some(listed),
            ..success()
        })
    }

    /// Signs one record with this computer's key in the network, hands it on when it is a new one,
    /// and answers whom it is about: `computer`, or this computer itself. One already signed is not
    /// handed over again: that would only use up what the members take from this computer in a minute.
    fn sign_participant(
        &mut self,
        id: &str,
        computer: Option<&str>,
        sign: impl FnOnce(&mut FleetDb, &radio_link::SecretKey) -> Result<Option<Record>, &'static str>,
    ) -> Result<Response, String> {
        if self.require_member_network(id)?.scope == "personal" {
            return Err(PERSONAL.into());
        }
        let (mut db, key) = self.network_store_and_key(id)?;
        let records = Vec::from_iter(sign(&mut db, &key)?);
        self.pass_on(id, records);
        let participant = listed(&db)?.into_iter().find(|one| match computer {
            Some(computer) => one.computer == computer,
            None => one.own,
        });
        Ok(Response {
            network_participant: participant,
            ..success()
        })
    }
}

/// Nobody, once a removal took the network's record and members off this computer.
fn listed(db: &FleetDb) -> Result<Vec<NetworkParticipant>, &'static str> {
    if db.fleet()?.is_none() {
        return Ok(Vec::new());
    }
    let own = db.own_network_key()?;
    let participants = db
        .participants()?
        .into_iter()
        .map(|one| NetworkParticipant {
            own: own.as_ref() == Some(&one.key),
            computer: one.key,
            participant: Participant {
                fingerprint: one.fingerprint,
                same_fingerprint: one.same_fingerprint,
                name: one.name,
                vouched_by: one.vouched_by,
                duplicate_name: one.duplicate_name,
            },
        });
    Ok(participants.collect())
}
