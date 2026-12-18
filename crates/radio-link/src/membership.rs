use crate::{computer_record::ComputerRecord, fleet::FleetRecord};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, net::SocketAddr};

pub const CONSENT_DOMAIN: &[u8] = b"radio join consent 1\n";
pub const MEMBERSHIP_DOMAIN: &[u8] = b"radio membership 1\n";
pub const ADDRS_MAX: usize = 2;
pub const COMPUTERS_MAX: usize = 1024;
pub const REMOVED_MAX: usize = 4096;
/// The most chunks a personal join answer may announce: 257 parts hold 263,168 computers, past the 171,000 a fleet is planned for.
pub const JOIN_CHUNKS_MAX: u32 = 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RecordBody {
    Introduction {
        fleet: String,
        inviter: String,
        counter: u64,
        newcomer: String,
        name: String,
        addrs: Vec<SocketAddr>,
        consent: String,
    },
    Removal {
        fleet: String,
        signer: String,
        counter: u64,
        subject: String,
    },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedRecord {
    pub body: RecordBody,
    pub signature: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Known {
    pub key: String,
    pub name: String,
    pub invited_by: Option<String>,
    pub addrs: Vec<SocketAddr>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JoinAnswer {
    pub fleet: FleetRecord,
    pub computers: Vec<Known>,
    pub removed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub records: Vec<ComputerRecord>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub chunks: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JoinChunk {
    pub computers: Vec<Known>,
    pub removed: Vec<String>,
}

pub fn split_join(mut answer: JoinAnswer) -> (JoinAnswer, Vec<JoinChunk>) {
    let mut computers = answer
        .computers
        .split_off(answer.computers.len().min(COMPUTERS_MAX))
        .into_iter();
    let mut removed = answer
        .removed
        .split_off(answer.removed.len().min(REMOVED_MAX))
        .into_iter();
    let mut chunks = Vec::new();
    while computers.len() != 0 || removed.len() != 0 {
        chunks.push(JoinChunk {
            computers: computers.by_ref().take(COMPUTERS_MAX).collect(),
            removed: removed.by_ref().take(REMOVED_MAX).collect(),
        });
    }
    answer.chunks = chunks.len() as u32;
    (answer, chunks)
}

const INVALID: &str = "the join answer is not valid";

pub struct JoinAssembly {
    answer: JoinAnswer,
    computers: HashSet<String>,
    removed: HashSet<String>,
}

impl JoinAssembly {
    pub fn new(first: JoinAnswer) -> Result<Self, &'static str> {
        if first.chunks > JOIN_CHUNKS_MAX {
            return Err(INVALID);
        }
        let mut computers = HashSet::new();
        let mut removed = HashSet::new();
        Self::check(
            &mut computers,
            &mut removed,
            &first.computers,
            &first.removed,
        )?;
        Ok(Self {
            answer: first,
            computers,
            removed,
        })
    }

    fn check(
        computers: &mut HashSet<String>,
        removed: &mut HashSet<String>,
        known: &[Known],
        keys: &[String],
    ) -> Result<(), &'static str> {
        if known.len() > COMPUTERS_MAX || keys.len() > REMOVED_MAX {
            return Err(INVALID);
        }
        for computer in known {
            if removed.contains(&computer.key) || !computers.insert(computer.key.clone()) {
                return Err(INVALID);
            }
        }
        for key in keys {
            if computers.contains(key) || !removed.insert(key.clone()) {
                return Err(INVALID);
            }
        }
        Ok(())
    }

    pub fn left(&self) -> u32 {
        self.answer.chunks
    }

    pub fn push(&mut self, chunk: JoinChunk) -> Result<(), &'static str> {
        if self.left() == 0 || (chunk.computers.is_empty() && chunk.removed.is_empty()) {
            return Err(INVALID);
        }
        Self::check(
            &mut self.computers,
            &mut self.removed,
            &chunk.computers,
            &chunk.removed,
        )?;
        self.answer.computers.extend(chunk.computers);
        self.answer.removed.extend(chunk.removed);
        self.answer.chunks -= 1;
        Ok(())
    }

    pub fn finish(self) -> Result<JoinAnswer, &'static str> {
        if self.left() != 0 {
            return Err(INVALID);
        }
        Ok(self.answer)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "state",
    rename_all = "snake_case",
    deny_unknown_fields,
    from = "NetworkJoinAnswerWire"
)]
// Keep the public answer shape the same as JoinAnswer, without an extra allocation.
#[allow(clippy::large_enum_variant)]
pub enum NetworkJoinAnswer {
    Waiting,
    Admitted { view: JoinAnswer },
}

// A struct variant also rejects extra fields on a waiting answer.
#[derive(Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
#[allow(clippy::large_enum_variant)]
enum NetworkJoinAnswerWire {
    Waiting {},
    Admitted { view: JoinAnswer },
}
impl From<NetworkJoinAnswerWire> for NetworkJoinAnswer {
    fn from(answer: NetworkJoinAnswerWire) -> Self {
        match answer {
            NetworkJoinAnswerWire::Waiting {} => Self::Waiting,
            NetworkJoinAnswerWire::Admitted { view } => Self::Admitted { view },
        }
    }
}

#[derive(Serialize)]
struct ConsentBody<'a> {
    fleet: &'a str,
    inviter: &'a str,
    newcomer: &'a str,
    name: &'a str,
    addrs: Vec<SocketAddr>,
}
fn consent_bytes(
    fleet: &str,
    inviter: &str,
    newcomer: &str,
    name: &str,
    addrs: &[SocketAddr],
) -> Vec<u8> {
    let mut bytes = CONSENT_DOMAIN.to_vec();
    bytes.extend(
        serde_json::to_vec(&ConsentBody {
            fleet,
            inviter,
            newcomer,
            name,
            addrs: addrs.to_vec(),
        })
        .expect("join consent serializes"),
    );
    bytes
}
pub fn consent(
    key: &iroh::SecretKey,
    fleet: &str,
    inviter: &str,
    name: &str,
    addrs: &[SocketAddr],
) -> String {
    data_encoding::HEXLOWER.encode(
        &key.sign(&consent_bytes(
            fleet,
            inviter,
            &key.public().to_string(),
            name,
            addrs,
        ))
        .to_bytes(),
    )
}
pub(crate) fn consent_holds(
    consent: &str,
    fleet: &str,
    inviter: &str,
    newcomer: &str,
    name: &str,
    addrs: &[SocketAddr],
) -> bool {
    let Some(key) = crate::fleet::public_key(newcomer) else {
        return false;
    };
    let Ok(bytes) = data_encoding::HEXLOWER.decode(consent.as_bytes()) else {
        return false;
    };
    let Ok(bytes) = <[u8; 64]>::try_from(bytes) else {
        return false;
    };
    key.verify(
        &consent_bytes(fleet, inviter, newcomer, name, addrs),
        &iroh::Signature::from_bytes(&bytes),
    )
    .is_ok()
}
fn signed_bytes(body: &RecordBody) -> Vec<u8> {
    let mut bytes = MEMBERSHIP_DOMAIN.to_vec();
    bytes.extend(serde_json::to_vec(body).expect("membership body serializes"));
    bytes
}
pub fn sign(body: RecordBody, key: &iroh::SecretKey) -> SignedRecord {
    SignedRecord {
        signature: data_encoding::HEXLOWER.encode(&key.sign(&signed_bytes(&body)).to_bytes()),
        body,
    }
}
impl SignedRecord {
    pub fn verify(&self) -> Result<(), &'static str> {
        const INVALID: &str = "not a membership record";
        let key = crate::fleet::public_key(self.signer()).ok_or(INVALID)?;
        let valid = match &self.body {
            RecordBody::Introduction {
                fleet,
                consent,
                inviter,
                newcomer,
                name,
                addrs,
                ..
            } => {
                crate::fleet::public_key(newcomer).is_some()
                    && newcomer != inviter
                    && crate::wire::member_name(name)
                    && valid_addrs(addrs, true)
                    && consent_holds(consent, fleet, inviter, newcomer, name, addrs)
            }
            RecordBody::Removal { subject, .. } => crate::fleet::public_key(subject).is_some(),
        };
        if !valid
            || !crate::wire::hex64(self.fleet())
            || self.counter() == 0
            || self.signature.len() != 128
        {
            return Err(INVALID);
        }
        let bytes: [u8; 64] = data_encoding::HEXLOWER
            .decode(self.signature.as_bytes())
            .map_err(|_| INVALID)?
            .try_into()
            .map_err(|_| INVALID)?;
        key.verify(
            &signed_bytes(&self.body),
            &iroh::Signature::from_bytes(&bytes),
        )
        .map_err(|_| "the membership record's signature does not verify")
    }
    pub fn signer(&self) -> &str {
        match &self.body {
            RecordBody::Introduction { inviter, .. } => inviter,
            RecordBody::Removal { signer, .. } => signer,
        }
    }
    pub fn counter(&self) -> u64 {
        match self.body {
            RecordBody::Introduction { counter, .. } | RecordBody::Removal { counter, .. } => {
                counter
            }
        }
    }
    pub fn fleet(&self) -> &str {
        match &self.body {
            RecordBody::Introduction { fleet, .. } | RecordBody::Removal { fleet, .. } => fleet,
        }
    }
}
pub(crate) fn valid_addrs(addrs: &[SocketAddr], empty: bool) -> bool {
    (empty && addrs.is_empty())
        || (addrs.len() <= ADDRS_MAX
            && crate::endpoint::usable(addrs).is_ok_and(|canonical| canonical == addrs))
}

impl Known {
    pub(crate) fn valid(&self) -> bool {
        crate::fleet::public_key(&self.key).is_some()
            && crate::wire::member_name(&self.name)
            && self
                .invited_by
                .as_ref()
                .is_none_or(|key| crate::fleet::public_key(key).is_some())
            && valid_addrs(&self.addrs, true)
    }
}

#[cfg(test)]
#[path = "membership_tests.rs"]
mod tests;
