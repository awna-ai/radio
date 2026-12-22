//! What a computer holds of its personal network, compared by key prefix. A computer that missed
//! records asks a neighbour which prefixes differ, then for the signed records it lacks.
use crate::{computer_record::ComputerRecord, membership::SignedRecord};
use sha2::{Digest as _, Sha256};

/// One bucket for each first hex digit of a key.
pub const BUCKETS: usize = 16;
/// The most records in one reply, and the most keys one request names.
pub const RECORDS_MAX: usize = 1024;
/// The most bytes of records in one reply, so it fits a 1 MiB frame.
pub const BYTES_MAX: usize = 768 * 1024;
const DOMAIN: &[u8] = b"radio catch-up digest 1\n";

/// The signed membership record held for a key, named by its signer and counter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Membership {
    Introduced { signer: String, counter: u64 },
    Removed { signer: String, counter: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub key: String,
    pub membership: Option<Membership>,
    /// The version of the computer's own record; 0 when none is held.
    pub version: u64,
    /// Whether that record carries app sections, which a shared computer never takes.
    pub sections: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bucket {
    pub count: u32,
    pub hash: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Digest {
    pub buckets: [Bucket; BUCKETS],
}

/// The records a computer lacks for one key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub key: String,
    pub introduction: bool,
    pub removal: bool,
    pub record: bool,
}

/// Membership records in the order the sender kept them, then computer records.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reply {
    pub membership: Vec<SignedRecord>,
    pub computers: Vec<ComputerRecord>,
}

/// What applying a reply did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CaughtUp {
    pub applied: Vec<crate::fleet_db::Applied>,
    /// Signed records kept for a change this computer already knew.
    pub kept: usize,
    /// The keys whose computer record is newer now.
    pub computers: Vec<String>,
    /// Why each other record was dropped.
    pub dropped: Vec<&'static str>,
}

/// The bucket a key falls in: its first hex digit.
pub fn bucket(key: &str) -> Option<usize> {
    match *key.as_bytes().first()? {
        digit @ b'0'..=b'9' => Some(usize::from(digit - b'0')),
        digit @ b'a'..=b'f' => Some(usize::from(digit - b'a') + 10),
        _ => None,
    }
}

impl Digest {
    /// Hashes each bucket's entries in key order, whatever order they come in.
    pub fn of(entries: &[Entry]) -> Self {
        let mut buckets: [Vec<&Entry>; BUCKETS] = Default::default();
        for entry in entries {
            if let Some(at) = bucket(&entry.key) {
                buckets[at].push(entry);
            }
        }
        Self {
            buckets: buckets.map(|mut entries| {
                entries.sort_by(|a, b| a.key.cmp(&b.key));
                let mut hash = Sha256::new();
                hash.update(DOMAIN);
                for entry in &entries {
                    entry.hash(&mut hash);
                }
                Bucket {
                    count: entries.len() as u32,
                    hash: hash.finalize().into(),
                }
            }),
        }
    }

    /// The buckets that differ, in order.
    pub fn differing(&self, other: &Self) -> Vec<usize> {
        (0..BUCKETS)
            .filter(|&at| self.buckets[at] != other.buckets[at])
            .collect()
    }
}

impl Entry {
    /// Keys are 64 hex digits and every other field has a fixed length for its tag, so no two
    /// lists of entries hash the same bytes.
    fn hash(&self, hash: &mut Sha256) {
        hash.update(self.key.as_bytes());
        match &self.membership {
            None => hash.update([0]),
            Some(Membership::Introduced { signer, counter }) => {
                hash.update([1]);
                hash.update(signer.as_bytes());
                hash.update(counter.to_be_bytes());
            }
            // Two computers can each sign a removal of one key. Either one removes it, so the
            // signer is left out; with it, their buckets would differ for ever.
            Some(Membership::Removed { .. }) => hash.update([2]),
        }
        hash.update(self.version.to_be_bytes());
    }
}

#[cfg(test)]
#[path = "catch_up_tests.rs"]
mod tests;
