//! The highest entry is equally likely to be any entry, so a relay with w of W entries
//! is home to w/W of members; changing one relay only moves members to or from it because the other scores stay fixed.

use crate::fleet::FleetBody;
use sha2::{Digest, Sha256};

pub const HOME_DOMAIN: &[u8] = b"radio relay home 1\n";

pub struct HomeRelays<'a> {
    pub home: &'a str,
    pub fallback: Option<&'a str>,
}

fn score(member: &iroh::PublicKey, url: &str, weight: u16) -> u64 {
    let mut base = Sha256::new();
    base.update(HOME_DOMAIN);
    base.update(member.as_bytes());
    base.update((url.len() as u32).to_be_bytes());
    base.update(url.as_bytes());
    (0..weight)
        .map(|entry| {
            let mut hash = base.clone();
            hash.update(entry.to_be_bytes());
            let bytes = hash.finalize();
            u64::from_be_bytes(bytes[..8].try_into().expect("eight score bytes"))
        })
        .max()
        .unwrap_or(0)
}

fn rank(scored: &mut [(u64, &str)]) {
    scored.sort_unstable_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.as_bytes().cmp(b.1.as_bytes()))
    });
}

/// The member's home relay and fallback; expects a verified record. None when it names no relays.
pub fn home_relays<'a>(member: &iroh::PublicKey, body: &'a FleetBody) -> Option<HomeRelays<'a>> {
    home_relays_of(member, &body.relays, &body.relay_weights)
}

/// Selects using the original record strings; missing weights count as one.
pub fn home_relays_of<'a>(
    member: &iroh::PublicKey,
    relays: &'a [String],
    weights: &[u16],
) -> Option<HomeRelays<'a>> {
    let mut ranked: Vec<_> = relays
        .iter()
        .enumerate()
        .map(|(index, url)| {
            (
                score(member, url, weights.get(index).copied().unwrap_or(1)),
                url.as_str(),
            )
        })
        .collect();
    rank(&mut ranked);
    Some(HomeRelays {
        home: ranked.first()?.1,
        fallback: ranked.get(1).map(|entry| entry.1),
    })
}

#[cfg(test)]
#[path = "home_relay_tests.rs"]
mod tests;
