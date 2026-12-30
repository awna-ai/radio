//! Which hides have an effect in a room, and how hidden messages appear in reads and pushes.
//! Records stay in the network's store; each read and push checks them against the held message.
use super::mutes::{ModeratedRoom, room_for_records};
use radio_link::{fleet_db::FleetDb, moderation::SharedMessage};
use radio_rooms::{
    Author, Batch, HIDDEN, Message, Numbered, RoomStore, STATUS_MAX_BYTES, StatusLine,
    parse_status_event, status_message_sets,
};

const BODY: &str = "A moderator hid this message.";
const NOTE: &str = "A moderator hid another message under this number: the room's home may have sent people different messages.";

fn stand_in(message: &mut Message) {
    message.author = Author::member(HIDDEN, "Hidden");
    message.body = BODY.into();
}

/// Whether a message already carries the hidden-message author and text.
pub(super) fn is_stand_in(message: &Message) -> bool {
    message.author.kind == HIDDEN && message.author.name == "Hidden" && message.body == BODY
}

/// Whether the standing hide names the held message or another under the same number.
pub(super) enum Hide {
    Hidden,
    Another,
}

/// Hashes the held message with the room secret for comparison with a hide. In a shared room it has the
/// secret both sides have, and the room's name for the home, which each side knows by another key.
pub(super) fn message_hash(
    moderated: &ModeratedRoom,
    room: &str,
    seq: u64,
    held: &Numbered,
) -> String {
    let (secret, home) = match &moderated.linked {
        Some(linked) => (linked, &moderated.name),
        None => (&moderated.secret, &held.home),
    };
    let by_home = held.author == held.home;
    SharedMessage {
        secret,
        home,
        room,
        seq,
        author: if by_home { home } else { &held.author },
        kind: held.kind,
        sent_at: held.sent_at,
        body: &held.body,
    }
    .hash()
}

/// Only numbers with a standing hide need their held message checked.
pub(super) fn classify(
    rooms: &RoomStore,
    members: &FleetDb,
    network: &str,
    room: &str,
    seqs: &[u64],
) -> Result<Vec<(u64, Hide)>, String> {
    let Some(moderated) = room_for_records(rooms, members, network, room)? else {
        return Ok(Vec::new());
    };
    moderated
        .hidden_numbers(rooms, members, room, seqs)?
        .into_iter()
        .map(|seq| {
            let hide = match rooms.numbered(network, &moderated.home, room, seq)? {
                Some(held)
                    if !moderated.hides(
                        rooms,
                        members,
                        room,
                        seq,
                        &message_hash(&moderated, room, seq, &held),
                    )? =>
                {
                    Hide::Another
                }
                _ => Hide::Hidden,
            };
            Ok((seq, hide))
        })
        .collect()
}

/// Replaces hidden text and returns the hidden flag and note for a read response.
pub(super) fn for_read(
    message: &mut Message,
    hide: Option<&Hide>,
    moderated_copy: bool,
) -> (Option<bool>, Option<String>) {
    let hidden = matches!(hide, Some(Hide::Hidden)) || (moderated_copy && is_stand_in(message));
    let note =
        (moderated_copy && !hidden && matches!(hide, Some(Hide::Another))).then(|| NOTE.into());
    if hidden {
        stand_in(message);
    }
    (hidden.then_some(true), note)
}

/// Replaces hidden messages, and leaves out what they quote, before a push, and returns their numbers.
pub(super) fn for_push(
    rooms: &RoomStore,
    members: &FleetDb,
    network: &str,
    batch: &mut Batch,
) -> Result<Vec<u64>, String> {
    let numbers: Vec<_> = batch.messages.iter().map(|message| message.seq).collect();
    let mut replaced = Vec::new();
    for (seq, hide) in classify(rooms, members, network, &batch.room, &numbers)? {
        if matches!(hide, Hide::Hidden)
            && let Some(message) = batch.messages.iter_mut().find(|message| message.seq == seq)
        {
            stand_in(message);
            batch.quotes.remove(&seq);
            replaced.push(seq);
        }
    }
    let hidden = hidden_status(rooms, members, network, &batch.room, &batch.status)?;
    for (index, seq) in &hidden {
        let mut key = format!("hidden-{seq}");
        while batch
            .status
            .iter()
            .enumerate()
            .any(|(other, line)| other != *index && line.key == key)
        {
            key.push('x');
        }
        let line = &mut batch.status[*index];
        line.key = key;
        line.line = BODY.into();
        line.set_by = Author::member(HIDDEN, "Hidden");
    }
    if batch
        .status
        .iter()
        .map(|line| line.line.len())
        .sum::<usize>()
        > STATUS_MAX_BYTES
    {
        for (index, _) in hidden {
            batch.status[index].line = "-".into();
        }
    }
    Ok(replaced)
}

pub(super) fn require_visible_turns(
    rooms: &RoomStore,
    members: &FleetDb,
    network: &str,
    room: &str,
    record: &crate::deliberation::Record,
) -> Result<(), String> {
    let Some(moderated) = room_for_records(rooms, members, network, room)? else {
        return Ok(());
    };
    let mut numbers = moderated.all_hidden_numbers(rooms, members, room)?;
    numbers.retain(|seq| record.may_be_turn_number(*seq));
    for (seq, hide) in classify(rooms, members, network, room, &numbers)? {
        if matches!(hide, Hide::Hidden)
            && rooms
                .numbered(network, &moderated.home, room, seq)?
                .is_some_and(|message| message.author == moderated.home)
            && let Some(message) = rooms.since(room, seq.saturating_sub(1), 1)?.first()
            && message.seq == seq
            && message.kind == radio_rooms::MessageKind::Post
            && record.may_be_turn(seq, &message.author)
        {
            return Err(crate::deliberation::HIDDEN_TURN.into());
        }
    }
    Ok(())
}

fn hidden_status(
    rooms: &RoomStore,
    members: &FleetDb,
    network: &str,
    room: &str,
    lines: &[StatusLine],
) -> Result<Vec<(usize, u64)>, String> {
    if lines.is_empty() {
        return Ok(Vec::new());
    }
    let Some(moderated) = room_for_records(rooms, members, network, room)? else {
        return Ok(Vec::new());
    };
    let numbers = moderated.all_hidden_numbers(rooms, members, room)?;
    let times: Vec<_> = lines.iter().map(|line| line.set_at).collect();
    let events = rooms.status_events(room, &numbers, &times)?;
    let numbers: Vec<_> = events.iter().map(|event| event.seq).collect();
    let hides = classify(rooms, members, network, room, &numbers)?;
    let mut backed = Vec::new();
    for event in events.iter().filter(|event| is_stand_in(event)) {
        for (index, line) in lines.iter().enumerate() {
            if event.sent_at == line.set_at && rooms.status_line_has_message(room, line)? {
                backed.push(index);
            }
        }
    }
    Ok(lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            events
                .iter()
                .find(|event| {
                    (status_message_sets(event, line)
                        && hides
                            .iter()
                            .any(|(seq, hide)| *seq == event.seq && matches!(hide, Hide::Hidden)))
                        || (event.sent_at == line.set_at
                            && is_stand_in(event)
                            && !backed.contains(&index))
                })
                .map(|event| (index, event.seq))
        })
        .collect())
}

fn stand_in_number(line: &StatusLine) -> Option<u64> {
    if line.set_by != Author::member(HIDDEN, "Hidden") {
        return None;
    }
    let number = line.key.strip_prefix("hidden-")?.trim_end_matches('x');
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    number.parse().ok()
}

impl super::Server {
    pub(super) fn moderated_copy(&mut self, room: &str) -> Result<bool, String> {
        Ok(self.store.is_cached(room)? && self.others_network(room)?.is_some())
    }

    pub(super) fn visible_status(
        &mut self,
        room: &str,
        now: f64,
    ) -> Result<Vec<StatusLine>, String> {
        let lines = self.store.status(room, now)?;
        if lines.is_empty() {
            return Ok(lines);
        }
        let moderated_copy = self.moderated_copy(room)?;
        let records = self.moderation_store(room)?;
        let hidden = match &records {
            Some((network, members)) => hidden_status(&self.store, members, network, room, &lines)?,
            None => Vec::new(),
        };
        let mut keys: std::collections::HashSet<_> = lines
            .iter()
            .enumerate()
            .filter(|(index, line)| {
                !(hidden.iter().any(|(other, _)| other == index)
                    || moderated_copy && stand_in_number(line).is_some())
            })
            .map(|(_, line)| line.key.clone())
            .collect();
        let mut visible = Vec::new();
        for (index, mut line) in lines.into_iter().enumerate() {
            if moderated_copy && let Some(seq) = stand_in_number(&line) {
                let Some((network, members)) = &records else {
                    continue;
                };
                let events = self.store.status_events(room, &[seq], &[line.set_at])?;
                let Some(event) = events
                    .into_iter()
                    .find(|event| event.sent_at == line.set_at)
                else {
                    continue;
                };
                if classify(&self.store, members, network, room, &[seq])?
                    .iter()
                    .any(|(_, hide)| matches!(hide, Hide::Hidden))
                {
                    continue;
                }
                let Some((key, text)) = parse_status_event(&event.body) else {
                    continue;
                };
                if !keys.insert(key.to_owned()) {
                    continue;
                }
                line.key = key.into();
                line.line = text.into();
                line.set_by_key = self
                    .store
                    .author_keys(room, std::slice::from_ref(&event))?
                    .remove(&event.seq);
                line.set_by = event.author;
            } else if hidden.iter().any(|(other, _)| *other == index) {
                continue;
            }
            visible.push(line);
        }
        if let Some((_, members)) = &records {
            let blocked = members.blocked_participants()?;
            visible = self.store.status_lines_without(room, visible, &blocked)?;
        }
        visible.sort_by(|left, right| left.key.cmp(&right.key));
        Ok(visible)
    }
}
