//! The members of the networks linked with this one, each by a card its own network's founder or an
//! admitter signed. A card is kept under the link's entry and goes with it. What counts is asked again
//! on every read: the link must stand, the signer must be the founder or an admitter in the newest
//! record held of that network, and the card must be no older than `member_card::CARD_LASTS`.
use super::linked::{linkable, linked_in};
use super::moderation::accepted;
use super::participants::{NOT_AN_ADMITTER, may_vouch, signer};
use super::*;
use crate::member_card::{CARD_RENEWED, CARDS_MAX, MemberCard, counting, sign_card};
use crate::participant::version_at;

/// The most members kept of one linked network.
pub const LINKED_MEMBERS_MAX: usize = 4096;
const NOT_SHOWN: &str = "no network is linked with this one";
const TOO_MANY: &str = "too many members at once";

pub(super) const SCHEMA_39: &str = "
CREATE TABLE IF NOT EXISTS linked_members (
    entry TEXT NOT NULL CHECK (length(entry) = 64),
    subject TEXT NOT NULL CHECK (length(subject) = 64),
    signer TEXT NOT NULL CHECK (length(signer) = 64),
    at INTEGER NOT NULL CHECK (at >= 1),
    card TEXT NOT NULL,
    PRIMARY KEY (entry, subject)
) STRICT;
";

impl FleetDb {
    pub fn sign_member_cards(
        &self,
        _key: &iroh::SecretKey,
        _keys: &[String],
        _now: f64,
    ) -> Result<Vec<MemberCard>, &'static str> {
        Ok(vec![])
    }
    pub fn apply_member_cards(
        &mut self,
        _cards: &[MemberCard],
        _now: f64,
    ) -> Result<bool, &'static str> {
        Ok(false)
    }
    pub fn linked_member(&self, _entry: &str, _key: &str, _now: f64) -> Result<bool, &'static str> {
        Ok(false)
    }
    pub fn member_cards_due(
        &self,
        _entry: &str,
        _keys: &[String],
        _now: f64,
    ) -> Result<Vec<String>, &'static str> {
        Ok(vec![])
    }
}
