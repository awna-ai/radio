//! The participants this computer's person blocked: what they wrote in the network's rooms is left
//! out of `read` and `status` here. It is worked out at each answer, as a mute is, and asked nowhere
//! else, so nothing this computer sends, numbers, signs or refuses depends on it.
use super::*;

const BOTH_OR_NEITHER: &str = "a block needs a computer and whether it is on, or neither";
const PERSONAL: &str = "nobody is blocked in the personal network's rooms";

impl Server {
    /// Lists the participants blocked in a network's rooms, after starting or stopping one if asked.
    /// A network this computer left, or was removed from, still has its rooms to read, so its blocks
    /// can still change.
    pub(super) fn network_participant_block(
        &mut self,
        id: &str,
        computer: Option<&str>,
        on: Option<bool>,
    ) -> Result<Response, String> {
        if self.require_network(id)?.scope == "personal" {
            return Err(PERSONAL.into());
        }
        let change = match (computer, on) {
            (None, None) => None,
            (Some(computer), Some(on)) => {
                computer_id(computer).map_err(|_| moderation_ops::NOT_COMPUTER_KEY)?;
                Some((computer, on))
            }
            _ => return Err(BOTH_OR_NEITHER.into()),
        };
        let mut members = self.network_store(id)?;
        if let Some((computer, on)) = change {
            members.block_participant(computer, on)?;
        }
        Ok(Response {
            blocked: Some(members.blocked_participants()?),
            ..success()
        })
    }
}
