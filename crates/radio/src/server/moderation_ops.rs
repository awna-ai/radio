use super::mutes::ModeratedRoom;
use super::*;
use radio_client::{Moderation, ModerationAct};
use radio_link::{
    fleet_db::FleetDb,
    moderation::{Act, Target},
};

const NO_SUCH_ROOM: &str = "no such room";
const NO_SUCH_MESSAGE: &str = "no such message";
pub(super) const NOT_COMPUTER_KEY: &str = "not a computer key";
const NOT_ITS_NETWORK: &str = "a shared room is moderated only on the network it belongs to, by a computer that has it through that one";
const NOBODY_THERE: &str = "that computer is not a member of this network, nor in that room";
const SECRET_MISSING: &str = "the room's home has not sent this computer the room's secret yet";

impl Server {
    /// Signs a moderator's act, or its undo, with this computer's key in the network, keeps it and
    /// passes it on. It leaves the network's own record as it is, so a relay change under way does
    /// not refuse it.
    pub(super) fn network_moderate(
        &mut self,
        id: &str,
        act: &ModerationAct,
        undo: bool,
    ) -> Result<Response, String> {
        let network = self.require_member_network(id)?;
        if network.scope == "personal" {
            return Err("the personal network has no moderators".into());
        }
        let (mut db, key) = self.network_store_and_key(id)?;
        let own = key.public().to_string();
        let target = self.moderation_target(id, &db, &own, act)?;
        let records = if undo {
            db.undo_moderation(&key, &target)?
        } else {
            let act = self.moderation_act(id, &db, &own, act)?;
            let known = db.moderation_signed(&own, &act)?;
            let record = db.moderate(&key, act)?;
            // Handing over again what was already signed would only use up what the members take
            // from this computer in a minute.
            Vec::from_iter((known.as_ref() != Some(&record)).then_some(record))
        };
        if !undo
            && matches!(act, ModerationAct::Remove { .. })
            && let Some(node) = self
                .network_links
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .node(id)
        {
            node.refresh_membership();
        }
        self.pass_on(id, records);
        let standing = db.moderation_standing(&target)? as u64;
        Ok(Response {
            moderation: Some(Moderation { standing }),
            ..success()
        })
    }

    fn moderation_target(
        &self,
        network: &str,
        members: &FleetDb,
        own: &str,
        act: &ModerationAct,
    ) -> Result<Target, String> {
        if let ModerationAct::Remove { computer } | ModerationAct::Mute { computer, .. } = act {
            computer_id(computer).map_err(|_| NOT_COMPUTER_KEY)?;
        }
        Ok(match act {
            ModerationAct::Remove { computer } => Target::removal(computer),
            ModerationAct::Hide { room, seq } => {
                Target::hidden(&self.moderated_room(network, own, room)?.name, *seq)
            }
            ModerationAct::Mute { room, computer } => {
                let moderated = self.moderated_room(network, own, room)?;
                match moderated.linked_subject(members, computer)? {
                    Some(subject) => Target::linked_mute(&moderated.name, &subject),
                    None => Target::mute(&moderated.name, computer),
                }
            }
        })
    }

    /// The act as it is signed. A hide needs the message itself, whose hash it carries.
    fn moderation_act(
        &self,
        network: &str,
        members: &FleetDb,
        own: &str,
        act: &ModerationAct,
    ) -> Result<Act, String> {
        Ok(match act {
            ModerationAct::Remove { computer } => Act::Remove {
                subject: computer.clone(),
            },
            ModerationAct::Hide { room, seq } => {
                let moderated = self.moderated_room(network, own, room)?;
                let held = self
                    .store
                    .numbered(network, own, room, *seq)?
                    .ok_or(NO_SUCH_MESSAGE)?;
                if self.store.is_cached(room)?
                    && self
                        .store
                        .since(room, seq.saturating_sub(1), 1)?
                        .first()
                        .is_some_and(|message| message.seq == *seq && hides::is_stand_in(message))
                {
                    return Err("this computer only has that message as hidden".into());
                }
                let message = hides::message_hash(&moderated, room, *seq, &held);
                Act::Hide {
                    room: moderated.name,
                    seq: *seq,
                    message,
                }
            }
            ModerationAct::Mute { room, computer } => {
                let moderated = self.moderated_room(network, own, room)?;
                let after = self.store.last_number(room)?;
                // The record goes to every member of the network, so it doesn't tell them the key of
                // somebody of the linked one.
                match moderated.linked_subject(members, computer)? {
                    Some(_) if !self.store.everyone(room)?.contains(computer) => {
                        return Err(NOBODY_THERE.into());
                    }
                    Some(subject) => Act::MuteLinked {
                        room: moderated.name,
                        subject,
                        after,
                    },
                    None => Act::Mute {
                        room: moderated.name,
                        subject: computer.clone(),
                        after,
                    },
                }
            }
        })
    }

    fn moderated_room(
        &self,
        network: &str,
        own: &str,
        room: &str,
    ) -> Result<ModeratedRoom, String> {
        let home = self.store.room_home(network, own, room)?;
        let shared = self.store.shared_with(room)?;
        if let Some((other, theirs)) = &shared
            && (other == network || home.is_some() && *theirs)
        {
            return Err(NOT_ITS_NETWORK.into());
        }
        let home = home.ok_or(NO_SUCH_ROOM)?;
        let secret = self
            .store
            .room_secret(network, room)?
            .ok_or(SECRET_MISSING)?;
        let other = shared.map(|(other, _)| other);
        Ok(ModeratedRoom::new(
            network,
            &home,
            room,
            secret,
            other.as_deref(),
        ))
    }
}
