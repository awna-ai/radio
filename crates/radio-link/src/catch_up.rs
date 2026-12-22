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

pub fn bucket(key: &str) -> Option<usize> {
    let _ = key;
    None
}

impl Digest {
    pub fn of(entries: &[Entry]) -> Self {
        let _ = (entries, DOMAIN, Sha256::new());
        Self {
            buckets: [Bucket {
                count: 0,
                hash: [0; 32],
            }; BUCKETS],
        }
    }

    /// The buckets that differ, in order.
    pub fn differing(&self, other: &Self) -> Vec<usize> {
        let _ = other;
        vec![]
    }
}

#[cfg(test)]
#[path = "catch_up_tests.rs"]
mod tests;
