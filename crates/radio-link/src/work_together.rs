use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const WORK_TOGETHER_DOMAIN: &[u8] = b"radio work together 1\n";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkTogetherBody {
    pub network: String,
    pub key: String,
    pub version: u64,
    pub on: bool,
    pub members: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkTogetherRecord {
    pub body: WorkTogetherBody,
    pub signature: String,
}

fn signed_bytes(body: &WorkTogetherBody) -> Vec<u8> {
    let mut bytes = WORK_TOGETHER_DOMAIN.to_vec();
    bytes.extend(serde_json::to_vec(body).expect("work together body serializes"));
    bytes
}

pub fn sign(body: WorkTogetherBody, key: &iroh::SecretKey) -> WorkTogetherRecord {
    WorkTogetherRecord {
        signature: data_encoding::HEXLOWER.encode(&key.sign(&signed_bytes(&body)).to_bytes()),
        body,
    }
}

impl WorkTogetherRecord {
    pub fn verify(&self) -> Result<(), &'static str> {
        const INVALID: &str = "not a work together record";
        let body = &self.body;
        let key = crate::fleet::public_key(&body.key).ok_or(INVALID)?;
        if !crate::wire::hex64(&body.network)
            || body.version == 0
            || body.version > i64::MAX as u64
            || !crate::wire::hex64(&body.members)
            || self.signature.len() != 128
        {
            return Err(INVALID);
        }
        let bytes: [u8; 64] = data_encoding::HEXLOWER
            .decode(self.signature.as_bytes())
            .map_err(|_| INVALID)?
            .try_into()
            .map_err(|_| INVALID)?;
        key.verify(&signed_bytes(body), &iroh::Signature::from_bytes(&bytes))
            .map_err(|_| INVALID)
    }
}

pub fn members_hash(keys: &[String]) -> String {
    let mut keys = keys.to_vec();
    keys.sort();
    let mut hash = Sha256::new();
    for key in keys {
        hash.update(key.as_bytes());
        hash.update(b"\n");
    }
    data_encoding::HEXLOWER.encode(&hash.finalize())
}

#[cfg(test)]
#[path = "work_together_tests.rs"]
mod tests;
