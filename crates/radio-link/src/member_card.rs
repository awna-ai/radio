//! A member of one network, as the networks linked with it know them. Most members hold no signed
//! record of how the others joined, so a network's founder or one of its admitters signs a card: this
//! key is a member's now. This is a card's form, signature and time; whether one counts is the
//! store's (`FleetDb::linked_member`), and how they travel is `linked_link`'s.
use crate::participant::{signature, signed, version_at};
use serde::{Deserialize, Serialize};

/// Separates a member card from all other signed messages.
pub const CARD_DOMAIN: &[u8] = b"radio member card 1\n";
const DAY: u64 = 24 * 60 * 60 * 1000;
/// How long a card counts after the time it states, in milliseconds. Whoever hands cards over may keep
/// back that a member was removed, but not for longer than this, unless the signer's clock was ahead.
pub const CARD_LASTS: u64 = 14 * DAY;
/// How old a card is when a new one is asked for.
pub const CARD_RENEWED: u64 = 7 * DAY;
/// How far the signer's clock may be ahead of the reader's.
pub const CARD_AHEAD: u64 = 10 * 60 * 1000;
/// The most cards in one message, so it fits a 64 KiB frame.
pub const CARDS_MAX: usize = 128;
const NOT_A_CARD: &str = "not a member card";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardBody {
    /// The `FleetBody::link_entry` of the network the member is in, so a card ends with the founder it
    /// was signed under.
    pub entry: String,
    pub signer: String,
    /// The member's key in that network.
    pub subject: String,
    /// When it was signed, in milliseconds since 1970.
    pub at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberCard {
    pub body: CardBody,
    pub signature: String,
}

/// Signs that `subject` is a member at `now`, in seconds, of the network with this link entry.
pub fn sign_card(entry: String, subject: String, now: f64, key: &iroh::SecretKey) -> MemberCard {
    let body = CardBody {
        entry,
        signer: key.public().to_string(),
        subject,
        at: version_at(now),
    };
    MemberCard {
        signature: signature(CARD_DOMAIN, &body, key),
        body,
    }
}

impl MemberCard {
    /// Checks the form and the signature, not the time, nor whether the signer may sign one.
    pub fn verify(&self) -> Result<(), &'static str> {
        let body = &self.body;
        (crate::wire::hex64(&body.entry)
            && crate::fleet::public_key(&body.subject).is_some()
            && (1..=i64::MAX as u64).contains(&body.at)
            && signed(CARD_DOMAIN, body, &body.signer, &self.signature))
        .then_some(())
        .ok_or(NOT_A_CARD)
    }
}

/// The earliest and the latest time a card that counts at `now`, in seconds, was signed.
pub(crate) fn counting(now: f64) -> std::ops::RangeInclusive<u64> {
    let now = version_at(now);
    now.saturating_sub(CARD_LASTS - 1)..=now.saturating_add(CARD_AHEAD)
}

#[cfg(test)]
#[path = "member_card_tests.rs"]
mod tests;
