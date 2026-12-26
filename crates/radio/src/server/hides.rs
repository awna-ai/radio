//! Which hides have an effect in a room, and how hidden messages appear in reads and pushes.
//! Records stay in the network's store; each read and push checks them against the held message.
use super::mutes::room_for_records;
use radio_link::{fleet_db::FleetDb, moderation::SharedMessage};
use radio_rooms::{Author, Batch, Message, Numbered, RoomStore};

pub(super) const HIDDEN: &str = "hidden";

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

/// Hashes the held message with the room secret for comparison with a hide.
pub(super) fn message_hash(secret: &str, room: &str, seq: u64, held: &Numbered) -> String {
    SharedMessage {
        secret,
        home: &held.home,
        room,
        seq,
        author: &held.author,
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
    members
        .hidden_numbers(&moderated.name, seqs)?
        .into_iter()
        .map(|seq| {
            let hide = match rooms.numbered(network, &moderated.home, room, seq)? {
                Some(held)
                    if !members.hides(
                        &moderated.name,
                        seq,
                        &message_hash(&moderated.secret, room, seq, &held),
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

/// Replaces hidden messages before a push and returns their numbers.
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
            replaced.push(seq);
        }
    }
    Ok(replaced)
}
