use serde::{Deserialize, Serialize};

pub const LINK_MAJOR: u32 = 1;
/// Minor 7 speaks gossip. Minor 6 still links and hears removals and leaves directly, but hears
/// introductions and announcements only after upgrading.
/// Minor 8 adds work together records on network links; an older member drops them,
/// so its `delivered` count is lower and the flag stays false there.
/// Minor 8 also covers a network link's `not_together` refusal and its withheld sectioned
/// records, which need no new minor: the refusal and a withheld fetch use the existing
/// `Refused` answer, and a join answer simply carries fewer records.
/// Minor 9 adds `Request::Network` on network links: the founder pushes a changed network record; an
/// older member resets it, so it keeps its record until the catch-up.
/// Minor 10 adds `Request::Room` on the personal link; an older computer resets the
/// unknown variant's stream, which the sender reads as not delivered.
/// Minor 11 adds `Request::RoomPush` and `Answer::Cached` on the personal link; an
/// older computer resets the stream, which the home reads as a failure and backs off.
/// Minor 12 adds `Request::RoomStatus` on the personal link; an older computer resets the
/// stream, which the member reads as a failure and backs off.
/// Minor 12 also covers `Request::Room` on a network link, from a room's participants, which
/// needs no new minor: a home without it resets the stream, as it did before.
/// So does `Request::RoomStatus` there, whose sender backs off until such a home upgrades.
/// `Request::RoomPush` on a network link carries the room's participants, and names each message's
/// author by membership key. It needs no new minor either: a member without it resets the stream,
/// and a push on a personal link is written as before.
/// Minor 13 sends a personal join answer past 1,024 computers or 4,096 removed keys in chunks:
/// the first answer says how many follow and the newcomer asks for each on the join connection.
/// An older newcomer cannot read such an answer and reports that the computer did not answer,
/// as the inviter refused that join before; an answer within those bounds is unchanged.
/// Minor 14 adds `Request::NetworkVersion` on network links: a member asks the founder, then each
/// admitter, for a newer network record; an older computer resets the stream, which the member
/// reads as no answer and asks the next one.
/// Minor 15 adds `Request::CatchUp`, `CatchUpEntries` and `CatchUpRecords` on the personal link:
/// a computer compares what it holds with a topic neighbour and pulls the signed records it lacks.
/// An older computer resets the stream, which the asker reads as a skipped round.
/// Minor 16 adds `Request::Moderation` and `Request::ModerationAfter` on network links: a moderator
/// hands a member one signed record, and a member that was off reads the ones it lacks. An older
/// computer resets either, so it holds no moderation record until it upgrades.
/// `Request::RoomSecret` sends the home's room secret and removed participant places on network links.
/// An older computer resets the stream, and the home sends it the rooms all the same.
/// `Request::Lifted` on network links replaces a stand-in after the home lifts its hide.
/// An older computer resets the stream, and keeps the stand-in until it upgrades.
/// `Request::RoomCheck` compares participants' copies; an older computer resets the stream, and
/// nothing is learned about the room.
/// Minor 17 adds `Request::Participant` and `Request::ParticipantsAfter` on network links: a member
/// hands over a signed name or vouch, and one that was off reads the ones it lacks. Neither is sent
/// to a computer whose hello says an older minor.
/// `Request::LinkAsk` and `Request::LinkAskBack` ask a network's founder to link it with another and
/// take that back; `Request::Linked` and `Request::LinkedCopy` pass on the records of the networks a
/// network links with. An older computer resets all four: it is asked nothing, and holds no such
/// record until it upgrades.
/// Minor 18 adds `set_by_key` to a pushed status line on network links: the membership key of the
/// computer that set it. A computer whose hello says an older minor would refuse the push, so it is
/// sent the line without.
/// Minor 19 adds `chosen` to a join request for a network that is not the personal one: the name its
/// person chose, signed. An older computer refuses it, and has said no hello yet, so a refused
/// request is sent once more without it.
/// Minor 20 adds `quote` to a room post, a pushed message and a lifted one: what the message brings in
/// from another network, as the sender's Radio wrote it. A computer whose hello says an older minor
/// would refuse any of the three, so it is sent the message without, whose body says only that there
/// is a quote.
/// Minor 21 adds `Request::MemberCardsFor` and `Request::MemberCards` on network links: a member has
/// its founder or an admitter sign who is a member, and members of a linked network are handed that.
/// Neither is sent to a computer whose hello says an older minor.
/// Minor 22 takes `Request::Network` and `Request::NetworkVersion` on the personal link too: whoever
/// has a newer record of the personal network hands it on. An older computer resets either, and keeps
/// the record it joined with.
/// Minor 23 takes `Request::LinkAsk`, `Request::LinkAskBack`, `Request::Linked` and
/// `Request::LinkedCopy` on the personal link too, since the personal network links as others do. An
/// older computer resets all four: its founder hears of no ask, and it holds no record of a network
/// the personal one links with.
/// Minor 24 adds `epoch` to `Request::NetworkVersion` and `recovery` to its answer: a computer that
/// missed the record with which the recovery key named a new founder is handed that one too, as it
/// takes no later record without it. An older computer would refuse the ask, so it is asked without,
/// and an ask without is answered without.
/// Minor 25 adds `shared` to `Request::RoomPush` on network links: the other network of a room shared with
/// a linked one, whose participants are of either. A computer whose hello says an older minor would refuse
/// the push, and is sent nothing of such a room.
/// Minor 26 takes `Request::MemberCardsFor`, `Request::MemberCards` and a push with `shared` on the
/// personal link too, for a room shared between the personal network and one it links with. An older
/// computer resets all three, so it is asked for no card and is sent nothing of such a room.
/// Minor 27 adds `Request::SharedModeration` on network links: a shared room's home hands the linked
/// network's participants what the moderators of the room's own network signed there. It isn't sent to a
/// computer whose hello says an older minor, which goes on showing what it was sent before a hide.
/// Minor 28 adds `Request::LinkedNames` on network links, and on the personal one but for a shared
/// computer: the names that members of a linked network signed there, and the vouches for them. It is not
/// sent to a computer whose hello says an older minor.
/// Minor 29 adds `moderation::Act::MuteLinked` to the moderation records on network links, and `linked_mutes`
/// to `Request::ModerationAfter`: a mute in a shared room of somebody of the linked network, by a hash. A
/// computer whose hello says an older minor would refuse what has such a record in it, so it is sent none, and
/// an ask without `linked_mutes` is answered without them.
/// Minor 30 takes `Request::RoomSecret`, `Request::Lifted`, `Request::SharedModeration` and
/// `Request::RoomCheck` on the personal link too, but for a shared computer: for a room shared between the
/// personal network and one it links with, and no other. A computer whose hello says an older minor resets
/// all four there, so it is sent none.
pub const LINK_MINOR: u32 = 30;
/// The first link minor that takes a status line's `set_by_key`.
pub const STATUS_KEYS_SINCE: u32 = 18;
/// The first link minor that takes a message's `quote`.
pub const QUOTES_SINCE: u32 = 20;
/// The first link minor that signs and takes member cards.
pub const MEMBER_CARDS_SINCE: u32 = 21;
/// The first minor that takes the names of a linked network's members.
pub const LINKED_NAMES_SINCE: u32 = 28;
/// The first link minor that takes an `epoch` in an ask for a newer network record.
pub const EPOCHS_SINCE: u32 = 24;
/// The first link minor that takes a room shared with a linked network.
pub const SHARED_ROOMS_SINCE: u32 = 25;
/// The first link minor that takes such a room, and member cards, on the personal link.
pub const PERSONAL_SHARED_ROOMS_SINCE: u32 = 26;
/// The first link minor that takes the moderation records of a room shared with a linked network.
pub const SHARED_MODERATION_SINCE: u32 = 27;
/// The first link minor that takes a mute of a linked network's member.
pub const LINKED_MUTES_SINCE: u32 = 29;
/// The first link minor that takes the moderation records of a shared room, its secret, lifted messages
/// and room checks on the personal link.
pub const PERSONAL_SHARED_SECRETS_SINCE: u32 = 30;
/// The most bytes of a message's `quote`.
pub const QUOTE_MAX: usize = 12 * 1024;
pub const NO_HANDLER: &str = "no_handler";
pub const CLOCK: &str = "clock";
pub const REPLAY: &str = "replay";
pub const TOO_BIG: &str = "too_big";
pub const HANDLER_TIMEOUT: &str = "handler_timeout";
pub const BAD_REPLY: &str = "bad_reply";
pub const NOT_TOGETHER: &str = "not_together";
pub const NO_FOLDER: &str = "no_folder";
pub const EXISTS: &str = "exists";
pub const BUSY: &str = "busy";
pub const FOLDER: &str = "folder";
pub const WRITE: &str = "write";
pub const FULL: &str = "full";
pub const SPACE: &str = "space";
pub const NO_ROOM: &str = "no_room";
pub const BAD_POST: &str = "bad_post";
pub const ROOM_STORE: &str = "room_store";
pub const ROOM_HELD: &str = "room_held";
pub const TOO_OLD: &str = "too_old";
pub const NOT_KEPT: &str = "not_kept";
pub const FOLDER_FILES: usize = 64;
pub const FOLDER_BYTES: u64 = 1 << 30;
pub const FREE_FLOOR: u64 = 256 << 20;
pub const FILE_CAP: u64 = 64 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JoinRequest {
    pub code: String,
    pub consent: String,
    pub name: String,
    pub addrs: Vec<std::net::SocketAddr>,
    /// The name the person chose for that network, signed (link minor 19). An older Radio refuses an
    /// ask that has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen: Option<crate::participant::NameRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JoinMore {
    pub chunk: u32,
}

impl std::fmt::Debug for JoinRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinRequest")
            .field("code", &"<hidden>")
            .field("consent", &"<hidden>")
            .field("name", &self.name)
            .field("addrs", &self.addrs)
            .field("chosen", &self.chosen)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    RoomCheck {
        check: RoomCheck,
    },
    Lifted {
        message: LiftedMessage,
    },
    RoomSecret {
        secret: RoomSecret,
    },
    SharedModeration {
        moderation: SharedModeration,
    },
    RoomPush {
        push: RoomPush,
    },
    Room {
        post: RoomPost,
    },
    RoomStatus {
        edit: RoomStatusEdit,
    },
    Heartbeat {},
    Fetch {
        key: String,
    },
    File {
        to: String,
        app: String,
        name: String,
        size: u64,
    },
    Computer {
        record: crate::computer_record::ComputerRecord,
    },
    Record {
        record: crate::membership::SignedRecord,
    },
    Hello {
        hello: Hello,
    },
    App {
        to: String,
        app: String,
        body: String,
        id: String,
        sent: u64,
    },
    Network {
        record: crate::fleet::FleetRecord,
    },
    NetworkVersion {
        network: String,
        version: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        epoch: Option<u64>,
    },
    CatchUp {
        digest: Box<crate::catch_up::Digest>,
    },
    CatchUpEntries {
        buckets: Vec<u8>,
        /// The last key of the page before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    CatchUpRecords {
        wanted: Vec<crate::catch_up::Wanted>,
    },
    WorkTogether {
        record: crate::work_together::WorkTogetherRecord,
    },
    Moderation {
        record: crate::moderation::ModerationRecord,
    },
    ModerationAfter {
        /// The `through` of the page before; 0 for the first.
        after: u64,
        /// Whether the asker reads `Act::MuteLinked`. A page with one is no page to an older computer, so
        /// those are left out for whoever doesn't say so.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        linked_mutes: bool,
    },
    Participant {
        record: crate::participant::Record,
    },
    ParticipantsAfter {
        /// The `through` of the page before; 0 for the first.
        after: u64,
    },
    LinkAsk {
        ask: Box<crate::link_ask::LinkAsk>,
    },
    LinkAskBack {
        /// The id of the network that asked.
        network: String,
    },
    /// Asks how the answerer's copy of a linked network's record compares with the asker's.
    Linked {
        /// The entry this network signed for the other one.
        entry: String,
        /// How new the asker's copy is; none when it has none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<crate::link_ask::Place>,
    },
    LinkedCopy {
        copy: Box<crate::link_ask::LinkedCopy>,
    },
    /// Asks the founder or an admitter to sign that these are members, for a network linked with this
    /// one.
    MemberCardsFor {
        keys: Vec<String>,
    },
    /// Hands over cards of a linked network's members.
    MemberCards {
        cards: Vec<crate::member_card::MemberCard>,
    },
    /// Hands over names that a linked network's members signed there, and vouches for them.
    LinkedNames {
        records: Vec<crate::participant::Record>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    deny_unknown_fields,
    from = "AnswerFields"
)]
pub enum Answer {
    RoomCheck {
        proof: Proof,
    },
    Cached {
        through: u64,
        /// How many of the room's participants the member holds; only on a network link.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        participants: Option<u64>,
    },
    Posted {
        seq: u64,
    },
    Computer {
        record: crate::computer_record::ComputerRecord,
    },
    Reply {
        reply: String,
        exit: i32,
    },
    Refused {
        reason: String,
    },
    Hello {
        hello: Hello,
    },
    Network {
        record: crate::fleet::FleetRecord,
        /// The record that began this one's epoch, for an asker of an earlier one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recovery: Option<Box<crate::fleet::FleetRecord>>,
    },
    CatchUp {
        differing: Vec<crate::catch_up::Differing>,
    },
    CatchUpEntries {
        entries: Vec<crate::catch_up::Entry>,
    },
    CatchUpRecords {
        reply: crate::catch_up::Reply,
    },
    Moderation {
        page: crate::moderation::Page,
    },
    Participants {
        page: crate::participant::Page,
    },
    /// A copy newer than the asker's.
    LinkedCopy {
        copy: Box<crate::link_ask::LinkedCopy>,
    },
    /// The answerer has an older copy than the asker's, or none.
    LinkedOlder {},
    /// One for each key asked about that is a member's.
    MemberCards {
        cards: Vec<crate::member_card::MemberCard>,
    },
    Ok,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum AnswerFields {
    RoomCheck {
        proof: Proof,
    },
    Cached {
        through: u64,
        #[serde(default)]
        participants: Option<u64>,
    },
    Posted {
        seq: u64,
    },
    Computer {
        record: crate::computer_record::ComputerRecord,
    },
    Reply {
        reply: String,
        exit: i32,
    },
    Refused {
        reason: String,
    },
    Hello {
        hello: Hello,
    },
    Network {
        record: crate::fleet::FleetRecord,
        #[serde(default)]
        recovery: Option<Box<crate::fleet::FleetRecord>>,
    },
    CatchUp {
        differing: Vec<crate::catch_up::Differing>,
    },
    CatchUpEntries {
        entries: Vec<crate::catch_up::Entry>,
    },
    CatchUpRecords {
        reply: crate::catch_up::Reply,
    },
    Moderation {
        page: crate::moderation::Page,
    },
    Participants {
        page: crate::participant::Page,
    },
    LinkedCopy {
        copy: Box<crate::link_ask::LinkedCopy>,
    },
    LinkedOlder {},
    MemberCards {
        cards: Vec<crate::member_card::MemberCard>,
    },
    Ok {},
}

impl From<AnswerFields> for Answer {
    fn from(fields: AnswerFields) -> Self {
        match fields {
            AnswerFields::RoomCheck { proof } => Self::RoomCheck { proof },
            AnswerFields::Cached {
                through,
                participants,
            } => Self::Cached {
                through,
                participants,
            },
            AnswerFields::Posted { seq } => Self::Posted { seq },
            AnswerFields::Computer { record } => Self::Computer { record },
            AnswerFields::Reply { reply, exit } => Self::Reply { reply, exit },
            AnswerFields::Refused { reason } => Self::Refused { reason },
            AnswerFields::Hello { hello } => Self::Hello { hello },
            AnswerFields::Network { record, recovery } => Self::Network { record, recovery },
            AnswerFields::CatchUp { differing } => Self::CatchUp { differing },
            AnswerFields::CatchUpEntries { entries } => Self::CatchUpEntries { entries },
            AnswerFields::CatchUpRecords { reply } => Self::CatchUpRecords { reply },
            AnswerFields::Moderation { page } => Self::Moderation { page },
            AnswerFields::Participants { page } => Self::Participants { page },
            AnswerFields::LinkedCopy { copy } => Self::LinkedCopy { copy },
            AnswerFields::LinkedOlder {} => Self::LinkedOlder {},
            AnswerFields::MemberCards { cards } => Self::MemberCards { cards },
            AnswerFields::Ok {} => Self::Ok,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hello {
    pub protocol: Protocol,
    pub fleet: String,
    pub sha: String,
    pub arch: String,
    pub name: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Protocol {
    pub major: u32,
    pub minor: u32,
}

pub fn app_name(app: &str) -> bool {
    !app.is_empty()
        && app.len() <= 64
        && (app.as_bytes()[0].is_ascii_lowercase() || app.as_bytes()[0].is_ascii_digit())
        && app.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

pub fn member_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name.as_bytes()[0].is_ascii_lowercase()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The name a computer goes by in a network: made from its key there, so that no network learns what
/// a computer calls itself. As long as a name may be, so that no two keys can be made to share one.
pub fn short_name(key: &str) -> String {
    format!("m-{}", key.get(..30).unwrap_or(key))
}

pub(crate) fn hex64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn valid_hello(hello: &Hello) -> bool {
    hello.protocol.major == LINK_MAJOR
        && hex64(&hello.fleet)
        && hex64(&hello.sha)
        && !hello.arch.is_empty()
        && hello.arch.len() <= 16
        && hello
            .arch
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && member_name(&hello.name)
}

pub(crate) fn valid_app(to: &str, app: &str, local: &iroh::EndpointId) -> bool {
    hex64(to) && to == local.to_string() && app_name(app)
}

pub fn file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub(crate) fn valid_file(
    to: &str,
    app: &str,
    name: &str,
    size: u64,
    local: &iroh::EndpointId,
) -> bool {
    valid_app(to, app, local) && file_name(name) && size <= FILE_CAP
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;

pub(crate) fn room_id(room: &str) -> bool {
    (1..=64).contains(&room.len())
        && room
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

pub(crate) fn message_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoomPost {
    pub room: String,
    pub id: String,
    pub author_kind: String,
    pub author: String,
    pub body: String,
    pub sent: u64,
    pub at: u64,
    /// What the post brings in from another network, in Radio's own form; this crate reads no part
    /// of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
}

impl std::fmt::Debug for RoomPost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RoomPost")
            .field("room", &self.room)
            .field("id", &self.id)
            .field("author_kind", &self.author_kind)
            .field("author", &self.author)
            .field("sent", &self.sent)
            .field("at", &self.at)
            .field("body_len", &self.body.len())
            .field("quote_len", &self.quote.as_ref().map(String::len))
            .finish()
    }
}

pub fn valid_room_post(post: &RoomPost) -> bool {
    valid_room_write(&post.room, &post.id, &post.author_kind, &post.author)
        && (1..=4096).contains(&post.body.len())
        && valid_quote(post.quote.as_deref())
}

fn valid_quote(quote: Option<&str>) -> bool {
    quote.is_none_or(|quote| (1..=QUOTE_MAX).contains(&quote.len()))
}

/// A member's status set (`line` present) or clear (`line` absent) for a room homed elsewhere.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoomStatusEdit {
    pub room: String,
    pub id: String,
    pub author_kind: String,
    pub author: String,
    pub key: String,
    pub line: Option<String>,
    pub expires: Option<u64>,
    pub sent: u64,
    pub at: u64,
}

impl std::fmt::Debug for RoomStatusEdit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RoomStatusEdit")
            .field("room", &self.room)
            .field("id", &self.id)
            .field("author_kind", &self.author_kind)
            .field("key", &self.key)
            .field("expires", &self.expires)
            .field("sent", &self.sent)
            .field("at", &self.at)
            .field("line_len", &self.line.as_ref().map(String::len))
            .finish()
    }
}

pub fn valid_room_status_edit(edit: &RoomStatusEdit) -> bool {
    valid_room_write(&edit.room, &edit.id, &edit.author_kind, &edit.author)
        && (1..=160).contains(&edit.key.len())
        && match &edit.line {
            Some(line) => (1..=800).contains(&line.len()),
            None => edit.expires.is_none(),
        }
}

fn valid_room_write(room: &str, id: &str, author_kind: &str, author: &str) -> bool {
    room_id(room)
        && message_id(id)
        && (1..=40).contains(&author_kind.len())
        && (1..=64).contains(&author.len())
}

/// A room comparison proof whose Debug output hides its value.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Proof(pub String);

impl std::fmt::Debug for Proof {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<hidden>")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoomCheck {
    pub room: String,
    pub home: String,
    pub proof: Proof,
}

pub fn valid_room_check(check: &RoomCheck) -> bool {
    room_id(&check.room) && hex64(&check.home) && hex64(&check.proof.0)
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoomSecret {
    pub room: String,
    pub secret: String,
    pub removed: Vec<u64>,
}

impl std::fmt::Debug for RoomSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RoomSecret")
            .field("room", &self.room)
            .field("secret", &"<hidden>")
            .field("removed", &self.removed)
            .finish()
    }
}

pub fn valid_room_secret(secret: &RoomSecret) -> bool {
    room_id(&secret.room)
        && hex64(&secret.secret)
        && secret.removed.first().is_none_or(|&place| place >= 1)
        && secret
            .removed
            .last()
            .is_none_or(|&place| place < ROOM_PARTICIPANTS)
        && secret.removed.windows(2).all(|pair| pair[0] < pair[1])
}

/// The most records and undone ones in one [`SharedModeration`], so that it fits a control frame.
pub const SHARED_RECORDS_MAX: usize = 64;

/// Hides and mutes that the moderators of a shared room's own network signed for it, handed by its home to a
/// participant from the linked one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedModeration {
    pub room: String,
    pub records: Vec<crate::moderation::ModerationRecord>,
    /// The ids of records that somebody undid. The home's word, not the undos themselves: one of them may be
    /// signed with the key the home has in the other network, which nobody here is told.
    pub undone: Vec<String>,
}

pub fn valid_shared_moderation(moderation: &SharedModeration) -> bool {
    room_id(&moderation.room)
        && (1..=SHARED_RECORDS_MAX).contains(&(moderation.records.len() + moderation.undone.len()))
        && moderation.undone.iter().all(|id| hex64(id))
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiftedMessage {
    pub room: String,
    pub seq: u64,
    pub author_kind: String,
    pub author: String,
    pub body: String,
    /// As in a [`RoomPost`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
}

pub fn valid_lifted_message(message: &LiftedMessage) -> bool {
    room_id(&message.room)
        && message.seq != 0
        && message.author_kind != "human"
        && sound_message(&message.author_kind, &message.author, &message.body)
        && valid_quote(message.quote.as_deref())
}

impl std::fmt::Debug for LiftedMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiftedMessage")
            .field("room", &self.room)
            .field("seq", &self.seq)
            .field("author_kind", &self.author_kind)
            .field("author", &self.author)
            .field("body_len", &self.body.len())
            .field("quote_len", &self.quote.as_ref().map(String::len))
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoomPush {
    pub room: String,
    pub title: String,
    pub created: u64,
    pub after: u64,
    pub from_start: bool,
    pub messages: Vec<PushedMessage>,
    pub status: Vec<PushedStatus>,
    pub at: u64,
    /// Always present on a network link and never on a personal one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub participants: Option<PushedParticipants>,
    /// Only on a network link, and there only for a room shared with a linked network.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<PushedShare>,
}

/// What a push of a shared room says besides, seen from the network whose link carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PushedShare {
    /// The id of the other of the room's two networks.
    pub network: String,
    /// Whether the room belongs to that one, and not to the network whose link this is.
    pub theirs: bool,
    /// The keys in this push that its home can't show to be members of either network any more, each once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ended: Vec<String>,
}

/// The most keys one push names: its participants, its messages' authors, and who set its status lines.
const NAMED_MAX: usize = PUSHED_PARTICIPANTS + 32 + 20;

/// The most participants one push carries.
pub const PUSHED_PARTICIPANTS: usize = 128;
/// The most participants a room has.
pub const ROOM_PARTICIPANTS: u64 = 1_000;

/// A run of a room's participants, in the order they joined.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PushedParticipants {
    /// How many participants come before the first key.
    pub after: u64,
    /// Membership keys in the room's network, or in the linked one of a shared room.
    pub keys: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PushedMessage {
    pub seq: u64,
    pub kind: String,
    pub author_host: String,
    pub author_kind: String,
    pub author: String,
    pub body: String,
    pub sent_at: u64,
    pub delivered_at: Option<u64>,
    /// As in a [`RoomPost`]; only a post has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
}

impl std::fmt::Debug for PushedMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PushedMessage")
            .field("seq", &self.seq)
            .field("kind", &self.kind)
            .field("author_host", &self.author_host)
            .field("author_kind", &self.author_kind)
            .field("author", &self.author)
            .field("body_len", &self.body.len())
            .field("sent_at", &self.sent_at)
            .field("delivered_at", &self.delivered_at)
            .field("quote_len", &self.quote.as_ref().map(String::len))
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PushedStatus {
    pub key: String,
    pub line: String,
    pub set_by_kind: String,
    pub set_by: String,
    pub set_at: u64,
    pub expires_at: Option<u64>,
    /// The membership key of the participant whose computer set the line, on a network link only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_by_key: Option<String>,
}

impl std::fmt::Debug for PushedStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PushedStatus")
            .field("key", &self.key)
            .field("line_len", &self.line.len())
            .field("set_by_kind", &self.set_by_kind)
            .field("set_by", &self.set_by)
            .field("set_at", &self.set_at)
            .field("expires_at", &self.expires_at)
            .field("set_by_key", &self.set_by_key)
            .finish()
    }
}

/// Whether a personal link takes this push: one of a room shared with a linked network, as a network
/// link does, or one of the person's own rooms.
pub fn valid_personal_push(push: &RoomPush) -> bool {
    valid_room_push(push) || push.shared.is_some() && valid_network_push(push)
}

/// Whether a push of one of the person's own rooms is well formed: 1 to 32 messages, and no
/// participants.
pub fn valid_room_push(push: &RoomPush) -> bool {
    push.participants.is_none()
        && push.shared.is_none()
        && !push.messages.is_empty()
        && push.status.iter().all(|line| line.set_by_key.is_none())
        && sound_push(push)
}

/// Whether a network link's push is well formed: it brings participants, messages or both, and
/// every author is a membership key, as is every computer that set a status line.
pub fn valid_network_push(push: &RoomPush) -> bool {
    push.participants.as_ref().is_some_and(|people| {
        !(people.keys.is_empty() && push.messages.is_empty())
            && people.keys.len() <= PUSHED_PARTICIPANTS
            && people
                .after
                .checked_add(people.keys.len() as u64)
                .is_some_and(|end| end <= ROOM_PARTICIPANTS)
            && people.keys.iter().all(|key| member_key(key))
    }) && push
        .messages
        .iter()
        .all(|message| member_key(&message.author_host))
        && push
            .status
            .iter()
            .all(|line| line.set_by_key.as_deref().is_none_or(member_key))
        && push.shared.as_ref().is_none_or(|shared| {
            member_key(&shared.network)
                && shared.ended.len() <= NAMED_MAX
                && shared.ended.iter().all(|key| member_key(key))
        })
        && sound_push(push)
}

fn member_key(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn sound_push(push: &RoomPush) -> bool {
    // A cleaned title holds 120 characters and may end with an ellipsis.
    const TITLE_BYTES: usize = 120 * 4 + 3;
    // The home's store caps a member name at 64 characters, not bytes.
    let name = |value: &str| (1..=64).contains(&value.chars().count());
    let key = |value: &str, cap: usize| {
        !value.is_empty()
            && value.len() <= cap
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    };
    room_id(&push.room)
        && !push.title.is_empty()
        && push.title.len() <= TITLE_BYTES
        && push.messages.len() <= 32
        && push.messages.iter().enumerate().all(|(index, message)| {
            push.after.checked_add(index as u64 + 1) == Some(message.seq)
                && matches!(
                    message.kind.as_str(),
                    "post" | "status_set" | "status_clear"
                )
                && (1..=64).contains(&message.author_host.len())
                && sound_message(&message.author_kind, &message.author, &message.body)
                && (message.quote.is_none() || message.kind == "post")
                && valid_quote(message.quote.as_deref())
        })
        && push.status.len() <= 20
        && push.status.iter().all(|line| {
            key(&line.key, 40)
                && (1..=800).contains(&line.line.len())
                && (1..=40).contains(&line.set_by_kind.len())
                && name(&line.set_by)
        })
}

fn sound_message(author_kind: &str, author: &str, body: &str) -> bool {
    (1..=40).contains(&author_kind.len())
        && (1..=64).contains(&author.chars().count())
        && (1..=4096).contains(&body.len())
}
