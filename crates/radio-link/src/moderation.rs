//! What a network's moderators sign: a participant taken out of the network, a hidden message, a
//! participant muted in a room, and the undo of one of the last two. This is the record's form and
//! signature; who may sign one, and what is kept, is the store's (`FleetDb::moderate`,
//! `FleetDb::undo_moderation`, `FleetDb::apply_moderation`).
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Separates moderation signatures from all other signed messages.
pub const MODERATION_DOMAIN: &[u8] = b"radio moderation 1\n";
const ROOM_DOMAIN: &[u8] = b"radio moderated room 1\n";
const LINKED_DOMAIN: &[u8] = b"radio linked room secret 1\n";
const SUBJECT_DOMAIN: &[u8] = b"radio linked room subject 1\n";
const MESSAGE_DOMAIN: &[u8] = b"radio hidden message 1\n";
const INVALID: &str = "not a moderation record";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Act {
    /// Takes a participant out of the network.
    Remove { subject: String },
    /// Hides one message of one room, by the number its home gave it, and only while the message
    /// under that number is the one `message` is the `SharedMessage::hash` of. `room` is a
    /// `room_name`.
    Hide {
        room: String,
        seq: u64,
        message: String,
    },
    /// Stops a participant's writes after `after`, the newest message number its signer's computer
    /// had of the room (a `room_name`), or zero when it had none.
    Mute {
        room: String,
        subject: String,
        after: u64,
    },
    /// The same against somebody of the linked network in a room shared with one. The record goes to every
    /// member of the room's own network, so `subject` is their `linked_subject` and not their key.
    MuteLinked {
        room: String,
        subject: String,
        after: u64,
    },
    /// Undoes the hide or the mute whose `ModerationRecord::id` this is, and no other: the two may
    /// arrive in either order, and a later act on the same target still counts.
    Lift { record: String },
}

/// How a record names a room: only current or former participants hold its secret, so an outsider
/// who never participated cannot compute the hash. The home's key distinguishes rooms with the
/// same id.
pub fn room_name(secret: &str, network: &str, home: &str, room: &str) -> String {
    hash(ROOM_DOMAIN, &(secret, network, home, room))
}

/// The secret that the participants from the linked `network` have of a room shared with it, made from the
/// room's own `secret`, which its own network's participants have. The two sides so share one, and the
/// linked one can't try keys of the other until the room's name comes out.
pub fn linked_secret(secret: &str, network: &str) -> String {
    hash(LINKED_DOMAIN, &(secret, network))
}

/// What a mute calls the participant `key` of the linked network, from that network's `linked_secret` of the
/// room and the room's `room_name`. Both sides have the two, and somebody who never was in the room can't try
/// keys until one fits.
pub fn linked_subject(linked: &str, room: &str, key: &str) -> String {
    hash(SUBJECT_DOMAIN, &(linked, room, key))
}

/// A message as each computer that holds its room has it. Only current or former participants
/// hold its secret.
#[derive(Clone, Serialize)]
pub struct SharedMessage<'a> {
    /// The room's secret, known to current and former participants; of a room shared with a linked
    /// network its `linked_secret`, which both sides can have.
    pub secret: &'a str,
    /// The key of the room's home, and the room's id. In a room shared with a linked network the
    /// `room_name` stands for that key, here and as `author`: each side knows the home by another.
    pub home: &'a str,
    pub room: &'a str,
    pub seq: u64,
    /// The key of its author's computer.
    pub author: &'a str,
    pub kind: &'a str,
    /// Milliseconds since the epoch, as the room's home sends it.
    pub sent_at: u64,
    pub body: &'a str,
}

impl SharedMessage<'_> {
    /// Includes the room's secret, so an outsider cannot compute it even knowing the message.
    pub fn hash(&self) -> String {
        hash(MESSAGE_DOMAIN, self)
    }
}

pub(crate) fn hash(domain: &[u8], value: &impl Serialize) -> String {
    let mut bytes = domain.to_vec();
    bytes.extend(serde_json::to_vec(value).expect("text and numbers serialize"));
    data_encoding::HEXLOWER.encode(&Sha256::digest(bytes))
}

/// What comes before the `linked_subject` in a [`Target`]'s name.
pub(crate) const LINKED: &str = "linked:";

/// What an act is done to. A hide's is its message's number alone, so a computer that does not hold
/// the message can still undo it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub(crate) kind: &'static str,
    /// A `room_name`; empty for a removal, which is about the whole network, and for an undo, which
    /// is about a record.
    pub(crate) room: String,
    /// The participant's key, `linked:` and their `linked_subject`, the hidden message's number, or the
    /// undone record's id.
    pub(crate) name: String,
}

impl Target {
    pub fn removal(subject: &str) -> Self {
        Self::new("remove", "", subject)
    }

    pub fn hidden(room: &str, seq: u64) -> Self {
        Self::new("hide", room, seq)
    }

    pub fn mute(room: &str, subject: &str) -> Self {
        Self::new("mute", room, subject)
    }

    /// A mute of somebody of the linked network. No key has the prefix, so whatever hash a signer makes up,
    /// it never stands for a key.
    pub fn linked_mute(room: &str, subject: &str) -> Self {
        Self::new("mute", room, format!("{LINKED}{subject}"))
    }

    fn new(kind: &'static str, room: &str, name: impl ToString) -> Self {
        Self {
            kind,
            room: room.to_owned(),
            name: name.to_string(),
        }
    }
}

impl Act {
    pub fn target(&self) -> Target {
        match self {
            Self::Remove { subject } => Target::removal(subject),
            Self::Hide { room, seq, .. } => Target::hidden(room, *seq),
            Self::Mute { room, subject, .. } => Target::mute(room, subject),
            Self::MuteLinked { room, subject, .. } => Target::linked_mute(room, subject),
            Self::Lift { record } => Target::new("lift", "", record),
        }
    }

    /// The key of the participant it is against; none for a hidden message, an undo, or a mute that names
    /// nobody's key.
    pub(crate) fn subject(&self) -> Option<&str> {
        match self {
            Self::Remove { subject } | Self::Mute { subject, .. } => Some(subject),
            Self::Hide { .. } | Self::MuteLinked { .. } | Self::Lift { .. } => None,
        }
    }

    /// Whether it is against a participant, however it names them. Those are counted and sent apart from
    /// what is done to messages.
    pub(crate) fn of_a_participant(&self) -> bool {
        matches!(self.target().kind, "remove" | "mute")
    }

    fn valid(&self) -> bool {
        use crate::wire::hex64;
        let is_key = |key: &str| crate::fleet::public_key(key).is_some();
        match self {
            Self::Remove { subject } => is_key(subject),
            Self::Hide { room, seq, message } => {
                hex64(room) && (1..=i64::MAX as u64).contains(seq) && hex64(message)
            }
            Self::Mute {
                room,
                subject,
                after,
            } => hex64(room) && is_key(subject) && *after <= i64::MAX as u64,
            Self::MuteLinked {
                room,
                subject,
                after,
            } => hex64(room) && hex64(subject) && *after <= i64::MAX as u64,
            Self::Lift { record } => hex64(record),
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
