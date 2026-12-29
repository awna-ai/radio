//! A deliberation: a room whose seats post turns, stepped in rounds with `radio-panels`.
//! Radio runs no app; whichever registered app lists a seat posts that seat's turn.

use radio_client::{Deliberation, DeliberationResult, DeliberationRound, Member};
use radio_panels::{
    Block, DeliberationState, Kind, Outcome, ProtocolError, RoundReport, TimeBox, build_result,
    match_key, parse_block, render_markdown, step_round, timebox_decision,
};
use radio_rooms::{Author, clean_body};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const NOT_DELIBERATION: &str = "not a deliberation";
pub(crate) const NOT_SEAT: &str = "not a seat";
pub(crate) const NOT_BLOCK: &str = "the turn holds no valid deliberation block";
pub(crate) const CLOSED: &str = "the deliberation is closed";
pub(crate) const POSTED: &str = "this seat has already posted in this round";
pub(crate) const ROUND_LIMIT: &str = "the deliberation has had its 50 rounds";
pub(crate) const NO_ROUND: &str = "no round has finished yet";
pub(crate) const HIDDEN_TURN: &str = "a moderator hid a turn of this deliberation";
pub(crate) const TIME_BOX: &str = "a time box is 15m, 1h or deadlock";
const ALREADY_BOXED: &str = "the deliberation already has a time box";
const NO_POST: &str = "no seat has posted in this round";
const NOT_KIND: &str = "not a deliberation kind";
const LIST_N: &str = "a list deliberation needs n from 1 to 12";
const TEXT_N: &str = "a text deliberation takes no n";
const SEATS: &str = "a deliberation needs 2 to 24 seats with different names";
pub(crate) const SEAT_NAME: &str =
    "a seat's name may hold only letters, digits, spaces and . _ : / ( ) -";
const UNREADABLE: &str = "the deliberation could not be read";
const ROUNDS_MAX: u32 = 50;

/// What Radio keeps for a deliberation room, as JSON in the rooms store.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    seats: Vec<Seat>,
    state: DeliberationState,
    /// The open round's blocks, by seat name.
    pending: BTreeMap<String, Block>,
    last: Option<RoundReport>,
    /// The time box asked at convene or set once while open; counted from then. Absent means
    /// until an outcome. Absent and unexpired fields are not written, so old records still read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    time_box: Option<Boxed>,
    /// Whether the time box ran out while the deliberation was open; it then takes no turns.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    expired: bool,
    /// Each counted turn's round and room seq, in the order they were taken. A record written
    /// before these were kept has none, and reads as such.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    turns: Vec<Counted>,
}

/// A message that counted as a turn, and the round it was counted in.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Counted {
    round: u32,
    seq: u64,
}

/// A time box asked at convene or set once while open; counted from then.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Boxed {
    word: String,
    #[serde(rename = "convened_at")]
    counts_from: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Seat {
    kind: String,
    name: String,
    /// The linked network it is bound to, in a room shared with that one; absent for the room's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    network: Option<String>,
}

impl Record {
    /// Checks the kind, size and seats; each seat is a member the caller has already checked.
    pub(crate) fn convene(kind: &str, n: Option<i64>, seats: Vec<Author>) -> Result<Self, String> {
        let kind = Kind::parse(kind).ok_or(NOT_KIND)?;
        // The result fences each dissenting seat's objections under a label holding its name.
        if !seats.iter().all(|seat| {
            seat.name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || " ._:/()-".contains(c))
        }) {
            return Err(SEAT_NAME.into());
        }
        let seats: Vec<Seat> = seats
            .into_iter()
            .map(|seat| Seat {
                kind: seat.kind,
                name: seat.name,
                network: None,
            })
            .collect();
        let crew = seats.iter().map(|seat| seat.name.clone()).collect();
        let state = DeliberationState::new(kind, n, crew).map_err(|error| match error {
            ProtocolError::InvalidState("list n must be 1..12") => LIST_N,
            ProtocolError::InvalidState("text n must be none") => TEXT_N,
            _ => SEATS,
        })?;
        Ok(Self {
            seats,
            state,
            pending: BTreeMap::new(),
            last: None,
            time_box: None,
            expired: false,
            turns: Vec::new(),
        })
    }

    /// Names the network of each seat of a linked one's, in the seats' order.
    pub(crate) fn seated_from(mut self, networks: Vec<Option<String>>) -> Self {
        for (seat, network) in self.seats.iter_mut().zip(networks) {
            seat.network = network;
        }
        self
    }

    /// Each seat with the linked network it is from, if it isn't the room's own.
    pub(crate) fn seats_from(&self) -> impl Iterator<Item = (Member, Option<&str>)> {
        (self.seats.iter()).map(|seat| (seat.member(), seat.network.as_deref()))
    }

    /// Sets the time box asked at convene, counted from `now`.
    pub(crate) fn time_boxed(mut self, time_box: Option<&str>, now: f64) -> Result<Self, String> {
        if let Some(word) = time_box {
            TimeBox::parse(word).map_err(|_| TIME_BOX)?;
        }
        self.time_box = time_box.map(|word| Boxed {
            word: word.to_owned(),
            counts_from: now,
        });
        Ok(self)
    }

    /// Sets a time box once while open, counted from `now`. Nothing changes on an error.
    pub(crate) fn set_time_box(&mut self, word: &str, now: f64) -> Result<(), String> {
        TimeBox::parse(word).map_err(|_| TIME_BOX)?;
        if self.state.closed.is_some() || self.expired {
            return Err(CLOSED.into());
        }
        if self.time_box.is_some() {
            return Err(ALREADY_BOXED.into());
        }
        self.time_box = Some(Boxed {
            word: word.to_owned(),
            counts_from: now,
        });
        Ok(())
    }

    /// Ends an open deliberation whose time box has run out at `now`: the open round steps with
    /// the seats that posted, if any, and the outcome stays as the step leaves it; a round that
    /// can't step is dropped, and the deliberation still ends. Answers whether the record changed.
    pub(crate) fn expire(&mut self, now: f64) -> bool {
        let Some((time_box, counts_from)) = self
            .time_box
            .as_ref()
            .and_then(|boxed| Some((TimeBox::parse(&boxed.word).ok()?, boxed.counts_from)))
        else {
            return false;
        };
        if self.expired
            || self.state.closed.is_some()
            || !timebox_decision(now - counts_from, &[], &[], Some(time_box), false, false).expired
        {
            return false;
        }
        let blocks = std::mem::take(&mut self.pending);
        if !blocks.is_empty() {
            let mut state = self.state.clone();
            if let Ok(report) = step_round(&mut state, &blocks) {
                self.state = state;
                self.last = Some(report);
            }
        }
        self.expired = true;
        true
    }

    pub(crate) fn from_json(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|_| UNREADABLE.into())
    }

    pub(crate) fn to_json(&self) -> Result<String, String> {
        serde_json::to_string(self).map_err(|_| UNREADABLE.into())
    }

    fn require_seat(&self, author: &Author) -> Result<(), String> {
        let sits = |seat: &Seat| (&seat.kind, &seat.name) == (&author.kind, &author.name);
        if self.seats.iter().any(sits) {
            Ok(())
        } else {
            Err(NOT_SEAT.into())
        }
    }

    /// Takes a seat's turn; answers whether it stepped the round. Nothing changes on an error.
    pub(crate) fn turn(&mut self, author: &Author, body: &str) -> Result<bool, String> {
        self.require_seat(author)?;
        if self.state.closed.is_some() || self.expired {
            return Err(CLOSED.into());
        }
        if self.state.round_no >= ROUNDS_MAX {
            return Err(ROUND_LIMIT.into());
        }
        if self.pending.contains_key(&author.name) {
            return Err(POSTED.into());
        }
        let known: BTreeSet<String> = self.state.drafts.keys().cloned().collect();
        let block = parse_block(
            body,
            self.state.kind,
            self.state.n,
            self.state.round_no + 1,
            &author.name,
            &self.state.crew,
            &known,
        )
        .ok_or(NOT_BLOCK)?;
        let block = clean_block(block)?;
        let mut next = self.clone();
        next.pending.insert(author.name.clone(), block);
        if next.pending.len() < next.seats.len() {
            *self = next;
            return Ok(false);
        }
        let blocks = std::mem::take(&mut next.pending);
        let report = step_round(&mut next.state, &blocks).map_err(|_| CLOSED)?;
        next.last = Some(report);
        *self = next;
        Ok(true)
    }

    /// Steps with the seats that posted; a silent seat carries its earlier block, if any.
    /// Nothing changes on an error.
    pub(crate) fn step(&mut self, author: &Author) -> Result<(), String> {
        self.require_seat(author)?;
        if self.state.closed.is_some() || self.expired {
            return Err(CLOSED.into());
        }
        if self.state.round_no >= ROUNDS_MAX {
            return Err(ROUND_LIMIT.into());
        }
        if self.pending.is_empty() {
            return Err(NO_POST.into());
        }
        let mut next = self.clone();
        let blocks = std::mem::take(&mut next.pending);
        let report = step_round(&mut next.state, &blocks).map_err(|_| CLOSED)?;
        next.last = Some(report);
        *self = next;
        Ok(())
    }

    /// The round a turn taken now counts in.
    pub(crate) fn open_round(&self) -> u32 {
        self.state.round_no + 1
    }

    /// Keeps the room seq of a turn counted in `round`.
    pub(crate) fn counted(&mut self, round: u32, seq: u64) {
        self.turns.push(Counted { round, seq });
    }

    /// The room seqs of the turns taken in a finished round, which are those the result counts.
    pub(crate) fn finished_turns(&self) -> Vec<u64> {
        self.turns
            .iter()
            .filter(|turn| turn.round <= self.state.round_no)
            .map(|turn| turn.seq)
            .collect()
    }

    /// The names of the seats that took a turn in a finished round, with its number kept or not.
    pub(crate) fn heard(&self) -> impl Iterator<Item = &str> {
        self.state
            .last_block
            .iter()
            .filter(|(_, block)| block.is_some())
            .map(|(name, _)| name.as_str())
    }

    // Records look alike, so even an ordinary seat post before the first kept turn counts, to refuse safely.
    pub(crate) fn may_be_turn(&self, seq: u64, author: &Author) -> bool {
        self.may_be_turn_number(seq)
            && self
                .seats
                .iter()
                .any(|seat| seat.kind == author.kind && seat.name == author.name)
    }

    pub(crate) fn may_be_turn_number(&self, seq: u64) -> bool {
        self.turns.iter().any(|turn| turn.seq == seq)
            || self
                .turns
                .iter()
                .map(|turn| turn.seq)
                .min()
                .is_none_or(|first| seq < first)
    }

    pub(crate) fn view(&self) -> Deliberation {
        let mut rounds: BTreeMap<u32, Vec<u64>> = BTreeMap::new();
        for turn in &self.turns {
            rounds.entry(turn.round).or_default().push(turn.seq);
        }
        let turns = rounds
            .into_iter()
            .map(|(round, mut seqs)| {
                seqs.sort_unstable();
                DeliberationRound { round, seqs }
            })
            .collect();
        Deliberation {
            kind: match self.state.kind {
                Kind::List => "list",
                Kind::Text => "text",
            }
            .into(),
            n: self.state.n,
            seats: self.seats.iter().map(Seat::member).collect(),
            round: self.state.round_no,
            posted: self
                .seats
                .iter()
                .filter(|seat| self.pending.contains_key(&seat.name))
                .map(Seat::member)
                .collect(),
            outcome: outcome(self.state.closed).into(),
            time_box: self.time_box.as_ref().map(|boxed| boxed.word.clone()),
            expired: self.expired,
            time_box_ends: self.time_box.as_ref().and_then(|boxed| {
                TimeBox::parse(&boxed.word)
                    .ok()?
                    .seconds()
                    .map(|seconds| boxed.counts_from + seconds)
            }),
            turns,
        }
    }

    /// The result and its markdown, once a round has been stepped.
    pub(crate) fn result(&self) -> Result<(DeliberationResult, String), String> {
        let last = self.last.as_ref().ok_or(NO_ROUND)?;
        let result = build_result(&self.state, last).map_err(|_| UNREADABLE)?;
        let markdown = render_markdown(&result).map_err(|_| UNREADABLE)?;
        let result = serde_json::to_value(&result)
            .and_then(serde_json::from_value)
            .map_err(|_| UNREADABLE)?;
        Ok((result, markdown))
    }
}

impl Seat {
    fn member(&self) -> Member {
        Member {
            kind: self.kind.clone(),
            name: self.name.clone(),
        }
    }
}

/// JSON escapes can restore characters the room cleaned from the body.
fn clean_block(mut block: Block) -> Result<Block, String> {
    block.draft = block.draft.map(|draft| clean_body(&draft));
    block.objections = clean_body(&block.objections);
    for item in &mut block.items {
        *item = clean_body(item);
        if item.is_empty() {
            return Err(NOT_BLOCK.to_owned());
        }
    }
    let mut seen = BTreeSet::new();
    block.items.retain(|item| seen.insert(match_key(item)));
    Ok(block)
}

fn outcome(closed: Option<Outcome>) -> &'static str {
    match closed {
        None => "open",
        Some(Outcome::Agreed) => "agreed",
        Some(Outcome::Deadlock) => "deadlock",
    }
}

#[cfg(test)]
#[path = "deliberation_tests.rs"]
mod tests;
