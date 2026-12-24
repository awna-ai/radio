//! What a network's moderators sign: a participant taken out of the network, a hidden message, a
//! participant muted in a room. This is the record's form and signature; who may sign one, and what
//! is kept, is the store's (`FleetDb::moderate`, `FleetDb::apply_moderation`).
use serde::{Deserialize, Serialize};

/// Separates moderation signatures from all other signed messages.
pub const MODERATION_DOMAIN: &[u8] = b"radio moderation 1\n";
const INVALID: &str = "not a moderation record";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Act {
    /// Takes a participant out of the network.
    Remove { subject: String },
    /// Hides one message of one room.
    Hide {
        home: String,
        room: String,
        message: String,
    },
    /// Stops a participant's writes into one room.
    Mute {
        home: String,
        room: String,
        subject: String,
    },
}

/// A room's id is its home's own choice, so an act on a room names the home's key too: another
/// computer's room under the same id is another room.
impl Act {
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Remove { .. } => "remove",
            Self::Hide { .. } => "hide",
            Self::Mute { .. } => "mute",
        }
    }

    /// The key of the room's home; empty for a removal, which is about the whole network.
    pub(crate) fn home(&self) -> &str {
        match self {
            Self::Remove { .. } => "",
            Self::Hide { home, .. } | Self::Mute { home, .. } => home,
        }
    }

    /// The room it is about; empty for a removal.
    pub(crate) fn room(&self) -> &str {
        match self {
            Self::Remove { .. } => "",
            Self::Hide { room, .. } | Self::Mute { room, .. } => room,
        }
    }

    /// The participant's key, or the hidden message's id.
    pub(crate) fn target(&self) -> &str {
        match self {
            Self::Remove { subject } | Self::Mute { subject, .. } => subject,
            Self::Hide { message, .. } => message,
        }
    }

    /// The participant it is against; none for a hidden message.
    pub(crate) fn subject(&self) -> Option<&str> {
        match self {
            Self::Remove { subject } | Self::Mute { subject, .. } => Some(subject),
            Self::Hide { .. } => None,
        }
    }

    fn valid(&self) -> bool {
        let is_key = |key: &str| crate::fleet::public_key(key).is_some();
        match self {
            Self::Remove { subject } => is_key(subject),
            Self::Hide {
                home,
                room,
                message,
            } => is_key(home) && crate::wire::room_id(room) && crate::wire::message_id(message),
            Self::Mute {
                home,
                room,
                subject,
            } => is_key(home) && crate::wire::room_id(room) && is_key(subject),
        }
    }
}

/// It carries no time: a signer can write any, so nothing may rely on one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModerationBody {
    pub network: String,
    pub signer: String,
    pub act: Act,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModerationRecord {
    pub body: ModerationBody,
    pub signature: String,
}

fn signed_bytes(body: &ModerationBody) -> Vec<u8> {
    let mut bytes = MODERATION_DOMAIN.to_vec();
    bytes.extend(serde_json::to_vec(body).expect("moderation body serializes"));
    bytes
}

pub fn sign(body: ModerationBody, key: &iroh::SecretKey) -> ModerationRecord {
    ModerationRecord {
        signature: data_encoding::HEXLOWER.encode(&key.sign(&signed_bytes(&body)).to_bytes()),
        body,
    }
}

impl ModerationRecord {
    /// Checks the form and the signature, not whether the signer may moderate.
    pub fn verify(&self) -> Result<(), &'static str> {
        let body = &self.body;
        let signer = crate::fleet::public_key(&body.signer).ok_or(INVALID)?;
        if !crate::wire::hex64(&body.network) || !body.act.valid() || self.signature.len() != 128 {
            return Err(INVALID);
        }
        let bytes: [u8; 64] = data_encoding::HEXLOWER
            .decode(self.signature.as_bytes())
            .map_err(|_| INVALID)?
            .try_into()
            .map_err(|_| INVALID)?;
        signer
            .verify(&signed_bytes(body), &iroh::Signature::from_bytes(&bytes))
            .map_err(|_| INVALID)
    }
}

#[cfg(test)]
#[path = "moderation_tests.rs"]
mod tests;
