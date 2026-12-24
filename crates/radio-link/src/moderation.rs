//! What a network's moderators sign: a participant taken out of the network, a hidden message, a
//! participant muted in a room, and the undo of one of the last two. This is the record's form and
//! signature; who may sign one, and what is kept, is the store's (`FleetDb::moderate`,
//! `FleetDb::undo_moderation`, `FleetDb::apply_moderation`).
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Separates moderation signatures from all other signed messages.
pub const MODERATION_DOMAIN: &[u8] = b"radio moderation 1\n";
const INVALID: &str = "not a moderation record";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Act {
    /// Takes a participant out of the network.
    Remove { subject: String },
    /// Hides one message of one room, by the number its home gave it: the only name for it that
    /// reaches the other computers. It says nothing about what the message holds.
    Hide {
        home: String,
        room: String,
        seq: u64,
    },
    /// Stops a participant's writes into one room.
    Mute {
        home: String,
        room: String,
        subject: String,
    },
    /// Undoes the hide or the mute whose `ModerationRecord::id` this is, and no other: the two may
    /// arrive in either order, and a later act on the same target still counts.
    Lift { record: String },
}

/// A room's id is its home's own choice, so an act on a room names the home's key too: another
/// computer's room under the same id is another room.
impl Act {
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Remove { .. } => "remove",
            Self::Hide { .. } => "hide",
            Self::Mute { .. } => "mute",
            Self::Lift { .. } => "lift",
        }
    }

    /// The key of the room's home; empty for a removal, which is about the whole network, and for
    /// an undo, which is about a record.
    pub(crate) fn home(&self) -> &str {
        match self {
            Self::Remove { .. } | Self::Lift { .. } => "",
            Self::Hide { home, .. } | Self::Mute { home, .. } => home,
        }
    }

    /// The room it is about; empty where `home` is.
    pub(crate) fn room(&self) -> &str {
        match self {
            Self::Remove { .. } | Self::Lift { .. } => "",
            Self::Hide { room, .. } | Self::Mute { room, .. } => room,
        }
    }

    /// The participant's key, the hidden message's number, or the undone record's id.
    pub(crate) fn target(&self) -> String {
        match self {
            Self::Remove { subject } | Self::Mute { subject, .. } => subject.clone(),
            Self::Hide { seq, .. } => seq.to_string(),
            Self::Lift { record } => record.clone(),
        }
    }

    /// The participant it is against; none for a hidden message or an undo.
    pub(crate) fn subject(&self) -> Option<&str> {
        match self {
            Self::Remove { subject } | Self::Mute { subject, .. } => Some(subject),
            Self::Hide { .. } | Self::Lift { .. } => None,
        }
    }

    fn valid(&self) -> bool {
        let is_key = |key: &str| crate::fleet::public_key(key).is_some();
        match self {
            Self::Remove { subject } => is_key(subject),
            Self::Hide { home, room, seq } => {
                is_key(home) && crate::wire::room_id(room) && (1..=i64::MAX as u64).contains(seq)
            }
            Self::Mute {
                home,
                room,
                subject,
            } => is_key(home) && crate::wire::room_id(room) && is_key(subject),
            Self::Lift { record } => crate::wire::hex64(record),
        }
    }
}

/// It carries no time: a signer can write any, so nothing may rely on one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModerationBody {
    pub network: String,
    pub signer: String,
    /// 32 random lowercase hex digits, so the same act signed again is another record.
    pub nonce: String,
    pub act: Act,
}

impl ModerationBody {
    /// An act by `signer` in `network`, with a nonce of its own.
    pub(crate) fn new(network: String, signer: String, act: Act) -> Result<Self, &'static str> {
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(|_| "the moderation record could not be made")?;
        Ok(Self {
            network,
            signer,
            nonce: data_encoding::HEXLOWER.encode(&nonce),
            act,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModerationRecord {
    pub body: ModerationBody,
    pub signature: String,
}

/// The most records in one `Page`, so it fits a 1 MiB frame.
pub const PAGE_MAX: usize = 1024;

/// Records in the order one computer kept them. The order is that computer's own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub records: Vec<ModerationRecord>,
    /// What to ask for the next page with: the place of the last record here.
    pub through: u64,
    /// Whether that computer kept more after it.
    pub more: bool,
}

impl Page {
    /// Whether an asker takes it: no longer than an honest page, and never empty with more to come.
    pub(crate) fn valid(&self) -> bool {
        self.records.len() <= PAGE_MAX && !(self.more && self.records.is_empty())
    }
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
    /// What an undo names it by: the SHA-256 of what was signed, in lowercase hex.
    pub fn id(&self) -> String {
        data_encoding::HEXLOWER.encode(&Sha256::digest(signed_bytes(&self.body)))
    }

    /// Checks the form and the signature, not whether the signer may moderate.
    pub fn verify(&self) -> Result<(), &'static str> {
        let body = &self.body;
        let signer = crate::fleet::public_key(&body.signer).ok_or(INVALID)?;
        if !crate::wire::hex64(&body.network)
            || !crate::wire::message_id(&body.nonce)
            || !body.act.valid()
            || self.signature.len() != 128
        {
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
