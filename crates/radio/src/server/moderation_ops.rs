use super::mutes::ModeratedRoom;
use super::*;
use radio_client::{Moderation, ModerationAct};
use radio_link::moderation::{Act, Target};

const NO_SUCH_ROOM: &str = "no such room";
const NO_SUCH_MESSAGE: &str = "no such message";
pub(super) const NOT_COMPUTER_KEY: &str = "not a computer key";
const SHARED_ROOM: &str = "a room shared with a linked network can't be moderated yet";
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
        let target = self.moderation_target(id, &own, act)?;
        let records = if undo {
            db.undo_moderation(&key, &target)?
        } else {
            let act = self.moderation_act(id, &own, act)?;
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
                Target::mute(&self.moderated_room(network, own, room)?.name, computer)
            }
        })
    }

    /// The act as it is signed. A hide needs the message itself, whose hash it carries.
    fn moderation_act(&self, network: &str, own: &str, act: &ModerationAct) -> Result<Act, String> {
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
                let message = hides::message_hash(&moderated.secret, room, *seq, &held);
                Act::Hide {
                    room: moderated.name,
                    seq: *seq,
                    message,
                }
            }
            ModerationAct::Mute { room, computer } => Act::Mute {
                room: self.moderated_room(network, own, room)?.name,
                subject: computer.clone(),
                after: self.store.last_number(room)?,
            },
        })
    }

    fn moderated_room(
        &self,
        network: &str,
        own: &str,
        room: &str,
    ) -> Result<ModeratedRoom, String> {
        let home = self
            .store
            .room_home(network, own, room)?
            .ok_or(NO_SUCH_ROOM)?;
        // The record would go to every member of the room's network, and name the linked one's by key.
        let row = self.store.room(room)?;
        if row.is_some_and(|row| row.shared_with.is_some()) {
            return Err(SHARED_ROOM.into());
        }
        let secret = self
            .store
            .room_secret(network, room)?
            .ok_or(SECRET_MISSING)?;
        Ok(ModeratedRoom::new(network, &home, room, secret))
    }
}
