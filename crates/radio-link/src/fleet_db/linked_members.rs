//! The members of the networks linked with this one, each by a card its own network's founder or an
//! admitter signed. A card is kept under the link's entry and goes with it. What counts is asked again
//! on every read: the link must stand, the signer must be the founder or an admitter in the newest
//! record held of that network, and the card must be no older than `member_card::CARD_LASTS`.
use super::linked::{LinkedNetwork, linked_in};
use super::moderation::accepted;
use super::participants::{NOT_AN_ADMITTER, may_vouch, member_signer};
use super::*;
use crate::member_card::{CARD_RENEWED, CARDS_MAX, MemberCard, counting, sign_card};
use crate::participant::version_at;
use std::collections::hash_map::Entry;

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

/// How a member of a linked network is known to be one.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkedAs {
    /// The network's record names it, so it needs no card.
    Founder,
    Card(Box<MemberCard>),
}

/// What this computer does with a card it was handed.
enum Card {
    New,
    /// The one kept counts and is at least as new.
    Known,
    Refused,
}

impl FleetDb {
    /// Signs a card for each of `keys` that is a member here now, to show the networks linked with this
    /// one. Only the founder or an admitter signs, and only while such a link stands. The founder gets
    /// none: the network's record names it.
    pub fn sign_member_cards(
        &self,
        key: &iroh::SecretKey,
        keys: &[String],
        now: f64,
    ) -> Result<Vec<MemberCard>, &'static str> {
        if keys.len() > CARDS_MAX {
            return Err(TOO_MANY);
        }
        let tx = self.conn.unchecked_transaction().map_err(|_| READ)?;
        let (fleet, own) = member_signer(&tx, key)?;
        if !may_vouch(&fleet, &own) {
            return Err(NOT_AN_ADMITTER);
        }
        if !linked_in(&tx)?.iter().any(|link| link.agreed) {
            return Err(NOT_SHOWN);
        }
        let entry = fleet.body.link_entry();
        let mut cards = Vec::new();
        for subject in keys {
            if *subject != fleet.body.founder && accepted(&tx, subject, Some(&own))? {
                cards.push(sign_card(entry.clone(), subject.clone(), now, key));
            }
        }
        Ok(cards)
    }

    /// Keeps the cards that count here at `now`, whoever handed them over: the signatures vouch for
    /// them. True when it now holds each of them, or one at least as new.
    pub fn apply_member_cards(
        &mut self,
        cards: &[MemberCard],
        now: f64,
    ) -> Result<bool, &'static str> {
        // Asked first on a plain read, so what is refused or known never takes the write lock.
        let networks = linked_in(&self.conn)?;
        let mut all = true;
        let mut new = Vec::new();
        for card in cards {
            match look(&self.conn, &networks, card, now)? {
                // Known or not: a made-up card would else be told whether that member is kept here.
                Card::New | Card::Known if card.verify().is_err() => all = false,
                Card::New => new.push(card),
                Card::Known => {}
                Card::Refused => all = false,
            }
        }
        if new.is_empty() {
            return Ok(all);
        }
        let tx = write(&mut self.conn)?;
        let networks = linked_in(&tx)?;
        let mut rooms = HashMap::new();
        for card in new {
            match look(&tx, &networks, card, now)? {
                Card::New => all &= keep(&tx, &networks, &mut rooms, card, now)?,
                Card::Known => {}
                Card::Refused => all = false,
            }
        }
        tx.commit().map_err(|_| WRITE)?;
        Ok(all)
    }

    /// Whether `key` is a member, at `now`, of the network linked with this one under `entry`: its
    /// founder, or whom a card that counts names. Nobody is while the link doesn't stand. Whether the
    /// link counts by this computer's own marks this store can't say: ask that first.
    pub fn linked_member(&self, entry: &str, key: &str, now: f64) -> Result<bool, &'static str> {
        let tx = self.conn.unchecked_transaction().map_err(|_| READ)?;
        let Some(record) = standing(&linked_in(&tx)?, entry).cloned() else {
            return Ok(false);
        };
        is_linked_member(&tx, &record, entry, key, now)
    }

    /// What shows that `key` is a member as [`Self::linked_member`] has it. It is answered from one
    /// view of the store: a card kept between two reads would make its member look like the founder.
    pub fn linked_as(
        &self,
        entry: &str,
        key: &str,
        now: f64,
    ) -> Result<Option<LinkedAs>, &'static str> {
        let tx = self.conn.unchecked_transaction().map_err(|_| READ)?;
        let networks = linked_in(&tx)?;
        let Some(record) = standing(&networks, entry) else {
            return Ok(None);
        };
        Ok(match held_card(&tx, record, entry, key, now)? {
            Some(card) => Some(LinkedAs::Card(Box::new(card))),
            None => (record.body.founder == key).then_some(LinkedAs::Founder),
        })
    }

    /// Those of `keys` to have a card signed for: of the network linked under `entry`, with no card
    /// that counts at `now`, or with one of a week ago.
    pub fn member_cards_due(
        &self,
        entry: &str,
        keys: &[String],
        now: f64,
    ) -> Result<Vec<String>, &'static str> {
        let tx = self.conn.unchecked_transaction().map_err(|_| READ)?;
        let Some(record) = standing(&linked_in(&tx)?, entry).cloned() else {
            return Ok(vec![]);
        };
        let mut due = Vec::new();
        for key in keys {
            let fresh = |at: u64| at.saturating_add(CARD_RENEWED) > version_at(now);
            if *key != record.body.founder
                && !held(&tx, &record, entry, key, now)?.is_some_and(fresh)
            {
                due.push(key.clone());
            }
        }
        Ok(due)
    }
}

/// The newest record held of the network linked under `entry`, while that link stands.
pub(super) fn standing<'a>(networks: &'a [LinkedNetwork], entry: &str) -> Option<&'a FleetRecord> {
    networks
        .iter()
        .find(|link| link.agreed && link.entry == entry)?
        .record
        .as_ref()
}

/// `FleetDb::linked_member`, with the record that names the founder and the admitters.
pub(super) fn is_linked_member(
    conn: &Connection,
    record: &FleetRecord,
    entry: &str,
    key: &str,
    now: f64,
) -> Result<bool, &'static str> {
    Ok(record.body.founder == key || held(conn, record, entry, key, now)?.is_some())
}

/// Everything but the card's signature and the room for it.
fn look(
    conn: &Connection,
    networks: &[LinkedNetwork],
    card: &MemberCard,
    now: f64,
) -> Result<Card, &'static str> {
    let body = &card.body;
    let Some(record) = standing(networks, &body.entry) else {
        return Ok(Card::Refused);
    };
    if !may_vouch(record, &body.signer) || !counting(now).contains(&body.at) {
        return Ok(Card::Refused);
    }
    let held = held(conn, record, &body.entry, &body.subject, now)?;
    Ok(if held.is_some_and(|at| at >= body.at) {
        Card::Known
    } else {
        Card::New
    })
}

/// When the card kept for `subject` was signed, if it counts at `now`.
fn held(
    conn: &Connection,
    record: &FleetRecord,
    entry: &str,
    subject: &str,
    now: f64,
) -> Result<Option<u64>, &'static str> {
    Ok(held_card(conn, record, entry, subject, now)?.map(|card| card.body.at))
}

/// The card kept for `subject`, if it counts at `now`.
fn held_card(
    conn: &Connection,
    record: &FleetRecord,
    entry: &str,
    subject: &str,
    now: f64,
) -> Result<Option<MemberCard>, &'static str> {
    let text: Option<String> = conn
        .prepare_cached("SELECT card FROM linked_members WHERE entry = ?1 AND subject = ?2")
        .and_then(|mut stmt| {
            stmt.query_row([entry, subject], |row| row.get(0))
                .optional()
        })
        .map_err(|_| READ)?;
    // One that can't be read is as none: another takes its place.
    let card: Option<MemberCard> = text.and_then(|text| serde_json::from_str(&text).ok());
    Ok(card.filter(|card| {
        card.body.entry == entry
            && card.body.subject == subject
            && may_vouch(record, &card.body.signer)
            && counting(now).contains(&card.body.at)
            && card.verify().is_ok()
    }))
}

/// How many more members of one linked network fit, worked out once for all the cards of a message.
struct Room {
    free: usize,
    /// Whether the cards that ended were dropped already: a second time would find none.
    made: bool,
}

/// Keeps a card in place of the one held for that member. False when the list is full of others that
/// count.
fn keep(
    conn: &Connection,
    networks: &[LinkedNetwork],
    rooms: &mut HashMap<String, Room>,
    card: &MemberCard,
    now: f64,
) -> Result<bool, &'static str> {
    let body = &card.body;
    let free = |conn: &Connection| {
        conn.query_row(
            "SELECT count(*) FROM linked_members WHERE entry = ?1",
            [&body.entry],
            |row| row.get::<_, i64>(0),
        )
        .map(|kept| LINKED_MEMBERS_MAX.saturating_sub(kept as usize))
        .map_err(|_| READ)
    };
    let replaces: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM linked_members WHERE entry = ?1 AND subject = ?2)",
            [&body.entry, &body.subject],
            |row| row.get(0),
        )
        .map_err(|_| READ)?;
    if !replaces {
        let room = match rooms.entry(body.entry.clone()) {
            Entry::Occupied(room) => room.into_mut(),
            Entry::Vacant(room) => room.insert(Room {
                free: free(conn)?,
                made: false,
            }),
        };
        if room.free == 0 && !room.made {
            drop_ended(conn, networks, &body.entry, now)?;
            *room = Room {
                free: free(conn)?,
                made: true,
            };
        }
        if room.free == 0 {
            return Ok(false);
        }
        room.free -= 1;
    }
    conn.execute(
        "INSERT OR REPLACE INTO linked_members (entry, subject, signer, at, card)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            body.entry,
            body.subject,
            body.signer,
            body.at as i64,
            serde_json::to_string(card).map_err(|_| WRITE)?
        ],
    )
    .map_err(|_| WRITE)?;
    Ok(true)
}

/// Drops the cards of one linked network that are too old, or whose signer signs none any more.
pub(super) fn drop_ended(
    conn: &Connection,
    networks: &[LinkedNetwork],
    entry: &str,
    now: f64,
) -> Result<(), &'static str> {
    let signers: Vec<&String> = standing(networks, entry)
        .map(|record| std::iter::once(&record.body.founder).chain(&record.body.admitters))
        .into_iter()
        .flatten()
        .collect();
    let times = counting(now);
    conn.execute(
        "DELETE FROM linked_members WHERE entry = ?1 AND (at NOT BETWEEN ?2 AND ?3
             OR signer NOT IN (SELECT value FROM json_each(?4)))",
        params![
            entry,
            *times.start() as i64,
            i64::try_from(*times.end()).unwrap_or(i64::MAX),
            serde_json::to_string(&signers).map_err(|_| WRITE)?
        ],
    )
    .map_err(|_| WRITE)?;
    Ok(())
}
