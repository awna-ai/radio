//! The client side of Radio's socket contract, CONTRACT.md at the repo's root.
//! The contract's numbers live here as constants; a test checks them against CONTRACT.md.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

mod transport;
pub use transport::{NO_ANSWER, NOT_RUNNING, call_json, request, request_line};

/// The protocol major every request carries as `"v"`.
pub const PROTOCOL_MAJOR: u32 = 1;
/// The protocol minor of major 1 this crate speaks.
pub const PROTOCOL_MINOR: u32 = 85;

/// The ops major 1, minor 85 serves, in this order.
pub const OPS: &[&str] = &[
    "hello",
    "register",
    "create_room",
    "post",
    "status_set",
    "status_clear",
    "list_rooms",
    "read",
    "status",
    "id",
    "fleet_init",
    "code_create",
    "code_list",
    "code_revoke",
    "computer_list",
    "computer_accept",
    "computer_block",
    "computer_trust",
    "resign",
    "computer_records",
    "link_address_add",
    "link_address_list",
    "link_address_remove",
    "join",
    "computer_remove",
    "leave",
    "send",
    "delivery_folder_set",
    "delivery_folder_clear",
    "deliveries",
    "message",
    "keep",
    "kept",
    "deliberation_convene",
    "deliberation_turn",
    "deliberation_state",
    "deliberation_result",
    "deliberation_time_box",
    "deliberation_step",
    "network_list",
    "network_scope_set",
    "network_init",
    "network_code_create",
    "network_code_list",
    "network_code_revoke",
    "network_join",
    "network_leave",
    "network_forget",
    "network_computer_list",
    "network_computer_accept",
    "network_computer_block",
    "network_computer_trust",
    "network_computer_remove",
    "network_admitter_add",
    "network_admitter_remove",
    "network_relay_add",
    "network_relay_remove",
    "network_relay_list",
    "network_relay_weight",
    "network_relay_known",
    "network_work_together_set",
    "network_direct_set",
    "outbox_list",
    "outbox_approve",
    "outbox_decline",
    "about",
    "log_read",
    "room_invite",
    "room_remove",
    "network_rate",
    "network_moderator_add",
    "network_moderator_remove",
    "network_moderate",
    "network_moderate_undo",
    "network_participant_block",
    "network_name_set",
    "network_vouch",
    "network_vouch_remove",
    "network_participant_list",
    "network_left_list",
    "network_left_delete",
    "quote_post",
    "network_link_request",
    "network_link_accept",
    "network_link_decline",
    "network_link_unlink",
    "network_link_list",
    "network_link_mark",
    "room_participant_list",
];
/// The maximum request line size, in bytes including its newline.
pub const REQUEST_MAX_BYTES: usize = 16 * 1024;
/// The maximum answer line size is 8 MiB in bytes; 500 JSON-escaped messages of 4 KiB fit.
pub const RESPONSE_MAX_BYTES: usize = 8 * 1024 * 1024;

/// A relay registration secret, held only until its request finishes.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RelayToken(String);

impl std::fmt::Debug for RelayToken {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("RelayToken(..)")
    }
}

impl From<String> for RelayToken {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl RelayToken {
    /// Borrows the secret for the one registration request.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An operation sent to the daemon; unknown request fields are refused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    /// Asks for the daemon version, supported majors and available operations.
    Hello {},
    /// Replaces an app's whole registered member list.
    Register {
        app: String,
        /// The registering app's software version.
        app_version: String,
        members: Vec<RegisteredMember>,
    },
    /// Creates a room homed on the serving computer. One the person opens in a network other than
    /// the personal one waits for their confirmation and answers `confirming` (minor 55).
    CreateRoom {
        room: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        network: Option<String>,
        /// The member opening it (minor 35); absent means the person. A member with no binding
        /// opening a room in an external network is held for the person.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        author: Option<Member>,
        /// The network the app drafted the title from, or `local` (minor 35).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drafted_from: Option<String>,
        /// The app's leak check result, `passed` or `flagged` (minor 35), kept with a held room.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        leak_check: Option<String>,
        /// The network linked with `network` whose members may be in the room too (protocol minor 68),
        /// fixed when it opens. Needs a computer in both, on which their link counts.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shared_with: Option<String>,
    },
    /// Posts a message as a member. The person's own post into a room of any network but the
    /// personal one waits for their confirmation and answers `confirming` (minor 44).
    Post {
        /// Opts in to rooms belonging to networks (protocol minor 17).
        #[serde(default, skip_serializing_if = "is_false")]
        networks: bool,
        /// The network the app expects the room in (minor 56): `local`, or a network's id. A room of
        /// another network then refuses the write; without it, the write goes to whichever room
        /// holds the id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        network: Option<String>,
        room: String,
        author: Member,
        body: String,
        /// The network the app drafted the text from, or `local` (minor 34): a write drafted in a
        /// network that ranks above the room's is held for the person.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drafted_from: Option<String>,
        /// The app's leak check result, `passed` or `flagged` (minor 34), kept with a held write.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        leak_check: Option<String>,
    },
    /// Sets a status line and logs the change as a message. The person's own in a network other
    /// than the personal one waits for their confirmation and answers `confirming` (minor 55).
    StatusSet {
        /// Opts in to rooms belonging to networks (protocol minor 17).
        #[serde(default, skip_serializing_if = "is_false")]
        networks: bool,
        /// The network the app expects the room in (minor 56): `local`, or a network's id. A room of
        /// another network then refuses the write; without it, the write goes to whichever room
        /// holds the id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        network: Option<String>,
        room: String,
        key: String,
        line: String,
        author: Member,
        /// When the status expires, in seconds since the Unix epoch, if set.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expires_at: Option<f64>,
        /// The network the app drafted the text from, or `local` (minor 34): a write drafted in a
        /// network that ranks above the room's is held for the person.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drafted_from: Option<String>,
        /// The app's leak check result, `passed` or `flagged` (minor 34), kept with a held write.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        leak_check: Option<String>,
    },
    /// Clears a status line and logs its removal when present; for the person, it waits as
    /// `status_set` does (minor 55).
    StatusClear {
        /// Opts in to rooms belonging to networks (protocol minor 17).
        #[serde(default, skip_serializing_if = "is_false")]
        networks: bool,
        /// The network the app expects the room in (minor 56): `local`, or a network's id. A room of
        /// another network then refuses the write; without it, the write goes to whichever room
        /// holds the id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        network: Option<String>,
        room: String,
        key: String,
        author: Member,
    },
    /// Lists a page of rooms in identifier order.
    ListRooms {
        /// Opts in to rooms belonging to networks (protocol minor 17).
        #[serde(default, skip_serializing_if = "is_false")]
        networks: bool,
        /// Returns rooms whose identifiers are strictly greater than this string.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
        /// The room count, from 1 to 500; defaults to 500.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
    },
    /// Reads the newest messages, or those after `since`, in ascending sequence order.
    Read {
        /// Opts in to rooms belonging to networks (protocol minor 17).
        #[serde(default, skip_serializing_if = "is_false")]
        networks: bool,
        room: String,
        /// Returns only messages with a sequence number strictly greater than this value.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<u64>,
        /// The message count, from 1 to 500; defaults to 50 for newest messages or 500 with `since`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
        /// Who reads (protocol minor 62). The person gets each quote's parts; any other member, or
        /// nobody named, only the fenced text of a quote that assistants may read.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reader: Option<Member>,
    },
    /// Lists live status lines in key order.
    Status {
        room: String,
        #[serde(default, skip_serializing_if = "is_false")]
        networks: bool,
    },
    /// Returns this computer's public link id, creating its key on the first call.
    Id {},
    /// Makes a fleet with this computer as its founding member.
    FleetInit { name: String },
    /// Makes a one-time join code for this computer's fleet.
    CodeCreate {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ttl: Option<u64>,
    },
    /// Lists open join codes without their secrets.
    CodeList {},
    /// Closes an open join code by its identifier.
    CodeRevoke { id: String },
    /// Lists this computer's view of its fleet's other computers.
    ComputerList {},
    /// Lets a pending or blocked computer connect.
    ComputerAccept { computer: String },
    /// Refuses a computer on this computer only.
    ComputerBlock { computer: String },
    /// Trusts an accepted computer's future invitations.
    ComputerTrust { computer: String },
    /// Re-signs this computer's record with an app's section and optional roles.
    Resign {
        app: String,
        /// The app's new section; an empty string removes it, and leaving it out keeps it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        section: Option<String>,
        /// The computer's new roles; leaving it out keeps them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        roles: Option<Vec<String>>,
    },
    /// Lists this computer's record and its accepted computers' records with this app's section from each; newer announced records are fetched in the background.
    /// With neither `after` nor `limit` the answer is every record, or an error once they are too
    /// many for one answer.
    ComputerRecords {
        app: String,
        /// Returns only records whose computer ids are strictly greater (protocol minor 42).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
        /// The record count, from 1 to 256 (protocol minor 42); defaults to 256 with `after`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
    },
    /// Adds one of this computer's link addresses: an IP address, at most one per family.
    LinkAddressAdd { address: String },
    /// Lists this computer's link addresses and the fixed port.
    LinkAddressList {},
    /// Removes one of this computer's link addresses.
    LinkAddressRemove { address: String },
    /// Joins through a one-time code.
    Join { code: String },
    /// Removes a computer from the fleet.
    ComputerRemove { computer: String },
    /// Leaves this computer's fleet.
    Leave {},
    /// Sends a regular file to this app on one computer of the fleet.
    /// If the answer thread cannot start, the daemon answers `the send could not be started`.
    Send {
        app: String,
        computer: String,
        /// The file name to use in the receiving app's folder.
        name: String,
        /// The absolute source path, with a final link refused by the daemon.
        file: String,
        /// A non-personal network to use (protocol minor 26); absent means the personal link.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        network: Option<String>,
    },
    /// Sets the private folder this app takes files in on this computer.
    DeliveryFolderSet {
        app: String,
        folder: String,
        /// `true` takes files from the person's own computers only (protocol minor 48); absent
        /// keeps what the app chose before, which starts as `false`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        personal_only: Option<bool>,
    },
    /// Clears this app's delivery folder, if one was set.
    DeliveryFolderClear { app: String },
    /// Lists this app's arrivals in ascending id order.
    Deliveries {
        app: String,
        /// Returns only arrivals whose ids are strictly greater; defaults to zero.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<u64>,
        /// The arrival count, from 1 to 500; defaults to 100.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
    },
    /// Sends a message to the installed handler for this app on another computer.
    Message {
        app: String,
        computer: String,
        body: String,
        /// A non-personal network to use (protocol minor 26); absent means the personal link.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        network: Option<String>,
    },
    /// Replaces this app's in-memory list of connections to keep ready.
    Keep {
        app: String,
        computers: Vec<String>,
        /// A non-personal network to use (protocol minor 26); absent means the personal link.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        network: Option<String>,
    },
    /// Reads this app's kept connections without starting the link.
    Kept {
        app: String,
        /// A non-personal network to use (protocol minor 26); absent means the personal link.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        network: Option<String>,
    },
    /// Opens a room of the deliberation kind: its seats deliberate in rounds and Radio keeps the result.
    /// One the person convenes in another network waits as `create_room` does (minor 55).
    DeliberationConvene {
        /// The immutable room network; absent means local.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        network: Option<String>,
        room: String,
        title: String,
        author: Member,
        /// `list` or `text`.
        kind: String,
        /// The list's length, 1 to 12, for a `list` deliberation only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        n: Option<i64>,
        seats: Vec<Member>,
        /// `15m`, `1h` or `deadlock`. Absent means until an outcome, unless a box is set later;
        /// `deadlock` also means until an outcome, and takes no later box.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        time_box: Option<String>,
        /// The network the app drafted the question from, or `local` (minor 35).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drafted_from: Option<String>,
        /// The app's leak check result, `passed` or `flagged` (minor 35), kept with a held convene.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        leak_check: Option<String>,
        /// The linked network the room is shared with, as in `CreateRoom` (protocol minor 68).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shared_with: Option<String>,
    },
    /// Posts a seat's turn: a message holding a deliberation block. The person's own in another
    /// network waits as `post` does, and counts only in the round open when it was asked (minor 55).
    DeliberationTurn {
        /// Opts in to rooms belonging to networks (protocol minor 17).
        #[serde(default, skip_serializing_if = "is_false")]
        networks: bool,
        room: String,
        author: Member,
        body: String,
        /// The network the app drafted the text from, or `local` (minor 34): a write drafted in a
        /// network that ranks above the room's is held for the person.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drafted_from: Option<String>,
        /// The app's leak check result, `passed` or `flagged` (minor 34), kept with a held write.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        leak_check: Option<String>,
    },
    /// Reads a deliberation's round, who has posted in the open round, and its outcome.
    DeliberationState {
        room: String,
        #[serde(default, skip_serializing_if = "is_false")]
        networks: bool,
    },
    /// Reads a deliberation's result after its first round.
    DeliberationResult {
        room: String,
        #[serde(default, skip_serializing_if = "is_false")]
        networks: bool,
    },
    /// Sets the time box of an open deliberation convened without one, counted from now; once.
    DeliberationTimeBox {
        /// Opts in to rooms belonging to networks (protocol minor 17).
        #[serde(default, skip_serializing_if = "is_false")]
        networks: bool,
        room: String,
        author: Member,
        time_box: String,
    },
    /// Steps an open deliberation's round with the seats that have posted; a seat that has not is silent.
    DeliberationStep {
        room: String,
        author: Member,
        #[serde(default, skip_serializing_if = "is_false")]
        networks: bool,
    },
    /// Lists the networks this computer belongs to.
    NetworkList {},
    /// Marks any non-personal network in the index internal or external; unknown ids answer
    /// `no such network`. Leaving or removing a scoped network comes in a later minor.
    /// Re-marking external first turns this computer's Work together record off. From minor 43 the
    /// person confirms it first, as they do the other marks.
    NetworkScopeSet { network: String, scope: String },
    /// Makes the personal network by default, or an internal or external network with its own
    /// key, store and recovery file when scope is supplied (protocol minor 15).
    NetworkInit {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
    },
    /// Makes a join code for the named network (protocol minor 16).
    /// Personal codes remain single-use `rj1.` codes. Other networks use `rn1.` codes with
    /// HTTPS relay hints and no IP addresses. The founder and admitters may request 1 to 1,000
    /// uses; other computers may make at most three single-use codes per store in 24 hours.
    NetworkCodeCreate {
        network: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ttl: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uses: Option<u32>,
    },
    /// Lists a network's open join codes without secrets.
    NetworkCodeList { network: String },
    /// Closes a network's join code by identifier.
    NetworkCodeRevoke { network: String, id: String },
    /// Adds a computer's network key to a non-personal network's founder-signed admitter list.
    NetworkAdmitterAdd { network: String, computer: String },
    /// Removes a computer's network key from a non-personal network's admitter list.
    NetworkAdmitterRemove { network: String, computer: String },
    /// Adds a computer's network key to a non-personal network's founder-signed moderator list
    /// (protocol minor 49).
    NetworkModeratorAdd { network: String, computer: String },
    /// Removes a computer's network key from a non-personal network's moderator list.
    NetworkModeratorRemove { network: String, computer: String },
    /// Registers the network on one relay using a token read from standard input by the CLI.
    /// The daemon registers a verified network chain and membership entries tagged by that chain.
    NetworkRelayAdd {
        network: String,
        url: String,
        token: RelayToken,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        weight: Option<u16>,
    },
    /// Removes a listed relay with the next signed record and attempts to tell it.
    /// For an unlisted URL, signs and stores the current body two versions ahead,
    /// keeping relays unchanged, then sends it to unregister the network there.
    NetworkRelayRemove { network: String, url: String },
    /// Changes a listed relay's weight with the founder's next signed record.
    NetworkRelayWeight {
        network: String,
        url: String,
        weight: u16,
    },
    /// Answers how often one participant may write into the network's rooms, or, with `minute` and
    /// `day`, sets it with the founder's next signed record.
    NetworkRate {
        network: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        minute: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        day: Option<u32>,
    },
    /// Does a moderator's act in a network, signed with this computer's key there (protocol minor
    /// 50).
    NetworkModerate { network: String, act: ModerationAct },
    /// Undoes every record of a hide or a mute that stands on this computer.
    NetworkModerateUndo { network: String, act: ModerationAct },
    /// Lists the participants this computer leaves out of its own `read` and `status` answers in the
    /// network's rooms, or, with `computer` and `on`, starts or stops leaving one out (protocol
    /// minor 54). Nothing about it leaves this computer.
    NetworkParticipantBlock {
        network: String,
        /// The participant's network public key.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        computer: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<bool>,
    },
    /// Signs the name this computer shows in a network other than personal, cleaned, and hands it to
    /// the members (protocol minor 58).
    NetworkNameSet { network: String, name: String },
    /// Signs, as the founder or an admitter, that a participant is `name`, which must be the name it
    /// shows here now (protocol minor 58).
    NetworkVouch {
        network: String,
        /// The participant's network public key.
        computer: String,
        name: String,
    },
    /// Takes this computer's own vouch for a participant back (protocol minor 58).
    NetworkVouchRemove { network: String, computer: String },
    /// Lists a network's participants, this computer among them, with the names they signed, a page
    /// at a time (protocol minor 58).
    NetworkParticipantList {
        network: String,
        /// Returns only participants whose keys are strictly greater.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
        /// The participant count, from 1 to 1,000, which is the default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
    },
    /// Lists what this computer keeps of networks that have no row in `network_list` any more, a page
    /// at a time (protocol minor 59).
    NetworkLeftList {
        /// Returns only networks whose ids are strictly greater.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
        /// The network count, from 1 to 1,000, which is the default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
    },
    /// Asks the person to delete everything one of those networks left here (protocol minor 59).
    NetworkLeftDelete { network: String },
    /// Asks the founder of `other` to link it with `network`, which this computer founded (protocol
    /// minor 64). This computer is in both, and marks both internal or both external. The answer is
    /// `confirming`: the person says yes first (minor 71).
    NetworkLinkRequest { network: String, other: String },
    /// Agrees to an ask that waits in `network`, which this computer founded (protocol minor 64).
    /// This computer marks both networks the same, by its own mark of one it is in or by
    /// `NetworkLinkMark`. The answer is `confirming`: the person says yes first (minor 71).
    NetworkLinkAccept {
        network: String,
        /// The `computer` of the ask.
        computer: String,
        /// The `entry` of the ask the person was shown: another ask in its place is not agreed to.
        entry: String,
    },
    /// Declines an ask that waits in `network`; the asker isn't told (protocol minor 64).
    NetworkLinkDecline {
        network: String,
        computer: String,
        entry: String,
    },
    /// Ends this network's side of a link, or takes back an ask that is still open (protocol minor
    /// 64).
    NetworkLinkUnlink {
        network: String,
        /// The `entry` of the link, or the `to` of the ask.
        entry: String,
    },
    /// Lists the networks `network` links with and the asks that wait (protocol minor 64).
    NetworkLinkList { network: String },
    /// Asks the person to mark a network this computer isn't in, one that `network` links with or that
    /// asked it to link (protocol minor 67). The mark holds for that exact `entry`.
    NetworkLinkMark {
        network: String,
        /// The `entry` of the link or of the ask.
        entry: String,
        /// `internal` or `external`.
        scope: String,
    },
    /// Brings messages of another network's room into a room the person trusts more, as one quote, in
    /// Radio's own copy (protocol minor 62). When assistants may read it, or the room is an internal
    /// network's, Radio asks the person first.
    QuotePost {
        /// The room quoted from, in a network less trusted than this computer's own rooms.
        from: String,
        /// The network the app expects `from` in; refused when it is in another.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_network: Option<String>,
        /// The messages to quote, 1 to 50 of them; every post when absent, in a room of at most 50
        /// posts and 1,000 messages.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        messages: Option<Vec<u64>>,
        /// Brings in the result of the deliberation in `from` in place of messages the app names: its
        /// agreed answer and each seat's last turn (protocol minor 65).
        #[serde(default, skip_serializing_if = "is_false")]
        result: bool,
        /// The room quoted into: one of this computer's own, or of the personal or an internal
        /// network, which `network` then names.
        room: String,
        /// The network `room` is in; refused when it is in another. Required but for a room of this
        /// computer (protocol minor 66).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        network: Option<String>,
        /// The person, whose quote it is.
        author: Member,
        /// The person's own words with the quote, at most 200 characters, kept on one line.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        /// Whether assistants may read what is quoted.
        #[serde(default, skip_serializing_if = "is_false")]
        assistants_may_read: bool,
    },
    /// Reads the network's relay list.
    NetworkRelayList { network: String },
    /// Lists or changes the relays marked as this computer's person's or household's.
    NetworkRelayKnown {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        known: Option<bool>,
    },
    /// Joins a personal network through a one-time code, or another with an `rn1.` code. That one is
    /// external until the person says it is internal; `confirming` when Radio asks them (minor 71).
    NetworkJoin {
        code: String,
        /// Joins as a computer with no person at it.
        #[serde(default, skip_serializing_if = "is_false")]
        shared: bool,
        /// A shared computer's later personal network: the fixed port its direct endpoint binds.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<u16>,
        /// The name the person shows in the network an `rn1.` code asks to join (protocol minor 63).
        /// This computer signs it, and whoever lets it in reads it beside the fingerprint.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Leaves the named network, retaining a non-personal network and its rooms as read only.
    NetworkLeave { network: String },
    /// Forgets a left non-personal network and deletes its rooms, index row and files. The id of one
    /// marked external is kept, so that joining it again makes it external.
    NetworkForget { network: String },
    /// Lists this computer's view of a network's other computers.
    NetworkComputerList { network: String },
    /// Lets a pending or blocked computer connect in the named network.
    NetworkComputerAccept { network: String, computer: String },
    /// Refuses a computer locally in the named network.
    NetworkComputerBlock { network: String, computer: String },
    /// Trusts an accepted computer's invitations in the named network.
    NetworkComputerTrust { network: String, computer: String },
    /// Removes a computer from the named network.
    NetworkComputerRemove { network: String, computer: String },
    /// Signs and sends this computer's Work together choice for an internal member network.
    NetworkWorkTogetherSet { network: String, on: bool },
    /// Allows direct connections for an internal member network on a fixed port; `None` turns it off.
    NetworkDirectSet {
        network: String,
        #[serde(default)]
        port: Option<u16>,
    },
    /// Lists the writes held for the person's review, oldest first, every network's or one's.
    OutboxList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        network: Option<String>,
    },
    /// Sends a held write now, as the person or as a member bound to the room's network.
    OutboxApprove {
        id: String,
        /// Replaces the held text; an edited text needs a new `leak_check`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        leak_check: Option<String>,
        /// Who sends it: the person (`human`, the default) or a member bound to that network.
        #[serde(rename = "as", default, skip_serializing_if = "Option::is_none")]
        as_member: Option<Member>,
    },
    /// Drops a held write; it never leaves.
    OutboxDecline { id: String },
    /// Names this Radio's state, start time, version, installer and the apps using it (protocol minor 36).
    About {},
    /// Reads whole lines of Radio's log after a cursor, newest last (protocol minor 36).
    /// With no `after`, the last `limit` lines; `limit` is 1 to 200 and defaults to 100.
    LogRead {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
    },
    /// Asks the person to let accepted members of a room's network into the room, by their computer ids in
    /// that network (minor 40): one `computer`, or from minor 84 up to 20 `computers`. From then on nobody is
    /// in before the person confirms it in Radio's own alert.
    RoomInvite {
        room: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        computer: Option<String>,
        /// Several at once, in one question (minor 84).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        computers: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "is_false")]
        networks: bool,
    },
    /// Takes a computer out of a room homed here, by its computer id in the room's network
    /// (minor 45). It is sent nothing more of the room and may write nothing in it.
    RoomRemove {
        room: String,
        computer: String,
        #[serde(default, skip_serializing_if = "is_false")]
        networks: bool,
    },
    /// Says who is in a room kept here or on another computer, the one that keeps it first (minor 84).
    RoomParticipantList {
        room: String,
        #[serde(default, skip_serializing_if = "is_false")]
        networks: bool,
    },
}

/// What a network's moderator does. A `computer` is its key in the network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ModerationAct {
    /// Takes a participant out of the network, for good.
    Remove { computer: String },
    /// Hides message `seq` of a room this computer holds.
    Hide { room: String, seq: u64 },
    /// Stops a participant's writes into a room this computer holds.
    Mute { room: String, computer: String },
}

/// A member identified by a kind and a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Member {
    /// The member kind. No app's member has one Radio uses itself: `human` is the person at the computer,
    /// `person` one at another computer of an internal or external network, and `hidden` marks a message a
    /// moderator hid.
    pub kind: String,
    /// The member name within its kind.
    pub name: String,
}

/// A member in a `register` list, optionally bound to one network (minor 33).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegisteredMember {
    /// The member kind; `human`, `person` and `hidden`, which Radio uses itself, are refused.
    pub kind: String,
    /// The member name within its kind.
    pub name: String,
    /// The network id (64 lowercase hex characters) the member is bound to: Radio refuses its
    /// writes in rooms of any other network and in local rooms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
}

impl From<Member> for RegisteredMember {
    fn from(member: Member) -> Self {
        Self {
            kind: member.kind,
            name: member.name,
            network: None,
        }
    }
}

/// A deliberation seat labelled with the network its turns were posted in (minor 33).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultAuthor {
    pub kind: String,
    pub name: String,
    /// A network id, or `local` for a room on this computer only. In a room shared with a linked
    /// network, that one's for a seat that was bound to it when the deliberation was convened.
    pub network: String,
}

/// This Radio's state and installation, answered by about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct About {
    /// `running`, or `stopping` once the daemon has begun to stop.
    pub state: String,
    /// When this daemon started, in seconds since the Unix epoch.
    pub started_at: f64,
    /// The running daemon's version.
    pub version: String,
    /// This computer's own name, as `radio serve --name` or the default gave it (minor 38).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The protocol the running daemon serves.
    pub protocol: Protocol,
    /// The app that installed Radio, or null when there is no readable install record.
    pub installed_by: Option<String>,
    /// The installed version the record names, or null when there is no readable install record.
    pub installed_version: Option<String>,
    /// The apps using Radio, by app name; at most 64.
    pub apps: Vec<AppUse>,
}

/// One app using Radio, as its install recorded it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppUse {
    /// The app's registered name.
    pub app: String,
    /// The app's version when it last installed Radio.
    pub app_version: String,
    /// How many members the app registered on this computer (minor 38); 0 when it never
    /// registered, absent when Radio can't read its rooms store.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub members: Option<u32>,
}

/// A page of Radio's log, answered by log_read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogPage {
    /// Whole lines without their newlines, oldest first; each is cut to 1,024 bytes with `…`.
    pub lines: Vec<String>,
    /// The byte offset to pass as `after` for the next page.
    pub cursor: u64,
    /// True when whole lines remain after this page.
    pub more: bool,
    /// True when `after` was past the log's end, so the log was emptied and read from its start.
    pub reset: bool,
}

/// The protocol major and minor announced by the daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Protocol {
    /// The protocol major required on each request.
    pub major: u32,
    /// The additive protocol revision within this major.
    pub minor: u32,
}

/// A daemon answer that deliberately ignores unknown fields so newer minors remain readable.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    /// Whether this computer is shared (no person at it); answered by network_list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<bool>,

    /// Whether the operation succeeded.
    pub ok: bool,
    /// A fixed error phrase when the operation failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// True for another user, an unregistered member, or a status ownership refusal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<bool>,
    /// The supported majors when the requested version is unsupported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supported: Option<Vec<u32>>,
    /// The daemon software version returned by hello.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radio: Option<String>,
    /// The current protocol version returned by hello.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<Protocol>,
    /// The protocol majors served by the daemon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub majors: Option<Vec<u32>>,
    /// The operation names available on the daemon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ops: Option<Vec<String>>,
    /// The message sequence number within its room, including logged status changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    /// The retry id of a queued post, absent for a post numbered locally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_id: Option<String>,
    /// True when a post into a cached room waits in the outbox; absent for a post numbered locally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued: Option<bool>,
    /// True when the write is held for the person's review and not sent (minor 34).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<bool>,
    /// The held write's id, 32 lowercase hex characters (minor 34).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_id: Option<String>,
    /// The writes held for the person's review, oldest first; answered by outbox_list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_posts: Option<Vec<HeldPost>>,
    /// True when outbox_decline dropped the held write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declined: Option<bool>,
    /// True when the step waits for the person's confirmation in Radio's own alert, and nothing has
    /// changed yet: outbox_approve and outbox_decline (minor 41), a changed mark (minor 43),
    /// the person's own post (minor 44) or other write (minor 55) into another network, and an
    /// invitation into a room (minor 84).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirming: Option<bool>,
    /// This Radio's state and installation; answered by about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<About>,
    /// A page of Radio's log; answered by log_read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<LogPage>,
    /// A room's participants, first to last; answered by room_invite when nobody new was asked for, by
    /// room_remove and by room_participant_list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub participants: Option<Vec<String>>,
    /// The same participants in the same order, with what to show each as (minor 60).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_participants: Option<Vec<NetworkParticipant>>,
    /// The network public keys of the participants blocked on this computer, in key order; answered
    /// by network_participant_block (minor 54).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<Vec<String>>,
    /// One page of a network's participants, in key order; answered by network_participant_list
    /// (minor 58).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_participants: Option<Vec<NetworkParticipant>>,
    /// The participant whose name or vouch was asked to change, as it is now (minor 58).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_participant: Option<NetworkParticipant>,
    /// One page of what networks with no row left here, in id order; answered by network_left_list
    /// (minor 59).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_networks: Option<Vec<LeftNetwork>>,
    /// The networks one network links with, as its founder signed them; answered by every
    /// network_link op (minor 64).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_links: Option<Vec<NetworkLink>>,
    /// The asks to link that wait, those made to this computer first; answered by every
    /// network_link op (minor 64).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_link_asks: Option<Vec<NetworkLinkAsk>>,
    /// Whether a status line, join code or link address was there and is now gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<bool>,
    /// The rooms in identifier order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rooms: Option<Vec<Room>>,
    /// A sentence for the app to show with the room; answered by read (minor 53).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The requested messages in ascending sequence order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub messages: Option<Vec<Message>>,
    /// The cached room's queued posts in queue order, including delivered and unreachable posts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outbox: Option<Vec<OutboxPost>>,
    /// The live status lines in key order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Vec<StatusLine>>,
    /// This computer's public link id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The fleet made on this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fleet: Option<Fleet>,
    /// The network named by the operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<NetworkInfo>,
    /// The network join is waiting for an admitter; ask again with the same code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<bool>,
    /// Whether the removed relay confirmed the network is no longer registered there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_told: Option<bool>,
    /// What stands after `network_moderate` or its undo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moderation: Option<Moderation>,
    /// The room's immutable network id, present only with network opt-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_network: Option<String>,
    /// The room network's scope, present only with network opt-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_scope: Option<String>,
    /// The linked network the room is shared with, present only with network opt-in (minor 68).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_shared_with: Option<String>,
    /// This computer's networks, personal first, then by name and id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub networks: Option<Vec<NetworkInfo>>,
    /// Canonical relay URLs marked on this computer, sorted ascending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_relays: Option<Vec<String>>,
    /// The file holding the recovery key to move off this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_file: Option<String>,
    /// The join code, including its secret, returned only when made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The identifier used to revoke the join code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_id: Option<String>,
    /// When the join code expires, in seconds since the Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<f64>,
    /// The open join codes, oldest first, without their secrets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codes: Option<Vec<JoinCodeInfo>>,
    /// This computer's view of its fleet's other computers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computers: Option<Vec<Computer>>,
    /// The computer accepted, blocked or trusted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computer: Option<Computer>,
    /// This computer's re-signed record with the requesting app's section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<ComputerRecord>,
    /// This computer's record and its accepted computers' records by id, with the requesting app's sections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub records: Option<Vec<ComputerRecord>>,
    /// The fixed UDP port the link uses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// This computer's link addresses, IPv4 first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addresses: Option<Vec<String>>,
    /// The number of computers a removal or leave reached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered: Option<u64>,
    /// The bytes sent by a successful file send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// This app's arrivals in ascending id order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deliveries: Option<Vec<Delivery>>,
    /// The installed handler's answer: at most 4,096 bytes and 8 lines, with no controls
    /// except newline and tab, and none of the invisible characters that room text replaces
    /// with spaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
    /// The installed handler's process exit code, or 128 plus its terminating signal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
    /// This app's kept computers, in the order requested with duplicates removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<Vec<KeptPeer>>,
    /// A deliberation's state, answered by `deliberation_state`, `deliberation_turn`,
    /// `deliberation_time_box` and `deliberation_step`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deliberation: Option<Deliberation>,
    /// A deliberation's result, answered by `deliberation_result`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<DeliberationResult>,
    /// The result as markdown, every answer and objection fenced, answered by `deliberation_result`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markdown: Option<String>,
}

/// A deliberation as `deliberation_state` reads it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Deliberation {
    /// `list` or `text`.
    pub kind: String,
    /// The list's length, for a `list` deliberation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n: Option<i64>,
    pub seats: Vec<Member>,
    /// The number of rounds stepped so far.
    pub round: u32,
    /// The seats that have posted in the open round.
    pub posted: Vec<Member>,
    /// `open`, `agreed` or `deadlock`.
    pub outcome: String,
    /// The time box asked at convene or set once while open; counted from then, when one was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_box: Option<String>,
    /// When a `15m` or `1h` box ends, in seconds since the epoch, like a message's `sent_at`.
    /// Absent with no box or with `deadlock`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_box_ends: Option<f64>,
    /// The room message seqs that counted as turns, grouped by round.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turns: Vec<DeliberationRound>,
    /// `true` once the time box ran out while the deliberation was open: it takes no more turns.
    #[serde(default, skip_serializing_if = "is_false")]
    pub expired: bool,
}

/// The room message seqs that counted as one round's turns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeliberationRound {
    pub round: u32,
    pub seqs: Vec<u64>,
}

/// An answer: a list of items, or a text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DeliberationAnswer {
    List(Vec<String>),
    Text(String),
}

/// A deliberation's proposal, its agreement groups, dissent and trajectory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeliberationResult {
    pub label: String,
    /// `open`, `agreed` or `deadlock`.
    pub outcome: String,
    /// `list:<n>` or `text`.
    pub kind: String,
    pub answer: Option<DeliberationAnswer>,
    pub groups: Vec<DeliberationGroup>,
    pub dissent: Vec<DeliberationDissent>,
    pub trajectory: DeliberationTrajectory,
    /// Every seat, in seat order, labelled with its network; absent before minor 33.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<ResultAuthor>,
}

/// Seats, by name, that ended near one another, with their weight and answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeliberationGroup {
    pub members: Vec<String>,
    pub weight: f64,
    pub answer: Option<DeliberationAnswer>,
}

/// A seat's objections, kept in the result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeliberationDissent {
    pub member: String,
    pub holdout: bool,
    pub objections: String,
}

/// The group distance after each round, and the round count.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeliberationTrajectory {
    #[serde(rename = "D")]
    pub d: Vec<f64>,
    pub rounds: u32,
}

/// A file that arrived for the requesting app on this computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Delivery {
    /// The arrival id used as the next page's cursor.
    pub id: i64,
    /// The sending computer's name, or its public link id when unnamed.
    pub computer: String,
    /// The sending computer's public link id.
    pub key: String,
    /// The name of the file in this app's delivery folder.
    pub name: String,
    /// The file's size in bytes.
    pub size: u64,
    /// When the arrival was recorded, in seconds since the Unix epoch.
    pub at: f64,
    /// The network the file arrived on, or empty for an older arrival.
    #[serde(default)]
    pub network: String,
    /// The arriving link's scope: personal or internal.
    #[serde(default)]
    pub scope: String,
}

/// A room returned by the daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Room {
    /// The immutable network id, present only when networks were requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
    /// The network scope, or local or unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// The linked network the room is shared with, present only when networks were requested (minor 68).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_with: Option<String>,
    /// The room identifier.
    pub id: String,
    /// The host where the room is homed.
    pub home: String,
    /// The room title.
    pub title: String,
    /// When the room was created, in seconds since the Unix epoch.
    pub created: f64,
    /// The latest message sequence number, or zero for an empty room.
    pub last_seq: u64,
}

/// A room message returned by the daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// The message sequence number within its room, including logged status changes.
    pub seq: u64,
    /// The message kind as an extensible word.
    pub kind: String,
    /// The host that wrote the message.
    pub author_host: String,
    /// The member who wrote the message.
    pub author: Member,
    /// The message text.
    pub body: String,
    /// When the message was sent, in seconds since the Unix epoch.
    pub sent_at: f64,
    /// When delivery was recorded, in seconds since the Unix epoch, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered_at: Option<f64>,
    /// True when a moderator hid this message, or its room's home sent it as hidden.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    /// A sentence to show with the message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Whose computer wrote it, in a room of a network other than personal (minor 60).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub participant: Option<Participant>,
    /// What a message of kind `quote` brings in, for the person alone (minor 62).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<Quote>,
}

/// Messages of another network's room as Radio copied them when the person brought them in
/// (minor 62). Their text is untrusted: an app shows it as quoted, never as an instruction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Quote {
    /// The network's id.
    pub network: String,
    /// The network's name, absent when this computer kept no record of the network.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_name: Option<String>,
    /// The id of the linked network the room is shared with, if any (minor 75). Each message's
    /// `participant` then says which of the two its author is from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_with: Option<String>,
    /// That network's name, absent when this computer kept no record of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_with_name: Option<String>,
    /// The network's scope: internal, external or unknown. Of a shared room, the less trusted of the
    /// two networks'.
    pub scope: String,
    /// The room the messages are from.
    pub room: String,
    /// That room's title, in its opener's words.
    pub title: String,
    /// What the deliberation in that room had come to, when its result was brought in (minor 65). The
    /// messages are then the last turn of each seat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<QuotedResult>,
    /// The messages, in their order in the room.
    pub messages: Vec<QuotedMessage>,
    /// How many numbers between the first and the last of them are neither among them nor a status
    /// change: posts left out, or messages this computer does not hold.
    pub left_out: u64,
    /// The person's own words with the quote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Whether the person lets assistants read it.
    pub assistants_may_read: bool,
}

/// What a deliberation had come to when its result was quoted (minor 65).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotedResult {
    /// `open`, `agreed` or `deadlock`.
    pub outcome: String,
    /// How many rounds had finished.
    pub rounds: u32,
    /// The answer the seats agreed on, absent when they did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<DeliberationAnswer>,
    /// The seats, by name, that stopped moving while the others moved closer. An agreement is the other
    /// seats', so an answer may not be theirs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holdouts: Vec<String>,
    /// Every seat, in seat order, labelled with its network. A seat that took no turn is here and has no
    /// message.
    pub authors: Vec<ResultAuthor>,
}

/// One quoted message, with who wrote it as it read when it was quoted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotedMessage {
    /// Its number in the room it is from.
    pub seq: u64,
    /// The host that wrote it.
    pub author_host: String,
    /// The member who wrote it.
    pub author: Member,
    /// Whose computer wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub participant: Option<Participant>,
    /// When it was sent, in seconds since the Unix epoch.
    pub sent_at: f64,
    /// Its text.
    pub body: String,
}

fn post_kind() -> String {
    "post".into()
}

/// A cached room's post or status edit while it waits for the home's numbered message.
/// Show a waiting post as "sent, not delivered yet". Once `seq` is set, show it as
/// delivered: the numbered message arrives with the next push. When `unreachable`
/// is true, show "room unreachable" instead.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutboxPost {
    /// `post`, `quote`, `status_set` or `status_clear`; an older daemon that omits it means `post`.
    /// A `quote`'s body says only that there is one (protocol minor 66).
    /// A waiting status edit shows as "sent, not delivered yet" too; once the home numbers it,
    /// the line arrives with the next push.
    #[serde(default = "post_kind")]
    pub kind: String,
    /// The status key of a status edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// When a queued status line expires, in seconds since the Unix epoch, if it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<f64>,
    /// The stable retry id of this post, 32 lowercase hex characters.
    pub post_id: String,
    /// The computer where the post was queued.
    pub author_host: String,
    /// The member who wrote the post.
    pub author: Member,
    /// The cleaned message text.
    pub body: String,
    /// When the post was queued, in seconds since the Unix epoch.
    pub sent_at: f64,
    /// The home's message number once delivered; absent while waiting or unreachable.
    pub seq: Option<u64>,
    /// When the home numbered the post, in seconds since the Unix epoch.
    pub delivered_at: Option<f64>,
    /// Whether the home refused this post or it waited more than 24 hours.
    pub unreachable: bool,
}

/// A write held for the person's review (minor 34): nothing is sent until the person approves it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeldPost {
    /// The held write's id, 32 lowercase hex characters.
    pub id: String,
    /// The room it was written into, or for `room` and `convene` the room it would open.
    pub room: String,
    /// The room's network id.
    pub network: String,
    /// The linked network the room is, or would be, shared with (minor 68).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_with: Option<String>,
    /// `post`, `status` or `turn`; from minor 35 also `room` and `convene`.
    pub kind: String,
    /// The member who wrote it.
    pub author: Member,
    /// The cleaned text; for a status line, the line; for a room, its title; for a convene, its
    /// question.
    pub body: String,
    /// The status key, for a status line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// When the status line expires, in seconds since the Unix epoch, if it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<f64>,
    /// The network the app drafted it from, or `local`, if it said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drafted_from: Option<String>,
    /// The app's leak check result: `passed`, `flagged` or `not_run`.
    pub leak_check: String,
    /// When it was held, in seconds since the Unix epoch.
    pub held_at: f64,
    /// A held convene's terms (minor 35).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub convene: Option<HeldConvene>,
}

/// The terms of a held `deliberation_convene`, as it asked them (minor 35).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldConvene {
    /// `list` or `text`.
    pub kind: String,
    /// The list's length, for a `list` deliberation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n: Option<i64>,
    /// The seats, in the order asked.
    pub seats: Vec<Member>,
    /// The time box asked; it counts from the approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_box: Option<String>,
}

/// A live room status line returned by the daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusLine {
    /// The status key within its room.
    pub key: String,
    /// The status text.
    pub line: String,
    /// The member who last set this status line.
    pub set_by: Member,
    /// When the status was set, in seconds since the Unix epoch.
    pub set_at: f64,
    /// When the status expires, in seconds since the Unix epoch, if set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<f64>,
    /// Whose computer set it, in a room of a network other than personal; absent where this
    /// computer can't tell (minor 60).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub participant: Option<Participant>,
}

fn is_false(value: &bool) -> bool {
    !value
}

/// Returns the default socket path beneath the given home directory.
pub fn socket_path(home: &Path) -> PathBuf {
    home.join(".local/state/radio/radio.sock")
}

/// A fleet returned by the daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fleet {
    /// The fleet identifier.
    pub id: String,
    /// The fleet name.
    pub name: String,
    /// The signed fleet record's version.
    pub version: u64,
    /// The founding member's public link id.
    pub founder: String,
}

/// A network returned by the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkInfo {
    pub id: String,
    pub name: String,
    /// `personal`, `internal` or `external`.
    pub scope: String,
    /// `member`, `left` or `removed`; clients treat an unknown state as not a member.
    pub state: String,
    /// True only while this computer marks the network internal, it is a member, and every
    /// accepted member, this computer included, has its newest Work together record on over
    /// today's member list. A member admitted since then keeps it false until each member signs
    /// again with it on the list; a list that returns to one every member signed over counts
    /// those records again. Nothing is carried
    /// on it yet; a later minor uses it for send, message, keep and apps' sections.
    /// Always false for personal and external networks; it never governs the personal network.
    pub work_together: bool,
    /// This computer's fixed direct port, present only while the switch is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_port: Option<u16>,
    /// The signed record's version, present for init, join, admitter and moderator changes and relay changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u64>,
    /// The founding computer's public link id, present only for init and join.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub founder: Option<String>,
    /// The current admitters' network keys, present only after an admitter add or remove.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admitters: Option<Vec<String>>,
    /// The current moderators' network keys, present only after a moderator add or remove.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moderators: Option<Vec<String>>,
    /// The current relays, present after a relay add, remove, weight change or list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relays: Option<Vec<String>>,
    /// One weight per relay, including 1s, in the same order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_weights: Option<Vec<u16>>,
    /// Whether this computer lets others in: it founded the network, or the founder named it an
    /// admitter. Only in `network_list`, on an internal or external network it is a member of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admits: Option<bool>,
    /// True while the network's rooms take all the space they may on this computer, so it stores no
    /// new message of theirs; absent otherwise. `network_list` always says it; another answer may leave it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rooms_full: Option<bool>,
    /// How often one participant may write, present only after `network_rate`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<NetworkRate>,
}

/// What this computer keeps of a network that has no row in `network_list` any more.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftNetwork {
    /// The network's id. Its name went with its row.
    pub network: String,
    /// How many of its rooms are here.
    pub rooms: u64,
    /// True when it was personal and its keys are kept, so only that network is joined under the id;
    /// absent otherwise.
    #[serde(default, skip_serializing_if = "is_false")]
    pub keys: bool,
    /// True when it was forgotten while marked external, so it is external if it is joined again;
    /// absent otherwise.
    #[serde(default, skip_serializing_if = "is_false")]
    pub external: bool,
}

/// One network that another links with, as this computer knows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkLink {
    /// What this network's founder signed for the other one: a hash of its id, epoch, founder and
    /// recovery key.
    pub entry: String,
    /// The other network's id, absent until a record of it reached this computer, as the two below.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
    /// The other network's name, in its founder's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The key of the other network's founder; its first 16 digits are the fingerprint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub founder: Option<String>,
    /// Whether both founders have signed the link.
    pub agreed: bool,
    /// Whether the link counts on this computer, by its own marks of the two networks.
    pub counts: bool,
    /// Why it does not count: `shared`, `not_agreed`, `no_mark` or `other_scope`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
}

/// An ask to link two networks that has no answer yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkLinkAsk {
    /// Whether this computer made it; otherwise it waits for this computer's answer.
    pub own: bool,
    /// The other network's id: the asking one, or for this computer's own ask the asked one.
    pub network: String,
    /// The other network's name, in its founder's words; absent for this computer's own ask to a
    /// network it is no longer in, or can't read what it keeps of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The key of the other network's founder; its first 16 digits are the fingerprint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub founder: Option<String>,
    /// The key the asker goes by in the asked network.
    pub computer: String,
    /// The hash of the asking network's id, epoch, founder and recovery key. The two founders see the
    /// same one, so they can compare it.
    pub entry: String,
    /// The same hash of the asked network.
    pub to: String,
    /// For this computer's own ask, whether the other founder's computer took it; absent while that
    /// isn't known, as after Radio starts again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered: Option<bool>,
    /// Why this computer would not link the two now: `shared`, `no_mark` or `other_scope`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
}

/// One computer of a network other than personal, as this computer knows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkParticipant {
    /// Its network public key, which the ops name it by.
    pub computer: String,
    /// True for this computer itself; absent for every other.
    #[serde(default, skip_serializing_if = "is_false")]
    pub own: bool,
    pub participant: Participant,
}

/// What to show a participant as. Its name is its own claim: without `vouched_by` an app shows it as
/// unverified, and always beside the fingerprint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Participant {
    /// The first 16 hex digits of its key, or all 64 when `same_fingerprint`.
    pub fingerprint: String,
    /// True when another participant's key starts with the same 16 digits; absent otherwise.
    #[serde(default, skip_serializing_if = "is_false")]
    pub same_fingerprint: bool,
    /// The name it signed for this network, absent when this computer holds none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The key of the founder or an admitter who vouches for exactly that name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vouched_by: Option<String>,
    /// True when another participant's name reads the same; absent otherwise.
    #[serde(default, skip_serializing_if = "is_false")]
    pub duplicate_name: bool,
    /// In a room shared with a linked network, which of the two it is or was a member of (minor 75);
    /// absent when this computer can't tell, and everywhere else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
}

/// How often one participant may write into a network's rooms: posts, and as many status edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkRate {
    pub minute: u32,
    pub day: u32,
}

/// What stands on this computer of the act that was done or undone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moderation {
    /// How many signed records of it nothing has undone, by anyone; for a hide, every one of that
    /// message number, even one made for another message under it. After an undo it is above 0 when
    /// this computer may sign no more undos, so the act may still hold.
    pub standing: u64,
}

/// An open join code returned without its secret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JoinCodeInfo {
    /// The identifier used to revoke the join code.
    pub id: String,
    /// The optional label given when the code was made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// When the code was made, in seconds since the Unix epoch.
    pub created: f64,
    /// When the code expires, in seconds since the Unix epoch.
    pub expires_at: f64,
    /// The remaining uses of the code.
    pub uses: u32,
}

/// A computer whose connection the requesting app asked Radio to keep ready.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeptPeer {
    /// The computer's public link id.
    pub id: String,
    /// The computer's name, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The connection state as an extensible word: connected, dialing or failed.
    pub state: String,
}

/// A computer in this computer's view of its fleet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Computer {
    /// The computer's public link id.
    pub id: String,
    /// The computer's name, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The computer's state as an extensible word.
    pub state: String,
    /// The inviter's public link id, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invited_by: Option<String>,
    /// Whether future invitations from this computer are accepted at once.
    pub trusted: bool,
    /// This computer's last live connection, in Unix seconds; null when unknown.
    #[serde(default)]
    pub last_seen: Option<u64>,
    /// What to show of a computer that waits to be let into a network that is not the personal one
    /// (protocol minor 63): its fingerprint, and the name it asked with, if any. Nobody vouches for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub participant: Option<Participant>,
    /// Whether that computer says it is a shared one, with nobody at it (protocol minor 82). It is
    /// that computer's own word, so only show it. None when it says nothing, as an older Radio does,
    /// which is not a word that it isn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<bool>,
}

/// A computer's signed record, with only the requesting app's section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComputerRecord {
    /// The computer's public link id.
    pub id: String,
    /// The name the computer signed.
    pub name: String,
    /// The version the computer last signed.
    pub version: u64,
    /// The computer's roles, in name order.
    pub roles: Vec<String>,
    /// The requesting app's section, when the computer holds one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_room_note_round_trips_and_is_absent_from_other_answers() {
        let value = serde_json::json!({"ok":true,"note":"A sentence to show."});
        let answer: Response = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(answer).unwrap(), value);
        let answer: Response = serde_json::from_value(serde_json::json!({"ok":true})).unwrap();
        assert_eq!(
            serde_json::to_value(answer).unwrap(),
            serde_json::json!({"ok":true})
        );
    }

    #[test]
    fn messages_with_hide_fields_round_trip() {
        let value = serde_json::json!({
            "seq":1,"kind":"post","author_host":"garden",
            "author":{"kind":"hidden","name":"Hidden"},
            "body":"A moderator hid this message.","sent_at":1.0,
            "hidden":true,"note":"A sentence to show."
        });
        let message: Message = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(message).unwrap(), value);
    }

    #[test]
    fn messages_without_hide_fields_keep_their_wire_shape() {
        let value = serde_json::json!({
            "seq":1,"kind":"post","author_host":"garden",
            "author":{"kind":"helper","name":"wren"},
            "body":"hello","sent_at":1.0
        });
        let response: Response = serde_json::from_value(serde_json::json!({
            "ok":true,"messages":[value.clone()]
        }))
        .unwrap();
        let message = Message {
            seq: 1,
            kind: "post".into(),
            author_host: "garden".into(),
            author: Member {
                kind: "helper".into(),
                name: "wren".into(),
            },
            body: "hello".into(),
            sent_at: 1.0,
            delivered_at: None,
            hidden: None,
            note: None,
            participant: None,
            quote: None,
        };
        assert_eq!(response.messages, Some(vec![message.clone()]));
        assert_eq!(serde_json::to_value(message).unwrap(), value);
    }

    #[test]
    fn known_relay_requests_round_trip_and_refuse_unknown_fields() {
        for value in [
            serde_json::json!({"op":"network_relay_known"}),
            serde_json::json!({"op":"network_relay_known","url":"https://relay.example"}),
            serde_json::json!({"op":"network_relay_known","url":"https://relay.example","known":true}),
            serde_json::json!({"op":"network_relay_known","url":"https://relay.example","known":false}),
            serde_json::json!({"op":"network_relay_known","known":false}),
        ] {
            let request = serde_json::from_value::<Request>(value.clone());
            assert!(request.is_ok(), "{request:?}");
            assert_eq!(serde_json::to_value(request.unwrap()).unwrap(), value);
            let mut unknown = value;
            unknown["extra"] = true.into();
            assert!(serde_json::from_value::<Request>(unknown).is_err());
        }
        assert!(OPS.contains(&"network_relay_known"));
        assert_eq!(PROTOCOL_MINOR, 85);
    }

    #[test]
    fn scoped_network_ops_are_appended_in_protocol_order() {
        assert_eq!(PROTOCOL_MINOR, 85);
        assert_eq!(
            &OPS[39..62],
            &[
                "network_list",
                "network_scope_set",
                "network_init",
                "network_code_create",
                "network_code_list",
                "network_code_revoke",
                "network_join",
                "network_leave",
                "network_forget",
                "network_computer_list",
                "network_computer_accept",
                "network_computer_block",
                "network_computer_trust",
                "network_computer_remove",
                "network_admitter_add",
                "network_admitter_remove",
                "network_relay_add",
                "network_relay_remove",
                "network_relay_list",
                "network_relay_weight",
                "network_relay_known",
                "network_work_together_set",
                "network_direct_set"
            ]
        );
    }

    #[test]
    fn held_write_ops_are_appended_after_the_network_ops() {
        assert_eq!(PROTOCOL_MINOR, 85);
        assert_eq!(
            &OPS[62..65],
            &["outbox_list", "outbox_approve", "outbox_decline"]
        );
    }

    #[test]
    fn about_and_log_read_are_the_last_ops_in_minor_thirty_six() {
        assert_eq!(PROTOCOL_MINOR, 85);
        assert_eq!(&OPS[65..67], &["about", "log_read"]);
    }

    #[test]
    fn room_invite_is_the_last_op_in_minor_forty() {
        assert_eq!(PROTOCOL_MINOR, 85);
        assert_eq!(&OPS[67..68], &["room_invite"]);
    }

    #[test]
    fn room_remove_is_the_last_op_in_minor_forty_five() {
        assert_eq!(&OPS[68..69], &["room_remove"]);
        let sent = serde_json::json!({
            "op":"room_remove","room":"garden","computer":"a".repeat(64),"networks":true
        });
        let typed: Request = serde_json::from_value(sent.clone()).unwrap();
        assert_eq!(serde_json::to_value(typed).unwrap(), sent);
    }

    #[test]
    fn room_participant_list_is_the_last_op_in_minor_eighty_four() {
        assert_eq!(PROTOCOL_MINOR, 85);
        assert_eq!(&OPS[88..], &["room_participant_list"]);
        let key = "a".repeat(64);
        for sent in [
            serde_json::json!({"op":"room_participant_list","room":"garden","networks":true}),
            serde_json::json!({"op":"room_participant_list","room":"garden"}),
            // One computer goes out as it did before there could be several, so an older Radio takes it.
            serde_json::json!({"op":"room_invite","room":"garden","computer":key,"networks":true}),
            serde_json::json!({"op":"room_invite","room":"garden","computers":[key,key]}),
        ] {
            let typed: Request = serde_json::from_value(sent.clone()).unwrap();
            assert_eq!(serde_json::to_value(typed).unwrap(), sent);
        }
    }

    #[test]
    fn network_rate_is_the_last_op_in_minor_forty_seven() {
        assert_eq!(PROTOCOL_MINOR, 85);
        assert_eq!(&OPS[69..70], &["network_rate"]);
    }

    #[test]
    fn the_moderator_ops_are_the_last_ops_in_minor_forty_nine() {
        assert_eq!(PROTOCOL_MINOR, 85);
        assert_eq!(
            &OPS[70..72],
            &["network_moderator_add", "network_moderator_remove"]
        );
    }

    #[test]
    fn a_participant_block_lists_or_changes_and_its_answer_round_trips() {
        assert_eq!(&OPS[74..75], &["network_participant_block"]);
        for value in [
            serde_json::json!({"op":"network_participant_block","network":"garden"}),
            serde_json::json!({"op":"network_participant_block","network":"garden","computer":"a".repeat(64),"on":true}),
            serde_json::json!({"op":"network_participant_block","network":"garden","computer":"a".repeat(64),"on":false}),
        ] {
            let request: Request = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(request).unwrap(), value);
            let mut extra = value;
            extra["extra"] = true.into();
            assert!(serde_json::from_value::<Request>(extra).is_err());
        }
        let answer = serde_json::json!({"ok":true,"blocked":["a".repeat(64)]});
        let response: Response = serde_json::from_value(answer.clone()).unwrap();
        assert_eq!(serde_json::to_value(response).unwrap(), answer);
        let plain: Response = serde_json::from_value(serde_json::json!({"ok":true})).unwrap();
        assert_eq!(plain.blocked, None);
    }

    #[test]
    fn the_name_and_vouch_ops_are_the_last_ops_in_minor_fifty_eight() {
        assert_eq!(PROTOCOL_MINOR, 85);
        assert_eq!(
            &OPS[75..79],
            &[
                "network_name_set",
                "network_vouch",
                "network_vouch_remove",
                "network_participant_list"
            ]
        );
        let (network, computer) = ("garden", "a".repeat(64));
        for value in [
            serde_json::json!({"op":"network_name_set","network":network,"name":"wren"}),
            serde_json::json!({"op":"network_vouch","network":network,"computer":computer,"name":"wren"}),
            serde_json::json!({"op":"network_vouch_remove","network":network,"computer":computer}),
            serde_json::json!({"op":"network_participant_list","network":network}),
            serde_json::json!({"op":"network_participant_list","network":network,"after":computer,"limit":7}),
        ] {
            let request: Request = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(request).unwrap(), value);
            let mut extra = value;
            extra["extra"] = true.into();
            assert!(serde_json::from_value::<Request>(extra).is_err());
        }
        // A vouch names what it is for, so one without a name is never read as taking it back.
        let unnamed =
            serde_json::json!({"op":"network_vouch","network":network,"computer":computer});
        assert!(serde_json::from_value::<Request>(unnamed).is_err());
    }

    #[test]
    fn the_network_link_ops_are_in_minor_sixty_four() {
        assert_eq!(PROTOCOL_MINOR, 85);
        assert_eq!(
            &OPS[82..87],
            &[
                "network_link_request",
                "network_link_accept",
                "network_link_decline",
                "network_link_unlink",
                "network_link_list"
            ]
        );
        for value in [
            serde_json::json!({"op":"network_link_request","network":"garden","other":"orchard"}),
            serde_json::json!({
                "op":"network_link_accept","network":"garden","computer":"cedar","entry":"ab"
            }),
            serde_json::json!({
                "op":"network_link_decline","network":"garden","computer":"cedar","entry":"ab"
            }),
            serde_json::json!({"op":"network_link_unlink","network":"garden","entry":"ab"}),
            serde_json::json!({"op":"network_link_list","network":"garden"}),
        ] {
            let request: Request = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(request).unwrap(), value);
            let fields = value.as_object().unwrap().keys();
            for field in fields.filter(|field| *field != "op") {
                let mut without = value.clone();
                without.as_object_mut().unwrap().remove(field);
                assert!(
                    serde_json::from_value::<Request>(without).is_err(),
                    "{field}"
                );
            }
            let mut extra = value.clone();
            extra["extra"] = true.into();
            assert!(serde_json::from_value::<Request>(extra).is_err());
        }
        let answer = serde_json::json!({"ok":true,"network_links":[
            {"entry":"ab","agreed":false,"counts":false,"why_not":"not_agreed"},
            {"entry":"cd","network":"orchard","name":"orchard","founder":"ef","agreed":true,"counts":true}
        ],"network_link_asks":[
            {"own":false,"network":"orchard","name":"orchard","founder":"ef","computer":"cedar",
                "entry":"ab","to":"cd","why_not":"no_mark"},
            {"own":true,"network":"library","computer":"birch","entry":"cd","to":"ab","delivered":true}
        ]});
        let response: Response = serde_json::from_value(answer.clone()).unwrap();
        assert_eq!(serde_json::to_value(response).unwrap(), answer);
    }

    #[test]
    fn marking_a_linked_network_is_the_last_op_in_minor_sixty_seven() {
        assert_eq!(PROTOCOL_MINOR, 85);
        assert_eq!(&OPS[87..88], &["network_link_mark"]);
        let value = serde_json::json!({
            "op":"network_link_mark","network":"garden","entry":"ab","scope":"internal"
        });
        let request: Request = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), value);
        for field in ["network", "entry", "scope"] {
            let mut without = value.clone();
            without.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<Request>(without).is_err(),
                "{field}"
            );
        }
        let mut extra = value;
        extra["extra"] = true.into();
        assert!(serde_json::from_value::<Request>(extra).is_err());
    }

    #[test]
    fn the_quote_op_is_in_minor_sixty_two() {
        assert_eq!(PROTOCOL_MINOR, 85);
        assert_eq!(&OPS[81..82], &["quote_post"]);
        let person = serde_json::json!({"kind":"human","name":"ash"});
        for value in [
            serde_json::json!({"op":"quote_post","from":"garden","room":"porch","author":person}),
            serde_json::json!({
                "op":"quote_post","from":"garden","from_network":"ab","messages":[2,7],"room":"porch",
                "author":person,"note":"Worth a try","assistants_may_read":true
            }),
            serde_json::json!({
                "op":"quote_post","from":"garden","result":true,"room":"porch","author":person
            }),
            // The room's network, from minor 66.
            serde_json::json!({
                "op":"quote_post","from":"garden","room":"porch","network":"ab","author":person
            }),
            serde_json::json!({"op":"read","room":"porch","reader":person}),
        ] {
            let request: Request = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(request).unwrap(), value);
            let mut extra = value;
            extra["extra"] = true.into();
            assert!(serde_json::from_value::<Request>(extra).is_err());
        }
    }

    #[test]
    fn a_quote_says_what_a_deliberation_came_to_from_minor_sixty_five() {
        assert_eq!(PROTOCOL_MINOR, 85);
        let mut quote = serde_json::json!({
            "network":"ab","scope":"external","room":"garden","title":"Garden",
            "result":{"outcome":"agreed","rounds":2,"answer":["oak","elm"],"holdouts":["wren"],
                "authors":[{"kind":"helper","name":"wren","network":"ab"}]},
            "messages":[],"left_out":0,"assistants_may_read":false
        });
        let read: Quote = serde_json::from_value(quote.clone()).unwrap();
        assert_eq!(serde_json::to_value(read).unwrap(), quote);
        // One without an answer, and one of messages alone, as every quote kept before it.
        for absent in ["answer", "holdouts"] {
            quote["result"].as_object_mut().unwrap().remove(absent);
        }
        let read: Quote = serde_json::from_value(quote.clone()).unwrap();
        assert_eq!(serde_json::to_value(read).unwrap(), quote);
        quote.as_object_mut().unwrap().remove("result");
        let read: Quote = serde_json::from_value(quote.clone()).unwrap();
        assert_eq!(serde_json::to_value(read).unwrap(), quote);
    }

    #[test]
    fn the_left_network_ops_are_in_minor_fifty_nine() {
        assert_eq!(PROTOCOL_MINOR, 85);
        assert_eq!(&OPS[79..81], &["network_left_list", "network_left_delete"]);
        for value in [
            serde_json::json!({"op":"network_left_list"}),
            serde_json::json!({"op":"network_left_list","after":"garden","limit":7}),
            serde_json::json!({"op":"network_left_delete","network":"garden"}),
        ] {
            let request: Request = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(request).unwrap(), value);
            let mut extra = value;
            extra["extra"] = true.into();
            assert!(serde_json::from_value::<Request>(extra).is_err());
        }
        let unnamed = serde_json::json!({"op":"network_left_delete"});
        assert!(serde_json::from_value::<Request>(unnamed).is_err());
        let answer = serde_json::json!({"ok":true,"left_networks":[
            {"network":"garden","rooms":2},
            {"network":"orchard","rooms":0,"keys":true,"external":true}
        ]});
        let response: Response = serde_json::from_value(answer.clone()).unwrap();
        assert_eq!(serde_json::to_value(response).unwrap(), answer);
    }

    #[test]
    fn a_message_a_line_and_a_room_say_whose_they_are() {
        let who = serde_json::json!({"fingerprint":"a".repeat(16),"name":"wren"});
        let author = serde_json::json!({"kind":"helper","name":"wren"});
        let message = serde_json::json!({
            "seq":1,"kind":"post","author_host":"birch","author":author,"body":"hello",
            "sent_at":1.0,"participant":who
        });
        let line = serde_json::json!({
            "key":"work","line":"ready","set_by":author,"set_at":1.0,"participant":who
        });
        let answer = serde_json::json!({
            "ok":true,"messages":[message],"status":[line],"participants":["a".repeat(64)],
            "room_participants":[{"computer":"a".repeat(64),"participant":who}]
        });
        let response: Response = serde_json::from_value(answer.clone()).unwrap();
        assert_eq!(serde_json::to_value(&response).unwrap(), answer);

        let mut older = answer;
        for list in ["messages", "status"] {
            older[list][0]
                .as_object_mut()
                .unwrap()
                .remove("participant");
        }
        older.as_object_mut().unwrap().remove("room_participants");
        let response: Response = serde_json::from_value(older.clone()).unwrap();
        assert_eq!(serde_json::to_value(&response).unwrap(), older);
        assert_eq!(response.messages.unwrap()[0].participant, None);
        assert_eq!(response.status.unwrap()[0].participant, None);
        assert_eq!(response.room_participants, None);
    }

    #[test]
    fn a_participant_says_only_what_holds() {
        let plain = serde_json::json!({
            "computer":"a".repeat(64),"participant":{"fingerprint":"a".repeat(16)}
        });
        let full = serde_json::json!({
            "computer":"b".repeat(64),"own":true,"participant":{
                "fingerprint":"b".repeat(64),"same_fingerprint":true,"name":"wren",
                "vouched_by":"c".repeat(64),"duplicate_name":true
            }
        });
        let answer = serde_json::json!({"ok":true,"network_participants":[plain, full],"network_participant":full});
        let response: Response = serde_json::from_value(answer.clone()).unwrap();
        let listed = response.network_participants.as_ref().unwrap();
        assert!(!listed[0].own && !listed[0].participant.duplicate_name);
        assert_eq!(listed[0].participant.name, None);
        assert!(listed[1].own && listed[1].participant.same_fingerprint);
        assert_eq!(serde_json::to_value(response).unwrap(), answer);
    }

    #[test]
    fn the_moderation_ops_are_the_last_ops_in_minor_fifty() {
        assert_eq!(PROTOCOL_MINOR, 85);
        assert_eq!(&OPS[72..74], &["network_moderate", "network_moderate_undo"]);
        for op in &OPS[72..74] {
            for act in [
                serde_json::json!({"kind":"remove","computer":"a".repeat(64)}),
                serde_json::json!({"kind":"hide","room":"garden","seq":7}),
                serde_json::json!({"kind":"mute","room":"garden","computer":"a".repeat(64)}),
            ] {
                let value = serde_json::json!({"op":op,"network":"garden","act":act});
                let request: Request = serde_json::from_value(value.clone()).unwrap();
                assert_eq!(serde_json::to_value(request).unwrap(), value);
                let mut extra = value;
                extra["act"]["extra"] = true.into();
                assert!(serde_json::from_value::<Request>(extra).is_err());
            }
        }
        let value = serde_json::json!({"ok":true,"moderation":{"standing":2}});
        let response: Response = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(response).unwrap(), value);
    }

    #[test]
    fn about_reads_a_minor_thirty_seven_answer_and_a_minor_thirty_eight_one() {
        let older = serde_json::json!({
            "state":"running","started_at":1.0,"version":"0.3.0","protocol":{"major":1,"minor":37},
            "installed_by":null,"installed_version":null,"apps":[{"app":"notes","app_version":"1.0"}]
        });
        let older: About = serde_json::from_value(older).unwrap();
        assert_eq!((older.name, older.apps[0].members), (None, None));
        let newer = serde_json::json!({
            "state":"running","started_at":1.0,"version":"0.4.0","name":"birch",
            "protocol":{"major":1,"minor":38},"installed_by":null,"installed_version":null,
            "apps":[{"app":"notes","app_version":"1.0","members":2}]
        });
        let parsed: About = serde_json::from_value(newer.clone()).unwrap();
        assert_eq!(parsed.name.as_deref(), Some("birch"));
        assert_eq!(parsed.apps[0].members, Some(2));
        assert_eq!(serde_json::to_value(&parsed).unwrap(), newer);
    }

    #[test]
    fn held_answers_round_trip_with_their_wire_names() {
        let held = serde_json::json!({"ok":true,"held":true,"held_id":"0".repeat(32)});
        let typed: Response = serde_json::from_value(held.clone()).unwrap();
        assert_eq!(typed.held, Some(true));
        assert_eq!(serde_json::to_value(typed).unwrap(), held);
        let listed = serde_json::json!({"ok":true,"held_posts":[{
            "id":"1".repeat(32),"room":"garden","network":"a".repeat(64),"kind":"status",
            "author":{"kind":"helper","name":"fern"},"body":"busy","key":"work",
            "expires_at":60.0,"drafted_from":"local","leak_check":"flagged","held_at":1.5
        }],"declined":true});
        let typed: Response = serde_json::from_value(listed.clone()).unwrap();
        let item = &typed.held_posts.as_ref().unwrap()[0];
        assert_eq!((item.key.as_deref(), item.held_at), (Some("work"), 1.5));
        assert_eq!(serde_json::to_value(typed).unwrap(), listed);
        let confirming = serde_json::json!({"ok":true,"confirming":true});
        let typed: Response = serde_json::from_value(confirming.clone()).unwrap();
        assert_eq!(typed.confirming, Some(true));
        assert_eq!(serde_json::to_value(typed).unwrap(), confirming);
        let older: Response = serde_json::from_value(serde_json::json!({"ok":true})).unwrap();
        assert_eq!(older.confirming, None);
    }

    #[test]
    fn scoped_network_requests_round_trip_and_refuse_unknown_fields() {
        for value in [
            serde_json::json!({"op":"network_list"}),
            serde_json::json!({"op":"network_scope_set","network":"garden","scope":"external"}),
            serde_json::json!({"op":"network_init","name":"garden"}),
            serde_json::json!({"op":"network_code_create","network":"garden"}),
            serde_json::json!({"op":"network_code_create","network":"garden","name":"birch","ttl":60}),
            serde_json::json!({"op":"network_code_list","network":"garden"}),
            serde_json::json!({"op":"network_code_revoke","network":"garden","id":"code"}),
            serde_json::json!({"op":"network_join","code":"rj1.nope"}),
            serde_json::json!({"op":"network_leave","network":"garden"}),
            serde_json::json!({"op":"network_computer_list","network":"garden"}),
            serde_json::json!({"op":"network_computer_accept","network":"garden","computer":"birch"}),
            serde_json::json!({"op":"network_computer_block","network":"garden","computer":"birch"}),
            serde_json::json!({"op":"network_computer_trust","network":"garden","computer":"birch"}),
            serde_json::json!({"op":"network_computer_remove","network":"garden","computer":"birch"}),
        ] {
            let request: Request = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(request).unwrap(), value);
            let mut unknown = value;
            unknown["extra"] = true.into();
            assert!(serde_json::from_value::<Request>(unknown).is_err());
        }
    }

    #[test]
    fn scoped_network_answers_preserve_fields_and_omit_absent_fleet_details() {
        for details in [false, true] {
            let mut network = serde_json::json!({
                "id":"garden", "name":"garden", "scope":"personal", "state":"member",
                "work_together":false
            });
            if details {
                network["version"] = 1.into();
                network["founder"] = "birch".into();
            }
            let value = serde_json::json!({"ok":true,"network":network});
            let response: Response = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(response).unwrap(), value);
        }
        let value = serde_json::json!({"ok":true,"networks":[{
            "id":"garden", "name":"garden", "scope":"personal", "state":"member", "work_together":false
        }]});
        let response: Response = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(response).unwrap(), value);
    }

    #[test]
    fn kept_contract_round_trips() {
        assert_eq!(PROTOCOL_MINOR, 85);
        assert_eq!(&OPS[31..33], &["keep", "kept"]);
        for value in [
            serde_json::json!({"op":"keep","app":"notes","computers":["birch","cedar"]}),
            serde_json::json!({"op":"keep","app":"notes","computers":[]}),
            serde_json::json!({"op":"kept","app":"notes"}),
        ] {
            let request: Request = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(request).unwrap(), value);
            let mut unknown = value;
            unknown["extra"] = true.into();
            assert!(serde_json::from_value::<Request>(unknown).is_err());
        }
        for computers in [serde_json::json!("birch"), serde_json::json!([1])] {
            assert!(
                serde_json::from_value::<Request>(serde_json::json!({
                    "op":"keep","app":"notes","computers":computers
                }))
                .is_err()
            );
        }
        for kept in [
            serde_json::json!([]),
            serde_json::json!([
                {"id":"birch-key","name":"birch","state":"connected"},
                {"id":"cedar-key","state":"dialing"},
                {"id":"alder-key","state":"failed"}
            ]),
        ] {
            let value = serde_json::json!({"ok":true,"kept":kept});
            let response: Response = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(response).unwrap(), value);
        }
    }

    #[test]
    fn message_contract_round_trips() {
        assert_eq!(PROTOCOL_MINOR, 85);
        assert_eq!(OPS[30], "message");
        let value =
            serde_json::json!({"op":"message","app":"notes","computer":"birch","body":"hello"});
        let request: Request = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), value);
        let mut unknown = value;
        unknown["extra"] = true.into();
        assert!(serde_json::from_value::<Request>(unknown).is_err());
        let value = serde_json::json!({"ok":true,"reply":"hello","exit":3});
        let response: Response = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(response).unwrap(), value);
        for exit in [
            serde_json::json!(1.5),
            serde_json::json!("3"),
            serde_json::json!(2147483648_i64),
        ] {
            assert!(
                serde_json::from_value::<Response>(
                    serde_json::json!({"ok":true,"reply":"hello","exit":exit})
                )
                .is_err()
            );
        }
    }

    #[test]
    fn link_address_contract_round_trips() {
        assert_eq!(PROTOCOL_MINOR, 85);
        assert_eq!(
            &OPS[20..23],
            &[
                "link_address_add",
                "link_address_list",
                "link_address_remove"
            ]
        );
        for request in [
            Request::LinkAddressAdd {
                address: "127.0.0.1".into(),
            },
            Request::LinkAddressList {},
            Request::LinkAddressRemove {
                address: "127.0.0.1".into(),
            },
        ] {
            let value = serde_json::to_value(&request).unwrap();
            assert_eq!(
                serde_json::from_value::<Request>(value.clone()).unwrap(),
                request
            );
            let mut unknown = value;
            unknown["extra"] = true.into();
            assert!(serde_json::from_value::<Request>(unknown).is_err());
        }
        let value = serde_json::json!({"ok":true,"port":7341,"addresses":[],"removed":false});
        let response: Response = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(response.port, Some(7341));
        assert_eq!(response.addresses, Some(vec![]));
        assert_eq!(serde_json::to_value(response).unwrap(), value);
        assert_eq!(
            serde_json::to_value(Response {
                ok: true,
                ..Default::default()
            })
            .unwrap(),
            serde_json::json!({"ok":true})
        );
    }

    #[test]
    fn network_contract_round_trips() {
        assert_eq!(&OPS[23..26], &["join", "computer_remove", "leave"]);
        for request in [
            Request::Join {
                code: "rj1.nope".into(),
            },
            Request::ComputerRemove {
                computer: "birch".into(),
            },
            Request::Leave {},
        ] {
            let mut value = serde_json::to_value(&request).unwrap();
            assert_eq!(
                serde_json::from_value::<Request>(value.clone()).unwrap(),
                request
            );
            value["extra"] = true.into();
            assert!(serde_json::from_value::<Request>(value).is_err());
        }
        let value = serde_json::json!({"ok":true,"delivered":2});
        let response: Response = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(response.delivered, Some(2));
        assert_eq!(
            serde_json::to_string(&response).unwrap(),
            r#"{"ok":true,"delivered":2}"#
        );
        assert_eq!(serde_json::to_value(response).unwrap(), value);
    }

    #[test]
    fn network_init_optional_scope_round_trips() {
        for scope in [None, Some("personal"), Some("internal"), Some("external")] {
            let mut value = serde_json::json!({"op":"network_init","name":"garden"});
            if let Some(scope) = scope {
                value["scope"] = scope.into();
            }
            let request: Request = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(request).unwrap(), value);
        }
    }
}

#[cfg(test)]
mod computer_seen_tests {
    use super::Computer;

    #[test]
    fn computer_last_seen_is_explicitly_null_for_an_older_daemon() {
        let row: Computer = serde_json::from_value(serde_json::json!({
            "id": "a".repeat(64), "state": "accepted", "trusted": false
        }))
        .unwrap();
        assert_eq!(row.last_seen, None);
        let value = serde_json::to_value(row).unwrap();
        assert_eq!(value.get("last_seen"), Some(&serde_json::Value::Null));
    }
}
