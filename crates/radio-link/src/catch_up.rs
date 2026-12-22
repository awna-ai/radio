//! What a computer holds of its personal network, compared by key prefix. A computer that missed
//! records asks a neighbour which prefixes differ, then for the signed records it lacks.
use crate::{
    computer_record::ComputerRecord,
    membership::{RecordBody, SignedRecord},
    wire,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::{HashMap, HashSet};

/// One bucket for each first hex digit of a key.
pub const BUCKETS: usize = 16;
/// The most records in one reply, and the most keys one request names.
pub const RECORDS_MAX: usize = 1024;
/// The most bytes of records in one reply, so it fits a 1 MiB frame.
pub const BYTES_MAX: usize = 768 * 1024;
/// The most entries in one page of a computer's list, so it fits a 1 MiB frame.
pub const ENTRIES_PAGE: usize = 2048;
/// The most keys one link request names, so it fits a 64 KiB frame.
pub const WANTED_PAGE: usize = 256;
const DOMAIN: &[u8] = b"radio catch-up digest 1\n";

/// The signed membership record held for a key, named by its signer and counter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Membership {
    Introduced { signer: String, counter: u64 },
    Removed { signer: String, counter: u64 },
}

impl Membership {
    pub fn signer(&self) -> &str {
        match self {
            Self::Introduced { signer, .. } | Self::Removed { signer, .. } => signer,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub membership: Option<Membership>,
    /// The version of the computer's own record; 0 when none is held.
    pub version: u64,
    /// Whether that record carries app sections, which a shared computer never takes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sections: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bucket {
    pub count: u32,
    #[serde(with = "hash_hex")]
    pub hash: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Digest {
    pub buckets: [Bucket; BUCKETS],
}

/// A bucket where two computers differ, and how many entries the answering one has in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Differing {
    pub bucket: u8,
    pub count: u32,
}

/// The records a computer lacks for one key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wanted {
    pub key: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub introduction: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removal: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub record: bool,
}

/// Membership records in the order the sender kept them, then computer records.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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

    /// The buckets that differ from `theirs`, with this computer's count for each.
    pub fn against(&self, theirs: &Self) -> Vec<Differing> {
        self.differing(theirs)
            .into_iter()
            .map(|at| Differing {
                bucket: at as u8,
                count: self.buckets[at].count,
            })
            .collect()
    }
}

/// The entries in `buckets` whose keys come after `after`, at most `ENTRIES_PAGE`. `entries` is in
/// key order. There may be more after a full page.
pub fn page(mut entries: Vec<Entry>, buckets: &[u8], after: Option<&str>) -> Vec<Entry> {
    entries.retain(|entry| {
        in_buckets(&entry.key, buckets) && after.is_none_or(|after| entry.key.as_str() > after)
    });
    entries.truncate(ENTRIES_PAGE);
    entries
}

fn in_buckets(key: &str, buckets: &[u8]) -> bool {
    bucket(key).is_some_and(|at| buckets.contains(&(at as u8)))
}

/// Whether these name at least one bucket, each once and in order.
pub fn valid_buckets(buckets: &[u8]) -> bool {
    !buckets.is_empty()
        && buckets.iter().all(|&at| usize::from(at) < BUCKETS)
        && buckets.is_sorted_by(|a, b| a < b)
}

pub fn valid_differing(differing: &[Differing]) -> bool {
    differing
        .iter()
        .all(|one| usize::from(one.bucket) < BUCKETS)
        && differing.is_sorted_by(|a, b| a.bucket < b.bucket)
}

/// Whether a page answers a request for `buckets` after `after`: keys in order and in those
/// buckets, no more than a page, and every signer a key.
pub fn valid_page(entries: &[Entry], buckets: &[u8], after: Option<&str>) -> bool {
    entries.len() <= ENTRIES_PAGE
        && entries.is_sorted_by(|a, b| a.key < b.key)
        && entries.iter().all(|entry| {
            wire::hex64(&entry.key)
                && in_buckets(&entry.key, buckets)
                && after.is_none_or(|after| entry.key.as_str() > after)
                && entry
                    .membership
                    .as_ref()
                    .is_none_or(|membership| wire::hex64(membership.signer()))
        })
}

pub fn valid_wanted(wanted: &[Wanted]) -> bool {
    (1..=WANTED_PAGE).contains(&wanted.len()) && wanted.iter().all(|one| wire::hex64(&one.key))
}

impl Reply {
    /// Leaves out every record `wanted` did not ask for and every repeat, so a peer can't add its
    /// own choice, except the removal of a computer whose introduction was asked for. At most two
    /// membership records and a computer record are left for each key.
    pub fn only(mut self, wanted: &[Wanted]) -> Self {
        let mut introductions = HashSet::new();
        let mut removals = HashSet::new();
        let mut computers = HashSet::new();
        for one in wanted {
            let key = one.key.as_str();
            if one.introduction {
                introductions.insert(key);
            }
            // The peer may have removed the computer since it listed the introduction.
            if one.introduction || one.removal {
                removals.insert(key);
            }
            if one.record {
                computers.insert(key);
            }
        }
        self.membership.retain(|record| match &record.body {
            RecordBody::Introduction { newcomer, .. } => introductions.remove(newcomer.as_str()),
            RecordBody::Removal { subject, .. } => removals.remove(subject.as_str()),
        });
        self.computers
            .retain(|record| computers.remove(record.body.key.as_str()));
        self
    }

    /// The same records in the same order, about `size` at a time. A part goes on past `size` to
    /// a removal whose introduction is in it: between two parts the link serves other computers,
    /// and the removed one must not be let in there.
    pub fn parts(&self, size: usize) -> impl Iterator<Item = Self> {
        let removed: HashMap<&str, usize> = self
            .membership
            .iter()
            .enumerate()
            .filter_map(|(at, record)| match &record.body {
                RecordBody::Removal { subject, .. } => Some((subject.as_str(), at)),
                RecordBody::Introduction { .. } => None,
            })
            .collect();
        let mut membership = Vec::new();
        let (mut start, mut until) = (0, 0);
        for (at, record) in self.membership.iter().enumerate() {
            if let RecordBody::Introduction { newcomer, .. } = &record.body {
                until = until.max(removed.get(newcomer.as_str()).copied().unwrap_or(0));
            }
            let last = at + 1 == self.membership.len();
            if last || (at + 1 - start >= size && at >= until) {
                membership.push(Self {
                    membership: self.membership[start..=at].to_vec(),
                    computers: Vec::new(),
                });
                start = at + 1;
            }
        }
        membership
            .into_iter()
            .chain(self.computers.chunks(size).map(|records| Self {
                membership: Vec::new(),
                computers: records.to_vec(),
            }))
    }
}

mod hash_hex {
    use data_encoding::HEXLOWER;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(hash: &[u8; 32], to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&HEXLOWER.encode(hash))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<[u8; 32], D::Error> {
        HEXLOWER
            .decode(String::deserialize(from)?.as_bytes())
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(|| D::Error::custom("not a hash"))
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
