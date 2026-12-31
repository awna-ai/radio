use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, TransactionBehavior, params};
use std::{
    collections::{HashMap, HashSet},
    fs,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

/// The phrase for an empty or over-long body.
pub const MESSAGE_INVALID: &str = "the message is empty or too long";
/// A member reused one of its post identifiers for a different room.
pub const POST_REUSED: &str = "post id already used";
/// The refusal when a moderator muted a computer in the room.
pub const MUTED: &str = "a moderator muted this computer in that room";
/// The maximum message body size, in bytes.
pub const BODY_MAX_BYTES: usize = 4096;
/// The maximum status line length, in characters.
pub const STATUS_LINE_MAX_CHARS: usize = 200;
/// The maximum number of live status keys per room.
pub const STATUS_MAX_KEYS: usize = 20;
/// The maximum combined live status text size per room, in bytes.
pub const STATUS_MAX_BYTES: usize = 2048;
/// The maximum status key length, in characters.
pub const KEY_MAX_CHARS: usize = 40;
/// The maximum cleaned name length, in characters.
pub const NAME_MAX_CHARS: usize = 64;
/// The default filename for the rooms store.
pub const DB_FILE: &str = "rooms.db";
const STORE_OPEN_FLAGS: OpenFlags = OpenFlags::SQLITE_OPEN_READ_WRITE
    .union(OpenFlags::SQLITE_OPEN_NO_MUTEX)
    .union(OpenFlags::SQLITE_OPEN_NOFOLLOW);
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
const NEWER: &str = "the room store is newer than this build";
const UNREADABLE: &str = "the room store could not be read";
const UNWRITABLE: &str = "the room store could not be written";
/// The refusal returned when a nonhuman author changes another member's status.
pub const OWNED: &str = "the status line belongs to someone else";

const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE schema_version (version INTEGER NOT NULL);
    CREATE TABLE rooms (
        id TEXT PRIMARY KEY, home TEXT NOT NULL, title TEXT NOT NULL, created REAL NOT NULL
    ) STRICT;
    CREATE TABLE messages (
        room TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
        seq INTEGER NOT NULL, author_host TEXT NOT NULL,
        author_kind TEXT NOT NULL CHECK (@author_kind@),
        author TEXT NOT NULL, body TEXT NOT NULL, sent_at REAL NOT NULL, delivered_at REAL,
        PRIMARY KEY (room, seq)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE room_status (
        room TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
        key TEXT NOT NULL, line TEXT NOT NULL, set_by TEXT NOT NULL,
        set_at REAL NOT NULL, expires_at REAL, PRIMARY KEY (room, key)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE outbox (
        id INTEGER PRIMARY KEY, room TEXT NOT NULL, home TEXT NOT NULL,
        author_kind TEXT NOT NULL CHECK (@author_kind@),
        author TEXT NOT NULL, body TEXT NOT NULL, queued_at REAL NOT NULL
    ) STRICT;
",
    "
    ALTER TABLE messages ADD COLUMN kind TEXT NOT NULL DEFAULT 'post'
        CHECK (kind IN ('post','status_set','status_clear'));
    ALTER TABLE room_status ADD COLUMN set_by_kind TEXT NOT NULL DEFAULT 'human'
        CHECK (@set_by_kind@);
",
    "
    CREATE TABLE messages_new (
        room TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
        seq INTEGER NOT NULL, author_host TEXT NOT NULL,
        author_kind TEXT NOT NULL CHECK (@author_kind@),
        author TEXT NOT NULL, body TEXT NOT NULL, sent_at REAL NOT NULL, delivered_at REAL,
        kind TEXT NOT NULL DEFAULT 'post' CHECK (kind IN ('post','status_set','status_clear')),
        PRIMARY KEY (room, seq)
    ) STRICT, WITHOUT ROWID;
    INSERT INTO messages_new (room, seq, author_host, author_kind, author, body, sent_at, delivered_at, kind)
        SELECT room, seq, author_host, author_kind, author, body, sent_at, delivered_at, kind FROM messages;
    DROP TABLE messages;
    ALTER TABLE messages_new RENAME TO messages;
    CREATE TABLE room_status_new (
        room TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
        key TEXT NOT NULL, line TEXT NOT NULL, set_by TEXT NOT NULL,
        set_at REAL NOT NULL, expires_at REAL,
        set_by_kind TEXT NOT NULL CHECK (@set_by_kind@),
        PRIMARY KEY (room, key)
    ) STRICT, WITHOUT ROWID;
    INSERT INTO room_status_new (room, key, line, set_by, set_at, expires_at, set_by_kind)
        SELECT room, key, line, set_by, set_at, expires_at, set_by_kind FROM room_status;
    DROP TABLE room_status;
    ALTER TABLE room_status_new RENAME TO room_status;
    CREATE TABLE outbox_new (
        id INTEGER PRIMARY KEY, room TEXT NOT NULL, home TEXT NOT NULL,
        author_kind TEXT NOT NULL CHECK (@author_kind@),
        author TEXT NOT NULL, body TEXT NOT NULL, queued_at REAL NOT NULL
    ) STRICT;
    INSERT INTO outbox_new (id, room, home, author_kind, author, body, queued_at)
        SELECT id, room, home, author_kind, author, body, queued_at FROM outbox;
    DROP TABLE outbox;
    ALTER TABLE outbox_new RENAME TO outbox;
    CREATE TABLE apps (app TEXT PRIMARY KEY, app_version TEXT NOT NULL, registered_at REAL NOT NULL) STRICT;
    CREATE TABLE members (
        app TEXT NOT NULL REFERENCES apps(app) ON DELETE CASCADE,
        kind TEXT NOT NULL CHECK (@kind@ AND kind <> 'human'),
        name TEXT NOT NULL,
        PRIMARY KEY (app, kind, name)
    ) STRICT, WITHOUT ROWID;
",
    "
    CREATE TABLE imports (
        source TEXT PRIMARY KEY, imported_at REAL NOT NULL,
        rooms INTEGER NOT NULL, messages INTEGER NOT NULL, statuses INTEGER NOT NULL, skipped INTEGER NOT NULL
    ) STRICT;
",
    "
    CREATE TABLE deliberations (
        room TEXT PRIMARY KEY REFERENCES rooms(id) ON DELETE CASCADE, record TEXT NOT NULL
    ) STRICT, WITHOUT ROWID;
",
    "ALTER TABLE rooms ADD COLUMN network TEXT NOT NULL DEFAULT 'local'
        CHECK (network = 'local' OR (length(network) = 64 AND network NOT GLOB '*[^0-9a-f]*'));
    CREATE TRIGGER room_network_immutable BEFORE UPDATE OF network ON rooms
        BEGIN SELECT RAISE(ABORT, 'the room network cannot change'); END;",
    "
    CREATE TABLE remote_posts (
        sender TEXT NOT NULL CHECK (length(sender) = 64 AND sender NOT GLOB '*[^0-9a-f]*'),
        id TEXT NOT NULL CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*'),
        room TEXT NOT NULL, seq INTEGER NOT NULL, received_at REAL NOT NULL,
        PRIMARY KEY (sender, id),
        FOREIGN KEY (room, seq) REFERENCES messages(room, seq) ON DELETE CASCADE
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX remote_posts_received ON remote_posts (received_at);
",
    "
    CREATE TABLE room_cache (
        room TEXT PRIMARY KEY REFERENCES rooms(id) ON DELETE CASCADE,
        home_key TEXT NOT NULL CHECK (length(home_key) = 64 AND home_key NOT GLOB '*[^0-9a-f]*'),
        through INTEGER NOT NULL, cached_at REAL NOT NULL
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE room_pushes (
        member TEXT NOT NULL CHECK (length(member) = 64 AND member NOT GLOB '*[^0-9a-f]*'),
        room TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
        through INTEGER NOT NULL, PRIMARY KEY (member, room)
    ) STRICT, WITHOUT ROWID;
",
    "
    CREATE TABLE outbox_new (
        id INTEGER PRIMARY KEY,
        post_id TEXT NOT NULL UNIQUE CHECK (length(post_id) = 32 AND post_id NOT GLOB '*[^0-9a-f]*'),
        room TEXT NOT NULL, home TEXT NOT NULL, author_host TEXT NOT NULL,
        author_kind TEXT NOT NULL CHECK (@author_kind@),
        author TEXT NOT NULL, body TEXT NOT NULL, queued_at REAL NOT NULL,
        seq INTEGER, delivered_at REAL, failed_at REAL
    ) STRICT;
    INSERT INTO outbox_new (id, post_id, room, home, author_host, author_kind, author, body, queued_at)
        SELECT id, lower(hex(randomblob(16))), room, home, '', author_kind, author, body, queued_at FROM outbox;
    DROP TABLE outbox;
    ALTER TABLE outbox_new RENAME TO outbox;
    CREATE INDEX outbox_room ON outbox (room, id);
",
    "
    CREATE TABLE outbox_new (
        id INTEGER PRIMARY KEY,
        post_id TEXT NOT NULL UNIQUE CHECK (length(post_id) = 32 AND post_id NOT GLOB '*[^0-9a-f]*'),
        room TEXT NOT NULL, home TEXT NOT NULL, author_host TEXT NOT NULL,
        author_kind TEXT NOT NULL CHECK (@author_kind@),
        author TEXT NOT NULL, body TEXT NOT NULL, queued_at REAL NOT NULL,
        seq INTEGER, delivered_at REAL, failed_at REAL,
        kind TEXT NOT NULL DEFAULT 'post' CHECK (kind IN ('post', 'status_set', 'status_clear')),
        status_key TEXT, expires_at REAL,
        CHECK ((kind = 'post') = (status_key IS NULL)),
        CHECK (expires_at IS NULL OR kind = 'status_set')
    ) STRICT;
    INSERT INTO outbox_new (id, post_id, room, home, author_host, author_kind, author, body, queued_at, seq, delivered_at, failed_at)
        SELECT id, post_id, room, home, author_host, author_kind, author, body, queued_at, seq, delivered_at, failed_at FROM outbox;
    DROP TABLE outbox;
    ALTER TABLE outbox_new RENAME TO outbox;
    CREATE INDEX outbox_room ON outbox (room, id);
    CREATE TABLE remote_edits (
        sender TEXT NOT NULL CHECK (length(sender) = 64 AND sender NOT GLOB '*[^0-9a-f]*'),
        id TEXT NOT NULL CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*'),
        room TEXT NOT NULL, seq INTEGER, received_at REAL NOT NULL,
        PRIMARY KEY (sender, id),
        FOREIGN KEY (room, seq) REFERENCES messages(room, seq) ON DELETE CASCADE
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX remote_edits_received ON remote_edits (received_at);
",
    "ALTER TABLE members ADD COLUMN network TEXT
        CHECK (network IS NULL OR (length(network) = 64 AND network NOT GLOB '*[^0-9a-f]*'));",
    "
    CREATE TABLE held (
        n INTEGER PRIMARY KEY,
        id TEXT NOT NULL UNIQUE CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*'),
        room TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
        author_host TEXT NOT NULL,
        author_kind TEXT NOT NULL CHECK (@author_kind@),
        author TEXT NOT NULL, body TEXT NOT NULL,
        kind TEXT NOT NULL CHECK (kind IN ('post', 'status', 'turn')),
        status_key TEXT, expires_at REAL,
        drafted_from TEXT CHECK (drafted_from IS NULL OR drafted_from = 'local'
            OR (length(drafted_from) = 64 AND drafted_from NOT GLOB '*[^0-9a-f]*')),
        leak_check TEXT NOT NULL CHECK (leak_check IN ('passed', 'flagged', 'not_run')),
        held_at REAL NOT NULL,
        CHECK ((kind = 'status') = (status_key IS NOT NULL)),
        CHECK (expires_at IS NULL OR kind = 'status')
    ) STRICT;
    CREATE INDEX held_room ON held (room);
",
    "
    CREATE TABLE held_new (
        n INTEGER PRIMARY KEY,
        id TEXT NOT NULL UNIQUE CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*'),
        room TEXT REFERENCES rooms(id) ON DELETE CASCADE,
        author_host TEXT NOT NULL,
        author_kind TEXT NOT NULL CHECK (@author_kind@),
        author TEXT NOT NULL, body TEXT NOT NULL,
        kind TEXT NOT NULL CHECK (kind IN ('post', 'status', 'turn', 'room', 'convene')),
        status_key TEXT, expires_at REAL,
        drafted_from TEXT CHECK (drafted_from IS NULL OR drafted_from = 'local'
            OR (length(drafted_from) = 64 AND drafted_from NOT GLOB '*[^0-9a-f]*')),
        leak_check TEXT NOT NULL CHECK (leak_check IN ('passed', 'flagged', 'not_run')),
        held_at REAL NOT NULL,
        opens TEXT, network TEXT CHECK (network IS NULL OR network = 'local'
            OR (length(network) = 64 AND network NOT GLOB '*[^0-9a-f]*')),
        terms TEXT,
        CHECK ((kind = 'status') = (status_key IS NOT NULL)),
        CHECK (expires_at IS NULL OR kind = 'status'),
        CHECK ((kind IN ('room', 'convene')) = (room IS NULL)),
        CHECK ((room IS NULL) = (opens IS NOT NULL)),
        CHECK ((room IS NULL) = (network IS NOT NULL)),
        CHECK ((kind = 'convene') = (terms IS NOT NULL))
    ) STRICT;
    INSERT INTO held_new (n, id, room, author_host, author_kind, author, body, kind, status_key, expires_at, drafted_from, leak_check, held_at)
        SELECT n, id, room, author_host, author_kind, author, body, kind, status_key, expires_at, drafted_from, leak_check, held_at FROM held;
    DROP TABLE held;
    ALTER TABLE held_new RENAME TO held;
    CREATE INDEX held_room ON held (room);
    CREATE INDEX held_network ON held (network);
",
    "
    CREATE TABLE room_participants (
        room TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
        key TEXT NOT NULL CHECK (length(key) = 64 AND key NOT GLOB '*[^0-9a-f]*'),
        position INTEGER NOT NULL CHECK (position >= 0),
        PRIMARY KEY (room, key),
        UNIQUE (room, position)
    ) STRICT;
",
    // A message's author key is its writer's membership key in the room's network; none means this home wrote
    // it. A post from before this column, past the two days its record is kept, has none either.
    "
    ALTER TABLE messages ADD COLUMN author_key TEXT
        CHECK (length(author_key) = 64 AND author_key NOT GLOB '*[^0-9a-f]*');
    ALTER TABLE room_pushes ADD COLUMN participants INTEGER NOT NULL DEFAULT 0;
    UPDATE messages SET author_key = remote_posts.sender FROM remote_posts
        WHERE remote_posts.room = messages.room AND remote_posts.seq = messages.seq
            AND EXISTS(SELECT 1 FROM room_participants WHERE room = messages.room);
",
    // Whose computer set the line, as `messages.author_key` says it; none means this home.
    "
    ALTER TABLE room_status ADD COLUMN set_by_key TEXT
        CHECK (length(set_by_key) = 64 AND set_by_key NOT GLOB '*[^0-9a-f]*');
",
    // An author's messages by the time they count at for the rates.
    "
    CREATE INDEX messages_counted
        ON messages (author_key, MAX(sent_at, COALESCE(delivered_at, sent_at)));
",
    // A participant the home removed keeps its position, so its earlier messages keep their author.
    "
    ALTER TABLE room_participants ADD COLUMN removed INTEGER NOT NULL DEFAULT 0
        CHECK (removed IN (0, 1));
",
    space::SIZES,
    "
    CREATE TABLE room_secrets (
        room TEXT PRIMARY KEY REFERENCES rooms(id) ON DELETE CASCADE,
        secret TEXT NOT NULL CHECK (length(secret) = 64 AND secret NOT GLOB '*[^0-9a-f]*')
    ) STRICT, WITHOUT ROWID;
    ALTER TABLE room_pushes ADD COLUMN secret INTEGER NOT NULL DEFAULT 0 CHECK (secret IN (0, 1));
",
    // This participant was sent a stand-in for this message.
    "
    CREATE TABLE room_stand_ins (
        room TEXT NOT NULL, seq INTEGER NOT NULL,
        member TEXT NOT NULL CHECK (length(member) = 64 AND member NOT GLOB '*[^0-9a-f]*'),
        PRIMARY KEY (room, seq, member),
        FOREIGN KEY (room, seq) REFERENCES messages(room, seq) ON DELETE CASCADE
    ) STRICT, WITHOUT ROWID;
",
    // Whether this participant's computer holds another secret for the room than this one does.
    "
    CREATE TABLE room_checks (
        room TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
        member TEXT NOT NULL CHECK (length(member) = 64 AND member NOT GLOB '*[^0-9a-f]*'),
        differs INTEGER NOT NULL CHECK (differs IN (0, 1)),
        PRIMARY KEY (room, member)
    ) STRICT, WITHOUT ROWID;
",
    // Radio uses these kinds itself: no app's member has one. What such a member queued is not sent, and its
    // status lines go from the rooms kept here. In a network's room, a line somebody else's computer set has a key.
    "
    DELETE FROM members WHERE kind IN ('person', 'hidden');
    UPDATE outbox SET failed_at = unixepoch()
        WHERE author_kind IN ('person', 'hidden') AND seq IS NULL AND failed_at IS NULL;
    DELETE FROM room_status WHERE set_by_kind IN ('person', 'hidden') AND set_by_key IS NULL
        AND NOT EXISTS(SELECT 1 FROM room_cache c WHERE c.room = room_status.room);
",
    // What a message brings in from another network's room. The message itself says only that it does,
    // so nothing that reads messages alone gives the quoted text away.
    "
    CREATE TABLE room_quotes (
        room TEXT NOT NULL, seq INTEGER NOT NULL, quote TEXT NOT NULL,
        PRIMARY KEY (room, seq),
        FOREIGN KEY (room, seq) REFERENCES messages(room, seq) ON DELETE CASCADE
    ) STRICT, WITHOUT ROWID;
",
    quotes::SHARED,
    // The linked network a room is shared with, fixed as its own network is. A held room says it before
    // there is a room.
    "
    ALTER TABLE rooms ADD COLUMN shared_with TEXT
        CHECK (shared_with IS NULL OR (length(shared_with) = 64 AND shared_with NOT GLOB '*[^0-9a-f]*'
            AND network <> 'local' AND shared_with <> network));
    CREATE TRIGGER room_share_immutable BEFORE UPDATE OF shared_with ON rooms
        BEGIN SELECT RAISE(ABORT, 'the network a room is shared with cannot change'); END;
    ALTER TABLE held ADD COLUMN shared_with TEXT
        CHECK (shared_with IS NULL OR (length(shared_with) = 64 AND shared_with NOT GLOB '*[^0-9a-f]*'
            AND room IS NULL AND network <> 'local' AND shared_with <> network));
",
    // Whether a shared room belongs to the network in `shared_with`, and came here through the one in
    // `network`: a computer in the linked network alone holds it so.
    "
    ALTER TABLE rooms ADD COLUMN theirs INTEGER NOT NULL DEFAULT 0
        CHECK (theirs IN (0, 1) AND (theirs = 0 OR shared_with IS NOT NULL));
    CREATE TRIGGER room_theirs_immutable BEFORE UPDATE OF theirs ON rooms
        BEGIN SELECT RAISE(ABORT, 'the network a room belongs to cannot change'); END;
",
    handed::SCHEMA,
];

/// The most participants one room keeps.
pub const PARTICIPANTS_MAX: i64 = 1_000;
/// The refusal for an invitation to a room with a write waiting for the person's approval.
pub const ROOM_AWAITS_APPROVAL: &str = "the room has writes waiting for approval";
/// The refusal for an invitation past [`PARTICIPANTS_MAX`].
pub const TOO_MANY_PARTICIPANTS: &str = "the room has too many participants";
/// The refusal for removing the computer a room is homed on.
pub const HOME_STAYS: &str = "a room's own computer can't be removed from it";
/// The refusal for removing a computer that was never in the room.
pub const NOT_PARTICIPANT: &str = "that computer is not in the room";

/// The reserved kind for the person at the computer.
pub const HUMAN: &str = "human";
/// The reserved kind of the author shown for a message a moderator hid.
pub const HIDDEN: &str = "hidden";
/// The maximum number of messages returned by one read.
pub const READ_MAX: usize = 500;
/// The maximum number of members accepted in one registration.
pub const MEMBERS_MAX: usize = 256;

/// A message author or status owner, identified by kind and name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Author {
    /// The member kind, with `human` reserved for the person at the computer.
    pub kind: String,
    /// The member name within its kind.
    pub name: String,
}
impl Author {
    /// Creates a human author without cleaning or validating the name.
    pub fn human(name: impl Into<String>) -> Self {
        Self::member(HUMAN, name)
    }
    /// Creates an author without cleaning or validating its kind or name.
    pub fn member(kind: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            name: name.into(),
        }
    }
    /// Returns whether this author has the reserved human kind.
    pub fn is_human(&self) -> bool {
        self.kind == HUMAN
    }
    fn parts(&self) -> (&str, &str) {
        (&self.kind, &self.name)
    }
}
/// Checks for a valid kind: 1 to 40 lowercase ASCII letters, digits, underscores or hyphens, starting with a letter.
pub fn is_kind(kind: &str) -> bool {
    !kind.is_empty()
        && kind.len() <= 40
        && kind.as_bytes()[0].is_ascii_lowercase()
        && kind
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

/// The stored kinds of room messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    /// A posted message.
    Post,
    /// A logged status update.
    StatusSet,
    /// A logged status removal.
    StatusClear,
}

impl MessageKind {
    /// Returns the word stored for this message kind.
    pub fn word(self) -> &'static str {
        match self {
            Self::Post => "post",
            Self::StatusSet => "status_set",
            Self::StatusClear => "status_clear",
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        [Self::Post, Self::StatusSet, Self::StatusClear]
            .into_iter()
            .find(|kind| kind.word() == word)
    }
}

/// A stored room message, including status changes.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    /// The message sequence number within its room.
    pub seq: u64,
    /// Whether this is a post, a status update or a status removal.
    pub kind: MessageKind,
    /// The host that wrote the message.
    pub author_host: String,
    /// The member who wrote the message.
    pub author: Author,
    /// The message text.
    pub body: String,
    /// When the message was sent, in seconds since the Unix epoch.
    pub sent_at: f64,
    /// When delivery was recorded, in seconds since the Unix epoch, if known.
    pub delivered_at: Option<f64>,
}

/// Where a room belongs: one network, and the linked one it is shared with, if any. Both are fixed
/// when it is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Belongs<'a> {
    /// The room's own network, or `local`.
    pub network: &'a str,
    /// The linked network whose members may be in the room too.
    pub shared_with: Option<&'a str>,
}

impl<'a> From<&'a str> for Belongs<'a> {
    fn from(network: &'a str) -> Self {
        Self {
            network,
            shared_with: None,
        }
    }
}

impl<'a> From<&'a String> for Belongs<'a> {
    fn from(network: &'a String) -> Self {
        network.as_str().into()
    }
}

/// A room and its latest message sequence number.
#[derive(Debug, Clone, PartialEq)]
pub struct RoomRow {
    /// The room identifier.
    pub id: String,
    /// The network fixed when this room was opened.
    pub network: String,
    /// The linked network it is shared with, fixed then too. In a copy that came through the linked
    /// network, that one is `network` and this is the one the room belongs to.
    pub shared_with: Option<String>,
    /// The host where the room is homed.
    pub home: String,
    /// The room title.
    pub title: String,
    /// When the room was created, in seconds since the Unix epoch.
    pub created: f64,
    /// The latest message sequence number, or zero for an empty room.
    pub last_seq: u64,
}

impl RoomRow {
    /// Where the room belongs.
    pub fn belongs(&self) -> Belongs<'_> {
        Belongs {
            network: &self.network,
            shared_with: self.shared_with.as_deref(),
        }
    }
}

/// A room status line and its owner and expiry.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusLine {
    /// The status key within its room.
    pub key: String,
    /// The status text.
    pub line: String,
    /// The member who last set this status line.
    pub set_by: Author,
    /// When the status was set, in seconds since the Unix epoch.
    pub set_at: f64,
    /// When the status expires, in seconds since the Unix epoch, if set.
    pub expires_at: Option<f64>,
    /// The membership key of the participant whose computer set it. Without one it was this
    /// computer, in a room homed here; a copy of another's room was not told.
    pub set_by_key: Option<String>,
}

#[path = "push.rs"]
mod push;

#[path = "participants.rs"]
mod participants;
pub use participants::{
    Over, PARTICIPANTS_BATCH, PERSON, ParticipantPush, Positions, SharedRoom, as_person,
};

#[path = "outbox.rs"]
mod outbox;
pub use outbox::{Queued, QueuedKind, ROOM_UNREACHABLE, RoomRead};

#[path = "held.rs"]
mod held;
pub use held::{HELD_FULL, HELD_MAX, Held, HeldKind, HeldRoom, HeldWrite, LeakCheck, NO_SUCH_HELD};

#[path = "room_checks.rs"]
mod room_checks;
pub use room_checks::UncheckedRoom;

#[path = "stand_ins.rs"]
mod stand_ins;

#[path = "handed.rs"]
mod handed;
pub use handed::{HANDED_MAX, HANDED_PER_SIGNER, Handed, HandedAct, HandedMute};

#[path = "room_secret.rs"]
mod room_secret;
pub use room_secret::{OwedSecret, SECRET_DIFFERS};

#[path = "numbered.rs"]
mod numbered;
pub use numbered::{Numbered, millis};

#[path = "rates.rs"]
mod rates;
pub use rates::{Counted, RATE_REACHED, Rate};

#[path = "space.rs"]
mod space;
pub use space::ROOMS_FULL;

#[path = "remote_status.rs"]
mod remote_status;
pub use remote_status::StatusEdit;

#[path = "cache.rs"]
mod cache;
pub use cache::{Batch, CachedPush, HOMED_ELSEWHERE, ROOM_HELD};

#[path = "quotes.rs"]
mod quotes;
pub use quotes::{QUOTE_BODY, Text};

#[path = "import.rs"]
mod import;
pub use import::{Import, ImportReport};

#[path = "snapshot.rs"]
mod snapshot;
pub use snapshot::{checkpoint_store, restore_store, snapshot_store};

/// A private SQLite rooms store with one writing daemon.
pub struct RoomStore {
    conn: Connection,
    path: PathBuf,
}

/// The room a computer opens for itself at a start, one for each name it has had.
const OWN_ROOMS: &str = "FROM rooms WHERE home = id AND network = 'local'";

impl RoomStore {
    /// Opens or creates a private store and applies missing schema migrations.
    pub fn open(path: &Path) -> Result<Self, String> {
        let parent = path.parent().ok_or("the rooms directory is missing")?;
        crate::private_dir(parent, true)
            .map_err(|reason| format!("the rooms directory {reason}"))?;
        let path = parent
            .canonicalize()
            .map_err(|_| "the room store could not be opened")?
            .join(
                path.file_name()
                    .ok_or("the room store could not be opened")?,
            );
        let file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)
            .map_err(|_| "the room store could not be opened")?;
        if !file.metadata().map_err(|_| UNREADABLE)?.is_file() {
            return Err("the room store is not a file".into());
        }
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|_| "the room store could not be opened")?;
        let mut conn = Connection::open_with_flags(&path, STORE_OPEN_FLAGS)
            .map_err(|_| "the room store could not be opened")?;
        conn.busy_timeout(BUSY_TIMEOUT).map_err(|_| UNWRITABLE)?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|_| UNWRITABLE)?;
        conn.pragma_update(None, "foreign_keys", true)
            .map_err(|_| UNWRITABLE)?;
        migrate(&mut conn)?;
        Ok(Self { conn, path })
    }

    /// Whether this computer keeps any room of a network, its own or another computer's.
    pub fn holds_rooms_of(&self, network: &str) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM rooms WHERE network = ?1)",
                [network],
                |row| row.get(0),
            )
            .map_err(|_| UNREADABLE.into())
    }

    /// How many rooms this computer keeps of each network, by its id; its local rooms are no network's.
    pub fn rooms_by_network(&self) -> Result<Vec<(String, u64)>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT network, COUNT(*) FROM rooms WHERE network != 'local' GROUP BY network",
            )
            .map_err(|_| UNREADABLE)?;
        stmt.query_map([], |row| Ok((row.get(0)?, row.get::<_, i64>(1)? as u64)))
            .and_then(Iterator::collect)
            .map_err(|_| UNREADABLE.into())
    }

    /// How many messages this computer keeps in a network's rooms.
    pub fn messages_in(&self, network: &str) -> Result<u64, String> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE room IN (SELECT id FROM rooms WHERE network = ?1)",
                [network],
                |row| row.get::<_, i64>(0),
            )
            .map(|count| count as u64)
            .map_err(|_| UNREADABLE.into())
    }

    /// The titles of a network's first `limit` rooms: those homed here, then the cached ones, each oldest
    /// first. Another home says when its own rooms were made.
    pub fn titles_in(&self, network: &str, limit: usize) -> Result<Vec<String>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT title FROM rooms WHERE network = ?1 ORDER BY EXISTS(SELECT 1 FROM room_cache WHERE room = rooms.id), created, id LIMIT ?2",
            )
            .map_err(|_| UNREADABLE)?;
        stmt.query_map(params![network, limit as i64], |row| row.get(0))
            .and_then(Iterator::collect)
            .map_err(|_| UNREADABLE.into())
    }

    /// Deletes a network's rooms and all records owned by those rooms atomically.
    pub fn delete_network_rooms(&mut self, network: &str) -> Result<usize, String> {
        if network == "local" {
            return Err("local rooms cannot be forgotten".into());
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        let removed = tx
            .execute("DELETE FROM rooms WHERE network = ?1", [network])
            .map_err(|_| UNWRITABLE)?;
        // A held room is not a room yet, so its row does not go with the rooms.
        tx.execute("DELETE FROM held WHERE network = ?1", [network])
            .map_err(|_| UNWRITABLE)?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(removed)
    }

    /// Creates a room; an existing identifier is an error.
    pub fn create_room<'a>(
        &mut self,
        id: &str,
        home: &str,
        title: &str,
        now: f64,
        belongs: impl Into<Belongs<'a>>,
    ) -> Result<(), String> {
        let (home, title, now) = clean_room(id, home, title, now)?;
        insert_new_room(&self.conn, id, &home, &title, now, belongs.into())
    }

    /// Creates a missing room and returns whether it was inserted, leaving an existing room unchanged.
    pub fn ensure_room(
        &mut self,
        id: &str,
        home: &str,
        title: &str,
        now: f64,
    ) -> Result<bool, String> {
        let (home, title, now) = clean_room(id, home, title, now)?;
        self.conn
            .prepare_cached(
                "INSERT INTO rooms (id, home, title, created) VALUES (?1, ?2, ?3, ?4) ON CONFLICT (id) DO NOTHING",
            )
            .and_then(|mut stmt| stmt.execute(params![id, home, title, now]))
            .map(|inserted| inserted == 1)
            .map_err(|_| UNWRITABLE.into())
    }

    /// Makes `host`, this computer's name now, the home of every room of a network kept here: what
    /// is owed of them, and who may write in them, is looked up by that name.
    pub fn rename_home(&mut self, host: &str) -> Result<(), String> {
        const RENAMED: &str = "FROM rooms WHERE network <> 'local' AND home <> ?1
            AND NOT EXISTS(SELECT 1 FROM room_cache WHERE room = rooms.id)";
        // A plain read first, so a start under the same name never waits for the write lock.
        let renamed: bool = self
            .conn
            .prepare_cached(&format!("SELECT EXISTS(SELECT 1 {RENAMED})"))
            .and_then(|mut stmt| stmt.query_row([host], |row| row.get(0)))
            .map_err(|_| UNREADABLE)?;
        if renamed {
            self.conn
                .prepare_cached(&format!(
                    "UPDATE rooms SET home = ?1 WHERE id IN (SELECT id {RENAMED})"
                ))
                .and_then(|mut stmt| stmt.execute([host]))
                .map_err(|_| UNWRITABLE)?;
        }
        Ok(())
    }

    /// Whether this computer has gone by `name`: it keeps a room of its own under each of its names.
    fn was_named(&self, name: &str) -> Result<bool, String> {
        self.conn
            .prepare_cached(&format!("SELECT EXISTS(SELECT 1 {OWN_ROOMS} AND id = ?1)"))
            .and_then(|mut stmt| stmt.query_row([name], |row| row.get(0)))
            .map_err(|_| UNREADABLE.into())
    }

    /// Every name this computer has gone by.
    pub fn own_names(&self) -> Result<HashSet<String>, String> {
        self.conn
            .prepare_cached(&format!("SELECT id {OWN_ROOMS}"))
            .and_then(|mut stmt| stmt.query_map([], |row| row.get(0))?.collect())
            .map_err(|_| UNREADABLE.into())
    }

    /// Appends a cleaned message and returns its sequence number.
    pub fn post(
        &mut self,
        room: &str,
        author_host: &str,
        author: &Author,
        body: &str,
        now: f64,
    ) -> Result<u64, String> {
        self.post_visible(room, author_host, author, body, now, true)
    }

    /// Uses the caller's network visibility at the room-existence check.
    #[allow(clippy::too_many_arguments)]
    pub fn post_visible<'a>(
        &mut self,
        room: &str,
        author_host: &str,
        author: &Author,
        text: impl Into<Text<'a>>,
        now: f64,
        networks: bool,
    ) -> Result<u64, String> {
        let text = text.into();
        let (author_host, author, body, now) =
            clean_message(author_host, author, text.body(), now)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        require_room(&tx, room, networks)?;
        let seq = append(
            &tx,
            room,
            &author_host,
            &author,
            MessageKind::Post,
            &body,
            now,
            None,
        )?;
        quotes::keep(&tx, room, seq, text.quote())?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(seq)
    }

    /// Numbers a member's post at its home, remembering retries by sender and post identifier.
    #[allow(clippy::too_many_arguments)]
    pub fn post_from_member<'a>(
        &mut self,
        room: &str,
        network: &str,
        home: &str,
        sender: &str,
        id: &str,
        author_host: &str,
        author: &Author,
        text: impl Into<Text<'a>>,
        sent_at: f64,
        now: f64,
    ) -> Result<u64, String> {
        self.post_from_remote(
            room,
            network,
            home,
            sender,
            id,
            author_host,
            author,
            text.into(),
            sent_at,
            now,
            None,
        )
    }

    /// [`Self::post_from_member`] for a room with participants: the sender must be one of them,
    /// or, while none is stored, the room's opener. Anything else answers `no such room`, and a post
    /// past `rate` answers [`RATE_REACHED`].
    #[allow(clippy::too_many_arguments)]
    pub fn post_from_participant<'a>(
        &mut self,
        room: &str,
        network: &str,
        home: &str,
        sender: &str,
        id: &str,
        author_host: &str,
        author: &Author,
        text: impl Into<Text<'a>>,
        sent_at: f64,
        now: f64,
        opener: &str,
        rate: Rate,
        muted: bool,
    ) -> Result<u64, String> {
        self.post_from_remote(
            room,
            network,
            home,
            sender,
            id,
            author_host,
            author,
            text.into(),
            sent_at,
            now,
            Some((opener, rate, muted)),
        )
    }

    /// Whether `key` is stored as a participant of `room`.
    pub fn is_participant(&self, room: &str, key: &str) -> Result<bool, String> {
        Ok(participants(&self.conn, room)?
            .iter()
            .any(|stored| stored == key))
    }

    /// Everyone who has had a place in this room, including removed participants.
    pub fn everyone(&self, room: &str) -> Result<Vec<String>, String> {
        places(&self.conn, room)
    }

    /// Who is in this room, first to last, its home first. Nobody, until the first is let in or its home
    /// said.
    pub fn participants(&self, room: &str) -> Result<Vec<String>, String> {
        participants(&self.conn, room)
    }

    /// Those of `keys` who aren't in `room`. While a write into it waits for the person's approval nobody
    /// may join who would then receive it, nor may more than the room holds.
    pub fn newcomers(&self, room: &str, keys: &[String]) -> Result<Vec<String>, String> {
        newcomers(&self.conn, room, keys)
    }

    /// [`Self::add_participants`] for one.
    pub fn add_participant(
        &mut self,
        room: &str,
        network: &str,
        home: &str,
        opener: &str,
        key: &str,
    ) -> Result<Vec<String>, String> {
        self.add_participants(room, network, home, opener, &[key.to_owned()])
    }

    /// Adds `keys`, each named once, to a room homed here, on `network`, all or none, first storing
    /// `opener` as the room's first participant when it has none. One removed before comes back in its
    /// old place. Refuses as [`Self::newcomers`] does. Answers every participant, first to last.
    pub fn add_participants(
        &mut self,
        room: &str,
        network: &str,
        home: &str,
        opener: &str,
        keys: &[String],
    ) -> Result<Vec<String>, String> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        require_member_room(&tx, room, network, home)?;
        let mut places = places(&tx, room)?;
        if places.is_empty() {
            insert_participant(&tx, room, opener, 0)?;
            places.push(opener.to_owned());
        }
        for key in newcomers(&tx, room, keys)? {
            if places.contains(&key) {
                mark_removed(&tx, room, &key, false)?;
            } else {
                let next = i64::try_from(places.len()).map_err(|_| UNREADABLE)?;
                insert_participant(&tx, room, &key, next)?;
                places.push(key);
            }
        }
        let participants = participants(&tx, room)?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(participants)
    }

    /// Takes `key` out of a room homed here, on `network`, and answers who is left, first to last. It is
    /// sent nothing more and may write nothing; its earlier messages stay. One removed already stays so.
    pub fn remove_participant(
        &mut self,
        room: &str,
        network: &str,
        home: &str,
        opener: &str,
        key: &str,
    ) -> Result<Vec<String>, String> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        require_member_room(&tx, room, network, home)?;
        if key == opener {
            return Err(HOME_STAYS.into());
        }
        if !mark_removed(&tx, room, key, true)? {
            return Err(NOT_PARTICIPANT.into());
        }
        let left = participants(&tx, room)?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(left)
    }

    #[allow(clippy::too_many_arguments)]
    fn post_from_remote(
        &mut self,
        room: &str,
        network: &str,
        home: &str,
        sender: &str,
        id: &str,
        author_host: &str,
        author: &Author,
        text: Text<'_>,
        sent_at: f64,
        now: f64,
        people: Option<(&str, Rate, bool)>,
    ) -> Result<u64, String> {
        let numbered = |conn: &Connection| {
            let opener = people.map(|(opener, _, _)| opener);
            let belongs = require_sender(conn, room, network, home, sender, opener)?;
            let previous = numbered_post(conn, room, sender, id)?;
            if previous.is_none()
                && let Some((_, rate, muted)) = people
            {
                if muted {
                    return Err(MUTED.into());
                }
                cache::not_ahead(sent_at, now)?;
                let at = finite(sent_at)?.max(finite(now)?);
                rates::require_rate(
                    conn,
                    network,
                    false,
                    Some(sender),
                    Counted::Post,
                    text.size(),
                    rate,
                    at,
                )?;
                space::require_space(conn, &belongs)?;
            }
            Ok::<_, String>(previous)
        };
        // A plain read first, so a sender who may not post now never waits for the write lock.
        if people.is_some()
            && let Some(seq) = numbered(&self.conn)?
        {
            return Ok(seq);
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        if let Some(seq) = numbered(&tx)? {
            return Ok(seq);
        }
        let (author_host, author, body, sent_at) =
            clean_message(author_host, author, text.body(), sent_at)?;
        let now = finite(now)?;
        let seq = append(
            &tx,
            room,
            &author_host,
            &author,
            MessageKind::Post,
            &body,
            sent_at,
            Some(now),
        )?;
        keep_author_key(&tx, room, seq, people.map(|_| sender))?;
        quotes::keep(&tx, room, seq, text.quote())?;
        tx.prepare_cached("INSERT INTO remote_posts (sender, id, room, seq, received_at) VALUES (?1, ?2, ?3, ?4, ?5)")
            .and_then(|mut stmt| stmt.execute(params![sender, id, room, seq as i64, now]))
            .map_err(|_| UNWRITABLE)?;
        tx.prepare_cached("DELETE FROM remote_posts WHERE received_at < ?1")
            .and_then(|mut stmt| stmt.execute([now - 48.0 * 3600.0]))
            .map_err(|_| UNWRITABLE)?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(seq)
    }

    /// Opens a room homed here together with its deliberation record, in one transaction.
    pub fn create_deliberation<'a>(
        &mut self,
        id: &str,
        home: &str,
        title: &str,
        record: &str,
        now: f64,
        belongs: impl Into<Belongs<'a>>,
    ) -> Result<(), String> {
        let (home, title, now) = clean_room(id, home, title, now)?;
        let belongs = belongs.into();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        insert_new_room(&tx, id, &home, &title, now, belongs)?;
        tx.prepare_cached("INSERT INTO deliberations (room, record) VALUES (?1, ?2)")
            .and_then(|mut stmt| stmt.execute(params![id, record]))
            .map_err(|_| UNWRITABLE)?;
        tx.commit().map_err(|_| UNWRITABLE.to_owned())
    }

    /// Returns a room's deliberation record, or `None` for a room that is not a deliberation.
    pub fn deliberation(&self, room: &str) -> Result<Option<String>, String> {
        self.conn
            .prepare_cached("SELECT record FROM deliberations WHERE room = ?1")
            .and_then(|mut stmt| stmt.query_map([room], |row| row.get(0))?.next().transpose())
            .map_err(|_| UNREADABLE.to_owned())
    }

    /// Replaces a room's deliberation record without a post.
    pub fn replace_deliberation(&mut self, room: &str, record: &str) -> Result<(), String> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        cache::require_home(&tx, room)?;
        let updated = tx
            .prepare_cached("UPDATE deliberations SET record = ?2 WHERE room = ?1")
            .and_then(|mut stmt| stmt.execute(params![room, record]))
            .map_err(|_| UNWRITABLE)?;
        if updated != 1 {
            return Err("not a deliberation".into());
        }
        tx.commit().map_err(|_| UNWRITABLE.into())
    }

    /// Appends a turn as a post and replaces the room's deliberation record, in one transaction.
    pub fn post_turn(
        &mut self,
        room: &str,
        author_host: &str,
        author: &Author,
        body: &str,
        record: impl FnOnce(u64) -> Result<String, String>,
        now: f64,
    ) -> Result<u64, String> {
        let (author_host, author, body, now) = clean_message(author_host, author, body, now)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        cache::require_home(&tx, room)?;
        let seq = append(
            &tx,
            room,
            &author_host,
            &author,
            MessageKind::Post,
            &body,
            now,
            None,
        )?;
        let record = record(seq)?;
        let updated = tx
            .prepare_cached("UPDATE deliberations SET record = ?2 WHERE room = ?1")
            .and_then(|mut stmt| stmt.execute(params![room, record]))
            .map_err(|_| UNWRITABLE)?;
        if updated != 1 {
            return Err("not a deliberation".into());
        }
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(seq)
    }

    /// Sets and logs a status line; `OWNED` refuses changes to another nonhuman member's line.
    #[allow(clippy::too_many_arguments)]
    pub fn set_status(
        &mut self,
        room: &str,
        key: &str,
        line: &str,
        author_host: &str,
        by: &Author,
        expires_at: Option<f64>,
        now: f64,
    ) -> Result<u64, String> {
        self.set_status_visible(room, key, line, author_host, by, expires_at, now, true)
    }

    /// Uses the caller's network visibility at the room-existence check.
    #[allow(clippy::too_many_arguments)]
    pub fn set_status_visible(
        &mut self,
        room: &str,
        key: &str,
        line: &str,
        author_host: &str,
        by: &Author,
        expires_at: Option<f64>,
        now: f64,
        networks: bool,
    ) -> Result<u64, String> {
        let (author_host, status) =
            prepare_status_set(key, line, author_host, by, expires_at, now)?;
        let StatusLine {
            line,
            set_by: by,
            set_at: now,
            expires_at,
            ..
        } = status;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        require_room(&tx, room, networks)?;
        let seq = apply_status_set(
            &tx,
            room,
            key,
            &line,
            &author_host,
            &by,
            None,
            expires_at,
            now,
        )?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(seq)
    }

    /// Clears and logs a status line, returning its event number; `OWNED` is an ownership refusal.
    pub fn clear_status(
        &mut self,
        room: &str,
        key: &str,
        author_host: &str,
        by: &Author,
        now: f64,
    ) -> Result<Option<u64>, String> {
        self.clear_status_visible(room, key, author_host, by, now, true)
    }

    /// Uses the caller's network visibility at the room-existence check.
    #[allow(clippy::too_many_arguments)]
    pub fn clear_status_visible(
        &mut self,
        room: &str,
        key: &str,
        author_host: &str,
        by: &Author,
        now: f64,
        networks: bool,
    ) -> Result<Option<u64>, String> {
        let (author_host, by, now) = prepare_status_clear(key, author_host, by, now)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        require_room(&tx, room, networks)?;
        let seq = apply_status_clear(&tx, room, key, &author_host, &by, None, now)?;
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(seq)
    }

    /// Lists rooms after `after` in identifier order, capped at `READ_MAX`.
    pub fn rooms(&self, after: Option<&str>, limit: usize) -> Result<Vec<RoomRow>, String> {
        let mut stmt = self.conn.prepare_cached("SELECT id, home, title, created, COALESCE((SELECT MAX(seq) FROM messages WHERE messages.room = rooms.id), 0), network, shared_with FROM rooms WHERE (?1 IS NULL OR id > ?1) ORDER BY id LIMIT ?2")
            .map_err(|_| UNREADABLE)?;
        stmt.query_map(params![after, limit.min(READ_MAX) as i64], room_row)
            .and_then(|rows| rows.collect())
            .map_err(|_| UNREADABLE.to_owned())
    }

    /// Returns a room by identifier, or none when it is missing.
    pub fn room(&self, id: &str) -> Result<Option<RoomRow>, String> {
        let mut stmt = self.conn.prepare_cached("SELECT id, home, title, created, COALESCE((SELECT MAX(seq) FROM messages WHERE messages.room = rooms.id), 0), network, shared_with FROM rooms WHERE id = ?1")
            .map_err(|_| UNREADABLE)?;
        let mut rows = stmt.query_map([id], room_row).map_err(|_| UNREADABLE)?;
        rows.next().transpose().map_err(|_| UNREADABLE.to_owned())
    }

    /// Returns the newest `limit` messages, capped at `READ_MAX`, in ascending sequence order.
    pub fn tail(&self, room: &str, limit: usize) -> Result<Vec<Message>, String> {
        self.tail_except(room, limit, &HashMap::new())
    }

    fn tail_except(
        &self,
        room: &str,
        limit: usize,
        left_out: &HashMap<String, u64>,
    ) -> Result<Vec<Message>, String> {
        if left_out.is_empty() {
            let mut stmt = self.conn.prepare_cached("SELECT seq, kind, author_host, author_kind, author, body, sent_at, delivered_at FROM (SELECT seq, kind, author_host, author_kind, author, body, sent_at, delivered_at FROM messages WHERE room = ?1 ORDER BY seq DESC LIMIT ?2) ORDER BY seq")
                .map_err(|_| UNREADABLE)?;
            return stmt
                .query_map(params![room, limit.min(READ_MAX) as i64], message_row)
                .and_then(|rows| rows.collect())
                .map_err(|_| UNREADABLE.to_owned());
        }
        let mut messages = self.messages_except(room, None, limit, left_out)?;
        messages.reverse();
        Ok(messages)
    }

    /// Returns messages strictly after `after`, oldest first, up to `limit` capped at `READ_MAX`.
    pub fn since(&self, room: &str, after: u64, limit: usize) -> Result<Vec<Message>, String> {
        self.since_except(room, after, limit, &HashMap::new())
    }

    fn since_except(
        &self,
        room: &str,
        after: u64,
        limit: usize,
        left_out: &HashMap<String, u64>,
    ) -> Result<Vec<Message>, String> {
        if left_out.is_empty() {
            let after = i64::try_from(after).unwrap_or(i64::MAX);
            let mut stmt = self.conn.prepare_cached("SELECT seq, kind, author_host, author_kind, author, body, sent_at, delivered_at FROM messages WHERE room = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3")
                .map_err(|_| UNREADABLE)?;
            return stmt
                .query_map(
                    params![room, after, limit.min(READ_MAX) as i64],
                    message_row,
                )
                .and_then(|rows| rows.collect())
                .map_err(|_| UNREADABLE.to_owned());
        }
        self.messages_except(room, Some(after), limit, left_out)
    }

    /// The messages after `after`, oldest first, or the newest when there is none, newest first. A
    /// message without an author's key is its home's. Filtered row by row: a page holds `limit`
    /// messages while that many remain.
    fn messages_except(
        &self,
        room: &str,
        after: Option<u64>,
        limit: usize,
        left_out: &HashMap<String, u64>,
    ) -> Result<Vec<Message>, String> {
        let home = self.home_key(room)?;
        let order = if after.is_some() { "ASC" } else { "DESC" };
        let mut stmt = self
            .conn
            .prepare_cached(&format!(
                "SELECT seq, kind, author_host, author_kind, author, body, sent_at, delivered_at,
                COALESCE(author_key, ?3) FROM messages
                WHERE room = ?1 AND seq > ?2 ORDER BY seq {order}"
            ))
            .map_err(|_| UNREADABLE)?;
        let after = after.map_or(0, |n| i64::try_from(n).unwrap_or(i64::MAX));
        let mut rows = stmt
            .query(params![room, after, home])
            .map_err(|_| UNREADABLE)?;
        let mut messages = Vec::new();
        while messages.len() < limit.min(READ_MAX) {
            let Some(row) = rows.next().map_err(|_| UNREADABLE)? else {
                break;
            };
            let key: Option<String> = row.get(8).map_err(|_| UNREADABLE)?;
            let seq = row.get::<_, i64>(0).map_err(|_| UNREADABLE)? as u64;
            if key
                .as_ref()
                .and_then(|key| left_out.get(key))
                .is_some_and(|after| seq > *after)
            {
                continue;
            }
            messages.push(message_row(row).map_err(|_| UNREADABLE)?);
        }
        Ok(messages)
    }

    /// Lists unexpired status lines in key order, using seconds since the Unix epoch for `now`.
    pub fn status(&self, room: &str, now: f64) -> Result<Vec<StatusLine>, String> {
        let now = finite(now)?;
        let mut stmt = self.conn.prepare_cached("SELECT key, line, set_by_kind, set_by, set_at, expires_at, set_by_key FROM room_status WHERE room = ?1 AND (expires_at IS NULL OR expires_at > ?2) ORDER BY key")
            .map_err(|_| UNREADABLE)?;
        stmt.query_map(params![room, now], |row| {
            Ok(StatusLine {
                key: row.get(0)?,
                line: row.get(1)?,
                set_by: Author::member(row.get::<_, String>(2)?, row.get::<_, String>(3)?),
                set_at: row.get(4)?,
                expires_at: row.get(5)?,
                set_by_key: row.get(6)?,
            })
        })
        .and_then(|rows| rows.collect())
        .map_err(|_| UNREADABLE.to_owned())
    }

    /// Replaces an app's whole member list, none bound to a network, and returns its size.
    pub fn register(
        &mut self,
        app: &str,
        app_version: &str,
        members: &[Author],
        now: f64,
    ) -> Result<usize, String> {
        let members: Vec<_> = members
            .iter()
            .map(|member| (member.clone(), None))
            .collect();
        self.register_bound(app, app_version, &members, now)
    }

    /// Replaces an app's whole member list, each member optionally bound to one network id,
    /// and returns its size. A member listed twice must carry the same binding both times, and none
    /// may have a kind Radio uses itself: [`HUMAN`], [`PERSON`] or [`HIDDEN`].
    pub fn register_bound(
        &mut self,
        app: &str,
        app_version: &str,
        members: &[(Author, Option<String>)],
        now: f64,
    ) -> Result<usize, String> {
        if !is_key(app, 64) {
            return Err("not an app name".into());
        }
        if app_version.is_empty()
            || app_version.len() > 64
            || !app_version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'))
        {
            return Err("not a version".into());
        }
        if members.len() > MEMBERS_MAX {
            return Err("too many members".into());
        }
        let mut cleaned = std::collections::BTreeMap::new();
        for (member, network) in members {
            if matches!(member.kind.as_str(), HUMAN | PERSON | HIDDEN) {
                return Err("not a member kind".into());
            }
            let member = clean_author(member)?;
            if network.as_deref().is_some_and(|id| !is_network_id(id)) {
                return Err("not a network".into());
            }
            match cleaned.entry((member.kind, member.name)) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(network.clone());
                }
                std::collections::btree_map::Entry::Occupied(entry) => {
                    if entry.get() != network {
                        return Err("a member is bound to two networks".into());
                    }
                }
            }
        }
        let now = finite(now)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| UNWRITABLE)?;
        tx.execute("INSERT INTO apps (app, app_version, registered_at) VALUES (?1, ?2, ?3) ON CONFLICT (app) DO UPDATE SET app_version = excluded.app_version, registered_at = excluded.registered_at", params![app, app_version, now]).map_err(|_| UNWRITABLE)?;
        tx.execute("DELETE FROM members WHERE app = ?1", [app])
            .map_err(|_| UNWRITABLE)?;
        for ((kind, name), network) in &cleaned {
            tx.prepare_cached(
                "INSERT INTO members (app, kind, name, network) VALUES (?1, ?2, ?3, ?4)",
            )
            .and_then(|mut stmt| stmt.execute(params![app, kind, name, network]))
            .map_err(|_| UNWRITABLE)?;
        }
        tx.commit().map_err(|_| UNWRITABLE)?;
        Ok(cleaned.len())
    }

    /// How many members the app registered; 0 when it never registered.
    pub fn member_count(&self, app: &str) -> Result<u32, String> {
        self.conn
            .prepare_cached("SELECT COUNT(*) FROM members WHERE app = ?1")
            .and_then(|mut stmt| stmt.query_row([app], |row| row.get(0)))
            .map_err(|_| UNREADABLE.to_owned())
    }

    /// Whether any app has a registered member.
    pub fn has_members(&self) -> Result<bool, String> {
        self.conn
            .query_row("SELECT EXISTS(SELECT 1 FROM members)", [], |row| row.get(0))
            .map_err(|_| UNREADABLE.to_owned())
    }

    /// Whether the app has registered its member list.
    pub fn registered(&self, app: &str) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM apps WHERE app = ?1)",
                [app],
                |row| row.get(0),
            )
            .map_err(|_| UNREADABLE.to_owned())
    }

    /// Humans are members; other authors must occur in a registered list.
    pub fn is_member(&self, author: &Author) -> Result<bool, String> {
        let author = clean_author(author)?;
        if author.is_human() {
            return Ok(true);
        }
        self.conn
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM members WHERE kind = ?1 AND name = ?2)")
            .and_then(|mut stmt| {
                stmt.query_row(params![author.kind, author.name], |row| row.get(0))
            })
            .map_err(|_| UNREADABLE.to_owned())
    }

    /// The networks registered apps bind this member to, sorted and without repeats; empty
    /// for the human and for a member no app binds. A member is bound once any app binds it,
    /// and an app listing it unbound never widens that.
    pub fn bindings(&self, author: &Author) -> Result<Vec<String>, String> {
        let author = clean_author(author)?;
        if author.is_human() {
            return Ok(Vec::new());
        }
        self.conn
            .prepare_cached(
                "SELECT DISTINCT network FROM members
                 WHERE kind = ?1 AND name = ?2 AND network IS NOT NULL ORDER BY network",
            )
            .and_then(|mut stmt| {
                stmt.query_map(params![author.kind, author.name], |row| row.get(0))?
                    .collect()
            })
            .map_err(|_| UNREADABLE.to_owned())
    }

    /// Exposes the connection for store tests.
    #[cfg(test)]
    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }
}

fn clean_room(
    id: &str,
    home: &str,
    title: &str,
    now: f64,
) -> Result<(String, String, f64), String> {
    if !is_room_id(id) {
        return Err("not a room id".into());
    }
    let home = name(home)?;
    let now = finite(now)?;
    let title = clean_title(title);
    if title.is_empty() {
        return Err("the room needs a title".into());
    }
    Ok((home, title, now))
}

/// Validates a room's id and title before the caller opens it later.
pub fn validate_room(id: &str, home: &str, title: &str, now: f64) -> Result<(), String> {
    clean_room(id, home, title, now).map(|_| ())
}

/// Validates a post's input before the caller checks a room's write policy.
pub fn validate_post(host: &str, author: &Author, body: &str, now: f64) -> Result<(), String> {
    clean_message(host, author, body, now).map(|_| ())
}

/// Validates a status change before the caller checks a room's write policy.
pub fn validate_status_set(
    key: &str,
    line: &str,
    host: &str,
    by: &Author,
    expires_at: Option<f64>,
    now: f64,
) -> Result<(), String> {
    prepare_status_set(key, line, host, by, expires_at, now).map(|_| ())
}

fn prepare_status_set(
    key: &str,
    line: &str,
    host: &str,
    by: &Author,
    expires_at: Option<f64>,
    now: f64,
) -> Result<(String, StatusLine), String> {
    if !is_key(key, KEY_MAX_CHARS) {
        return Err("not a status key".into());
    }
    let host = name(host)?;
    let status = clean_status(key, line, by, now, expires_at)?;
    if status.expires_at.is_some_and(|at| at <= now) {
        return Err("the expiry is not in the future".into());
    }
    Ok((host, status))
}

/// Validates a status removal before the caller checks a room's write policy.
pub fn validate_status_clear(key: &str, host: &str, by: &Author, now: f64) -> Result<(), String> {
    prepare_status_clear(key, host, by, now).map(|_| ())
}

fn prepare_status_clear(
    key: &str,
    host: &str,
    by: &Author,
    now: f64,
) -> Result<(String, Author, f64), String> {
    if !is_key(key, KEY_MAX_CHARS) {
        return Err("not a status key".into());
    }
    Ok((name(host)?, clean_author(by)?, finite(now)?))
}

fn clean_message(
    host: &str,
    author: &Author,
    body: &str,
    now: f64,
) -> Result<(String, Author, String, f64), String> {
    let author_host = name(host)?;
    let author = clean_author(author)?;
    let now = finite(now)?;
    let body = clean_body(body);
    if body.is_empty() || body.len() > BODY_MAX_BYTES {
        return Err(MESSAGE_INVALID.into());
    }
    Ok((author_host, author, body, now))
}

fn clean_status(
    key: &str,
    line: &str,
    by: &Author,
    now: f64,
    expires_at: Option<f64>,
) -> Result<StatusLine, String> {
    if !is_key(key, KEY_MAX_CHARS) {
        return Err("not a status key".into());
    }
    let by = clean_author(by)?;
    let now = finite(now)?;
    let expires_at = expires_at.map(finite).transpose()?;
    let line = clean_status_line(line);
    if line.is_empty() || line.chars().count() > STATUS_LINE_MAX_CHARS {
        return Err("the status line is empty or too long".into());
    }
    Ok(StatusLine {
        key: key.into(),
        line,
        set_by: by,
        set_at: now,
        expires_at,
        set_by_key: None,
    })
}

fn name(text: &str) -> Result<String, String> {
    let text = crate::text::clean(text, usize::MAX).replace(['\n', '\t'], " ");
    if text.is_empty() || text.chars().count() > NAME_MAX_CHARS {
        Err("not a name".into())
    } else {
        Ok(text)
    }
}

/// Cleans and shortens a room title as stored.
pub fn clean_title(title: &str) -> String {
    crate::text::clean(title, 120)
}

/// Cleans a status line as stored.
pub fn clean_status_line(line: &str) -> String {
    clean_body(line).replace(['\n', '\t'], " ")
}

/// Cleans a message body as `post` stores it, before its size is checked.
pub fn clean_body(body: &str) -> String {
    crate::text::clean(body, usize::MAX)
}

/// Whether `id` is a network id: 64 lowercase hex characters.
pub fn is_network_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether `id` can be a room's.
pub fn is_room_id(id: &str) -> bool {
    is_key(id, 64)
}

/// Checks a member's kind and cleans its name as the store keeps it.
pub fn clean_author(author: &Author) -> Result<Author, String> {
    if !is_kind(&author.kind) {
        return Err("not a member kind".into());
    }
    Ok(Author::member(&author.kind, name(&author.name)?))
}

/// Opens a room inside the caller's transaction; an existing identifier is an error.
fn insert_new_room(
    conn: &Connection,
    id: &str,
    home: &str,
    title: &str,
    now: f64,
    belongs: Belongs,
) -> Result<(), String> {
    let Belongs {
        network,
        shared_with,
    } = belongs;
    conn.prepare_cached(
        "INSERT INTO rooms (id, home, title, created, network, shared_with) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )
    .and_then(|mut stmt| stmt.execute(params![id, home, title, now, network, shared_with]))
    .map(|_| ())
    .map_err(|error| match error {
        rusqlite::Error::SqliteFailure(code, _)
            if code.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY =>
        {
            "the room already exists".to_owned()
        }
        _ => UNWRITABLE.to_owned(),
    })
}

/// A room's id, home, title, opening time, last number, network and the network it is shared with.
fn room_row(row: &Row) -> rusqlite::Result<RoomRow> {
    Ok(RoomRow {
        id: row.get(0)?,
        network: row.get(5)?,
        shared_with: row.get(6)?,
        home: row.get(1)?,
        title: row.get(2)?,
        created: row.get(3)?,
        last_seq: u64::try_from(row.get::<_, i64>(4)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
    })
}

fn message_row(row: &Row) -> rusqlite::Result<Message> {
    Ok(Message {
        seq: u64::try_from(row.get::<_, i64>(0)?).map_err(|_| rusqlite::Error::InvalidQuery)?,
        kind: MessageKind::from_word(&row.get::<_, String>(1)?)
            .ok_or(rusqlite::Error::InvalidQuery)?,
        author_host: row.get(2)?,
        author: Author::member(row.get::<_, String>(3)?, row.get::<_, String>(4)?),
        body: row.get(5)?,
        sent_at: row.get(6)?,
        delivered_at: row.get(7)?,
    })
}

#[allow(clippy::too_many_arguments)]
fn append(
    conn: &Connection,
    room: &str,
    author_host: &str,
    author: &Author,
    kind: MessageKind,
    body: &str,
    now: f64,
    delivered_at: Option<f64>,
) -> Result<u64, String> {
    let last: i64 = conn
        .prepare_cached("SELECT COALESCE(MAX(seq), 0) FROM messages WHERE room = ?1")
        .and_then(|mut stmt| stmt.query_row([room], |row| row.get(0)))
        .map_err(|_| UNREADABLE)?;
    let seq = last
        .checked_add(1)
        .filter(|seq| *seq > 0)
        .ok_or("the room has too many messages")?;
    let (author_kind, author_name) = author.parts();
    conn.prepare_cached("INSERT INTO messages (room, seq, kind, author_host, author_kind, author, body, sent_at, delivered_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)")
        .and_then(|mut stmt| stmt.execute(params![room, seq, kind.word(), author_host, author_kind, author_name, body, now, delivered_at]))
        .map_err(|_| UNWRITABLE)?;
    Ok(seq as u64)
}

/// The text of the message a status line leaves in its room.
fn status_event(key: &str, line: &str) -> String {
    format!("{key}: {line}")
}

/// Whether this message set this status line.
pub fn status_message_sets(message: &Message, line: &StatusLine) -> bool {
    message.kind == MessageKind::StatusSet
        && message.sent_at == line.set_at
        && message.body == status_event(&line.key, &line.line)
}

/// Takes a status event apart if its key and line are valid as stored.
pub fn parse_status_event(body: &str) -> Option<(&str, &str)> {
    let (key, line) = body.split_once(": ")?;
    (is_key(key, KEY_MAX_CHARS)
        && !line.is_empty()
        && line.chars().count() <= STATUS_LINE_MAX_CHARS
        && clean_status_line(line) == line)
        .then_some((key, line))
}

/// Sets a cleaned status line inside the caller's transaction, after the caller's room check.
/// `from` is the membership key of the participant whose computer sent it, none for this home's own.
#[allow(clippy::too_many_arguments)]
fn apply_status_set(
    conn: &Connection,
    room: &str,
    key: &str,
    line: &str,
    author_host: &str,
    by: &Author,
    from: Option<&str>,
    expires_at: Option<f64>,
    now: f64,
) -> Result<u64, String> {
    drop_expired(conn, room, now)?;
    require_owner(conn, room, key, by, from)?;
    let (keys, bytes): (i64, i64) = conn.prepare_cached("SELECT COUNT(*), COALESCE(SUM(length(CAST(line AS BLOB))), 0) FROM room_status WHERE room = ?1 AND key != ?2")
        .and_then(|mut stmt| stmt.query_row(params![room, key], |row| Ok((row.get(0)?, row.get(1)?))))
        .map_err(|_| UNREADABLE)?;
    if keys >= STATUS_MAX_KEYS as i64 || bytes + line.len() as i64 > STATUS_MAX_BYTES as i64 {
        return Err("the room has too much status".into());
    }
    let (by_kind, by_name) = by.parts();
    conn.prepare_cached("INSERT INTO room_status (room, key, line, set_by, set_by_kind, set_at, expires_at, set_by_key) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT (room, key) DO UPDATE SET line = excluded.line, set_by = excluded.set_by, set_by_kind = excluded.set_by_kind, set_at = excluded.set_at, expires_at = excluded.expires_at, set_by_key = excluded.set_by_key")
        .and_then(|mut stmt| stmt.execute(params![room, key, line, by_name, by_kind, now, expires_at, from]))
        .map_err(|_| UNWRITABLE)?;
    let event = status_event(key, line);
    let seq = append(
        conn,
        room,
        author_host,
        by,
        MessageKind::StatusSet,
        &event,
        now,
        None,
    )?;
    keep_author_key(conn, room, seq, from)?;
    Ok(seq)
}

/// Clears a status line inside the caller's transaction, answering its event or none when no line was there.
fn apply_status_clear(
    conn: &Connection,
    room: &str,
    key: &str,
    author_host: &str,
    by: &Author,
    from: Option<&str>,
    now: f64,
) -> Result<Option<u64>, String> {
    drop_expired(conn, room, now)?;
    require_owner(conn, room, key, by, from)?;
    let removed = conn
        .prepare_cached("DELETE FROM room_status WHERE room = ?1 AND key = ?2")
        .and_then(|mut stmt| stmt.execute(params![room, key]))
        .map_err(|_| UNWRITABLE)?;
    if removed == 0 {
        return Ok(None);
    }
    let seq = append(
        conn,
        room,
        author_host,
        by,
        MessageKind::StatusClear,
        key,
        now,
        None,
    )?;
    keep_author_key(conn, room, seq, from)?;
    Ok(Some(seq))
}

/// Notes which participant's computer wrote a message; one this home wrote keeps no key.
fn keep_author_key(
    conn: &Connection,
    room: &str,
    seq: u64,
    from: Option<&str>,
) -> Result<(), String> {
    if from.is_some() {
        conn.prepare_cached("UPDATE messages SET author_key = ?3 WHERE room = ?1 AND seq = ?2")
            .and_then(|mut stmt| stmt.execute(params![room, seq as i64, from]))
            .map_err(|_| UNWRITABLE)?;
    }
    Ok(())
}

/// The number a sender's post already has here, by the identifier its retries carry.
fn numbered_post(
    conn: &Connection,
    room: &str,
    sender: &str,
    id: &str,
) -> Result<Option<u64>, String> {
    let previous: Option<(String, i64)> = conn
        .prepare_cached("SELECT room, seq FROM remote_posts WHERE sender = ?1 AND id = ?2")
        .and_then(|mut stmt| {
            stmt.query_map(params![sender, id], |row| Ok((row.get(0)?, row.get(1)?)))?
                .next()
                .transpose()
        })
        .map_err(|_| UNREADABLE)?;
    match previous {
        Some((stored_room, _)) if stored_room != room => Err(POST_REUSED.into()),
        Some((_, seq)) => u64::try_from(seq).map(Some).map_err(|_| UNREADABLE.into()),
        None => Ok(None),
    }
}

/// The room's participants, first to last.
fn participants(conn: &Connection, room: &str) -> Result<Vec<String>, String> {
    keys(
        conn,
        room,
        "SELECT key FROM room_participants WHERE room = ?1 AND removed = 0 ORDER BY position",
    )
}

fn newcomers(conn: &Connection, room: &str, keys: &[String]) -> Result<Vec<String>, String> {
    let inside = participants(conn, room)?;
    let new: Vec<String> = keys
        .iter()
        .filter(|key| !inside.contains(key))
        .cloned()
        .collect();
    if new.is_empty() {
        return Ok(new);
    }
    let waiting: bool = conn
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM held WHERE room = ?1)")
        .and_then(|mut stmt| stmt.query_row([room], |row| row.get(0)))
        .map_err(|_| UNREADABLE)?;
    if waiting {
        return Err(ROOM_AWAITS_APPROVAL.into());
    }
    let places = places(conn, room)?;
    let further = new.iter().filter(|key| !places.contains(key)).count();
    // The room's home has the first place, also before it is stored.
    if further > 0 && places.len().max(1) + further > PARTICIPANTS_MAX as usize {
        return Err(TOO_MANY_PARTICIPANTS.into());
    }
    Ok(new)
}

/// Everyone with a place in the room, first to last: its participants, and those it had, who may
/// have written what it still holds.
fn places(conn: &Connection, room: &str) -> Result<Vec<String>, String> {
    keys(
        conn,
        room,
        "SELECT key FROM room_participants WHERE room = ?1 ORDER BY position",
    )
}

fn keys(conn: &Connection, room: &str, query: &str) -> Result<Vec<String>, String> {
    conn.prepare_cached(query)
        .and_then(|mut stmt| {
            stmt.query_map([room], |row| row.get(0))?
                .collect::<Result<Vec<String>, _>>()
        })
        .map_err(|_| UNREADABLE.into())
}

/// Marks whether a key with a place in the room is out of it, answering false for one with none.
fn mark_removed(conn: &Connection, room: &str, key: &str, removed: bool) -> Result<bool, String> {
    let changed = conn
        .prepare_cached(
            "UPDATE room_participants SET removed = ?3
            WHERE room = ?1 AND key = ?2 AND removed <> ?3",
        )
        .and_then(|mut stmt| stmt.execute(params![room, key, removed]))
        .map_err(|_| UNWRITABLE)?;
    if changed == 1 {
        conn.execute("UPDATE room_pushes SET secret = 0 WHERE room = ?1", [room])
            .map_err(|_| UNWRITABLE)?;
        return Ok(true);
    }
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM room_participants WHERE room = ?1 AND key = ?2)",
        params![room, key],
        |row| row.get(0),
    )
    .map_err(|_| UNREADABLE.into())
}

/// Refuses, as a missing room, what `sender` may not write into, and answers the network the room belongs
/// to. The person's own computers have no `opener`: they write into any room of their network that is
/// not shared, since a shared one goes by who is in it.
fn require_sender(
    conn: &Connection,
    room: &str,
    network: &str,
    home: &str,
    sender: &str,
    opener: Option<&str>,
) -> Result<String, String> {
    if let Some(opener) = opener {
        return require_participant(conn, room, network, home, sender, opener);
    }
    require_member_room(conn, room, network, home)?;
    let shared: bool = conn
        .prepare_cached("SELECT shared_with IS NOT NULL FROM rooms WHERE id = ?1")
        .and_then(|mut stmt| stmt.query_row([room], |row| row.get(0)))
        .map_err(|_| UNREADABLE)?;
    if shared {
        return Err("no such room".into());
    }
    Ok(network.to_owned())
}

/// Refuses, as a missing room, a sender who is not one of the room's participants, or, while the
/// room has none stored, not its opener, and a room that is neither `network`'s nor shared with it.
/// Answers the network the room belongs to. Whether a shared one takes anything over `network`'s link
/// now is for the caller to ask first.
fn require_participant(
    conn: &Connection,
    room: &str,
    network: &str,
    home: &str,
    sender: &str,
    opener: &str,
) -> Result<String, String> {
    cache::require_home(conn, room)?;
    conn.prepare_cached(
        "SELECT network FROM rooms WHERE id = ?1 AND home = ?5 AND network <> 'local'
            AND (network = ?4 OR shared_with = ?4)
            AND CASE WHEN EXISTS(SELECT 1 FROM room_participants WHERE room = ?1)
            THEN EXISTS(SELECT 1 FROM room_participants
                WHERE room = ?1 AND key = ?2 AND removed = 0)
            ELSE ?2 = ?3 END",
    )
    .and_then(|mut stmt| {
        stmt.query_row(params![room, sender, opener, network, home], |row| {
            row.get(0)
        })
        .optional()
    })
    .map_err(|_| UNREADABLE)?
    .ok_or_else(|| "no such room".into())
}

fn insert_participant(
    conn: &Connection,
    room: &str,
    key: &str,
    position: i64,
) -> Result<(), String> {
    conn.prepare_cached("INSERT INTO room_participants (room, key, position) VALUES (?1, ?2, ?3)")
        .and_then(|mut stmt| stmt.execute(params![room, key, position]))
        .map(|_| ())
        .map_err(|_| UNWRITABLE.into())
}

/// Requires a networked room homed here, by this name, on the sender's network.
fn require_member_room(
    conn: &Connection,
    room: &str,
    network: &str,
    home: &str,
) -> Result<(), String> {
    cache::require_home(conn, room)?;
    if network == "local" {
        return Err("no such room".into());
    }
    let exists: bool = conn
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM rooms WHERE id = ?1 AND network = ?2 AND home = ?3 AND network <> 'local')",
        )
        .and_then(|mut stmt| stmt.query_row(params![room, network, home], |row| row.get(0)))
        .map_err(|_| UNREADABLE)?;
    if exists {
        Ok(())
    } else {
        Err("no such room".into())
    }
}

fn drop_expired(conn: &Connection, room: &str, now: f64) -> Result<(), String> {
    conn.prepare_cached("DELETE FROM room_status WHERE room = ?1 AND expires_at <= ?2")
        .and_then(|mut stmt| stmt.execute(params![room, now]))
        .map(|_| ())
        .map_err(|_| UNWRITABLE.to_owned())
}

/// Refuses a change to a line someone else set. The person here changes any line; one at a
/// participant's computer (`from`) only those that computer set, and a member only its own, from there.
fn require_owner(
    conn: &Connection,
    room: &str,
    key: &str,
    by: &Author,
    from: Option<&str>,
) -> Result<(), String> {
    if by.is_human() {
        return Ok(());
    };
    let owner: Option<(String, String, Option<String>)> = conn
        .prepare_cached(
            "SELECT set_by_kind, set_by, set_by_key FROM room_status WHERE room = ?1 AND key = ?2",
        )
        .and_then(|mut stmt| {
            let mut rows = stmt.query_map(params![room, key], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
            rows.next().transpose()
        })
        .map_err(|_| UNREADABLE)?;
    let Some((kind, name, set_from)) = owner else {
        return Ok(());
    };
    let person_there = from.is_some() && by.kind == PERSON;
    if set_from.as_deref() == from && (person_there || (kind == by.kind && name == by.name)) {
        Ok(())
    } else {
        Err(OWNED.into())
    }
}

fn finite(at: f64) -> Result<f64, String> {
    if at.is_finite() {
        Ok(at)
    } else {
        Err("not a time".into())
    }
}

fn is_key(key: &str, max: usize) -> bool {
    !key.is_empty()
        && key.len() <= max
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn require_room(conn: &Connection, room: &str, networks: bool) -> Result<(), String> {
    let exists: bool = conn
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM rooms WHERE id = ?1 AND (?2 OR network = 'local'))",
        )
        .and_then(|mut stmt| stmt.query_row(params![room, networks], |row| row.get(0)))
        .map_err(|_| UNREADABLE)?;
    if exists {
        cache::require_home(conn, room)
    } else {
        Err("no such room".into())
    }
}

/// Checks whether an existing store needs a newer build, without migrating or writing it.
pub fn store_is_newer(path: &Path) -> Result<bool, String> {
    match kept_version(path) {
        Ok(_) => Ok(false),
        Err(e) if e == NEWER => Ok(true),
        Err(e) => Err(e),
    }
}

/// Checks whether opening an existing store would migrate it, without migrating or writing it.
pub fn store_is_older(path: &Path) -> Result<bool, String> {
    Ok(kept_version(path)?.is_some_and(|version| version < MIGRATIONS.len()))
}

/// The schema version of the store at `path`, read without writing it; none where there is no store.
fn kept_version(path: &Path) -> Result<Option<usize>, String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(UNREADABLE.into()),
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Err(UNREADABLE.into()),
    }
    let path = path
        .parent()
        .and_then(|parent| parent.canonicalize().ok())
        .and_then(|parent| path.file_name().map(|name| parent.join(name)))
        .ok_or(UNREADABLE)?;
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| UNREADABLE)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(|_| UNREADABLE)?;
    schema_version(&conn).map(Some)
}

fn schema_version(conn: &Connection) -> Result<usize, String> {
    let exists: bool = conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'schema_version')")
        .and_then(|mut stmt| stmt.query_row([], |row| row.get(0)))
        .map_err(|_| UNREADABLE)?;
    if !exists {
        return Ok(0);
    }
    let (count, version): (i64, i64) = conn
        .prepare_cached("SELECT COUNT(*), COALESCE(MIN(version), 0) FROM schema_version")
        .and_then(|mut stmt| stmt.query_row([], |row| Ok((row.get(0)?, row.get(1)?))))
        .map_err(|_| UNREADABLE)?;
    if count != 1 || version < 1 {
        return Err("the room store schema is not supported".into());
    }
    if version > MIGRATIONS.len() as i64 {
        return Err(NEWER.into());
    }
    Ok(version as usize)
}

const KIND_CHECK: &str =
    "{col} GLOB '[a-z]*' AND {col} NOT GLOB '*[^a-z0-9_-]*' AND length({col}) <= 40";

fn migration_sql(version: usize) -> String {
    let mut sql = MIGRATIONS[version].to_owned();
    for col in ["author_kind", "set_by_kind", "kind"] {
        sql = sql.replace(&format!("@{col}@"), &KIND_CHECK.replace("{col}", col));
    }
    sql
}

fn migrate(conn: &mut Connection) -> Result<(), String> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| UNWRITABLE)?;
    let version = schema_version(&tx)?;
    if version == MIGRATIONS.len() {
        return Ok(());
    }
    for pending in version..MIGRATIONS.len() {
        tx.execute_batch(&migration_sql(pending))
            .map_err(|_| "the room store could not be migrated")?;
    }
    tx.execute("DELETE FROM schema_version", [])
        .map_err(|_| UNWRITABLE)?;
    tx.execute(
        "INSERT INTO schema_version (version) VALUES (?1)",
        [MIGRATIONS.len() as i64],
    )
    .map_err(|_| UNWRITABLE)?;
    tx.commit().map_err(|_| UNWRITABLE.to_owned())
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
