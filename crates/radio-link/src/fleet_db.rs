use crate::{
    admit::Standing,
    code::{Hints, JoinCode, NetworkCode, NetworkHints},
    computer_record::{
        self, APPS_MAX, ComputerBody, ComputerRecord, ROLES_MAX, SECTION_MAX, SHARED_ROLE,
    },
    endpoint,
    fleet::{self, FleetRecord},
    key,
    membership::{
        self, COMPUTERS_MAX, JoinAnswer, Known, NetworkJoinAnswer, REMOVED_MAX, RecordBody,
        SignedRecord,
    },
    network_rule::{self, NetworkView, REMOVE_AUTH, Verdict},
    relay_gate,
    topic::Announcement,
    wire,
    work_together::{self, WorkTogetherBody, WorkTogetherRecord},
};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Row, Transaction, TransactionBehavior, params,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::{self, OpenOptions},
    io::Write,
    net::{IpAddr, SocketAddr},
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    time::Duration,
};

mod asks;
mod blocks;
mod catch_up;
mod link_asks;
mod link_marks;
mod linked;
mod linked_members;
mod linked_names;
mod moderation;
mod participants;
mod unsaid_scopes;

pub use blocks::BLOCKED_PARTICIPANTS_MAX;
pub use link_asks::{LINK_ASKS_MAX, LINK_ASKS_PER_MEMBER, OPEN_LINK_ASKS_MAX};
pub use link_marks::LINK_MARKS_MAX;
pub use linked::{LinkedNetwork, OtherSide};
pub use linked_members::{LINKED_MEMBERS_MAX, LinkedAs};
pub use linked_names::LINKED_NAMES_MAX;
pub use moderation::{MODERATION_MAX, MODERATION_PER_SIGNER, MODERATION_SIGNERS, RoomModeration};

pub const DB_FILE: &str = "fleet.db";
pub const SCHEMA_VERSION: i64 = 43;
pub const JOIN_RECORDS_MAX: usize = 256 * 1024;
pub const CODES_MAX: usize = 64;
pub const CODE_USES_MAX: u32 = 1_000;
pub use crate::network_rule::{ADMISSIONS_PER_HOUR, HELD_MAX, HELD_PER_SIGNER};
pub const WAITING_MAX: i64 = 256;
pub const CODES_PER_DAY: i64 = 3;
pub const TTL_DEFAULT: u64 = 30 * 60;
pub const TTL_MIN: u64 = 60;
pub const TTL_MAX: u64 = 24 * 60 * 60;
pub const RECOVERY_FILE: &str = "recovery.key";
pub const STATUS_FILE: &str = "status.json";
pub const NOT_LINK_ADDRESS: &str = "not a link address";
pub const FAMILY_TAKEN: &str =
    "this computer already has a link address of that family; remove it first";
const READ: &str = "fleet.db could not be read";
const WRITE: &str = "fleet.db could not be written";
const OPEN: &str = "fleet.db could not be opened";
const RECOVERY_WRITE: &str = "the recovery key could not be written";
const NOT_LIVE: &str = "not a live join code";
const NOT_THE_FOUNDER: &str = "only the founder changes the network's record";
/// The refusal for a rate no founder may set.
pub const NOT_A_RATE: &str =
    "not a rate; 1 to 100 a minute and 1 to 3000 a day, and no more a minute than a day";
const SCHEMA_1: &str = "
CREATE TABLE fleet (
    one INTEGER PRIMARY KEY CHECK (one = 1),
    record TEXT NOT NULL
) STRICT;
CREATE TABLE codes (
    id TEXT PRIMARY KEY CHECK (length(id) = 16),
    hash BLOB NOT NULL UNIQUE CHECK (length(hash) = 32),
    name TEXT,
    created REAL NOT NULL,
    expires_at REAL NOT NULL,
    uses INTEGER NOT NULL CHECK (uses >= 1)
) STRICT;
";

const SCHEMA_2: &str = "
CREATE TABLE local (
    one INTEGER PRIMARY KEY CHECK (one = 1),
    next_counter INTEGER NOT NULL CHECK (next_counter >= 1),
    invited_by TEXT CHECK (invited_by IS NULL OR length(invited_by) = 64)
) STRICT;
CREATE TABLE computers (
    key TEXT PRIMARY KEY CHECK (length(key) = 64),
    name TEXT NOT NULL UNIQUE,
    state TEXT NOT NULL CHECK (state IN ('accepted', 'pending', 'blocked')),
    invited_by TEXT CHECK (invited_by IS NULL OR length(invited_by) = 64),
    trusted INTEGER NOT NULL CHECK (trusted IN (0, 1)),
    addrs TEXT NOT NULL,
    added REAL NOT NULL
) STRICT;
CREATE TABLE tombstones (
    key TEXT PRIMARY KEY CHECK (length(key) = 64),
    name TEXT,
    signer TEXT NOT NULL CHECK (length(signer) = 64),
    at REAL NOT NULL
) STRICT;
CREATE TABLE held (
    signer TEXT NOT NULL CHECK (length(signer) = 64),
    subject TEXT NOT NULL CHECK (length(subject) = 64),
    at REAL NOT NULL,
    PRIMARY KEY (signer, subject)
) STRICT;
CREATE TABLE records (
    signer TEXT NOT NULL CHECK (length(signer) = 64),
    counter INTEGER NOT NULL CHECK (counter >= 1),
    kind TEXT NOT NULL CHECK (kind IN ('introduction', 'removal')),
    at REAL NOT NULL,
    PRIMARY KEY (signer, counter)
) STRICT;
";

const SCHEMA_3: &str = "
CREATE TABLE computer_records (
    key TEXT PRIMARY KEY CHECK (length(key) = 64),
    version INTEGER NOT NULL CHECK (version >= 1),
    record TEXT NOT NULL
) STRICT;
";

const SCHEMA_4: &str = "
CREATE TABLE link_addresses (
    ip TEXT PRIMARY KEY,
    family INTEGER NOT NULL UNIQUE CHECK (family IN (4, 6))
) STRICT;
";

const SCHEMA_5: &str = "
CREATE TABLE delivery_folders (app TEXT PRIMARY KEY, folder TEXT NOT NULL UNIQUE, dev INTEGER NOT NULL, ino INTEGER NOT NULL) STRICT;
CREATE TABLE arrivals (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    app TEXT NOT NULL, name TEXT NOT NULL, size INTEGER NOT NULL,
    computer TEXT NOT NULL, key TEXT NOT NULL, at REAL NOT NULL
) STRICT;
";

// The direct address each computer's last dialed connection used; dials try it first.
const SCHEMA_6: &str = "ALTER TABLE computers ADD COLUMN last_addr TEXT;";

// The newest announcement held for each computer's record; a fetched record must match it.
const SCHEMA_7: &str = "
CREATE TABLE announcements (
    key TEXT PRIMARY KEY CHECK (length(key) = 64),
    version INTEGER NOT NULL CHECK (version >= 1),
    announcement TEXT NOT NULL
) STRICT;
";

const SCHEMA_8: &str = "
CREATE TABLE networks (
    id TEXT PRIMARY KEY CHECK (length(id) = 64),
    scope TEXT NOT NULL CHECK (scope IN ('personal', 'internal', 'external')),
    name TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('member')),
    work_together INTEGER NOT NULL DEFAULT 0 CHECK (work_together IN (0, 1))
) STRICT;
CREATE UNIQUE INDEX one_personal ON networks (scope) WHERE scope = 'personal';
";

const SCHEMA_9: &str = "
CREATE TABLE networks_new (
    id TEXT PRIMARY KEY CHECK (length(id) = 64),
    scope TEXT NOT NULL CHECK (scope IN ('personal', 'internal', 'external')),
    name TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('member', 'left')),
    work_together INTEGER NOT NULL DEFAULT 0 CHECK (work_together IN (0, 1)),
    CHECK (NOT (scope = 'external' AND work_together = 1))
) STRICT;
INSERT INTO networks_new SELECT id, scope, name, state, CASE WHEN scope = 'external' THEN 0 ELSE work_together END FROM networks;
DROP TABLE networks;
ALTER TABLE networks_new RENAME TO networks;
CREATE UNIQUE INDEX one_personal ON networks (scope) WHERE scope = 'personal';
";

const SCHEMA_10: &str = "CREATE TABLE code_issues (created REAL NOT NULL) STRICT;";

const SCHEMA_11: &str = "CREATE TABLE IF NOT EXISTS join_requests (key TEXT PRIMARY KEY, name TEXT NOT NULL, consent TEXT NOT NULL, asked REAL NOT NULL) STRICT;";

const SCHEMA_12: &str = "
CREATE TABLE membership_records (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    signer TEXT NOT NULL CHECK (length(signer) = 64),
    counter INTEGER NOT NULL CHECK (counter >= 1),
    subject TEXT NOT NULL CHECK (length(subject) = 64),
    kind TEXT NOT NULL CHECK (kind IN ('introduction', 'removal')),
    held INTEGER NOT NULL CHECK (held IN (0, 1)),
    record TEXT NOT NULL,
    UNIQUE (signer, counter)
) STRICT;
";

pub const NETWORKS_OTHER_MAX: usize = 8;
/// A shared computer's later personal memberships, counted apart from the other networks.
pub const LATER_PERSONAL_MAX: usize = 8;
pub const LATER_PERSONAL_FULL: &str = "too many personal networks; at most 8 besides the first one";

const SCHEMA_13: &str = "
CREATE TABLE relay_outbox (
    relay TEXT NOT NULL,
    seq INTEGER NOT NULL,
    PRIMARY KEY (relay, seq)
) STRICT, WITHOUT ROWID;
CREATE TABLE relay_push (
    relay TEXT PRIMARY KEY,
    record_due INTEGER NOT NULL CHECK (record_due IN (0, 1)),
    failures INTEGER NOT NULL DEFAULT 0 CHECK (failures >= 0),
    next_at REAL NOT NULL DEFAULT 0
) STRICT;
";

const SCHEMA_14: &str = "
ALTER TABLE local ADD COLUMN own_key TEXT;
UPDATE local SET own_key = (SELECT json_extract(record, '$.body.founder') FROM fleet)
WHERE invited_by IS NULL AND (SELECT json_extract(record, '$.body.epoch') FROM fleet) = 0;
CREATE TABLE fleet_records (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    epoch INTEGER NOT NULL,
    version INTEGER NOT NULL,
    record TEXT NOT NULL,
    UNIQUE (epoch, version)
) STRICT;
INSERT INTO fleet_records (epoch, version, record)
SELECT json_extract(record, '$.body.epoch'), json_extract(record, '$.body.version'), record
FROM fleet WHERE NOT EXISTS (SELECT 1 FROM networks);
CREATE TABLE membership_records_new (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    signer TEXT NOT NULL CHECK (length(signer) = 64),
    counter INTEGER NOT NULL CHECK (counter >= 1),
    subject TEXT NOT NULL CHECK (length(subject) = 64),
    kind TEXT NOT NULL CHECK (kind IN ('introduction', 'removal')),
    held INTEGER NOT NULL CHECK (held IN (0, 1)),
    record TEXT NOT NULL,
    under INTEGER NOT NULL REFERENCES fleet_records(seq),
    UNIQUE (signer, counter)
) STRICT;
INSERT INTO membership_records_new
SELECT *, (SELECT seq FROM fleet_records) FROM membership_records;
DROP TABLE membership_records;
ALTER TABLE membership_records_new RENAME TO membership_records;
";

const SCHEMA_15: &str = "
CREATE TABLE known_relays (url TEXT PRIMARY KEY, marked REAL NOT NULL) STRICT;
";

const SCHEMA_16: &str = "
CREATE TABLE work_together (key TEXT PRIMARY KEY, version INTEGER NOT NULL, record TEXT NOT NULL) STRICT;
";

const SCHEMA_17: &str = "
ALTER TABLE arrivals ADD COLUMN network TEXT NOT NULL DEFAULT '';
ALTER TABLE arrivals ADD COLUMN scope TEXT NOT NULL DEFAULT 'personal';
";

const SCHEMA_18: &str = "
CREATE TABLE networks_new (
    id TEXT PRIMARY KEY CHECK (length(id) = 64),
    scope TEXT NOT NULL CHECK (scope IN ('personal', 'internal', 'external')),
    name TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('member', 'left')),
    work_together INTEGER NOT NULL DEFAULT 0 CHECK (work_together IN (0, 1)),
    direct_port INTEGER CHECK (direct_port IS NULL OR (direct_port BETWEEN 1024 AND 65535 AND direct_port != 7341)),
    CHECK (NOT (scope = 'external' AND work_together = 1)),
    CHECK (direct_port IS NULL OR scope = 'internal')
) STRICT;
INSERT INTO networks_new SELECT id, scope, name, state, work_together, NULL FROM networks;
DROP TABLE networks;
ALTER TABLE networks_new RENAME TO networks;
CREATE UNIQUE INDEX one_personal ON networks (scope) WHERE scope = 'personal';
CREATE UNIQUE INDEX one_direct_port ON networks (direct_port) WHERE direct_port IS NOT NULL;
";

const SCHEMA_19: &str =
    "CREATE TABLE shared_computer (one INTEGER PRIMARY KEY CHECK (one = 1)) STRICT;";

const SCHEMA_20: &str = "
CREATE TABLE later_personal (
    id TEXT PRIMARY KEY CHECK (length(id) = 64),
    name TEXT NOT NULL,
    direct_port INTEGER NOT NULL UNIQUE CHECK (direct_port BETWEEN 1024 AND 65535 AND direct_port != 7341)
) STRICT;
";

const SCHEMA_21: &str = "ALTER TABLE computers ADD COLUMN last_seen INTEGER;";

/// Set, the app takes files from the person's own computers only.
const SCHEMA_22: &str = "ALTER TABLE delivery_folders ADD COLUMN personal_only INTEGER NOT NULL DEFAULT 0 CHECK (personal_only IN (0, 1));";

/// One moderation record for each target, whoever signed it.
const SCHEMA_23: &str = "
CREATE TABLE moderation (
    kind TEXT NOT NULL CHECK (kind IN ('remove', 'hide', 'mute')),
    home TEXT NOT NULL CHECK ((home = '') = (kind = 'remove')),
    room TEXT NOT NULL CHECK ((room = '') = (kind = 'remove')),
    target TEXT NOT NULL,
    signer TEXT NOT NULL,
    record TEXT NOT NULL,
    PRIMARY KEY (kind, home, room, target)
) STRICT;
CREATE INDEX moderation_signer ON moderation (signer);
";

/// Every moderation record, not one for each target: an undo names the record it lifts. No release
/// kept one before, so none is carried over. `seq` is the order this computer kept them in, and a
/// number is never used again. An undo's target is that record's id.
const SCHEMA_24: &str = "
DROP TABLE moderation;
CREATE TABLE moderation (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK (kind IN ('remove', 'hide', 'mute', 'lift')),
    home TEXT NOT NULL CHECK ((home = '') = (kind IN ('remove', 'lift'))),
    room TEXT NOT NULL CHECK ((room = '') = (kind IN ('remove', 'lift'))),
    target TEXT NOT NULL,
    signer TEXT NOT NULL,
    record TEXT NOT NULL
) STRICT;
CREATE INDEX moderation_target ON moderation (kind, home, room, target);
CREATE INDEX moderation_signer ON moderation (signer);
";

/// A room is named by one hash its home's key is part of, so there is no `home`. No release kept a
/// record before, so none is carried over.
const SCHEMA_25: &str = "
DROP TABLE moderation;
CREATE TABLE moderation (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK (kind IN ('remove', 'hide', 'mute', 'lift')),
    room TEXT NOT NULL CHECK ((room = '') = (kind IN ('remove', 'lift'))),
    target TEXT NOT NULL,
    signer TEXT NOT NULL,
    record TEXT NOT NULL
) STRICT;
CREATE INDEX moderation_target ON moderation (kind, room, target);
CREATE INDEX moderation_signer ON moderation (signer);
";

/// A mute includes the newest room message its signer had. No release kept the older form.
const SCHEMA_26: &str = "
DROP TABLE moderation;
CREATE TABLE moderation (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK (kind IN ('remove', 'hide', 'mute', 'lift')),
    room TEXT NOT NULL CHECK ((room = '') = (kind IN ('remove', 'lift'))),
    target TEXT NOT NULL,
    signer TEXT NOT NULL,
    record TEXT NOT NULL,
    after INTEGER CHECK ((after IS NULL) = (kind <> 'mute'))
) STRICT;
CREATE INDEX moderation_target ON moderation (kind, room, target);
CREATE INDEX moderation_signer ON moderation (signer);
";

const SCHEMA_27: &str = "
ALTER TABLE relay_outbox ADD COLUMN answered INTEGER NOT NULL DEFAULT 0 CHECK (answered IN (0, 1));
CREATE TABLE relay_out (
    relay TEXT PRIMARY KEY,
    version INTEGER NOT NULL DEFAULT 0 CHECK (version >= 0),
    sent TEXT,
    failures INTEGER NOT NULL DEFAULT 0 CHECK (failures >= 0),
    next_at REAL NOT NULL DEFAULT 0
) STRICT;
";

const SCHEMA_28: &str = "
CREATE TABLE out_notice (
    one INTEGER PRIMARY KEY CHECK (one = 1),
    key TEXT NOT NULL,
    founder TEXT NOT NULL,
    epoch INTEGER NOT NULL CHECK (epoch >= 0),
    record INTEGER NOT NULL CHECK (record >= 1)
) STRICT;
";

const SCHEMA_29: &str = "
CREATE TABLE blocked_participants (
    key TEXT PRIMARY KEY CHECK (length(key) = 64 AND key NOT GLOB '*[^0-9a-f]*')
) STRICT, WITHOUT ROWID;
";

/// The newest record this computer has of each network the store's own network links with, under the
/// entry its founder signed.
const SCHEMA_30: &str = "
CREATE TABLE linked_networks (
    entry TEXT PRIMARY KEY CHECK (length(entry) = 64),
    record TEXT NOT NULL
) STRICT;
";

/// The networks forgotten while they were marked external, by id and nothing else. Each is kept until
/// that network is added again: only the person's confirmation takes the mark off.
const SCHEMA_33: &str = "
CREATE TABLE IF NOT EXISTS forgotten_external (
    id TEXT PRIMARY KEY CHECK (length(id) = 64 AND id NOT GLOB '*[^0-9a-f]*')
) STRICT, WITHOUT ROWID;
";

/// Refused for a personal network that takes the id of one forgotten while it was external, or marked
/// external from outside it: nothing in a personal network is held for the person, and it links as an
/// internal one, so it would take the mark off without asking.
pub const WAS_EXTERNAL: &str = "that network was external here; it can't be a personal network";

/// The personal networks this computer is no longer in, by id, with the keys their record named. Their
/// rooms stay here under that id, which anyone can sign a record under, so only those keys bring the
/// network back. Kept without a time limit: whatever dropped a row would open its rooms to any of them.
const SCHEMA_34: &str = "
CREATE TABLE IF NOT EXISTS left_personal (
    id TEXT PRIMARY KEY CHECK (length(id) = 64 AND id NOT GLOB '*[^0-9a-f]*'),
    epoch INTEGER NOT NULL CHECK (epoch >= 0),
    founder TEXT NOT NULL CHECK (length(founder) = 64),
    recovery TEXT NOT NULL CHECK (length(recovery) = 64)
) STRICT, WITHOUT ROWID;
";

/// A network's store before 36 named its computers by what they called themselves. Every name moves
/// aside first, as one may be the name another computer's key makes. A removal known only from a join
/// answer keeps having none, which is how it is told apart. A record that says another name goes.
const NAMES_FROM_KEYS_36: &str = "
UPDATE computers SET name = 'x-' || key;
UPDATE computers SET name = 'm-' || substr(key, 1, 30);
UPDATE tombstones SET name = 'm-' || substr(key, 1, 30) WHERE name IS NOT NULL;
DELETE FROM computer_records
WHERE json_extract(record, '$.body.name') IS NOT 'm-' || substr(key, 1, 30);
";

/// How far each relay's turns through the records it refused have come: the last one asked about
/// again. It only says where the next turn begins, so a wrong one delays a record and loses none.
const SCHEMA_41: &str = "
CREATE TABLE IF NOT EXISTS relay_turns (
    relay TEXT PRIMARY KEY,
    through INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
";

/// The epoch of the network's record that each relay took last; none counts as the first epoch.
const SCHEMA_42: &str = "
CREATE TABLE IF NOT EXISTS relay_epochs (
    relay TEXT PRIMARY KEY,
    epoch INTEGER NOT NULL CHECK (epoch >= 0)
) STRICT, WITHOUT ROWID;
";

/// Refused for a join whose record is under a left personal network's id and not that network's.
pub const OTHER_KEYS: &str =
    "that network has the id of a personal network this computer left, but other keys";
/// Refused for a network of another kind that takes a left personal network's id.
pub const WAS_PERSONAL: &str = "that network was personal here; it can't be another kind";

/// The keys a left personal network's record named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftPersonal {
    pub id: String,
    epoch: i64,
    founder: String,
    recovery: String,
}

impl LeftPersonal {
    fn of(record: &FleetRecord) -> Self {
        Self {
            id: record.body.id.clone(),
            epoch: stored_epoch(record),
            founder: record.body.founder.clone(),
            recovery: record.body.recovery.clone(),
        }
    }

    /// Whether a verified record is this network's, by the rules `fleet::accept` holds a newer record
    /// to: the recovery key never changes, and only it starts an epoch or names another founder.
    fn is_of(&self, record: &FleetRecord) -> bool {
        let epoch = stored_epoch(record);
        let same = epoch == self.epoch && record.body.founder == self.founder;
        record.body.recovery == self.recovery
            && match record.signer {
                fleet::Signer::Founder => same,
                fleet::Signer::Recovery => same || epoch > self.epoch,
            }
    }
}

/// An epoch past what SQLite holds is kept as the last one, so no record can stop a leave.
fn stored_epoch(record: &FleetRecord) -> i64 {
    i64::try_from(record.body.epoch).unwrap_or(i64::MAX)
}

/// The most relays this computer marks as the person's or their household's.
pub const KNOWN_RELAYS_MAX: usize = 64;
pub const KNOWN_RELAYS_FULL: &str = "at most 64 relays are marked";
pub const MEMBERS_CHANGED: &str = "the network's members changed since this was asked";
pub const PERSONAL_DIRECT: &str = "the personal network's connection is fixed";
pub const EXTERNAL_DIRECT: &str = "an external network is never direct";
pub const DIRECT_PORT_RANGE: &str = "a network's link port is 1024 to 65535";
pub const DIRECT_PORT_TAKEN: &str = "another network holds that port";

/// How many membership records from before a recovery a relay is asked about ahead of it, the newest.
/// Whoever stole the replaced founder's key chose how many there are.
const BEFORE_RECOVERY_MAX: i64 = 4_096;

/// The records that wait for a relay, by sequence, and where the turn of the refused ones ends. That
/// may not be the highest of them when the turn has started over.
type Waiting = (Vec<(i64, SignedRecord)>, Option<i64>);

#[derive(Debug, Clone)]
pub struct RelayPush {
    pub relay: String,
    pub record: Option<FleetRecord>,
    pub records: Vec<(i64, SignedRecord)>,
    /// The records are from before a recovery, and the network's record waits for them.
    pub earlier: bool,
    /// The last of the records whose turn it was to be asked about again.
    turn: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct RelayOut {
    pub epoch: u64,
    pub record: u64,
    pub relay: String,
    pub version: u64,
    pub out: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct RelayBackoff {
    pub base_secs: f64,
    pub cap_secs: f64,
}
impl Default for RelayBackoff {
    fn default() -> Self {
        Self {
            base_secs: 2.0,
            cap_secs: 600.0,
        }
    }
}
impl RelayBackoff {
    pub fn delay(self, failures: u64, jitter: f64) -> f64 {
        let mut delay = self.base_secs.min(self.cap_secs);
        for _ in 1..failures {
            if delay >= self.cap_secs {
                break;
            }
            delay = if delay >= self.cap_secs / 2.0 {
                self.cap_secs
            } else {
                delay * 2.0
            };
        }
        delay * (0.5 + 0.5 * jitter)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Personal,
    Internal,
    External,
}
impl Scope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::Internal => "internal",
            Self::External => "external",
        }
    }
    pub fn parse(value: &str) -> Result<Self, &'static str> {
        match value {
            "personal" => Ok(Self::Personal),
            "internal" => Ok(Self::Internal),
            "external" => Ok(Self::External),
            _ => Err("not a scope"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    pub id: String,
    pub name: String,
    pub scope: Scope,
    pub state: &'static str,
    pub work_together: bool,
    pub direct_port: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaterPersonal {
    pub id: String,
    pub name: String,
    pub direct_port: u16,
}

pub const INTRODUCTIONS_PER_DAY: i64 = 3;
pub const DAY: f64 = 86400.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Accepted,
    Pending,
    Blocked,
    Removed,
    Left,
}
impl State {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Pending => "pending",
            Self::Blocked => "blocked",
            Self::Removed => "removed",
            Self::Left => "left",
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct Computer {
    pub key: String,
    pub name: Option<String>,
    pub state: State,
    pub invited_by: Option<String>,
    pub trusted: bool,
    pub addrs: Vec<std::net::SocketAddr>,
    pub last_seen: Option<u64>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    Added { pending: bool },
    Held,
    Removed(iroh::EndpointId),
    LeftFleet,
}
pub type Recipient = (iroh::EndpointId, Vec<std::net::SocketAddr>);

#[derive(Debug, Clone, PartialEq)]
pub struct CodeRow {
    pub id: String,
    pub name: Option<String>,
    pub created: f64,
    pub expires_at: f64,
    pub uses: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeliveryFolder {
    pub path: PathBuf,
    pub dev: u64,
    pub ino: u64,
    /// The app takes files from the person's own computers only.
    pub personal_only: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Arrival {
    pub id: i64,
    pub app: String,
    pub network: String,
    pub scope: String,
    pub name: String,
    pub size: u64,
    pub computer: String,
    pub key: String,
    pub at: f64,
}

/// The most computers one role's list in a network's record names.
const ROLE_MAX: usize = 64;

/// What a founder names other computers to in a network's record, each role with a list of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Admitter,
    Moderator,
}

impl Role {
    fn list(self, body: &mut fleet::FleetBody) -> &mut Vec<String> {
        match self {
            Self::Admitter => &mut body.admitters,
            Self::Moderator => &mut body.moderators,
        }
    }

    fn founder_has_it(self) -> &'static str {
        match self {
            Self::Admitter => "the founder already admits",
            Self::Moderator => "the founder already moderates",
        }
    }

    fn already(self) -> &'static str {
        match self {
            Self::Admitter => "already an admitter",
            Self::Moderator => "already a moderator",
        }
    }

    fn full(self) -> &'static str {
        match self {
            Self::Admitter => "too many admitters; at most 64",
            Self::Moderator => "too many moderators; at most 64",
        }
    }

    fn missing(self) -> &'static str {
        match self {
            Self::Admitter => "not an admitter",
            Self::Moderator => "not a moderator",
        }
    }
}

pub struct FleetDb {
    conn: Connection,
    folder: PathBuf,
}

pub fn network_store_path(fleet_db: &Path, network: &str) -> Result<PathBuf, &'static str> {
    if !wire::hex64(network) {
        return Err("not a network id");
    }
    Ok(fleet_db
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .join(key::NETWORKS_DIR)
        .join(format!("{network}.db")))
}

impl FleetDb {
    /// Lists marks in the index store (`fleet.db`).
    /// Every store shares `migrate`, so a network store also has an empty `known_relays`.
    /// Calling this on a network store reads marks nobody uses; call it only on the index store.
    pub fn known_relays(&self) -> Result<Vec<String>, &'static str> {
        self.conn
            .prepare("SELECT url FROM known_relays ORDER BY url")
            .and_then(|mut stmt| stmt.query_map([], |row| row.get(0))?.collect())
            .map_err(|_| READ)
    }

    /// Adds a mark in the index store (`fleet.db`).
    /// Every store shares `migrate`, so a network store also has an empty `known_relays`.
    /// Calling this on a network store writes marks nobody uses; call it only on the index store.
    pub fn mark_relay(&mut self, url: &str, now: f64) -> Result<(), &'static str> {
        if !crate::code::relay_name(url) {
            return Err("not a relay address");
        }
        let url = relay_gate::canonical_relay(url);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let exists: bool = tx
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM known_relays WHERE url = ?1)",
                [&url],
                |row| row.get(0),
            )
            .map_err(|_| READ)?;
        if exists {
            return Ok(());
        }
        let count: i64 = tx
            .query_row("SELECT COUNT(*) FROM known_relays", [], |row| row.get(0))
            .map_err(|_| READ)?;
        if count >= KNOWN_RELAYS_MAX as i64 {
            return Err(KNOWN_RELAYS_FULL);
        }
        tx.execute(
            "INSERT INTO known_relays (url, marked) VALUES (?1, ?2)",
            params![url, now],
        )
        .map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)
    }

    /// Removes a mark in the index store (`fleet.db`).
    /// Every store shares `migrate`, so a network store also has an empty `known_relays`.
    /// Calling this on a network store writes marks nobody uses; call it only on the index store.
    pub fn unmark_relay(&mut self, url: &str) -> Result<(), &'static str> {
        if !crate::code::relay_name(url) {
            return Err("not a relay address");
        }
        self.conn
            .execute(
                "DELETE FROM known_relays WHERE url = ?1",
                [relay_gate::canonical_relay(url)],
            )
            .map(|_| ())
            .map_err(|_| WRITE)
    }

    /// Checks relays against marks in the index store (`fleet.db`).
    /// Every store shares `migrate`, so a network store also has an empty `known_relays`.
    /// Calling this on a network store reads marks nobody uses; call it only on the index store.
    pub fn relay_gate(&self, relays: &[String]) -> Result<(), &'static str> {
        let marks = self.known_relays()?.into_iter().collect();
        if relay_gate::unmarked(relays, &marks).is_empty() {
            Ok(())
        } else {
            Err(relay_gate::REFUSED)
        }
    }

    pub fn open(path: &Path) -> Result<Self, &'static str> {
        Self::open_with_create(path, true)
    }

    /// Opens a kept store without creating a missing file.
    pub fn open_existing(path: &Path) -> Result<Self, &'static str> {
        Self::open_with_create(path, false)
    }

    /// Opens a kept store for reads only and never writes.
    pub fn open_reader(path: &Path) -> Result<Self, &'static str> {
        Self::open_checked(path, false, true)
    }

    fn open_with_create(path: &Path, create: bool) -> Result<Self, &'static str> {
        Self::open_checked(path, create, false)
    }

    fn open_checked(path: &Path, create: bool, reader: bool) -> Result<Self, &'static str> {
        let parent = path.parent().ok_or("the fleet folder is not usable")?;
        let _folder = if reader {
            // Unlike private_folder, a reader must neither create nor chmod the folder.
            let folder = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(parent)
                .map_err(|_| "the fleet folder is not usable")?;
            let metadata = folder.metadata().map_err(|_| OPEN)?;
            // SAFETY: geteuid has no arguments or memory preconditions.
            if !metadata.is_dir()
                || metadata.uid() != unsafe { libc::geteuid() }
                || metadata.mode() & 0o077 != 0
            {
                return Err("the fleet folder is not usable");
            }
            folder
        } else {
            key::private_folder(parent).map_err(|_| "the fleet folder is not usable")?
        };
        let folder = parent.canonicalize().map_err(|_| OPEN)?;
        let path = folder.join(path.file_name().ok_or(OPEN)?);
        let file = OpenOptions::new()
            .write(true)
            .create(create)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path)
            .map_err(|_| OPEN)?;
        let metadata = file.metadata().map_err(|_| OPEN)?;
        // SAFETY: geteuid has no arguments or memory preconditions.
        if !metadata.is_file() || metadata.uid() != unsafe { libc::geteuid() } {
            return Err(OPEN);
        }
        if !reader {
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(|_| OPEN)?;
        }
        let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        if create {
            flags |= OpenFlags::SQLITE_OPEN_CREATE;
        }
        let mut conn = Connection::open_with_flags(path, flags).map_err(|_| OPEN)?;
        conn.busy_timeout(Duration::from_secs(5))
            .map_err(|_| READ)?;
        conn.pragma_update(None, "trusted_schema", false)
            .map_err(|_| WRITE)?;
        if reader {
            conn.pragma_update(None, "query_only", true)
                .map_err(|_| READ)?;
            let version: i64 = conn
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .map_err(|_| READ)?;
            if version > SCHEMA_VERSION {
                return Err("fleet.db is newer than this build");
            }
            if version < SCHEMA_VERSION {
                return Err(READ);
            }
        } else {
            conn.pragma_update(None, "journal_mode", "WAL")
                .map_err(|_| WRITE)?;
            migrate(&mut conn)?;
        }
        Ok(Self { conn, folder })
    }

    /// Returns signed records in the order they arrived, with earlier removals moved
    /// just after their subject's introduction, keeping their order among themselves.
    /// Only applied removals and winning holds with a kept introduction are sent.
    /// Outstanding holds and removals of never-introduced keys are left out.
    /// Only the founder's store exports history, refusing incomplete histories or a replay
    /// that does not register exactly its accepted and introduced locally blocked members.
    /// Personal stores return no history.
    pub fn relay_history(&self) -> Result<network_rule::RelayHistory, &'static str> {
        if !network_store(&self.conn)? {
            return Ok(network_rule::RelayHistory::default());
        }
        if !is_founder_store(&self.conn)? {
            return Err("only the founder's store gives a relay history");
        }
        let mut chain = self
            .conn
            .prepare("SELECT seq, record FROM fleet_records ORDER BY seq")
            .map_err(|_| READ)?;
        let rows = chain
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|_| READ)?;
        let mut records = Vec::new();
        let mut indices = HashMap::new();
        for row in rows {
            let (seq, text) = row.map_err(|_| READ)?;
            indices.insert(seq, records.len());
            records.push(serde_json::from_str::<FleetRecord>(&text).map_err(|_| READ)?);
        }
        let mut stmt = self
            .conn
            .prepare("SELECT record, held, under FROM membership_records ORDER BY seq")
            .map_err(|_| READ)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, bool>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })
            .map_err(|_| READ)?;
        let mut introduced = HashSet::new();
        let mut waiting: HashMap<String, Vec<usize>> = HashMap::new();
        let mut ordered: Vec<Option<network_rule::HistoryEntry>> = Vec::new();
        for row in rows {
            let (text, held, seq) = row.map_err(|_| READ)?;
            let record: SignedRecord = serde_json::from_str(&text).map_err(|_| READ)?;
            record.verify().map_err(|_| READ)?;
            if held {
                continue;
            }
            let entry = network_rule::HistoryEntry {
                under: *indices.get(&seq).ok_or(READ)?,
                record: record.clone(),
            };
            match &record.body {
                RecordBody::Introduction { newcomer, .. } => {
                    introduced.insert(newcomer.clone());
                    let pending = waiting.remove(newcomer).unwrap_or_default();
                    ordered.push(Some(entry));
                    for index in pending {
                        let removal = ordered[index].take().ok_or(READ)?;
                        ordered.push(Some(removal));
                    }
                }
                RecordBody::Removal { subject, .. } => {
                    let known = introduced.contains(subject);
                    if !known {
                        waiting
                            .entry(subject.clone())
                            .or_default()
                            .push(ordered.len());
                    }
                    ordered.push(Some(entry));
                }
            }
        }
        for indices in waiting.values() {
            for &index in indices {
                ordered[index] = None;
            }
        }
        let history: Vec<_> = ordered.into_iter().flatten().collect();
        let record = load_fleet(&self.conn)?.ok_or(READ)?;
        let founder = &record.body.founder;
        let incomplete: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM held h WHERE NOT EXISTS
             (SELECT 1 FROM membership_records m WHERE m.held = 1 AND m.signer = h.signer AND m.subject = h.subject))
             OR EXISTS(SELECT 1 FROM tombstones t WHERE NOT EXISTS
             (SELECT 1 FROM membership_records m WHERE m.kind = 'removal' AND m.subject = t.key))
             OR EXISTS(SELECT 1 FROM records r WHERE r.kind = 'introduction' AND NOT EXISTS
             (SELECT 1 FROM membership_records m WHERE m.signer = r.signer AND m.counter = r.counter))",
            [], |row| row.get(0),
        ).map_err(|_| READ)?;
        if incomplete {
            return Err("the network's history is incomplete");
        }
        let mut members = self
            .conn
            .prepare("SELECT key FROM computers WHERE state = 'accepted' AND key != ?1")
            .map_err(|_| READ)?;
        for member in members
            .query_map([founder], |row| row.get::<_, String>(0))
            .map_err(|_| READ)?
        {
            if !introduced.contains(&member.map_err(|_| READ)?) {
                return Err("the network's history is incomplete");
            }
        }
        if records.last() != Some(&record) {
            return Err("the network's history no longer replays");
        }
        let replayed = network_rule::replay(&records, &history)
            .map_err(|_| "the network's history no longer replays")?;
        let mut expected = BTreeSet::from([founder.clone()]);
        let mut members = self
            .conn
            .prepare("SELECT key, state = 'accepted' FROM computers WHERE state IN ('accepted', 'blocked')")
            .map_err(|_| READ)?;
        for member in members
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?))
            })
            .map_err(|_| READ)?
        {
            let (key, accepted) = member.map_err(|_| READ)?;
            if accepted || introduced.contains(&key) {
                expected.insert(key);
            }
        }
        if replayed.members != expected {
            return Err("the network's history no longer replays");
        }
        Ok(network_rule::RelayHistory { records, history })
    }

    /// Whether this network founder joined or holds a record past the founding epoch.
    pub fn recovery_founder(&self) -> Result<bool, &'static str> {
        if !is_founder_store(&self.conn)? {
            return Ok(false);
        }
        let joined: bool = self
            .conn
            .query_row(
                "SELECT invited_by IS NOT NULL FROM local WHERE one = 1",
                [],
                |row| row.get(0),
            )
            .map_err(|_| READ)?;
        Ok(joined || load_fleet(&self.conn)?.ok_or(READ)?.body.epoch > 0)
    }

    pub fn relay_out_due(&self, now: f64) -> Result<Vec<RelayOut>, &'static str> {
        Ok(self
            .relay_out_pending()?
            .into_iter()
            .filter_map(|(sent, at)| (at <= now).then_some(sent))
            .collect())
    }

    pub fn relay_out_next_at(&self) -> Result<Option<f64>, &'static str> {
        Ok(self
            .relay_out_pending()?
            .into_iter()
            .map(|(_, at)| at)
            .reduce(f64::min))
    }

    fn relay_out_pending(&self) -> Result<Vec<(RelayOut, f64)>, &'static str> {
        if !is_founder_store(&self.conn)? {
            return Ok(vec![]);
        }
        let record = load_fleet(&self.conn)?.ok_or(READ)?;
        let own = own_key(&self.conn)?;
        let mut stmt = self.conn.prepare(&format!(
            "SELECT key FROM computers WHERE state = 'accepted' AND key != ?1 AND {} ORDER BY key LIMIT ?2",
            moderation::removed("computers.key"),
        )).map_err(|_| READ)?;
        let out = stmt
            .query_map(
                params![own, crate::relay_out::RELAY_OUT_MAX as i64],
                |row| row.get::<_, String>(0),
            )
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(|_| READ)?;
        let hash = relay_out_hash(&out, record.body.epoch, record.body.version)?;
        let mut pending = Vec::new();
        for relay in record.body.relays {
            let (version, sent, at) = self
                .conn
                .query_row(
                    "SELECT version, sent, next_at FROM relay_out WHERE relay = ?1",
                    [&relay],
                    |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, Option<String>>(1)?,
                            row.get::<_, f64>(2)?,
                        ))
                    },
                )
                .optional()
                .map_err(|_| READ)?
                .unwrap_or((0, None, 0.0));
            if sent.as_ref() == Some(&hash) || (sent.is_none() && out.is_empty()) {
                continue;
            }
            let record_due: bool = self
                .conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM relay_push WHERE relay = ?1 AND record_due = 1)",
                    [&relay],
                    |row| row.get(0),
                )
                .map_err(|_| READ)?;
            if record_due {
                continue;
            }
            let queued: bool = self.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM relay_outbox o JOIN membership_records m ON m.seq = o.seq
                 WHERE o.relay = ?1 AND o.answered = 0 AND m.signer IN (SELECT value FROM json_each(?2)))",
                params![relay, serde_json::to_string(&out).map_err(|_| READ)?], |row| row.get(0),
            ).map_err(|_| READ)?;
            if queued {
                continue;
            }
            let Some(version) = version.checked_add(1) else {
                continue;
            };
            pending.push((
                RelayOut {
                    epoch: record.body.epoch,
                    record: record.body.version,
                    relay,
                    version: version as u64,
                    out: out.clone(),
                },
                at,
            ));
        }
        Ok(pending)
    }

    pub fn relay_out_sending(&mut self, relay: &str) -> Result<(), &'static str> {
        if is_founder_store(&self.conn)?
            && load_fleet(&self.conn)?
                .ok_or(READ)?
                .body
                .relays
                .iter()
                .any(|url| url == relay)
        {
            self.conn
                .execute(
                    "INSERT INTO relay_out (relay, sent) VALUES (?1, '')
                 ON CONFLICT(relay) DO UPDATE SET sent = excluded.sent",
                    [relay],
                )
                .map_err(|_| WRITE)?;
        }
        Ok(())
    }

    pub fn relay_out_hold(&mut self, relay: &str, until: f64) -> Result<(), &'static str> {
        if is_founder_store(&self.conn)?
            && load_fleet(&self.conn)?
                .ok_or(READ)?
                .body
                .relays
                .iter()
                .any(|url| url == relay)
        {
            self.conn
                .execute(
                    "INSERT INTO relay_out (relay, next_at) VALUES (?1, ?2)
                 ON CONFLICT(relay) DO UPDATE SET next_at = excluded.next_at",
                    params![relay, until],
                )
                .map_err(|_| WRITE)?;
        }
        Ok(())
    }

    pub fn relay_out_done(
        &mut self,
        sent: &RelayOut,
        outcome: &Result<crate::relay_client::OutAnswer, crate::relay_client::Fail>,
        now: f64,
        jitter: f64,
        backoff: RelayBackoff,
    ) -> Result<(), &'static str> {
        use crate::relay_client::{Fail, OutAnswer};
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        if !is_founder_store(&tx)?
            || !load_fleet(&tx)?
                .ok_or(READ)?
                .body
                .relays
                .contains(&sent.relay)
        {
            return Ok(());
        }
        let (held, hash, failures) = tx
            .query_row(
                "SELECT version, sent, failures FROM relay_out WHERE relay = ?1",
                [&sent.relay],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| READ)?
            .unwrap_or((0, None, 0));
        let failures = failures.saturating_add(1);
        let (version, hash, failures, at) = match outcome {
            Ok(OutAnswer::Taken(_) | OutAnswer::NotRegistered) | Err(Fail::NotRegistered) => (
                i64::try_from(sent.version).map_err(|_| WRITE)?,
                Some(relay_out_hash(&sent.out, sent.epoch, sent.record)?),
                0,
                now,
            ),
            Ok(OutAnswer::NotNewer(version)) => (
                i64::try_from(*version).map_err(|_| WRITE)?,
                hash,
                failures,
                if failures == 1 {
                    now
                } else {
                    now + backoff.delay(failures as u64, jitter)
                },
            ),
            Ok(OutAnswer::NotUnderstood) => (held, hash, failures, now + 3600.0),
            Err(Fail::Unreachable) => (
                held,
                hash,
                failures,
                now + backoff.delay(failures as u64, jitter),
            ),
        };
        tx.execute(
            "INSERT INTO relay_out (relay, version, sent, failures, next_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(relay) DO UPDATE SET version = excluded.version, sent = excluded.sent,
             failures = excluded.failures, next_at = excluded.next_at", params![sent.relay, version, hash, failures, at],
        ).map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)
    }

    /// Snapshots the first batch for each currently named relay that is due.
    pub fn relay_push_due(&self, now: f64) -> Result<Vec<RelayPush>, &'static str> {
        if !is_founder_store(&self.conn)? {
            return Ok(vec![]);
        }
        let record = load_fleet(&self.conn)?.ok_or(READ)?;
        let mut pushes = Vec::new();
        for relay in &record.body.relays {
            let due: Option<bool> = self
                .conn
                .query_row(
                    "SELECT record_due FROM relay_push WHERE relay = ?1 AND next_at <= ?2",
                    params![relay, now],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|_| READ)?;
            let Some(record_due) = due else { continue };
            // Once a relay goes by a recovery it refuses what the replaced founder signed. So it is
            // asked first about each record from before the recovery that waits for its answer.
            let (mut records, mut turn) = if record_due {
                self.relay_waiting(relay, Some(record.body.epoch))?
            } else {
                (vec![], None)
            };
            let earlier = !records.is_empty();
            if !earlier {
                (records, turn) = self.relay_waiting(relay, None)?;
            }
            if record_due || !records.is_empty() {
                pushes.push(RelayPush {
                    relay: relay.clone(),
                    record: (record_due && !earlier).then(|| record.clone()),
                    records,
                    earlier,
                    turn,
                });
            }
        }
        Ok(pushes)
    }

    /// The first records that wait for a relay, by sequence: those it hasn't answered about, and then
    /// the ones it refused, in turn, or 256 that it never takes would keep it from the rest. With
    /// `before`, only the newest of those kept under a record of an earlier epoch, where the relay has
    /// not answered about them. The replaced founder's own leave waits: a full relay gives their place
    /// to the new founder.
    fn relay_waiting(&self, relay: &str, before: Option<u64>) -> Result<Waiting, &'static str> {
        let before = before.map(i64::try_from).transpose().map_err(|_| READ)?;
        let mut stmt = self.conn.prepare(
            "SELECT m.seq, m.record, o.answered FROM relay_outbox o JOIN membership_records m ON m.seq = o.seq JOIN fleet_records f ON f.seq = m.under
             WHERE o.relay = ?1 AND (?2 IS NULL OR (f.epoch < ?2 AND o.answered = 0 AND m.subject != json_extract(f.record, '$.body.founder')
                 AND m.seq > COALESCE((SELECT e.seq FROM membership_records e JOIN fleet_records g ON g.seq = e.under
                     WHERE g.epoch < ?2 ORDER BY e.seq DESC LIMIT 1 OFFSET ?3), 0)))
             ORDER BY o.answered, o.answered AND o.seq <= COALESCE((SELECT t.through FROM relay_turns t WHERE t.relay = ?1), 0), o.seq LIMIT 256",
        ).map_err(|_| READ)?;
        let rows = stmt
            .query_map(params![relay, before, BEFORE_RECOVERY_MAX], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, bool>(2)?,
                ))
            })
            .map_err(|_| READ)?;
        let (mut records, mut turn) = (Vec::new(), None);
        for row in rows {
            let (seq, text, again) = row.map_err(|_| READ)?;
            let signed = serde_json::from_str(&text).map_err(|_| READ)?;
            records.push((seq, signed));
            turn = again.then_some(seq);
        }
        records.sort_by_key(|(seq, _)| *seq);
        Ok((records, turn))
    }

    /// Defers a relay without changing its queued work or failure count.
    pub fn relay_push_hold(&mut self, relay: &str, until: f64) -> Result<(), &'static str> {
        self.conn
            .execute(
                "UPDATE relay_push SET next_at = ?2 WHERE relay = ?1",
                params![relay, until],
            )
            .map(|_| ())
            .map_err(|_| WRITE)
    }

    /// Earliest retry with work remaining; idle rows never keep the worker awake.
    pub fn relay_push_next_at(&self) -> Result<Option<f64>, &'static str> {
        if !is_founder_store(&self.conn)? {
            return Ok(None);
        }
        let record = load_fleet(&self.conn)?.ok_or(READ)?;
        let mut next: Option<f64> = None;
        for relay in &record.body.relays {
            let at: Option<f64> = self.conn.query_row(
                "SELECT next_at FROM relay_push p WHERE relay = ?1 AND (record_due = 1 OR EXISTS (SELECT 1 FROM relay_outbox o WHERE o.relay = p.relay))",
                [relay], |row| row.get(0),
            ).optional().map_err(|_| READ)?;
            if let Some(at) = at {
                next = Some(next.map_or(at, |old| old.min(at)));
            }
        }
        Ok(next)
    }

    /// Acknowledge only work in the snapshot, retaining concurrently queued changes.
    pub fn relay_push_done(
        &mut self,
        relay: &str,
        sent: &RelayPush,
        outcome: &crate::relay_client::PushOutcome,
        now: f64,
        jitter: f64,
        backoff: RelayBackoff,
    ) -> Result<bool, &'static str> {
        use crate::relay_client::{Fail, PutAnswer, RecordAnswer};
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        if !is_founder_store(&tx)? {
            return Ok(false);
        }
        let current = load_fleet(&tx)?.ok_or(READ)?;
        if sent.relay != relay || !current.body.relays.iter().any(|url| url == relay) {
            return Ok(false);
        }
        let mut progress = false;
        let unregistered = matches!(
            outcome.put,
            Some(Ok(PutAnswer::NotRegistered) | Err(Fail::NotRegistered))
        ) || matches!(outcome.post, Some(Err(Fail::NotRegistered)));
        if unregistered {
            progress |= tx
                .execute("DELETE FROM relay_outbox WHERE relay = ?1", [relay])
                .map_err(|_| WRITE)?
                > 0;
            forget_answers(&tx, relay)?;
            progress |= tx
                .execute(
                    "UPDATE relay_push SET record_due = 0 WHERE relay = ?1 AND record_due = 1",
                    [relay],
                )
                .map_err(|_| WRITE)?
                > 0;
        } else {
            if matches!(
                outcome.put,
                Some(Ok(PutAnswer::Taken | PutAnswer::NotNewer))
            ) && sent.record.as_ref().is_some_and(|record| {
                (record.body.epoch, record.body.version)
                    == (current.body.epoch, current.body.version)
            }) {
                progress |= tx
                    .execute(
                        "UPDATE relay_push SET record_due = 0 WHERE relay = ?1 AND record_due = 1",
                        [relay],
                    )
                    .map_err(|_| WRITE)?
                    > 0;
                let taken = matches!(outcome.put, Some(Ok(PutAnswer::Taken)));
                ask_again_since_recovery(&tx, relay, &current, taken)?;
            }
            if let Some(Ok(answers)) = &outcome.post
                && answers.len() == sent.records.len()
            {
                for ((seq, _), answer) in sent.records.iter().zip(answers) {
                    if matches!(answer, RecordAnswer::Applied | RecordAnswer::Already) {
                        progress |= tx
                            .execute(
                                "DELETE FROM relay_outbox WHERE relay = ?1 AND seq = ?2",
                                params![relay, seq],
                            )
                            .map_err(|_| WRITE)?
                            > 0;
                    } else {
                        // A first answer is progress, whatever it says: the recovery and the
                        // records behind these wait for it.
                        progress |= tx
                            .execute(
                                "UPDATE relay_outbox SET answered = 1 WHERE relay = ?1 AND seq = ?2 AND answered = 0",
                                params![relay, seq],
                            )
                            .map_err(|_| WRITE)?
                            > 0;
                    }
                }
                if let Some(turn) = sent.turn {
                    tx.execute(
                        "INSERT INTO relay_turns (relay, through) VALUES (?1, ?2) ON CONFLICT(relay) DO UPDATE SET through = excluded.through",
                        params![relay, turn],
                    )
                    .map_err(|_| WRITE)?;
                }
            }
        }
        if progress {
            tx.execute(
                "UPDATE relay_push SET failures = 0, next_at = ?2 WHERE relay = ?1",
                params![relay, now],
            )
            .map_err(|_| WRITE)?;
        } else {
            let failures: Option<i64> = tx
                .query_row(
                    "SELECT failures FROM relay_push WHERE relay = ?1",
                    [relay],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|_| READ)?;
            if let Some(failures) = failures {
                let failures = failures.saturating_add(1);
                let next_at = now + backoff.delay(failures as u64, jitter);
                tx.execute(
                    "UPDATE relay_push SET failures = ?2, next_at = ?3 WHERE relay = ?1",
                    params![relay, failures, next_at],
                )
                .map_err(|_| WRITE)?;
            }
        }
        tx.commit().map_err(|_| WRITE)?;
        Ok(unregistered)
    }

    pub fn networks(&self) -> Result<Vec<Network>, &'static str> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, scope, state, work_together, direct_port FROM networks ORDER BY scope != 'personal', name, id",
        ).map_err(|_| READ)?;
        stmt.query_map([], network_row)
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(|_| READ)
    }

    pub fn network(&self, id: &str) -> Result<Network, &'static str> {
        load_network(&self.conn, id)?.ok_or("no such network")
    }

    /// Whether the network `id` was forgotten here while it was marked external.
    pub fn was_external(&self, id: &str) -> Result<bool, &'static str> {
        was_external(&self.conn, id)
    }

    /// Whether the person marked the network `id` external, and this computer isn't in it: it was
    /// forgotten so, or it is a linked network they marked from outside.
    pub fn marked_external(&self, id: &str) -> Result<bool, &'static str> {
        marked_external(&self.conn, id)
    }

    /// The keys of a personal network that was left here, by its id.
    pub fn left_personal(&self, id: &str) -> Result<Option<LeftPersonal>, &'static str> {
        left_personal(&self.conn, id)
    }

    /// The ids of the personal networks that were left here with their keys.
    pub fn left_personals(&self) -> Result<Vec<String>, &'static str> {
        ids(&self.conn, "SELECT id FROM left_personal ORDER BY id")
    }

    /// The ids of the networks forgotten here while they were marked external.
    pub fn forgotten_externals(&self) -> Result<Vec<String>, &'static str> {
        ids(&self.conn, "SELECT id FROM forgotten_external ORDER BY id")
    }

    /// Refuses a network that has a row here, of any kind: it is left or forgotten first.
    pub fn require_no_row(&self, id: &str) -> Result<(), &'static str> {
        require_no_row(&self.conn, id)
    }

    /// Drops what the index keeps of a network with no row, its keys and its external mark, and has
    /// `rooms` delete its rooms from the store that holds them: all of it, or none when either fails.
    /// The rooms go last, just before the commit. Should that alone fail, the rows stay without rooms,
    /// which only holds more back, and it can be asked again.
    pub fn drop_left(
        &mut self,
        id: &str,
        rooms: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        require_no_row(&tx, id)?;
        for table in ["left_personal", "forgotten_external"] {
            tx.execute(&format!("DELETE FROM {table} WHERE id = ?1"), [id])
                .map_err(|_| WRITE)?;
        }
        rooms()?;
        tx.commit().map_err(|_| WRITE.into())
    }

    /// The keys to keep for this store's own personal network as its membership ends: those of the
    /// record it still holds, or those it kept when the record went.
    pub fn leaving_personal(&self, id: &str) -> Result<Option<LeftPersonal>, &'static str> {
        match load_fleet(&self.conn)? {
            Some(record) if record.body.id == id => Ok(Some(LeftPersonal::of(&record))),
            _ => left_personal(&self.conn, id),
        }
    }

    /// Holds this store to the keys another store kept, before anything is joined into it.
    pub fn hold_to_left(&mut self, left: &LeftPersonal) -> Result<(), &'static str> {
        keep_left(&self.conn, left)
    }

    pub fn later_personals(&self) -> Result<Vec<LaterPersonal>, &'static str> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, direct_port FROM later_personal ORDER BY id")
            .map_err(|_| READ)?;
        stmt.query_map([], |row| {
            Ok(LaterPersonal {
                id: row.get(0)?,
                name: row.get(1)?,
                direct_port: row.get(2)?,
            })
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| READ)
    }

    pub fn add_later_personal(
        &mut self,
        id: &str,
        name: &str,
        port: u16,
    ) -> Result<(), &'static str> {
        if !wire::hex64(id) {
            return Err("not a network id");
        }
        if !wire::member_name(name) {
            return Err("not a network name");
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let joined: bool = tx
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM networks WHERE id = ?1 UNION ALL SELECT 1 FROM later_personal WHERE id = ?1)",
                [id],
                |row| row.get(0),
            )
            .map_err(|_| READ)?;
        if joined {
            return Err("already in that personal network");
        }
        if marked_external(&tx, id)? {
            return Err(WAS_EXTERNAL);
        }
        let held: i64 = tx
            .query_row("SELECT COUNT(*) FROM later_personal", [], |row| row.get(0))
            .map_err(|_| READ)?;
        if held >= LATER_PERSONAL_MAX as i64 {
            return Err(LATER_PERSONAL_FULL);
        }
        if port == endpoint::PORT {
            return Err(endpoint::NETWORK_PORT);
        }
        if port < 1024 {
            return Err(DIRECT_PORT_RANGE);
        }
        let taken: bool = tx
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM networks WHERE direct_port = ?1 UNION ALL SELECT 1 FROM later_personal WHERE direct_port = ?1)",
                [port],
                |row| row.get(0),
            )
            .map_err(|_| READ)?;
        if taken {
            return Err(DIRECT_PORT_TAKEN);
        }
        tx.execute(
            "INSERT INTO later_personal (id, name, direct_port) VALUES (?1, ?2, ?3)",
            params![id, name, port],
        )
        .map_err(|_| WRITE)?;
        link_marks::joined(&tx, id)?;
        tx.commit().map_err(|_| WRITE)
    }

    /// Removes a later personal network's row, keeping the keys it `left`: its rooms stay here.
    pub fn remove_later_personal(
        &mut self,
        id: &str,
        left: Option<&LeftPersonal>,
    ) -> Result<bool, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        if let Some(left) = left {
            keep_left(&tx, left)?;
        }
        let removed = tx
            .execute("DELETE FROM later_personal WHERE id = ?1", [id])
            .map_err(|_| WRITE)?
            != 0;
        tx.commit().map_err(|_| WRITE)?;
        Ok(removed)
    }

    /// Checks what `set_network_direct` would refuse, changing nothing, and answers the network
    /// as it is now.
    pub fn check_network_direct(
        &self,
        id: &str,
        port: Option<u16>,
    ) -> Result<Network, &'static str> {
        direct_change(&self.conn, id, port)
    }

    pub fn set_network_direct(
        &mut self,
        id: &str,
        port: Option<u16>,
    ) -> Result<Network, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let mut network = direct_change(&tx, id, port)?;
        if network.direct_port != port {
            tx.execute(
                "UPDATE networks SET direct_port = ?1 WHERE id = ?2",
                params![port, id],
            )
            .map_err(|_| WRITE)?;
            network.direct_port = port;
        }
        tx.commit().map_err(|_| WRITE)?;
        Ok(network)
    }

    pub fn leave_network(&mut self, id: &str) -> Result<Network, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let network = load_network(&tx, id)?.ok_or("no such network")?;
        if network.scope == Scope::Personal {
            return Err("the personal network is left through its link");
        }
        if network.state == "left" {
            return Err("that network was left");
        }
        tx.execute(
            "UPDATE networks SET state = 'left', direct_port = NULL WHERE id = ?1",
            [id],
        )
        .map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(network)
    }

    /// Removes a left network from the index. One the person marked external leaves its id behind, so
    /// that `add_network` brings it back external.
    pub fn forget_network(&mut self, id: &str) -> Result<Network, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let network = load_network(&tx, id)?.ok_or("no such network")?;
        if network.scope == Scope::Personal {
            return Err("the personal network is never forgotten; leave it instead");
        }
        if network.state != "left" {
            return Err("leave the network first");
        }
        if network.scope == Scope::External && !unsaid_scopes::unsaid(&tx, id)? {
            tx.execute(
                "INSERT OR IGNORE INTO forgotten_external (id) VALUES (?1)",
                [id],
            )
            .map_err(|_| WRITE)?;
        }
        unsaid_scopes::settle(&tx, id)?;
        tx.execute("DELETE FROM networks WHERE id = ?1", [id])
            .map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(network)
    }

    pub fn personal_network(&self) -> Result<Option<Network>, &'static str> {
        self.conn.query_row(
            "SELECT id, name, scope, state, work_together, direct_port FROM networks WHERE scope = 'personal'",
            [], network_row,
        ).optional().map_err(|_| READ)
    }

    /// Sets the scope the person said, which may be the one the network has already.
    pub fn set_network_scope(&mut self, id: &str, scope: Scope) -> Result<Network, &'static str> {
        if scope == Scope::Personal {
            return Err("a network's scope is internal or external");
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let mut network = load_network(&tx, id)?.ok_or("no such network")?;
        if network.scope == Scope::Personal {
            return Err("the personal network's scope is fixed");
        }
        if network.scope != scope {
            tx.execute(
                "UPDATE networks SET scope = ?1, direct_port = CASE WHEN ?1 = 'external' THEN NULL ELSE direct_port END WHERE id = ?2",
                params![scope.as_str(), id],
            )
            .map_err(|_| WRITE)?;
            network.scope = scope;
            if scope == Scope::External {
                network.direct_port = None;
            }
        }
        unsaid_scopes::settle(&tx, id)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(network)
    }

    /// Adds a non-personal network to this computer's index, subject to the membership cap. One that
    /// was external when it was forgotten is external again, whatever `scope` says.
    pub fn add_network(
        &mut self,
        id: &str,
        name: &str,
        scope: Scope,
    ) -> Result<Network, &'static str> {
        self.add(id, name, scope, true)
    }

    /// `add_network` for one this computer joined: `scope` holds until the person says which it is
    /// (`scope_unsaid`), unless they marked the network external already.
    pub fn add_joined_network(
        &mut self,
        id: &str,
        name: &str,
        scope: Scope,
    ) -> Result<Network, &'static str> {
        self.add(id, name, scope, false)
    }

    fn add(
        &mut self,
        id: &str,
        name: &str,
        scope: Scope,
        said: bool,
    ) -> Result<Network, &'static str> {
        if scope == Scope::Personal {
            return Err("the personal network follows the fleet");
        }
        if !wire::hex64(id) {
            return Err("not a network id");
        }
        if !wire::member_name(name) {
            return Err("not a network name");
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        if network_store(&tx)? {
            return Err("not a personal fleet");
        }
        if load_network(&tx, id)?.is_some() {
            return Err("already in that network");
        }
        let later: bool = tx
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM later_personal WHERE id = ?1)",
                [id],
                |row| row.get(0),
            )
            .map_err(|_| READ)?;
        if later {
            return Err("already in that network");
        }
        if left_personal(&tx, id)?.is_some() {
            return Err(WAS_PERSONAL);
        }
        let count: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM networks WHERE scope != 'personal'",
                [],
                |r| r.get(0),
            )
            .map_err(|_| READ)?;
        if count >= NETWORKS_OTHER_MAX as i64 {
            return Err("too many networks; at most 8 besides the personal one");
        }
        // A joined network keeps the mark made from outside too; one created here can have none.
        let marked = marked_external(&tx, id)?;
        let external = if said { was_external(&tx, id)? } else { marked };
        tx.execute("DELETE FROM forgotten_external WHERE id = ?1", [id])
            .map_err(|_| WRITE)?;
        let scope = if external { Scope::External } else { scope };
        insert_network(&tx, id, name, scope)?;
        link_marks::joined(&tx, id)?;
        if !said && !marked {
            unsaid_scopes::wait(&tx, id)?;
        }
        let network = load_network(&tx, id)?.ok_or(READ)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(network)
    }

    /// `personal_only` left out keeps the app's choice, which starts as `false`.
    pub fn set_delivery_folder(
        &mut self,
        app: &str,
        folder: &Path,
        personal_only: Option<bool>,
    ) -> Result<(), &'static str> {
        if !wire::app_name(app) {
            return Err("not an app name");
        }
        if !folder.is_absolute() {
            return Err("the folder must be an absolute path");
        }
        let bytes = folder.as_os_str().as_bytes();
        let mut end = bytes.len();
        while end > 1 && bytes[end - 1] == b'/' {
            end -= 1;
        }
        let folder = Path::new(std::ffi::OsStr::from_bytes(&bytes[..end]));
        let folder_text = folder.to_str().ok_or(WRITE)?;
        let held: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM delivery_folders WHERE folder = ?1 AND app != ?2)",
                params![folder_text, app],
                |row| row.get(0),
            )
            .map_err(|_| READ)?;
        if held {
            return Err("that folder is another app's");
        }
        let (made, parent, last) = match crate::delivery::make_folder_in(folder) {
            Ok(made) => made,
            Err("the folder already exists; name a new one") => {
                if let Some(existing) = self.delivery_folder(app)?
                    && existing.path == folder
                    && crate::delivery::open_folder(&existing).is_ok()
                {
                    if let Some(personal_only) = personal_only {
                        self.conn
                            .execute(
                                "UPDATE delivery_folders SET personal_only = ?2 WHERE app = ?1",
                                params![app, personal_only],
                            )
                            .map_err(|_| WRITE)?;
                    }
                    return Ok(());
                }
                return Err("the folder already exists; name a new one");
            }
            Err(error) => return Err(error),
        };
        if self.conn.execute("INSERT INTO delivery_folders (app, folder, dev, ino, personal_only) VALUES (?1, ?2, ?3, ?4, COALESCE(?5, 0)) ON CONFLICT(app) DO UPDATE SET folder = excluded.folder, dev = excluded.dev, ino = excluded.ino, personal_only = COALESCE(?5, personal_only)", params![app, folder_text, made.dev as i64, made.ino as i64, personal_only]).is_err() {
            use std::os::fd::AsRawFd;
            // SAFETY: parent is live and last names the empty directory just created.
            unsafe { libc::unlinkat(parent.as_raw_fd(), last.as_ptr(), libc::AT_REMOVEDIR) };
            return Err(WRITE);
        }
        Ok(())
    }
    pub fn clear_delivery_folder(&mut self, app: &str) -> Result<bool, &'static str> {
        self.conn
            .execute("DELETE FROM delivery_folders WHERE app = ?1", [app])
            .map(|rows| rows != 0)
            .map_err(|_| WRITE)
    }
    pub fn delivery_folder(&self, app: &str) -> Result<Option<DeliveryFolder>, &'static str> {
        self.conn
            .query_row(
                "SELECT folder, dev, ino, personal_only FROM delivery_folders WHERE app = ?1",
                [app],
                delivery_folder_row,
            )
            .optional()
            .map_err(|_| READ)
    }
    pub fn delivery_folders(&self) -> Result<Vec<(String, DeliveryFolder)>, &'static str> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT folder, dev, ino, personal_only, app FROM delivery_folders ORDER BY app",
            )
            .map_err(|_| READ)?;
        stmt.query_map([], |row| Ok((row.get(4)?, delivery_folder_row(row)?)))
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(|_| READ)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn add_arrival(
        &mut self,
        app: &str,
        name: &str,
        size: u64,
        computer: &str,
        key: &str,
        at: f64,
        network: &str,
        scope: &str,
    ) -> Result<i64, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        tx.execute(
            "INSERT INTO arrivals (app, name, size, computer, key, at, network, scope) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                app,
                name,
                i64::try_from(size).map_err(|_| WRITE)?,
                computer,
                key,
                at,
                network,
                scope
            ],
        )
        .map_err(|_| WRITE)?;
        let id = tx.last_insert_rowid();
        tx.execute("DELETE FROM arrivals WHERE app = ?1 AND id IN (SELECT id FROM arrivals WHERE app = ?1 ORDER BY id DESC LIMIT -1 OFFSET 10000)", [app]).map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(id)
    }
    pub fn arrivals(
        &self,
        app: &str,
        after: i64,
        limit: usize,
    ) -> Result<Vec<Arrival>, &'static str> {
        let mut stmt = self.conn.prepare("SELECT id, app, name, size, computer, key, at, network, scope FROM arrivals WHERE app = ?1 AND id > ?2 ORDER BY id LIMIT ?3").map_err(|_| READ)?;
        stmt.query_map(params![app, after, limit.clamp(1, 500) as i64], |row| {
            Ok(Arrival {
                id: row.get(0)?,
                app: row.get(1)?,
                name: row.get(2)?,
                size: u64::try_from(row.get::<_, i64>(3)?)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?,
                computer: row.get(4)?,
                key: row.get(5)?,
                at: row.get(6)?,
                network: row.get(7)?,
                scope: row.get(8)?,
            })
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| READ)
    }

    pub fn link_addresses(&self) -> Result<Vec<IpAddr>, &'static str> {
        read_link_addresses(&self.conn)
    }

    pub fn add_link_address(&mut self, ip: IpAddr) -> Result<Vec<IpAddr>, &'static str> {
        let ip = ip.to_canonical();
        if !endpoint::link_ip(&ip) {
            return Err(NOT_LINK_ADDRESS);
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let family = if ip.is_ipv4() { 4 } else { 6 };
        let stored: Option<String> = tx
            .query_row(
                "SELECT ip FROM link_addresses WHERE family = ?1",
                [family],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| READ)?;
        let ip = ip.to_string();
        match stored {
            Some(stored) if stored != ip => return Err(FAMILY_TAKEN),
            Some(_) => {}
            None => {
                tx.execute(
                    "INSERT INTO link_addresses (ip, family) VALUES (?1, ?2)",
                    params![ip, family],
                )
                .map_err(|_| WRITE)?;
            }
        }
        let addresses = read_link_addresses(&tx)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(addresses)
    }

    pub fn remove_link_address(&mut self, ip: IpAddr) -> Result<bool, &'static str> {
        let ip = ip.to_canonical();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let rows = {
            let mut stmt = tx
                .prepare("SELECT ip FROM link_addresses")
                .map_err(|_| READ)?;
            stmt.query_map([], |row| row.get::<_, String>(0))
                .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
                .map_err(|_| READ)?
        };
        let mut removed = false;
        for text in rows {
            if text
                .parse::<IpAddr>()
                .is_ok_and(|stored| stored.to_canonical() == ip)
            {
                removed |= tx
                    .execute("DELETE FROM link_addresses WHERE ip = ?1", [text])
                    .map_err(|_| WRITE)?
                    != 0;
            }
        }
        tx.commit().map_err(|_| WRITE)?;
        Ok(removed)
    }

    pub fn direct_addrs(&self) -> Result<Vec<SocketAddr>, &'static str> {
        Ok(self
            .link_addresses()?
            .into_iter()
            .map(|ip| SocketAddr::new(ip, endpoint::PORT))
            .collect())
    }

    /// Whether this computer has no person at it.
    pub fn shared_computer(&self) -> Result<bool, &'static str> {
        shared_mark(&self.conn)
    }

    /// Sets the shared mark and answers whether it changed.
    pub fn set_shared_computer(&mut self, shared: bool) -> Result<bool, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let changed = tx
            .execute(
                if shared {
                    "INSERT OR IGNORE INTO shared_computer VALUES (1)"
                } else {
                    "DELETE FROM shared_computer"
                },
                [],
            )
            .map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(changed != 0)
    }

    /// Whether no membership, including a left network, is held.
    pub fn in_no_network(&self) -> Result<bool, &'static str> {
        self.conn
            .query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM fleet) AND NOT EXISTS(SELECT 1 FROM networks) AND NOT EXISTS(SELECT 1 FROM later_personal)",
                [],
                |row| row.get(0),
            )
            .map_err(|_| READ)
    }

    /// This computer's stored key in the network, without reading its key file.
    pub fn own_network_key(&self) -> Result<Option<String>, &'static str> {
        moderation::stored_own_key(&self.conn)
    }

    pub fn fleet(&self) -> Result<Option<FleetRecord>, &'static str> {
        load_fleet(&self.conn)
    }

    pub fn found(
        &mut self,
        node: &iroh::SecretKey,
        name: &str,
        link_dir: &Path,
    ) -> Result<(FleetRecord, PathBuf), &'static str> {
        let path = link_dir.join(RECOVERY_FILE);
        let record = self.found_record(node, None, name, &path, true)?;
        Ok((record, path))
    }

    /// Founds a network only in its own store, without adding an index row.
    pub fn found_network(
        &mut self,
        key: &iroh::SecretKey,
        id: &str,
        name: &str,
        recovery_path: &Path,
    ) -> Result<FleetRecord, &'static str> {
        self.found_record(key, Some(id), name, recovery_path, false)
    }

    fn found_record(
        &mut self,
        node: &iroh::SecretKey,
        id: Option<&str>,
        name: &str,
        path: &Path,
        personal: bool,
    ) -> Result<FleetRecord, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let exists: bool = tx
            .query_row("SELECT EXISTS(SELECT 1 FROM fleet)", [], |row| row.get(0))
            .map_err(|_| READ)?;
        if exists {
            return Err("already in a fleet");
        }
        let (record, recovery) = match id {
            Some(id) => fleet::found_network(node, id, name)?,
            None => fleet::found(node, name)?,
        };
        check_record_relays(&tx, &record, !personal)?;
        let parent = path.parent().ok_or("the link folder is not usable")?;
        let _folder = key::private_folder(parent).map_err(|_| "the link folder is not usable")?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::AlreadyExists {
                    "a recovery key file is waiting to be moved"
                } else {
                    RECOVERY_WRITE
                }
            })?;
        key::exclude_from_backup(&file);
        let result = (|| {
            let secret = data_encoding::HEXLOWER.encode(&recovery.to_bytes());
            file.write_all(secret.as_bytes())
                .map_err(|_| RECOVERY_WRITE)?;
            file.write_all(b"\n").map_err(|_| RECOVERY_WRITE)?;
            file.sync_all().map_err(|_| RECOVERY_WRITE)?;
            let text = serde_json::to_string(&record).map_err(|_| WRITE)?;
            tx.execute("INSERT INTO fleet (one, record) VALUES (1, ?1)", [text])
                .map_err(|_| WRITE)?;
            if !personal {
                keep_fleet_record(&tx, &record)?;
            }
            if personal {
                insert_network(&tx, &record.body.id, &record.body.name, Scope::Personal)?;
            }
            tx.execute("INSERT INTO local (one, next_counter, invited_by, own_key) VALUES (1, 1, NULL, ?1)", [node.public().to_string()])
                .map_err(|_| WRITE)?;
            tx.commit().map_err(|_| WRITE)
        })();
        if let Err(error) = result {
            let _ = fs::remove_file(path);
            return Err(error);
        }
        Ok(record)
    }

    pub fn standing(&self, key: &iroh::EndpointId) -> Result<Standing, &'static str> {
        let key = key.to_string();
        if gone(&self.conn, &key)? {
            return Ok(Standing::Refused);
        }
        Ok(match find_computer(&self.conn, &key)?.map(|c| c.state) {
            Some(State::Accepted) => Standing::Accepted,
            Some(State::Blocked) => Standing::Refused,
            _ => Standing::Unknown,
        })
    }
    pub fn computer(&self, target: &str) -> Result<Computer, &'static str> {
        load_fleet(&self.conn)?.ok_or("not in a fleet")?;
        resolve(&self.conn, target)
    }
    pub fn computers(&self) -> Result<Vec<Computer>, &'static str> {
        let mut computers = all_computers(&self.conn)?;
        let mut stmt = self
            .conn
            .prepare("SELECT key, name, signer FROM tombstones ORDER BY key")
            .map_err(|_| READ)?;
        let removed = stmt
            .query_map([], |r| {
                let key: String = r.get(0)?;
                let signer: String = r.get(2)?;
                Ok(Computer {
                    state: if signer == key {
                        State::Left
                    } else {
                        State::Removed
                    },
                    key,
                    name: r.get(1)?,
                    invited_by: None,
                    trusted: false,
                    addrs: vec![],
                    last_seen: None,
                })
            })
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(|_| READ)?;
        computers.extend(removed);
        Ok(computers)
    }
    /// The computer whose code this one joined with; none on the founder.
    pub(crate) fn inviter(&self) -> Result<Option<iroh::EndpointId>, &'static str> {
        let inviter: Option<Option<String>> = self
            .conn
            .query_row("SELECT invited_by FROM local WHERE one = 1", [], |r| {
                r.get(0)
            })
            .optional()
            .map_err(|_| READ)?;
        inviter
            .flatten()
            .map(|key| key.parse().map_err(|_| READ))
            .transpose()
    }

    pub fn network_members(&self) -> Result<Vec<String>, &'static str> {
        work_together_members(&self.conn)
    }

    pub fn set_work_together(
        &mut self,
        key: &iroh::SecretKey,
        on: bool,
        now: f64,
    ) -> Result<(WorkTogetherRecord, bool), &'static str> {
        self.set_work_together_with(key, on, now, None)
    }

    /// Signs this computer's choice as `set_work_together` does, refusing in the same transaction
    /// when `asked` is given and is not exactly today's member keys, sorted.
    pub fn set_work_together_with(
        &mut self,
        key: &iroh::SecretKey,
        on: bool,
        now: f64,
        asked: Option<&[String]>,
    ) -> Result<(WorkTogetherRecord, bool), &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let members = work_together_members(&tx)?;
        let own = own_key(&tx)?;
        if key.public().to_string() != own {
            return Err("that is not this computer's key");
        }
        if asked.is_some_and(|asked| asked != members) {
            return Err(MEMBERS_CHANGED);
        }
        let members = work_together::members_hash(&members);
        let previous = load_work_together(&tx, &own)?;
        if let Some(record) = &previous
            && record.body.on == on
            && record.body.members == members
        {
            return Ok((record.clone(), false));
        }
        let version = previous
            .map_or(0, |record| record.body.version)
            .saturating_add(1)
            .max((now * 1000.0).floor() as u64)
            .max(1);
        let record = work_together::sign(
            WorkTogetherBody {
                network: load_fleet(&tx)?.ok_or(READ)?.body.id,
                key: own,
                version,
                on,
                members,
            },
            key,
        );
        record.verify()?;
        store_work_together(&tx, &record)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok((record, true))
    }

    pub fn apply_work_together(
        &mut self,
        record: &WorkTogetherRecord,
        from: &iroh::EndpointId,
    ) -> Result<bool, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        if !network_store(&tx)? {
            return Err("not a network store");
        }
        record.verify()?;
        if record.body.key != from.to_string() {
            return Err("a record comes only from its own signer");
        }
        if record.body.network != load_fleet(&tx)?.ok_or(READ)?.body.id {
            return Err("not this network's record");
        }
        if record.body.key == own_key(&tx)? {
            return Err("that is this computer's own record");
        }
        let signer = fleet::public_key(&record.body.key).ok_or("not a member")?;
        if gone(&tx, &signer.to_string())?
            || !find_computer(&tx, &signer.to_string())?
                .is_some_and(|computer| computer.state == State::Accepted)
        {
            return Err("not a member");
        }
        if load_work_together(&tx, &record.body.key)?
            .is_some_and(|previous| previous.body.version >= record.body.version)
        {
            return Ok(false);
        }
        store_work_together(&tx, record)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(true)
    }

    /// Reads this computer's newest signed choice on a network store.
    pub fn own_work_together(&self) -> Result<Option<WorkTogetherRecord>, &'static str> {
        load_work_together(&self.conn, &own_key(&self.conn)?)
    }

    pub fn works_together(&self) -> Result<bool, &'static str> {
        let members = self.network_members()?;
        if self.removed_here()? {
            return Ok(false);
        }
        let hash = work_together::members_hash(&members);
        for key in members {
            if !load_work_together(&self.conn, &key)?
                .is_some_and(|record| record.body.on && record.body.members == hash)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The accepted members other than this computer: in the personal network those with an address
    /// here, in any other all of them, without one.
    pub(crate) fn peers(&self, own: &iroh::EndpointId) -> Result<Vec<Recipient>, &'static str> {
        if network_store(&self.conn)? {
            self.network_peers(own)
        } else {
            recipients(&self.conn, own)
        }
    }

    /// Lists accepted network members other than self, without addresses.
    pub fn network_peers(&self, own: &iroh::EndpointId) -> Result<Vec<Recipient>, &'static str> {
        if !network_store(&self.conn)? {
            return Err("not a network store");
        }
        let own = own.to_string();
        all_computers(&self.conn)?
            .into_iter()
            .filter(|computer| computer.state == State::Accepted && computer.key != own)
            .map(|computer| Ok((fleet::public_key(&computer.key).ok_or(READ)?, vec![])))
            .collect()
    }

    /// Lists accepted network members other than self and the newcomer, without addresses.
    pub fn network_recipients(
        &self,
        own: &iroh::EndpointId,
        newcomer: &iroh::EndpointId,
    ) -> Result<Vec<Recipient>, &'static str> {
        if !network_store(&self.conn)? {
            return Err("not a network store");
        }
        let (own, newcomer) = (own.to_string(), newcomer.to_string());
        all_computers(&self.conn)?
            .into_iter()
            .filter(|c| c.state == State::Accepted && c.key != own && c.key != newcomer)
            .map(|c| Ok((fleet::public_key(&c.key).ok_or(READ)?, vec![])))
            .collect()
    }

    pub fn recipients(&self, except: &iroh::EndpointId) -> Result<Vec<Recipient>, &'static str> {
        recipients(&self.conn, except)
    }
    /// Where Radio writes the connected computers, beside this store.
    pub fn status_path(&self) -> PathBuf {
        self.folder.join(STATUS_FILE)
    }
    /// Keeps `addr` as the address to try first, only when the accepted computer gave it.
    pub fn used(&mut self, key: &str, addr: SocketAddr) -> Result<bool, &'static str> {
        let Some(computer) = find_computer(&self.conn, key)? else {
            return Ok(false);
        };
        if computer.state != State::Accepted || !computer.addrs.contains(&addr) {
            return Ok(false);
        }
        self.conn
            .execute(
                "UPDATE computers SET last_addr = ?2 WHERE key = ?1",
                params![key, addr.to_string()],
            )
            .map_err(|_| WRITE)?;
        Ok(true)
    }
    /// Keeps this computer's latest observed live connection time for an accepted member.
    pub fn seen(&mut self, key: &str, at: u64) -> Result<bool, &'static str> {
        self.conn
            .execute(
                "UPDATE computers SET last_seen = ?2 WHERE key = ?1 AND state = 'accepted' AND (last_seen IS NULL OR last_seen < ?2)",
                params![key, i64::try_from(at).map_err(|_| WRITE)?],
            )
            .map(|changed| changed > 0)
            .map_err(|_| WRITE)
    }
    pub fn last_addr(&self, key: &str) -> Result<Option<SocketAddr>, &'static str> {
        let text: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT last_addr FROM computers WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| READ)?;
        Ok(text.flatten().and_then(|text| text.parse().ok()))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn resign(
        &mut self,
        node: &iroh::SecretKey,
        own_name: &str,
        own_addrs: &[SocketAddr],
        app: &str,
        section: Option<&str>,
        roles: Option<&[String]>,
        now: f64,
    ) -> Result<ComputerRecord, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let fleet = load_fleet(&tx)?.ok_or("not in a fleet")?;
        if !wire::app_name(app) {
            return Err("not an app name");
        }
        if let Some(section) = section
            && section.len() > SECTION_MAX
        {
            return Err("the section is too large");
        }
        let roles = roles.map(|roles| {
            let mut roles = roles.to_vec();
            roles.sort();
            roles.dedup();
            roles
        });
        if let Some(roles) = &roles {
            if !roles.iter().all(|role| computer_record::valid_role(role)) {
                return Err("not a role");
            }
            if roles.len() > ROLES_MAX {
                return Err("too many roles");
            }
            if roles.iter().any(|role| role == SHARED_ROLE) {
                return Err("that role is Radio's own");
            }
        }
        if !wire::member_name(own_name) {
            return Err("not a computer name");
        }
        let own = node.public().to_string();
        let stored = load_computer_record(&tx, &own)?;
        let mut body = own_body(stored.as_ref(), fleet.body.id, own);
        body.name = if network_store(&tx)? {
            wire::short_name(&body.key)
        } else {
            own_name.into()
        };
        if !own_addrs.is_empty() {
            body.addrs = own_addrs.to_vec();
        }
        if let Some(roles) = roles {
            body.roles = roles;
        }
        // An older Radio let an app set it, and no shared computer signs a record for an app.
        body.roles.retain(|role| role != SHARED_ROLE);
        if let Some(section) = section {
            if section.is_empty() {
                body.apps.remove(app);
            } else {
                body.apps.insert(app.into(), section.into());
            }
        }
        if body.apps.len() > APPS_MAX {
            return Err("too many app sections");
        }
        if let Some(stored) = &stored
            && stored.body == body
        {
            return Ok(stored.clone());
        }
        let record = sign_newer(&tx, body, node, now)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(record)
    }

    /// Says in this computer's own record of a personal network that it is a shared one, unless that
    /// says so already under this name: the others take no record under a name they don't know it by.
    /// The new record, to hand on.
    pub fn sign_shared(
        &mut self,
        node: &iroh::SecretKey,
        own_name: &str,
        now: f64,
    ) -> Result<Option<ComputerRecord>, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let Some(fleet) = load_fleet(&tx)? else {
            return Ok(None);
        };
        // Another network's members are not told what kind of computer this is.
        if network_store(&tx)? {
            return Ok(None);
        }
        let own = node.public().to_string();
        let stored = load_computer_record(&tx, &own)?;
        let mut body = own_body(stored.as_ref(), fleet.body.id, own);
        match (body.roles).binary_search_by(|role| role.as_str().cmp(SHARED_ROLE)) {
            Ok(_) if body.name == own_name => return Ok(None),
            Ok(_) => {}
            Err(at) => body.roles.insert(at, SHARED_ROLE.into()),
        }
        body.name = own_name.into();
        let record = sign_newer(&tx, body, node, now)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(Some(record))
    }

    /// The accepted computers whose own records say that they are shared ones.
    pub fn shared_computers(&self) -> Result<HashSet<String>, &'static str> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT held.key FROM computer_records AS held
                 JOIN computers ON computers.key = held.key AND computers.state = 'accepted'
                 WHERE EXISTS (SELECT 1 FROM json_each(held.record, '$.body.roles') WHERE value = ?1)",
            )
            .map_err(|_| READ)?;
        stmt.query_map([SHARED_ROLE], |row| row.get(0))
            .and_then(|rows| rows.collect::<rusqlite::Result<_>>())
            .map_err(|_| READ)
    }

    pub fn computer_record(
        &self,
        key: &iroh::EndpointId,
    ) -> Result<Option<ComputerRecord>, &'static str> {
        load_computer_record(&self.conn, &key.to_string())
    }

    pub fn served_record(
        &self,
        own: &iroh::EndpointId,
        key: &iroh::EndpointId,
    ) -> Result<Option<ComputerRecord>, &'static str> {
        let text = key.to_string();
        if gone(&self.conn, &text)? {
            return Ok(None);
        }
        if key == own {
            return self.computer_record(key);
        }
        let Some(computer) = find_computer(&self.conn, &text)? else {
            return Ok(None);
        };
        if computer.state != State::Accepted {
            return Ok(None);
        }
        Ok(self
            .computer_record(key)?
            .filter(|record| computer.name.as_deref() == Some(record.body.name.as_str())))
    }

    /// The records an app may read, by key: `own` and those of accepted computers, those after
    /// `after` when given, at most `limit` when given.
    pub fn listed_records(
        &self,
        own: &str,
        after: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Vec<ComputerRecord>, &'static str> {
        // A negative LIMIT is no limit in SQLite.
        let limit = limit.map_or(-1, |limit| i64::try_from(limit).unwrap_or(i64::MAX));
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT record FROM computer_records AS held
                 WHERE key > ?1 AND (key = ?2 OR EXISTS (
                     SELECT 1 FROM computers WHERE key = held.key AND state = 'accepted'))
                   AND NOT ({})
                 ORDER BY key LIMIT ?3",
                moderation::removed("held.key")
            ))
            .map_err(|_| READ)?;
        let rows = stmt
            .query_map(params![after.unwrap_or(""), own, limit], |row| {
                row.get::<_, String>(0)
            })
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(|_| READ)?;
        rows.iter()
            .map(|text| parse_computer_record(text))
            .collect()
    }

    /// Every record held, those of pending and blocked computers too.
    pub fn computer_records(&self) -> Result<Vec<ComputerRecord>, &'static str> {
        let mut stmt = self
            .conn
            .prepare("SELECT record FROM computer_records ORDER BY key")
            .map_err(|_| READ)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(|_| READ)?;
        rows.into_iter()
            .map(|text| parse_computer_record(&text))
            .collect()
    }

    pub fn apply_computer(
        &mut self,
        node: &iroh::EndpointId,
        record: &ComputerRecord,
    ) -> Result<(), &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        apply_computer_record(&tx, node, record)?;
        tx.commit().map_err(|_| WRITE)
    }

    /// Applies a computer record fetched from a member: only when it is the one the newest
    /// announcement held for its computer names (key, version and hash), and then by the rules of
    /// `apply_computer`.
    pub fn apply_fetched(
        &mut self,
        node: &iroh::EndpointId,
        record: &ComputerRecord,
    ) -> Result<(), &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        still_accepted(&tx, &record.body.key)?;
        let announcement =
            load_announcement(&tx, &record.body.key)?.ok_or("no announcement for that record")?;
        if !announcement.matches(record) {
            return Err("the record is not the one announced");
        }
        apply_computer_record(&tx, node, record)?;
        tx.commit().map_err(|_| WRITE)
    }

    /// Keeps a computer's announcement from the fleet's topic: only when it is signed by that
    /// computer for this fleet, the computer is a member here, and it names a version newer than
    /// both the stored record's and the newest announcement held.
    pub fn apply_announcement(
        &mut self,
        node: &iroh::EndpointId,
        announcement: &Announcement,
    ) -> Result<(), &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let fleet = load_fleet(&tx)?.ok_or("not in a fleet")?;
        announcement.verify(&fleet.body.id)?;
        if announcement.key == node.to_string() {
            return Err("the announcement is this computer's own");
        }
        if gone(&tx, &announcement.key)? {
            return Err("the computer was removed");
        }
        find_computer(&tx, &announcement.key)?.ok_or("no such computer")?;
        let stored = load_computer_record(&tx, &announcement.key)?.map(|r| r.body.version);
        let held = load_announcement(&tx, &announcement.key)?.map(|a| a.version);
        if stored
            .max(held)
            .is_some_and(|newest| newest >= announcement.version)
        {
            return Err("the announcement is not newer");
        }
        tx.execute(
            "INSERT INTO announcements (key, version, announcement) VALUES (?1, ?2, ?3) ON CONFLICT(key) DO UPDATE SET version = excluded.version, announcement = excluded.announcement",
            params![
                announcement.key,
                i64::try_from(announcement.version).map_err(|_| WRITE)?,
                serde_json::to_string(announcement).map_err(|_| WRITE)?
            ],
        )
        .map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)
    }

    pub fn announcement(
        &self,
        key: &iroh::EndpointId,
    ) -> Result<Option<Announcement>, &'static str> {
        load_announcement(&self.conn, &key.to_string())
    }

    /// Every fetch is scheduled through this.
    pub fn fetch_wanted(
        &self,
        key: &iroh::EndpointId,
    ) -> Result<Option<Announcement>, &'static str> {
        if self.standing(key)? != Standing::Accepted {
            return Ok(None);
        }
        let Some(announcement) = self.announcement(key)? else {
            return Ok(None);
        };
        if self
            .computer_record(key)?
            .is_some_and(|record| record.body.version >= announcement.version)
        {
            return Ok(None);
        }
        Ok(Some(announcement))
    }

    /// Takes in a computer's ask to join. The `name` it sends is kept with the ask, as its consent
    /// covers it, and nowhere else: here it goes by the name its key makes. The name the person at it
    /// chose is another one: see `keep_join_name`.
    #[allow(clippy::too_many_arguments)]
    pub fn admit_network(
        &mut self,
        node: &iroh::SecretKey,
        code: &NetworkCode,
        newcomer: &iroh::EndpointId,
        name: &str,
        addrs: &[SocketAddr],
        consent: &str,
        now: f64,
    ) -> Result<NetworkJoinAnswer, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        if !network_store(&tx)? {
            return Err("not a network store");
        }
        let record = load_fleet(&tx)?.ok_or("not in a fleet")?;
        let own = node.public().to_string();
        let key = newcomer.to_string();
        if gone(&tx, &own)? || code.inviter != node.public() || code.network != record.body.id {
            return Err(NOT_LIVE);
        }
        if !addrs.is_empty() {
            return Err("a network join carries no address");
        }
        if !wire::member_name(name) {
            return Err("not a computer name");
        }
        if !membership::consent_holds(consent, &record.body.id, &own, &key, name, &[]) {
            return Err("the join request is not signed");
        }
        let current = find_computer(&tx, &key)?;
        if newcomer == &node.public()
            || gone(&tx, &key)?
            || current.as_ref().is_some_and(|c| c.state == State::Blocked)
        {
            return Err("not let in");
        }
        let asked = asked_to_join(&tx, &key)?;
        if asked {
            return match current.map(|c| c.state) {
                // It may have been updated while it waits, and send another name than before.
                Some(State::Pending) => {
                    tx.execute(
                        "UPDATE join_requests SET name = ?2, consent = ?3
                         WHERE key = ?1 AND consent <> ?3",
                        params![key, name, consent],
                    )
                    .map_err(|_| WRITE)?;
                    tx.commit().map_err(|_| WRITE)?;
                    Ok(NetworkJoinAnswer::Waiting)
                }
                Some(State::Accepted) => {
                    let view = join_view(&tx, record, &own, &wire::short_name(&own), &[], &key)?;
                    network_view_fits(&view)?;
                    Ok(NetworkJoinAnswer::Admitted { view })
                }
                _ => Err("not let in"),
            };
        }
        if current.is_some() {
            return Err("the computer is already known");
        }
        let waiting: i64 = tx.query_row(
            "SELECT COUNT(*) FROM join_requests JOIN computers USING (key) WHERE state = 'pending'",
            [], |r| r.get(0),
        ).map_err(|_| READ)?;
        if waiting >= WAITING_MAX {
            return Err("too many computers waiting to join");
        }
        consume(&tx, &code.hash(), now)?;
        insert_computer(
            &tx,
            &Known {
                key: key.clone(),
                name: wire::short_name(&key),
                invited_by: Some(own),
                addrs: vec![],
            },
            State::Pending,
            now,
        )?;
        tx.execute(
            "INSERT INTO join_requests VALUES (?1, ?2, ?3, ?4)",
            params![key, name, consent, now],
        )
        .map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(NetworkJoinAnswer::Waiting)
    }

    pub fn admit_accept(
        &mut self,
        node: &iroh::SecretKey,
        target: &str,
        now: f64,
    ) -> Result<(Computer, SignedRecord), &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        if !network_store(&tx)? {
            return Err("not a network store");
        }
        let record = load_fleet(&tx)?.ok_or("not in a fleet")?;
        let own = node.public().to_string();
        if gone(&tx, &own)? || (own != record.body.founder && !record.body.admitters.contains(&own))
        {
            return Err("only the founder or an admitter lets a computer into a network");
        }
        let mut computer = resolve(&tx, target)?;
        let request: Option<(String, String)> = tx
            .query_row(
                "SELECT name, consent FROM join_requests WHERE key = ?1",
                [&computer.key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|_| READ)?;
        // One refused here before too: whoever refused it may think again.
        let (State::Pending | State::Blocked, Some((name, consent))) = (computer.state, request)
        else {
            return Err("that computer is not waiting to join here");
        };
        if u64::try_from(introductions_since(&tx, &own, now - 3600.0)?).map_err(|_| READ)?
            >= ADMISSIONS_PER_HOUR
        {
            return Err("too many admissions this hour");
        }
        if !membership::consent_holds(&consent, &record.body.id, &own, &computer.key, &name, &[]) {
            return Err("the join request is not signed");
        }
        tx.execute(
            "UPDATE computers SET state = 'accepted', invited_by = ?2 WHERE key = ?1",
            params![computer.key, own],
        )
        .map_err(|_| WRITE)?;
        let counter = take_counter(&tx)?;
        seen(&tx, &own, counter, "introduction", now)?;
        let introduction = membership::sign(
            RecordBody::Introduction {
                fleet: record.body.id,
                inviter: own,
                counter,
                newcomer: computer.key.clone(),
                name,
                addrs: vec![],
                consent,
            },
            node,
        );
        keep_record(&tx, &introduction, false)?;
        participants::admit_name(&tx, &computer.key)?;
        computer.state = State::Accepted;
        computer.invited_by = Some(node.public().to_string());
        tx.commit().map_err(|_| WRITE)?;
        Ok((computer, introduction))
    }

    pub fn waiting(&self, key: &iroh::EndpointId) -> Result<bool, &'static str> {
        self.conn.query_row("SELECT EXISTS(SELECT 1 FROM join_requests JOIN computers USING (key) WHERE key = ?1 AND state IN ('pending', 'accepted'))", [key.to_string()], |r| r.get(0)).map_err(|_| READ)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn admit(
        &mut self,
        node: &iroh::SecretKey,
        own_name: &str,
        own_addrs: &[SocketAddr],
        code: &JoinCode,
        newcomer: &iroh::EndpointId,
        name: &str,
        addrs: &[SocketAddr],
        consent: &str,
        now: f64,
    ) -> Result<(JoinAnswer, Option<SignedRecord>), &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        if network_store(&tx)? {
            return Err("not a personal fleet");
        }
        let fleet = load_fleet(&tx)?.ok_or("not in a fleet")?;
        let own = node.public().to_string();
        let key = newcomer.to_string();
        if code.inviter != node.public() || code.fleet != fleet.body.id {
            return Err(NOT_LIVE);
        }
        if !wire::member_name(name) {
            return Err("not a computer name");
        }
        if !membership::valid_addrs(addrs, false) {
            return Err("the computer's addresses are not usable");
        }
        if !membership::consent_holds(consent, &fleet.body.id, &own, &key, name, addrs) {
            return Err("the join request is not signed");
        }
        let current = find_computer(&tx, &key)?;
        if newcomer == &node.public()
            || tombstoned(&tx, &key)?
            || current.as_ref().is_some_and(|c| c.state == State::Blocked)
        {
            return Err("not let in");
        }
        if name == own_name || name_taken(&tx, name, &key)? {
            return Err("the name is taken");
        }
        consume(&tx, &code.hash(), now)?;
        let introduction = if let Some(current) = current {
            if current.name.as_deref() != Some(name) {
                tx.execute("DELETE FROM computer_records WHERE key = ?1", [&key])
                    .map_err(|_| WRITE)?;
                tx.execute("DELETE FROM announcements WHERE key = ?1", [&key])
                    .map_err(|_| WRITE)?;
            }
            tx.execute(
                "UPDATE computers SET state = 'accepted', name = ?2, addrs = ?3 WHERE key = ?1",
                params![key, name, serde_json::to_string(addrs).map_err(|_| WRITE)?],
            )
            .map_err(|_| WRITE)?;
            None
        } else {
            if introductions(&tx, &own, now)? >= INTRODUCTIONS_PER_DAY {
                return Err("too many introductions today");
            }
            insert_computer(
                &tx,
                &Known {
                    key: key.clone(),
                    name: name.into(),
                    invited_by: Some(own.clone()),
                    addrs: addrs.to_vec(),
                },
                State::Accepted,
                now,
            )?;
            let counter = take_counter(&tx)?;
            seen(&tx, &own, counter, "introduction", now)?;
            let introduction = membership::sign(
                RecordBody::Introduction {
                    fleet: fleet.body.id.clone(),
                    inviter: own.clone(),
                    counter,
                    newcomer: key.clone(),
                    name: name.into(),
                    addrs: addrs.to_vec(),
                    consent: consent.into(),
                },
                node,
            );
            keep_record(&tx, &introduction, false)?;
            Some(introduction)
        };
        let fleet = newcomers_record(&tx, fleet)?;
        let answer = join_view(&tx, fleet, &own, own_name, own_addrs, &key)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok((answer, introduction))
    }

    pub fn joined_network(
        &mut self,
        node: &iroh::EndpointId,
        code: &NetworkCode,
        answer: &JoinAnswer,
        now: f64,
    ) -> Result<(), &'static str> {
        const INVALID: &str = "the join answer is not valid";
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        if load_fleet(&tx)?.is_some()
            || tx
                .query_row("SELECT EXISTS(SELECT 1 FROM networks)", [], |r| {
                    r.get::<_, bool>(0)
                })
                .map_err(|_| READ)?
        {
            return Err("already in a fleet");
        }
        fleet::accept(None, &answer.fleet).map_err(|_| INVALID)?;
        if answer.fleet.body.id != code.network
            || answer.chunks != 0
            || answer.computers.len() > COMPUTERS_MAX
            || answer.removed.len() > REMOVED_MAX
        {
            return Err(INVALID);
        }
        let own = node.to_string();
        let inviter = code.inviter.to_string();
        let mut keys = HashSet::new();
        let mut names = HashSet::new();
        for known in &answer.computers {
            if !known.addrs.is_empty()
                || !known.valid()
                || known.key == own
                || !keys.insert(known.key.as_str())
                || !names.insert(known.name.as_str())
            {
                return Err(INVALID);
            }
        }
        if !keys.contains(inviter.as_str()) {
            return Err(INVALID);
        }
        for key in &answer.removed {
            if !wire::hex64(key) || key == &own || keys.contains(key.as_str()) {
                return Err(INVALID);
            }
        }
        let names_by_key: HashMap<&str, &str> = answer
            .computers
            .iter()
            .map(|computer| (computer.key.as_str(), computer.name.as_str()))
            .collect();
        let mut record_keys = HashSet::new();
        for record in &answer.records {
            let body = &record.body;
            if !record.body.addrs.is_empty()
                || record.verify().is_err()
                || body.fleet != answer.fleet.body.id
                || body.key == own
                || !record_keys.insert(&body.key)
                || names_by_key.get(body.key.as_str()) != Some(&body.name.as_str())
            {
                return Err(INVALID);
            }
        }
        check_record_relays(&tx, &answer.fleet, true)?;
        tx.execute(
            "INSERT INTO fleet VALUES (1, ?1)",
            [serde_json::to_string(&answer.fleet).map_err(|_| WRITE)?],
        )
        .map_err(|_| WRITE)?;
        keep_fleet_record(&tx, &answer.fleet)?;
        store_members(&tx, answer, &inviter, now)?;
        for record in &answer.records {
            let body = &record.body;
            // An older Radio's answer may hold records that say what a computer calls itself.
            if body.apps.is_empty() && body.name == wire::short_name(&body.key) {
                store_computer_record(&tx, record)?;
            }
        }
        tx.execute(
            "INSERT INTO local (one, next_counter, invited_by, own_key) VALUES (1, 1, ?1, ?2)",
            params![inviter, own],
        )
        .map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)
    }

    pub fn joined(
        &mut self,
        node: &iroh::EndpointId,
        code: &JoinCode,
        answer: &JoinAnswer,
        now: f64,
    ) -> Result<(), &'static str> {
        const INVALID: &str = "the join answer is not valid";
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        if load_fleet(&tx)?.is_some() {
            return Err("already in a fleet");
        }
        check_record_relays(&tx, &answer.fleet, false)?;
        check_no_roles(&answer.fleet)?;
        fleet::accept(None, &answer.fleet).map_err(|_| INVALID)?;
        if answer.fleet.body.id != code.fleet || answer.chunks != 0 {
            return Err(INVALID);
        }
        if load_network(&tx, &code.fleet)?.is_some() {
            return Err("already in that network");
        }
        if marked_external(&tx, &code.fleet)? {
            return Err(WAS_EXTERNAL);
        }
        if left_personal(&tx, &code.fleet)?.is_some_and(|left| !left.is_of(&answer.fleet)) {
            return Err(OTHER_KEYS);
        }
        let own = node.to_string();
        let inviter = code.inviter.to_string();
        let mut keys = HashSet::new();
        let mut names = HashSet::new();
        for known in &answer.computers {
            if !known.valid()
                || known.key == own
                || !keys.insert(known.key.as_str())
                || !names.insert(known.name.as_str())
            {
                return Err(INVALID);
            }
        }
        if !keys.contains(inviter.as_str()) {
            return Err(INVALID);
        }
        let mut removed = HashSet::new();
        for key in &answer.removed {
            if !wire::hex64(key)
                || key == &own
                || keys.contains(key.as_str())
                || !removed.insert(key.as_str())
            {
                return Err(INVALID);
            }
        }
        let names_by_key: HashMap<&str, &str> = answer
            .computers
            .iter()
            .map(|computer| (computer.key.as_str(), computer.name.as_str()))
            .collect();
        let mut record_keys = HashSet::new();
        for record in &answer.records {
            let body = &record.body;
            if record.verify().is_err()
                || body.fleet != answer.fleet.body.id
                || body.key == own
                || !record_keys.insert(&body.key)
                || names_by_key.get(body.key.as_str()) != Some(&body.name.as_str())
            {
                return Err(INVALID);
            }
        }
        tx.execute(
            "INSERT INTO fleet VALUES (1, ?1)",
            [serde_json::to_string(&answer.fleet).map_err(|_| WRITE)?],
        )
        .map_err(|_| WRITE)?;
        insert_network(
            &tx,
            &answer.fleet.body.id,
            &answer.fleet.body.name,
            Scope::Personal,
        )?;
        link_marks::joined(&tx, &answer.fleet.body.id)?;
        store_members(&tx, answer, &inviter, now)?;
        for record in &answer.records {
            store_computer_record(&tx, record)?;
        }
        tx.execute(
            "INSERT INTO local (one, next_counter, invited_by, own_key) VALUES (1, 1, ?1, ?2)",
            params![inviter, own],
        )
        .map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)
    }

    pub fn apply(
        &mut self,
        node: &iroh::EndpointId,
        own_name: &str,
        record: &SignedRecord,
        now: f64,
    ) -> Result<Applied, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        record.verify()?;
        let fleet = load_fleet(&tx)?.ok_or("not in a fleet")?;
        if record.fleet() != fleet.body.id {
            return Err("the record is for another fleet");
        }
        if record.signer() == node.to_string() {
            return Err("the record is this computer's own");
        }
        let (applied, kind) = if network_store(&tx)? {
            let subject = match &record.body {
                RecordBody::Removal { subject, .. } => Some(subject.as_str()),
                _ => None,
            };
            let view = StoreNetworkView {
                tx: &tx,
                now,
                node: node.to_string(),
                subject,
            };
            let verdict = network_rule::check(&fleet, record, &view)?;
            let applied = apply_network_verdict(&tx, node, record, verdict, now)?;
            let kind = match &record.body {
                RecordBody::Introduction { .. } => "introduction",
                RecordBody::Removal { .. } => "removal",
            };
            (applied, kind)
        } else {
            let counter = i64::try_from(record.counter()).map_err(|_| WRITE)?;
            let already: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM records WHERE signer = ?1 AND counter = ?2)",
                    params![record.signer(), counter],
                    |r| r.get(0),
                )
                .map_err(|_| READ)?;
            if already {
                return Err("the record was already seen");
            }
            match &record.body {
                RecordBody::Introduction {
                    inviter,
                    newcomer,
                    name,
                    addrs,
                    ..
                } => (
                    apply_introduction(&tx, node, own_name, inviter, newcomer, name, addrs, now)?,
                    "introduction",
                ),
                RecordBody::Removal {
                    signer, subject, ..
                } => (
                    apply_removal(&tx, node, &fleet, signer, subject, now)?,
                    "removal",
                ),
            }
        };
        if applied != Applied::LeftFleet {
            seen(&tx, record.signer(), record.counter(), kind, now)?;
            keep_record(&tx, record, applied == Applied::Held)?;
        }
        tx.commit().map_err(|_| WRITE)?;
        Ok(applied)
    }

    pub fn accept(&mut self, target: &str) -> Result<Computer, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        if network_store(&tx)? {
            return Err("not a personal fleet");
        }
        load_fleet(&tx)?.ok_or("not in a fleet")?;
        let mut computer = resolve(&tx, target)?;
        tx.execute(
            "UPDATE computers SET state = 'accepted' WHERE key = ?1",
            [&computer.key],
        )
        .map_err(|_| WRITE)?;
        computer.state = State::Accepted;
        tx.commit().map_err(|_| WRITE)?;
        Ok(computer)
    }
    pub fn block(&mut self, target: &str) -> Result<Computer, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        load_fleet(&tx)?.ok_or("not in a fleet")?;
        let mut computer = resolve(&tx, target)?;
        tx.execute(
            "UPDATE computers SET state = 'blocked', trusted = 0 WHERE key = ?1",
            [&computer.key],
        )
        .map_err(|_| WRITE)?;
        computer.state = State::Blocked;
        computer.trusted = false;
        tx.commit().map_err(|_| WRITE)?;
        Ok(computer)
    }
    pub fn trust(&mut self, target: &str) -> Result<Computer, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        if network_store(&tx)? {
            return Err("not a personal fleet");
        }
        load_fleet(&tx)?.ok_or("not in a fleet")?;
        let mut computer = resolve(&tx, target)?;
        if computer.state != State::Accepted {
            return Err("only an accepted computer can be trusted");
        }
        tx.execute(
            "UPDATE computers SET trusted = 1 WHERE key = ?1",
            [&computer.key],
        )
        .map_err(|_| WRITE)?;
        computer.trusted = true;
        tx.commit().map_err(|_| WRITE)?;
        Ok(computer)
    }
    pub fn removable(
        &self,
        node: &iroh::EndpointId,
        target: &str,
    ) -> Result<Computer, &'static str> {
        let fleet = load_fleet(&self.conn)?.ok_or("not in a fleet")?;
        let computer = resolve(&self.conn, target)?;
        may_remove(&self.conn, &fleet, &node.to_string(), &computer)?;
        Ok(computer)
    }
    pub fn remove(
        &mut self,
        node: &iroh::SecretKey,
        target: &str,
        now: f64,
    ) -> Result<(SignedRecord, iroh::EndpointId), &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let fleet = load_fleet(&tx)?.ok_or("not in a fleet")?;
        let computer = resolve(&tx, target)?;
        let own = node.public().to_string();
        may_remove(&tx, &fleet, &own, &computer)?;
        let key = fleet::public_key(&computer.key).ok_or(READ)?;
        delete_computer(&tx, &computer.key)?;
        store_tombstone(&tx, &computer.key, computer.name.as_deref(), &own, now)?;
        let counter = take_counter(&tx)?;
        seen(&tx, &own, counter, "removal", now)?;
        let record = membership::sign(
            RecordBody::Removal {
                fleet: fleet.body.id,
                signer: own,
                counter,
                subject: computer.key,
            },
            node,
        );
        keep_record(&tx, &record, false)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok((record, key))
    }
    pub fn leave(
        &mut self,
        node: &iroh::SecretKey,
        now: f64,
    ) -> Result<(SignedRecord, Vec<Recipient>), &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let fleet = load_fleet(&tx)?.ok_or("not in a fleet")?;
        let counter = take_counter(&tx)?;
        let own = node.public();
        tx.execute(
            "DELETE FROM join_requests WHERE key = ?1",
            [own.to_string()],
        )
        .map_err(|_| WRITE)?;
        seen(&tx, &own.to_string(), counter, "removal", now)?;
        let record = membership::sign(
            RecordBody::Removal {
                fleet: fleet.body.id,
                signer: own.to_string(),
                counter,
                subject: own.to_string(),
            },
            node,
        );
        let recipients = recipients(&tx, &own)?;
        keep_record(&tx, &record, false)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok((record, recipients))
    }

    pub fn forget(&mut self) -> Result<(), &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        load_fleet(&tx)?.ok_or("not in a fleet")?;
        clear_fleet(&tx)?;
        tx.execute_batch("DELETE FROM moderation; DELETE FROM blocked_participants;")
            .map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)
    }

    pub fn create_network_code(
        &mut self,
        key: &iroh::SecretKey,
        name: Option<&str>,
        ttl: Option<u64>,
        uses: Option<u32>,
        now: f64,
    ) -> Result<(NetworkCode, CodeRow), &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let record = load_fleet(&tx)?.ok_or("not in a fleet")?;
        if name.is_some_and(|name| !wire::member_name(name)) {
            return Err("not a code name");
        }
        let ttl = ttl.unwrap_or(TTL_DEFAULT);
        if !(TTL_MIN..=TTL_MAX).contains(&ttl) {
            return Err("not a code lifetime");
        }
        let uses = uses.unwrap_or(1);
        if !(1..=CODE_USES_MAX).contains(&uses) {
            return Err("not a code use count");
        }
        let caller = key.public().to_string();
        let privileged = caller == record.body.founder || record.body.admitters.contains(&caller);
        if uses > 1 && !privileged {
            return Err("only the founder or an admitter makes a code with more than one use");
        }
        let code = NetworkCode::new(
            record.body.id,
            key.public(),
            NetworkHints {
                relays: record.body.relays,
            },
        )?;
        tx.execute("DELETE FROM code_issues WHERE created < ?1", [now - DAY])
            .map_err(|_| WRITE)?;
        if !privileged {
            let count: i64 = tx
                .query_row("SELECT COUNT(*) FROM code_issues", [], |r| r.get(0))
                .map_err(|_| READ)?;
            if count >= CODES_PER_DAY {
                return Err("at most 3 join codes a day");
            }
        }
        drop_expired(&tx, now)?;
        let count: i64 = tx
            .query_row("SELECT COUNT(*) FROM codes", [], |r| r.get(0))
            .map_err(|_| READ)?;
        if count >= CODES_MAX as i64 {
            return Err("too many open join codes");
        }
        let mut id = [0; 8];
        getrandom::fill(&mut id).map_err(|_| "the join code could not be made")?;
        let row = CodeRow {
            id: data_encoding::HEXLOWER.encode(&id),
            name: name.map(str::to_owned),
            created: now,
            expires_at: now + ttl as f64,
            uses,
        };
        tx.execute("INSERT INTO codes (id, hash, name, created, expires_at, uses) VALUES (?1, ?2, ?3, ?4, ?5, ?6)", params![row.id, code.hash().as_slice(), row.name, row.created, row.expires_at, row.uses]).map_err(|_| WRITE)?;
        tx.execute("INSERT INTO code_issues (created) VALUES (?1)", [now])
            .map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok((code, row))
    }

    pub fn consume_network_code(
        &mut self,
        code: &NetworkCode,
        own: &iroh::EndpointId,
        now: f64,
    ) -> Result<CodeRow, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        if code.inviter != *own
            || load_fleet(&tx)?.is_none_or(|record| record.body.id != code.network)
        {
            return Err(NOT_LIVE);
        }
        let row = consume(&tx, &code.hash(), now)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(row)
    }

    pub fn add_admitter(
        &mut self,
        key: &iroh::SecretKey,
        computer: &str,
    ) -> Result<FleetRecord, &'static str> {
        self.change_role(key, computer, Role::Admitter, true)
    }

    pub fn remove_admitter(
        &mut self,
        key: &iroh::SecretKey,
        computer: &str,
    ) -> Result<FleetRecord, &'static str> {
        self.change_role(key, computer, Role::Admitter, false)
    }

    /// Signs the next relay list without storing the record.
    pub fn relay_record(
        &self,
        key: &iroh::SecretKey,
        relays: Vec<String>,
        weights: Vec<u16>,
    ) -> Result<FleetRecord, &'static str> {
        next_founder_record(&self.conn, key, 1, |body| {
            body.relays = relays;
            body.relay_weights = if weights.iter().all(|w| *w == 1) {
                vec![]
            } else {
                weights
            };
            Ok(())
        })
    }

    /// Signs and stores how often one participant may write into the network's rooms. The same rate
    /// answers the stored record unchanged.
    pub fn set_rate(
        &mut self,
        key: &iroh::SecretKey,
        rate: fleet::Rate,
    ) -> Result<FleetRecord, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let current = load_fleet(&tx)?.ok_or("not in a fleet")?;
        let now = current
            .body
            .rate
            .map_or(fleet::Rate::DEFAULT, |rate| rate.now);
        if current.body.founder == key.public().to_string() && now == rate {
            return Ok(current);
        }
        let record = next_founder_record(&tx, key, 1, |body| {
            if !rate.may_be_set() {
                return Err(NOT_A_RATE);
            }
            body.set_rate(rate);
            Ok(())
        })?;
        write_fleet_record(&tx, &record)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(record)
    }

    /// Signs the current body with its version advanced, without storing it.
    pub fn bumped_record(
        &self,
        key: &iroh::SecretKey,
        by: u64,
    ) -> Result<FleetRecord, &'static str> {
        next_founder_record(&self.conn, key, by, |_| Ok(()))
    }

    /// The record with which the recovery key began `epoch`, when this store kept it: one that joined
    /// later was given only the newest.
    pub fn recovery_record(&self, epoch: u64) -> Result<Option<FleetRecord>, &'static str> {
        let Ok(epoch) = i64::try_from(epoch) else {
            return Ok(None);
        };
        let text: Option<String> = self
            .conn
            .query_row(
                "SELECT record FROM fleet_records WHERE epoch = ?1 ORDER BY seq LIMIT 1",
                [epoch],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| READ)?;
        let record: Option<FleetRecord> = text
            .map(|text| serde_json::from_str(&text).map_err(|_| READ))
            .transpose()?;
        Ok(record.filter(|record| record.signer == fleet::Signer::Recovery))
    }

    /// The recovery a member must hold before it takes `record`, when this store kept that.
    pub fn recovery_before(
        &self,
        record: &FleetRecord,
    ) -> Result<Option<FleetRecord>, &'static str> {
        if record.signer == fleet::Signer::Recovery || record.body.epoch == 0 {
            return Ok(None);
        }
        self.recovery_record(record.body.epoch)
    }

    /// Stores a newer record after checking it against the current record atomically.
    pub fn store_record(&mut self, record: &FleetRecord) -> Result<(), &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let current = load_fleet(&tx)?.ok_or("not in a fleet")?;
        fleet::accept(Some(&current), record).map_err(|error| {
            if error == "the fleet record is not newer" {
                "the network's record changed meanwhile; try again"
            } else {
                error
            }
        })?;
        check_record_relays(&tx, record, false)?;
        if !network_store(&tx)? {
            check_no_roles(record)?;
        }
        write_fleet_record(&tx, record)?;
        tx.commit().map_err(|_| WRITE)
    }

    /// Signs and stores the record with a computer added to, or taken out of, one of its two lists.
    pub fn change_role(
        &mut self,
        key: &iroh::SecretKey,
        computer: &str,
        role: Role,
        add: bool,
    ) -> Result<FleetRecord, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let record = next_founder_record(&tx, key, 1, |body| {
            if fleet::public_key(computer).is_none() || computer == body.recovery {
                return Err("not a computer key");
            }
            let founder = computer == body.founder;
            let list = role.list(body);
            let at = list.iter().position(|value| value == computer);
            match (add, at) {
                (true, _) if founder => return Err(role.founder_has_it()),
                (true, Some(_)) => return Err(role.already()),
                (true, None) if list.len() >= ROLE_MAX => return Err(role.full()),
                (true, None) => list.push(computer.to_owned()),
                (false, Some(index)) => {
                    list.remove(index);
                }
                (false, None) => return Err(role.missing()),
            }
            Ok(())
        })?;
        write_fleet_record(&tx, &record)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(record)
    }

    pub fn create_code(
        &mut self,
        node: &iroh::SecretKey,
        name: Option<&str>,
        ttl: Option<u64>,
        hints: Hints,
        now: f64,
    ) -> Result<(JoinCode, CodeRow), &'static str> {
        let record = self.fleet()?.ok_or("not in a fleet")?;
        if name.is_some_and(|name| !wire::member_name(name)) {
            return Err("not a code name");
        }
        let ttl = ttl.unwrap_or(TTL_DEFAULT);
        if !(TTL_MIN..=TTL_MAX).contains(&ttl) {
            return Err("not a code lifetime");
        }
        let code = JoinCode::new(record.body.id, node.public(), hints)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        drop_expired(&tx, now)?;
        let count: i64 = tx
            .query_row("SELECT COUNT(*) FROM codes", [], |row| row.get(0))
            .map_err(|_| READ)?;
        if count >= CODES_MAX as i64 {
            return Err("too many open join codes");
        }
        let mut id = [0; 8];
        getrandom::fill(&mut id).map_err(|_| "the join code could not be made")?;
        let row = CodeRow {
            id: data_encoding::HEXLOWER.encode(&id),
            name: name.map(str::to_owned),
            created: now,
            expires_at: now + ttl as f64,
            uses: 1,
        };
        tx.execute("INSERT INTO codes (id, hash, name, created, expires_at, uses) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![row.id, code.hash().as_slice(), row.name, row.created, row.expires_at, row.uses]).map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok((code, row))
    }

    pub fn codes(&mut self, now: f64) -> Result<Vec<CodeRow>, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        drop_expired(&tx, now)?;
        let rows = list_codes(&tx, now)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(rows)
    }

    /// Lists unexpired codes without pruning the retained store.
    pub fn codes_read_only(&self, now: f64) -> Result<Vec<CodeRow>, &'static str> {
        list_codes(&self.conn, now)
    }

    pub fn revoke_code(&mut self, id: &str, now: f64) -> Result<bool, &'static str> {
        if id.len() != 16
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err("not a code id");
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        drop_expired(&tx, now)?;
        let changed = tx
            .execute("DELETE FROM codes WHERE id = ?1", [id])
            .map_err(|_| WRITE)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(changed != 0)
    }

    pub fn join_open(&self, now: f64) -> Result<bool, &'static str> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM codes WHERE expires_at > ?1)",
                [now],
                |row| row.get(0),
            )
            .map_err(|_| READ)
    }

    pub fn consume_code(
        &mut self,
        code: &JoinCode,
        own: &iroh::EndpointId,
        now: f64,
    ) -> Result<CodeRow, &'static str> {
        if code.inviter != *own
            || self
                .fleet()?
                .is_none_or(|record| record.body.id != code.fleet)
        {
            return Err(NOT_LIVE);
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        let row = consume(&tx, &code.hash(), now)?;
        tx.commit().map_err(|_| WRITE)?;
        Ok(row)
    }
}

fn still_accepted(conn: &Connection, key: &str) -> Result<(), &'static str> {
    if gone(conn, key)? || !find_computer(conn, key)?.is_some_and(|c| c.state == State::Accepted) {
        return Err("the computer is not accepted");
    }
    Ok(())
}

fn apply_computer_record(
    tx: &Transaction<'_>,
    node: &iroh::EndpointId,
    record: &ComputerRecord,
) -> Result<(), &'static str> {
    record.verify()?;
    let fleet = load_fleet(tx)?.ok_or("not in a fleet")?;
    let body = &record.body;
    if body.fleet != fleet.body.id {
        return Err("the record is for another fleet");
    }
    if body.key == node.to_string() {
        return Err("the record is this computer's own");
    }
    if gone(tx, &body.key)? {
        return Err("the computer was removed");
    }
    let computer = find_computer(tx, &body.key)?.ok_or("no such computer")?;
    if computer.name.as_deref() != Some(&body.name) {
        return Err("the record's name is not the computer's");
    }
    if load_computer_record(tx, &body.key)?
        .is_some_and(|stored| stored.body.version >= body.version)
    {
        return Err("the computer record is not newer");
    }
    store_computer_record(tx, record)?;
    if !body.addrs.is_empty() {
        tx.execute(
            "UPDATE computers SET addrs = ?2 WHERE key = ?1",
            params![
                body.key,
                serde_json::to_string(&body.addrs).map_err(|_| WRITE)?
            ],
        )
        .map_err(|_| WRITE)?;
    }
    Ok(())
}
fn load_announcement(conn: &Connection, key: &str) -> Result<Option<Announcement>, &'static str> {
    let text: Option<String> = conn
        .query_row(
            "SELECT announcement FROM announcements WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| READ)?;
    text.map(|text| serde_json::from_str(&text).map_err(|_| READ))
        .transpose()
}
fn parse_computer_record(text: &str) -> Result<ComputerRecord, &'static str> {
    let record: ComputerRecord = serde_json::from_str(text).map_err(|_| READ)?;
    record.verify().map_err(|_| READ)?;
    Ok(record)
}
fn own_key(conn: &Connection) -> Result<String, &'static str> {
    conn.query_row("SELECT own_key FROM local WHERE one = 1", [], |row| {
        row.get(0)
    })
    .map_err(|_| READ)
}

/// The network a direct-port change is for, once the change is one `set_network_direct` allows.
fn direct_change(conn: &Connection, id: &str, port: Option<u16>) -> Result<Network, &'static str> {
    let network = load_network(conn, id)?.ok_or("no such network")?;
    if network.scope == Scope::Personal {
        return Err(PERSONAL_DIRECT);
    }
    if network.state == "left" {
        return Err("that network was left");
    }
    if network.scope == Scope::External {
        return Err(EXTERNAL_DIRECT);
    }
    if let Some(port) = port {
        if port == endpoint::PORT {
            return Err(endpoint::NETWORK_PORT);
        }
        if port < 1024 {
            return Err(DIRECT_PORT_RANGE);
        }
        let taken: bool = conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM networks WHERE direct_port = ?1 AND id != ?2 UNION ALL SELECT 1 FROM later_personal WHERE direct_port = ?1)",
                params![port, id],
                |row| row.get(0),
            )
            .map_err(|_| READ)?;
        if taken {
            return Err(DIRECT_PORT_TAKEN);
        }
    }
    Ok(network)
}

fn work_together_members(conn: &Connection) -> Result<Vec<String>, &'static str> {
    if !network_store(conn)? {
        return Err("not a network store");
    }
    let mut keys: Vec<_> = all_computers(conn)?
        .into_iter()
        .filter(|computer| computer.state == State::Accepted)
        .map(|computer| computer.key)
        .collect();
    let own = own_key(conn)?;
    if !gone(conn, &own)? {
        keys.push(own);
    }
    keys.sort();
    keys.dedup();
    Ok(keys)
}

fn load_work_together(
    conn: &Connection,
    key: &str,
) -> Result<Option<WorkTogetherRecord>, &'static str> {
    let text: Option<String> = conn
        .query_row(
            "SELECT record FROM work_together WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| READ)?;
    text.map(|text| {
        let record: WorkTogetherRecord = serde_json::from_str(&text).map_err(|_| READ)?;
        record.verify().map_err(|_| READ)?;
        if record.body.key != key || record.body.network != load_fleet(conn)?.ok_or(READ)?.body.id {
            return Err(READ);
        }
        Ok(record)
    })
    .transpose()
}

fn store_work_together(conn: &Connection, record: &WorkTogetherRecord) -> Result<(), &'static str> {
    conn.execute(
        "INSERT INTO work_together (key, version, record) VALUES (?1, ?2, ?3) ON CONFLICT(key) DO UPDATE SET version = excluded.version, record = excluded.record",
        params![record.body.key, i64::try_from(record.body.version).map_err(|_| WRITE)?, serde_json::to_string(record).map_err(|_| WRITE)?],
    ).map_err(|_| WRITE)?;
    Ok(())
}

/// What this computer's own record says so far, to be changed and signed again.
fn own_body(stored: Option<&ComputerRecord>, fleet: String, own: String) -> ComputerBody {
    stored.map_or_else(
        || ComputerBody {
            fleet,
            key: own,
            version: 0,
            name: String::new(),
            roles: vec![],
            addrs: vec![],
            apps: BTreeMap::new(),
        },
        |record| record.body.clone(),
    )
}

/// Signs and stores this computer's own record under a version newer than the one `body` has.
fn sign_newer(
    conn: &Connection,
    mut body: ComputerBody,
    node: &iroh::SecretKey,
    now: f64,
) -> Result<ComputerRecord, &'static str> {
    body.version = body
        .version
        .saturating_add(1)
        .max((now * 1000.0).floor() as u64)
        .max(1);
    let record = computer_record::sign(body, node);
    record.verify()?;
    store_computer_record(conn, &record)?;
    Ok(record)
}

fn load_computer_record(
    conn: &Connection,
    key: &str,
) -> Result<Option<ComputerRecord>, &'static str> {
    let text: Option<String> = conn
        .query_row(
            "SELECT record FROM computer_records WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| READ)?;
    text.map(|text| parse_computer_record(&text)).transpose()
}
fn store_computer_record(conn: &Connection, record: &ComputerRecord) -> Result<(), &'static str> {
    execute_cached(
        conn,
        "INSERT INTO computer_records (key, version, record) VALUES (?1, ?2, ?3) ON CONFLICT(key) DO UPDATE SET version = excluded.version, record = excluded.record",
        params![
            record.body.key,
            i64::try_from(record.body.version).map_err(|_| WRITE)?,
            serde_json::to_string(record).map_err(|_| WRITE)?
        ],
    )
}
fn select_records<T>(records: impl IntoIterator<Item = (T, usize)>) -> Vec<T> {
    let mut remaining = JOIN_RECORDS_MAX;
    records
        .into_iter()
        .take_while(|(_, size)| {
            if *size > remaining {
                return false;
            }
            remaining -= size;
            true
        })
        .map(|(record, _)| record)
        .collect()
}

fn read_link_addresses(conn: &Connection) -> Result<Vec<IpAddr>, &'static str> {
    let mut stmt = conn
        .prepare("SELECT ip, family FROM link_addresses ORDER BY family")
        .map_err(|_| READ)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| READ)?;
    rows.into_iter()
        .map(|(text, family)| {
            let ip = text.parse::<IpAddr>().map_err(|_| READ)?;
            if ip.to_canonical() != ip
                || ip.to_string() != text
                || !endpoint::link_ip(&ip)
                || family != if ip.is_ipv4() { 4 } else { 6 }
            {
                return Err(READ);
            }
            Ok(ip)
        })
        .collect()
}

fn network_row(row: &Row<'_>) -> rusqlite::Result<Network> {
    let scope: String = row.get(2)?;
    let state: String = row.get(3)?;
    let state = match state.as_str() {
        "member" => "member",
        "left" => "left",
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    Ok(Network {
        id: row.get(0)?,
        name: row.get(1)?,
        scope: Scope::parse(&scope).map_err(|_| rusqlite::Error::InvalidQuery)?,
        state,
        work_together: row.get(4)?,
        direct_port: row.get(5)?,
    })
}

fn load_network(conn: &Connection, id: &str) -> Result<Option<Network>, &'static str> {
    conn.query_row(
        "SELECT id, name, scope, state, work_together, direct_port FROM networks WHERE id = ?1",
        [id],
        network_row,
    )
    .optional()
    .map_err(|_| READ)
}

fn require_no_row(conn: &Connection, id: &str) -> Result<(), &'static str> {
    let later = conn
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM later_personal WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )
        .map_err(|_| READ)?;
    match load_network(conn, id)? {
        Some(row) if row.state == "left" => Err("forget the network instead"),
        Some(_) => Err("leave the network first"),
        None if later => Err("leave the network first"),
        None => Ok(()),
    }
}

fn ids(conn: &Connection, query: &str) -> Result<Vec<String>, &'static str> {
    let mut stmt = conn.prepare(query).map_err(|_| READ)?;
    stmt.query_map([], |row| row.get(0))
        .and_then(Iterator::collect)
        .map_err(|_| READ)
}

fn was_external(conn: &Connection, id: &str) -> Result<bool, &'static str> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM forgotten_external WHERE id = ?1)",
        [id],
        |row| row.get(0),
    )
    .map_err(|_| READ)
}

fn marked_external(conn: &Connection, id: &str) -> Result<bool, &'static str> {
    Ok(was_external(conn, id)? || link_marks::external(conn, id)?)
}

fn left_personal(conn: &Connection, id: &str) -> Result<Option<LeftPersonal>, &'static str> {
    conn.query_row(
        "SELECT id, epoch, founder, recovery FROM left_personal WHERE id = ?1",
        [id],
        |row| {
            Ok(LeftPersonal {
                id: row.get(0)?,
                epoch: row.get(1)?,
                founder: row.get(2)?,
                recovery: row.get(3)?,
            })
        },
    )
    .optional()
    .map_err(|_| READ)
}

fn keep_left(conn: &Connection, left: &LeftPersonal) -> Result<(), &'static str> {
    conn.execute(
        "INSERT INTO left_personal (id, epoch, founder, recovery) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET
             epoch = excluded.epoch, founder = excluded.founder, recovery = excluded.recovery",
        params![left.id, left.epoch, left.founder, left.recovery],
    )
    .map(|_| ())
    .map_err(|_| WRITE)
}

fn insert_network(
    tx: &Transaction<'_>,
    id: &str,
    name: &str,
    scope: Scope,
) -> Result<(), &'static str> {
    tx.execute(
        "INSERT INTO networks (id, name, scope, state) VALUES (?1, ?2, ?3, 'member')",
        params![id, name, scope.as_str()],
    )
    .map_err(|_| WRITE)?;
    Ok(())
}

fn write(conn: &mut Connection) -> Result<Transaction<'_>, &'static str> {
    conn.transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| WRITE)
}

fn load_fleet(conn: &Connection) -> Result<Option<FleetRecord>, &'static str> {
    let text: Option<String> = conn
        .query_row("SELECT record FROM fleet WHERE one = 1", [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(|_| READ)?;
    text.map(|text| {
        let damaged = "fleet.db holds a damaged fleet record";
        let record: FleetRecord = serde_json::from_str(&text).map_err(|_| damaged)?;
        record.verify().map_err(|_| damaged)?;
        Ok(record)
    })
    .transpose()
}

fn computer_row(row: &Row<'_>) -> rusqlite::Result<Computer> {
    let state: String = row.get(2)?;
    let state = match state.as_str() {
        "accepted" => State::Accepted,
        "pending" => State::Pending,
        "blocked" => State::Blocked,
        "removed" => State::Removed,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    let text: String = row.get(5)?;
    let mut addrs: Vec<SocketAddr> =
        serde_json::from_str(&text).map_err(|_| rusqlite::Error::InvalidQuery)?;
    let last: Option<String> = row.get(6)?;
    if let Some(at) = last
        .and_then(|text| text.parse::<SocketAddr>().ok())
        .and_then(|last| addrs.iter().position(|addr| *addr == last))
    {
        let addr = addrs.remove(at);
        addrs.insert(0, addr);
    }
    Ok(Computer {
        key: row.get(0)?,
        name: row.get(1)?,
        state,
        invited_by: row.get(3)?,
        trusted: row.get(4)?,
        addrs,
        last_seen: row
            .get::<_, Option<i64>>(7)?
            .map(|at| u64::try_from(at).map_err(|_| rusqlite::Error::InvalidQuery))
            .transpose()?,
    })
}
/// Selects computer rows with effective moderation removals reflected in their state.
fn computer_select() -> String {
    format!(
        "SELECT key, name, CASE WHEN {} THEN 'removed' ELSE state END,
        invited_by, trusted, addrs, last_addr, last_seen FROM computers",
        moderation::removed("computers.key")
    )
}

fn all_computers(conn: &Connection) -> Result<Vec<Computer>, &'static str> {
    let mut stmt = conn
        .prepare(&format!("{} ORDER BY name", computer_select()))
        .map_err(|_| READ)?;
    stmt.query_map([], computer_row)
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| READ)
}
fn find_computer(conn: &Connection, key: &str) -> Result<Option<Computer>, &'static str> {
    conn.prepare_cached(&format!("{} WHERE key = ?1", computer_select()))
        .and_then(|mut stmt| stmt.query_row([key], computer_row))
        .optional()
        .map_err(|_| READ)
}
/// Includes moderation removals. A membership record's signer and inviter must not be out either:
/// `member` reads the computer list. Whether its subject was already removed goes by
/// `tombstoned`, as the relay does.
fn gone(conn: &Connection, key: &str) -> Result<bool, &'static str> {
    Ok(tombstoned(conn, key)?
        || conn
            .prepare_cached(&format!("SELECT {}", moderation::removed("?1")))
            .and_then(|mut stmt| stmt.query_row([key], |row| row.get(0)))
            .map_err(|_| READ)?)
}

fn tombstoned(conn: &Connection, key: &str) -> Result<bool, &'static str> {
    conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM tombstones WHERE key = ?1)")
        .and_then(|mut stmt| stmt.query_row([key], |r| r.get(0)))
        .map_err(|_| READ)
}
fn recipients(
    conn: &Connection,
    except: &iroh::EndpointId,
) -> Result<Vec<Recipient>, &'static str> {
    all_computers(conn)?
        .into_iter()
        .filter(|c| {
            c.state == State::Accepted && !c.addrs.is_empty() && c.key != except.to_string()
        })
        .map(|c| Ok((fleet::public_key(&c.key).ok_or(READ)?, c.addrs)))
        .collect()
}

fn consume(tx: &Transaction<'_>, hash: &[u8; 32], now: f64) -> Result<CodeRow, &'static str> {
    let mut matched = None;
    {
        let mut stmt = tx
            .prepare(
                "SELECT id, name, created, expires_at, uses, hash FROM codes WHERE expires_at > ?1",
            )
            .map_err(|_| READ)?;
        let mut rows = stmt.query([now]).map_err(|_| READ)?;
        while let Some(row) = rows.next().map_err(|_| READ)? {
            let stored: Vec<u8> = row.get(5).map_err(|_| READ)?;
            if same(hash, &stored) {
                matched = Some(code_row(row).map_err(|_| READ)?);
            }
        }
    }
    let row = matched.ok_or(NOT_LIVE)?;
    if row.uses == 1 {
        tx.execute("DELETE FROM codes WHERE id = ?1", [&row.id])
            .map_err(|_| WRITE)?;
    } else {
        tx.execute("UPDATE codes SET uses = uses - 1 WHERE id = ?1", [&row.id])
            .map_err(|_| WRITE)?;
    }
    Ok(row)
}
#[allow(clippy::too_many_arguments)]
fn apply_introduction(
    tx: &Transaction<'_>,
    node: &iroh::EndpointId,
    own_name: &str,
    inviter: &str,
    newcomer: &str,
    name: &str,
    addrs: &[SocketAddr],
    now: f64,
) -> Result<Applied, &'static str> {
    if !membership::valid_addrs(addrs, false) {
        return Err("not a membership record");
    }
    let inviter_row = find_computer(tx, inviter)?
        .filter(|c| c.state == State::Accepted)
        .ok_or("the inviter is not accepted here")?;
    if introductions(tx, inviter, now)? >= INTRODUCTIONS_PER_DAY {
        return Err("too many introductions from that computer today");
    }
    if newcomer == node.to_string()
        || tombstoned(tx, newcomer)?
        || find_computer(tx, newcomer)?.is_some()
    {
        return Err("the computer is already known");
    }
    let held: Option<String> = tx.query_row("SELECT signer FROM held WHERE subject = ?1 AND (signer = ?2 OR signer = ?1) ORDER BY signer LIMIT 1", params![newcomer, inviter], |r| r.get(0)).optional().map_err(|_| READ)?;
    if let Some(signer) = held {
        keep_winning_hold(tx, newcomer, &signer)?;
        delete_computer(tx, newcomer)?;
        store_tombstone(tx, newcomer, Some(name), &signer, now)?;
        return Ok(Applied::Removed(fleet::public_key(newcomer).ok_or(READ)?));
    }
    if name == own_name || name_taken(tx, name, newcomer)? {
        return Err("the name is taken here");
    }
    let pending = !inviter_row.trusted;
    insert_computer(
        tx,
        &Known {
            key: newcomer.into(),
            name: name.into(),
            invited_by: Some(inviter.into()),
            addrs: addrs.to_vec(),
        },
        if pending {
            State::Pending
        } else {
            State::Accepted
        },
        now,
    )?;
    Ok(Applied::Added { pending })
}
struct StoreNetworkView<'a, 'conn> {
    tx: &'a Transaction<'conn>,
    now: f64,
    node: String,
    subject: Option<&'a str>,
}
impl NetworkView for StoreNetworkView<'_, '_> {
    fn seen(&self, signer: &str, counter: u64) -> Result<bool, &'static str> {
        let counter = i64::try_from(counter).map_err(|_| WRITE)?;
        self.tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM records WHERE signer = ?1 AND counter = ?2)",
                params![signer, counter],
                |r| r.get(0),
            )
            .map_err(|_| READ)
    }
    fn removed(&self, key: &str) -> Result<bool, &'static str> {
        tombstoned(self.tx, key)
    }
    fn member(&self, key: &str) -> Result<Option<Option<String>>, &'static str> {
        if key == self.node {
            let inviter = self
                .tx
                .query_row("SELECT invited_by FROM local WHERE one = 1", [], |r| {
                    r.get(0)
                })
                .map_err(|_| READ)?;
            return Ok(Some(inviter));
        }
        // Pending and blocked subjects retain the store's existing removal rule.
        // They never authorize an introduction or another computer's removal.
        Ok(find_computer(self.tx, key)?
            .filter(|c| c.state == State::Accepted || self.subject == Some(key))
            .map(|c| c.invited_by))
    }
    fn blocked(&self, key: &str) -> Result<bool, &'static str> {
        Ok(find_computer(self.tx, key)?.is_some_and(|c| c.state == State::Blocked))
    }
    fn admissions_last_hour(&self, signer: &str) -> Result<u64, &'static str> {
        u64::try_from(introductions_since(self.tx, signer, self.now - 3600.0)?).map_err(|_| READ)
    }
    fn held_for(&self, subject: &str, inviter: &str) -> Result<Option<String>, &'static str> {
        self.tx.query_row("SELECT signer FROM held WHERE subject = ?1 AND (signer = ?2 OR signer = ?1) ORDER BY signer LIMIT 1", params![subject, inviter], |r| r.get(0)).optional().map_err(|_| READ)
    }
    fn held_from(&self, signer: &str) -> Result<u64, &'static str> {
        let count: i64 = self
            .tx
            .query_row(
                "SELECT COUNT(*) FROM held WHERE signer = ?1",
                [signer],
                |r| r.get(0),
            )
            .map_err(|_| READ)?;
        u64::try_from(count).map_err(|_| READ)
    }
    fn held_total(&self) -> Result<u64, &'static str> {
        let count: i64 = self
            .tx
            .query_row("SELECT COUNT(*) FROM held", [], |r| r.get(0))
            .map_err(|_| READ)?;
        u64::try_from(count).map_err(|_| READ)
    }
}

fn apply_network_verdict(
    tx: &Transaction<'_>,
    node: &iroh::EndpointId,
    record: &SignedRecord,
    verdict: Verdict,
    now: f64,
) -> Result<Applied, &'static str> {
    match verdict {
        Verdict::Add { .. } | Verdict::HeldRemoval { .. } => {
            let RecordBody::Introduction {
                inviter,
                newcomer,
                addrs,
                ..
            } = &record.body
            else {
                return Err(READ);
            };
            let current: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM computers WHERE key = ?1)",
                    [newcomer],
                    |row| row.get(0),
                )
                .map_err(|_| READ)?;
            // One refused here is taken in too: only this computer's list would lack it otherwise.
            if current && !asks::asked_and_not_in(tx, newcomer)? {
                return Err("the computer is already known");
            }
            if let Verdict::HeldRemoval { signer, .. } = verdict {
                if is_founder_store(tx)? {
                    let fleet = load_fleet(tx)?.ok_or(READ)?;
                    for relay in &fleet.body.relays {
                        tx.execute("INSERT OR IGNORE INTO relay_outbox (relay, seq) SELECT ?1, seq FROM membership_records WHERE kind = 'removal' AND subject = ?2 AND signer = ?3 AND held = 1", params![relay, newcomer, signer]).map_err(|_| WRITE)?;
                        tx.execute(
                            "INSERT OR IGNORE INTO relay_push (relay, record_due) VALUES (?1, 0)",
                            [relay],
                        )
                        .map_err(|_| WRITE)?;
                        tx.execute(
                            "UPDATE relay_push SET next_at = 0 WHERE relay = ?1",
                            [relay],
                        )
                        .map_err(|_| WRITE)?;
                    }
                }
                keep_winning_hold(tx, newcomer, &signer)?;
                delete_computer(tx, newcomer)?;
                let name = wire::short_name(newcomer);
                store_tombstone(tx, newcomer, Some(&name), &signer, now)?;
                return Ok(Applied::Removed(fleet::public_key(newcomer).ok_or(READ)?));
            }
            apply_network_add(tx, inviter, newcomer, addrs, current, now)
        }
        Verdict::Remove { subject, signer } | Verdict::Tombstone { subject, signer } => {
            if subject == node.to_string() {
                clear_fleet(tx)?;
                return Ok(Applied::LeftFleet);
            }
            let name = find_computer(tx, &subject)?.and_then(|c| c.name);
            delete_computer(tx, &subject)?;
            store_tombstone(tx, &subject, name.as_deref(), &signer, now)?;
            Ok(Applied::Removed(fleet::public_key(&subject).ok_or(READ)?))
        }
        Verdict::Hold { signer, subject } => {
            tx.execute(
                "INSERT INTO held VALUES (?1, ?2, ?3)",
                params![signer, subject, now],
            )
            .map_err(|_| WRITE)?;
            Ok(Applied::Held)
        }
    }
}

/// The introduction's name is what the newcomer called itself, kept only inside the signed record.
fn apply_network_add(
    tx: &Transaction<'_>,
    inviter: &str,
    newcomer: &str,
    addrs: &[SocketAddr],
    current: bool,
    now: f64,
) -> Result<Applied, &'static str> {
    if current {
        tx.execute(
            "UPDATE computers SET state = 'accepted', invited_by = ?2 WHERE key = ?1",
            params![newcomer, inviter],
        )
        .map_err(|_| WRITE)?;
        // It may have asked here too, and been let in by another admitter.
        participants::admit_name(tx, newcomer)?;
        return Ok(Applied::Added { pending: false });
    }
    insert_computer(
        tx,
        &Known {
            key: newcomer.into(),
            name: wire::short_name(newcomer),
            invited_by: Some(inviter.into()),
            addrs: addrs.to_vec(),
        },
        State::Accepted,
        now,
    )?;
    Ok(Applied::Added { pending: false })
}
fn may_remove(
    conn: &Connection,
    fleet: &FleetRecord,
    own: &str,
    computer: &Computer,
) -> Result<(), &'static str> {
    if network_store(conn)? {
        if own == computer.key {
            return Ok(());
        }
        if own != fleet.body.founder && !fleet.body.admitters.iter().any(|key| key == own) {
            return Err(REMOVE_AUTH);
        }
    }
    if fleet.body.founder != own && computer.invited_by.as_deref() != Some(own) {
        return Err(REMOVE_AUTH);
    }
    Ok(())
}
/// Whether `signer` is the fleet's founder, neither removed nor blocked here.
fn founder_may_remove(
    conn: &Connection,
    fleet: &FleetRecord,
    signer: &str,
) -> Result<bool, &'static str> {
    Ok(signer == fleet.body.founder
        && !tombstoned(conn, signer)?
        && !find_computer(conn, signer)?.is_some_and(|c| c.state == State::Blocked))
}
fn apply_removal(
    tx: &Transaction<'_>,
    node: &iroh::EndpointId,
    fleet: &FleetRecord,
    signer: &str,
    subject: &str,
    now: f64,
) -> Result<Applied, &'static str> {
    if tombstoned(tx, subject)? {
        return Err("the computer was already removed");
    }
    let founder_ok = founder_may_remove(tx, fleet, signer)?;
    let leaving = signer == subject;
    if !leaving
        && !founder_ok
        && !find_computer(tx, signer)?.is_some_and(|c| c.state == State::Accepted)
    {
        return Err("the signer is not accepted here");
    }
    if !leaving && subject == node.to_string() {
        let inviter: Option<String> = tx
            .query_row("SELECT invited_by FROM local WHERE one = 1", [], |r| {
                r.get(0)
            })
            .map_err(|_| READ)?;
        if !founder_ok && inviter.as_deref() != Some(signer) {
            return Err(REMOVE_AUTH);
        }
        clear_fleet(tx)?;
        return Ok(Applied::LeftFleet);
    }
    if let Some(computer) = find_computer(tx, subject)? {
        if !leaving && !founder_ok && computer.invited_by.as_deref() != Some(signer) {
            return Err(REMOVE_AUTH);
        }
        delete_computer(tx, subject)?;
        store_tombstone(tx, subject, computer.name.as_deref(), signer, now)?;
        return Ok(Applied::Removed(fleet::public_key(subject).ok_or(READ)?));
    }
    if !leaving && founder_ok {
        store_tombstone(tx, subject, None, signer, now)?;
        return Ok(Applied::Removed(fleet::public_key(subject).ok_or(READ)?));
    }
    let from_signer: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM held WHERE signer = ?1",
            [signer],
            |r| r.get(0),
        )
        .map_err(|_| READ)?;
    if u64::try_from(from_signer).map_err(|_| READ)? >= HELD_PER_SIGNER {
        return Err("too many held removals from that computer");
    }
    let total: i64 = tx
        .query_row("SELECT COUNT(*) FROM held", [], |r| r.get(0))
        .map_err(|_| READ)?;
    if u64::try_from(total).map_err(|_| READ)? >= HELD_MAX {
        return Err("too many held removals");
    }
    tx.execute(
        "INSERT INTO held VALUES (?1, ?2, ?3)",
        params![signer, subject, now],
    )
    .map_err(|_| WRITE)?;
    Ok(Applied::Held)
}
fn delete_computer(tx: &Transaction<'_>, key: &str) -> Result<(), &'static str> {
    tx.execute("DELETE FROM computers WHERE key = ?1", [key])
        .map_err(|_| WRITE)?;
    tx.execute("DELETE FROM computer_records WHERE key = ?1", [key])
        .map_err(|_| WRITE)?;
    tx.execute("DELETE FROM announcements WHERE key = ?1", [key])
        .map_err(|_| WRITE)?;
    participants::forget(tx, key)?;
    link_asks::forget(tx, key)
}
fn next_founder_record(
    conn: &Connection,
    key: &iroh::SecretKey,
    by: u64,
    change: impl FnOnce(&mut fleet::FleetBody) -> Result<(), &'static str>,
) -> Result<FleetRecord, &'static str> {
    let current = load_fleet(conn)?.ok_or("not in a fleet")?;
    if key.public().to_string() != current.body.founder {
        return Err(NOT_THE_FOUNDER);
    }
    let mut body = current.body.clone();
    // The founder the recovery key replaced signed these, maybe with a stolen key: a new founder
    // agrees to each itself or not at all.
    if current.signer == fleet::Signer::Recovery {
        body.links.clear();
    }
    change(&mut body)?;
    body.version = body.version.checked_add(by).ok_or(WRITE)?;
    let record = fleet::sign(body, fleet::Signer::Founder, key);
    fleet::accept(Some(&current), &record)?;
    check_record_relays(conn, &record, false)?;
    Ok(record)
}

fn relay_out_hash(out: &[String], epoch: u64, record: u64) -> Result<String, &'static str> {
    use sha2::{Digest, Sha256};
    let bytes = if out.is_empty() {
        serde_json::to_vec(out)
    } else {
        serde_json::to_vec(&(out, epoch, record))
    }
    .map_err(|_| WRITE)?;
    Ok(data_encoding::HEXLOWER.encode(&Sha256::digest(bytes)))
}

/// Counts what was kept since the recovery as not answered yet, where the relay goes by it from now on:
/// until then it refused whatever the new founder signed. Of what was kept under an earlier recovery
/// that the relay missed too, only this founder's own, as another founder of then may be a thief. A
/// relay that refuses the record answers as one that already has it, so only `taken` settles the epoch.
fn ask_again_since_recovery(
    conn: &Connection,
    relay: &str,
    record: &FleetRecord,
    taken: bool,
) -> Result<(), &'static str> {
    let epoch = stored_epoch(record);
    conn.execute(
        "UPDATE relay_outbox SET answered = 0 WHERE relay = ?1 AND answered = 1
         AND seq IN (SELECT m.seq FROM membership_records m JOIN fleet_records f ON f.seq = m.under
             WHERE f.epoch > COALESCE((SELECT e.epoch FROM relay_epochs e WHERE e.relay = ?1), 0) AND (f.epoch = ?2 OR m.signer = ?3))",
        params![relay, epoch, record.body.founder],
    )
    .map_err(|_| WRITE)?;
    if taken {
        conn.execute(
            "INSERT INTO relay_epochs (relay, epoch) VALUES (?1, ?2) ON CONFLICT(relay) DO UPDATE SET epoch = excluded.epoch",
            params![relay, epoch],
        )
        .map_err(|_| WRITE)?;
    }
    Ok(())
}

/// Drops how far a relay's turns have come and which epoch it took.
fn forget_answers(conn: &Connection, relay: &str) -> Result<(), &'static str> {
    for table in ["relay_turns", "relay_epochs"] {
        conn.execute(&format!("DELETE FROM {table} WHERE relay = ?1"), [relay])
            .map_err(|_| WRITE)?;
    }
    Ok(())
}

fn write_fleet_record(conn: &Connection, record: &FleetRecord) -> Result<(), &'static str> {
    let old = load_fleet(conn)?.ok_or(READ)?;
    let was_founder = is_founder_store(conn)?;
    let network = network_store(conn)?;
    if !network {
        // Radio before this one kept no personal record until a member's change named it.
        keep_personal_record(conn)?;
    }
    let text = serde_json::to_string(record).map_err(|_| WRITE)?;
    conn.execute("UPDATE fleet SET record = ?1 WHERE one = 1", [text])
        .map_err(|_| WRITE)?;
    if network {
        keep_fleet_record(conn, record)?;
    } else {
        keep_personal_record(conn)?;
    }
    linked::drop_unlinked(conn, record)?;
    link_asks::drop_stale(conn, record)?;
    if is_founder_store(conn)? {
        // Across a recovery, a relay may have dropped the list for a founder in between.
        if !was_founder || old.body.epoch != record.body.epoch {
            conn.execute("UPDATE relay_out SET sent = ''", [])
                .map_err(|_| WRITE)?;
        }
        for relay in &old.body.relays {
            if !record.body.relays.contains(relay) {
                conn.execute("DELETE FROM relay_outbox WHERE relay = ?1", [relay])
                    .map_err(|_| WRITE)?;
                conn.execute("DELETE FROM relay_push WHERE relay = ?1", [relay])
                    .map_err(|_| WRITE)?;
                forget_answers(conn, relay)?;
                conn.execute("DELETE FROM relay_out WHERE relay = ?1", [relay])
                    .map_err(|_| WRITE)?;
            }
        }
        for relay in &record.body.relays {
            let existing = old.body.relays.contains(relay);
            // The founder registers a relay with the record that adds it. A recovery may name one
            // this store hadn't heard of, and nobody has sent it there.
            let due = existing || record.signer == fleet::Signer::Recovery;
            conn.execute("INSERT INTO relay_push (relay, record_due) VALUES (?1, ?2) ON CONFLICT(relay) DO UPDATE SET record_due = excluded.record_due, next_at = 0", params![relay, due]).map_err(|_| WRITE)?;
            if !existing || !was_founder {
                conn.execute("INSERT OR IGNORE INTO relay_outbox (relay, seq) SELECT ?1, seq FROM membership_records WHERE held = 0", [relay]).map_err(|_| WRITE)?;
            }
        }
    }
    Ok(())
}

/// Keeps the personal network's current record beside the ones before it, once.
fn keep_personal_record(conn: &Connection) -> Result<(), &'static str> {
    conn.execute(
        "INSERT OR IGNORE INTO fleet_records (epoch, version, record) SELECT json_extract(record, '$.body.epoch'), json_extract(record, '$.body.version'), record FROM fleet",
        [],
    )
    .map(drop)
    .map_err(|_| WRITE)
}

fn keep_fleet_record(conn: &Connection, record: &FleetRecord) -> Result<(), &'static str> {
    conn.execute(
        "INSERT INTO fleet_records (epoch, version, record) VALUES (?1, ?2, ?3)",
        params![
            i64::try_from(record.body.epoch).map_err(|_| WRITE)?,
            i64::try_from(record.body.version).map_err(|_| WRITE)?,
            serde_json::to_string(record).map_err(|_| WRITE)?
        ],
    )
    .map_err(|_| WRITE)?;
    Ok(())
}

/// The personal network has no admitters or moderators, and no computer joins one that names any.
fn check_no_roles(record: &FleetRecord) -> Result<(), &'static str> {
    if !record.body.admitters.is_empty() || !record.body.moderators.is_empty() {
        return Err("not a fleet record");
    }
    Ok(())
}

/// The record a newcomer to the personal network is given: the newest of this epoch that links with
/// no other network. A Radio up to v0.4.0 joins none that names a link, and a newcomer doesn't say
/// its version before it is in. It hears the newest one in its first catch-up rounds. With none such,
/// as after a recovery that found a link, it is `current`: one of an earlier epoch would name a
/// founder that was replaced.
fn newcomers_record(conn: &Connection, current: FleetRecord) -> Result<FleetRecord, &'static str> {
    if current.body.links.is_empty() {
        return Ok(current);
    }
    let text: Option<String> = conn
        .query_row(
            "SELECT record FROM fleet_records WHERE epoch = ?1 AND json_array_length(record, '$.body.links') IS NOT TRUE ORDER BY version DESC LIMIT 1",
            [i64::try_from(current.body.epoch).map_err(|_| READ)?],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| READ)?;
    let Some(text) = text else {
        return Ok(current);
    };
    let record: FleetRecord = serde_json::from_str(&text).map_err(|_| READ)?;
    record.verify().map_err(|_| READ)?;
    Ok(record)
}

fn check_record_relays(
    conn: &Connection,
    record: &FleetRecord,
    new_network: bool,
) -> Result<(), &'static str> {
    // An empty store has no persisted kind; founding and joining name its kind.
    if !new_network && !network_store(conn)? && !record.body.relays.is_empty() {
        return Err("the personal network has no relays");
    }
    Ok(())
}
fn shared_mark(conn: &Connection) -> Result<bool, &'static str> {
    conn.query_row("SELECT EXISTS(SELECT 1 FROM shared_computer)", [], |row| {
        row.get(0)
    })
    .map_err(|_| READ)
}
fn network_store(conn: &Connection) -> Result<bool, &'static str> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM fleet) AND NOT EXISTS(SELECT 1 FROM networks)",
        [],
        |r| r.get(0),
    )
    .map_err(|_| READ)
}
fn is_founder_store(conn: &Connection) -> Result<bool, &'static str> {
    if !network_store(conn)? {
        return Ok(false);
    }
    let own: Option<String> = conn
        .query_row("SELECT own_key FROM local WHERE one = 1", [], |row| {
            row.get(0)
        })
        .map_err(|_| READ)?;
    Ok(own.as_deref() == Some(load_fleet(conn)?.ok_or(READ)?.body.founder.as_str()))
}
fn network_view_fits(answer: &JoinAnswer) -> Result<(), &'static str> {
    if answer.computers.len() > COMPUTERS_MAX || answer.removed.len() > REMOVED_MAX {
        return Err("the fleet is too large to join");
    }
    Ok(())
}

fn join_view(
    tx: &Transaction<'_>,
    fleet: FleetRecord,
    own: &str,
    own_name: &str,
    own_addrs: &[SocketAddr],
    key: &str,
) -> Result<JoinAnswer, &'static str> {
    let network = network_store(tx)?;
    let rooms_only = !network && shared_mark(tx)?;
    let invited_by = tx
        .query_row("SELECT invited_by FROM local WHERE one = 1", [], |r| {
            r.get(0)
        })
        .map_err(|_| READ)?;
    let mut computers = vec![Known {
        key: own.into(),
        name: own_name.into(),
        invited_by,
        addrs: own_addrs.to_vec(),
    }];
    let mut others = all_computers(tx)?;
    if network {
        others.sort_by(|a, b| a.key.cmp(&b.key));
    }
    for c in others
        .into_iter()
        .filter(|c| c.state == State::Accepted && c.key != key)
    {
        computers.push(Known {
            key: c.key,
            name: c.name.ok_or(READ)?,
            invited_by: c.invited_by,
            addrs: if network { vec![] } else { c.addrs },
        });
    }
    let removed = {
        let mut stmt = tx
            .prepare("SELECT key FROM tombstones ORDER BY key")
            .map_err(|_| READ)?;
        stmt.query_map([], |r| r.get::<_, String>(0))
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(|_| READ)?
    };
    let mut others: Vec<_> = computers.iter().skip(1).collect();
    others.sort_by(|a, b| a.key.cmp(&b.key));
    let mut records = Vec::new();
    for computer in computers.first().into_iter().chain(others) {
        if let Some(record) = load_computer_record(tx, &computer.key)? {
            if record.body.name != computer.name
                || (rooms_only && !record.body.apps.is_empty())
                || (network && (!record.body.addrs.is_empty() || !record.body.apps.is_empty()))
            {
                continue;
            }
            let size = serde_json::to_vec(&record).map_err(|_| READ)?.len();
            records.push((record, size));
        }
    }
    let records = select_records(records);
    Ok(JoinAnswer {
        chunks: 0,
        fleet,
        computers,
        removed,
        records,
    })
}

fn clear_fleet(tx: &Transaction<'_>) -> Result<(), &'static str> {
    // A personal network's rooms stay when its row goes, so the keys that may bring it back stay too.
    if !network_store(tx)?
        && let Some(record) = load_fleet(tx)?
    {
        keep_left(tx, &LeftPersonal::of(&record))?;
    }
    // A removed computer keeps its rooms, so it keeps what was hidden in them.
    tx.execute_batch("DELETE FROM work_together; DELETE FROM participant_records; DELETE FROM join_names; DELETE FROM join_requests; DELETE FROM announcements; DELETE FROM computer_records; DELETE FROM local; DELETE FROM computers; DELETE FROM tombstones; DELETE FROM held;").map_err(|_| WRITE)?;
    drop_discarded_holds(tx)?;
    tx.execute_batch("DELETE FROM out_notice; DELETE FROM relay_outbox; DELETE FROM relay_push; DELETE FROM relay_turns; DELETE FROM relay_epochs; DELETE FROM relay_out; DELETE FROM membership_records; DELETE FROM fleet_records; DELETE FROM records; DELETE FROM codes; DELETE FROM linked_networks; DELETE FROM linked_members; DELETE FROM linked_names; DELETE FROM link_asks; DELETE FROM open_link_asks; DELETE FROM fleet; DELETE FROM networks WHERE scope = 'personal';").map_err(|_| WRITE)
}

fn resolve(conn: &Connection, target: &str) -> Result<Computer, &'static str> {
    if target.len() == 64 {
        fleet::public_key(target).ok_or("not a computer")?;
        if let Some(computer) = find_computer(conn, target)? {
            return Ok(computer);
        }
        return Err(if tombstoned(conn, target)? {
            "the computer was removed"
        } else {
            "no such computer"
        });
    }
    if !wire::member_name(target) {
        return Err("not a computer");
    }
    conn.query_row(
        &format!("{} WHERE name = ?1", computer_select()),
        [target],
        computer_row,
    )
    .optional()
    .map_err(|_| READ)?
    .ok_or("no such computer")
}

/// Whether this computer asked to join the network here and that ask is still kept.
fn asked_to_join(conn: &Connection, key: &str) -> Result<bool, &'static str> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM join_requests WHERE key = ?1)",
        [key],
        |r| r.get(0),
    )
    .map_err(|_| READ)
}

fn name_taken(conn: &Connection, name: &str, key: &str) -> Result<bool, &'static str> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM computers WHERE name = ?1 AND key != ?2)",
        params![name, key],
        |r| r.get(0),
    )
    .map_err(|_| READ)
}
fn introductions(conn: &Connection, signer: &str, now: f64) -> Result<i64, &'static str> {
    conn.prepare_cached(
        "SELECT COUNT(*) FROM records WHERE signer = ?1 AND kind = 'introduction' AND at > ?2",
    )
    .and_then(|mut stmt| stmt.query_row(params![signer, now - DAY], |r| r.get(0)))
    .map_err(|_| READ)
}
fn introductions_since(conn: &Connection, signer: &str, since: f64) -> Result<i64, &'static str> {
    conn.query_row(
        "SELECT COUNT(*) FROM records WHERE signer = ?1 AND kind = 'introduction' AND at > ?2",
        params![signer, since],
        |r| r.get(0),
    )
    .map_err(|_| READ)
}

/// Stores a join answer's computers and removed keys. An answer can name thousands, so the
/// records behind the holds they settle are dropped once, after the last of them.
fn store_members(
    tx: &Transaction<'_>,
    answer: &JoinAnswer,
    inviter: &str,
    now: f64,
) -> Result<(), &'static str> {
    let network = network_store(tx)?;
    for known in &answer.computers {
        let mut known = known.clone();
        if network {
            known.name = wire::short_name(&known.key);
        }
        insert_computer_row(tx, &known, State::Accepted, now)?;
    }
    for key in &answer.removed {
        store_tombstone_row(tx, key, None, inviter, now)?;
    }
    drop_discarded_holds(tx)
}
fn insert_computer(
    conn: &Connection,
    known: &Known,
    state: State,
    now: f64,
) -> Result<(), &'static str> {
    insert_computer_row(conn, known, state, now)?;
    drop_discarded_holds(conn)
}
/// The caller runs `drop_discarded_holds` after its last row.
fn insert_computer_row(
    conn: &Connection,
    known: &Known,
    state: State,
    now: f64,
) -> Result<(), &'static str> {
    execute_cached(
        conn,
        "INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added) VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6)",
        params![
            known.key,
            known.name,
            state.as_str(),
            known.invited_by,
            serde_json::to_string(&known.addrs).map_err(|_| WRITE)?,
            now
        ],
    )?;
    execute_cached(conn, "DELETE FROM held WHERE subject = ?1", [&known.key])
}
fn store_tombstone(
    tx: &Transaction<'_>,
    key: &str,
    name: Option<&str>,
    signer: &str,
    now: f64,
) -> Result<(), &'static str> {
    store_tombstone_row(tx, key, name, signer, now)?;
    drop_discarded_holds(tx)
}
/// The caller runs `drop_discarded_holds` after its last row.
fn store_tombstone_row(
    tx: &Transaction<'_>,
    key: &str,
    name: Option<&str>,
    signer: &str,
    now: f64,
) -> Result<(), &'static str> {
    execute_cached(
        tx,
        "INSERT OR IGNORE INTO tombstones VALUES (?1, ?2, ?3, ?4)",
        params![key, name, signer, now],
    )?;
    execute_cached(tx, "DELETE FROM join_requests WHERE key = ?1", [key])?;
    execute_cached(tx, "DELETE FROM join_names WHERE key = ?1", [key])?;
    execute_cached(tx, "DELETE FROM held WHERE subject = ?1", [key])
}
/// Runs a write whose prepared statement the connection keeps for the next row.
fn execute_cached(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<(), &'static str> {
    conn.prepare_cached(sql)
        .and_then(|mut stmt| stmt.execute(params))
        .map_err(|_| WRITE)?;
    Ok(())
}
fn drop_discarded_holds(tx: &Connection) -> Result<(), &'static str> {
    tx.execute(
        "DELETE FROM relay_outbox WHERE seq IN (SELECT seq FROM membership_records WHERE held = 1 AND NOT EXISTS (SELECT 1 FROM held h WHERE h.signer = membership_records.signer AND h.subject = membership_records.subject))",
        [],
    ).map_err(|_| WRITE)?;
    tx.execute(
        "DELETE FROM membership_records WHERE held = 1 AND NOT EXISTS (SELECT 1 FROM held h WHERE h.signer = membership_records.signer AND h.subject = membership_records.subject)",
        [],
    ).map_err(|_| WRITE)?;
    Ok(())
}
fn take_counter(tx: &Transaction<'_>) -> Result<u64, &'static str> {
    let counter: i64 = tx
        .query_row("SELECT next_counter FROM local WHERE one = 1", [], |r| {
            r.get(0)
        })
        .map_err(|_| READ)?;
    let next = counter.checked_add(1).ok_or(WRITE)?;
    tx.execute("UPDATE local SET next_counter = ?1 WHERE one = 1", [next])
        .map_err(|_| WRITE)?;
    u64::try_from(counter).map_err(|_| READ)
}
/// Marks a held removal as applied before its hold is dropped, so its signed form stays.
fn keep_winning_hold(
    tx: &Transaction<'_>,
    subject: &str,
    signer: &str,
) -> Result<(), &'static str> {
    tx.execute(
        "UPDATE membership_records SET held = 0, under = (SELECT seq FROM fleet_records ORDER BY seq DESC LIMIT 1) WHERE kind = 'removal' AND subject = ?1 AND signer = ?2 AND held = 1",
        params![subject, signer],
    )
    .map_err(|_| WRITE)?;
    Ok(())
}
fn keep_record(
    tx: &Transaction<'_>,
    record: &SignedRecord,
    held: bool,
) -> Result<(), &'static str> {
    if !network_store(tx)? {
        // A personal store may not hold its first record yet, for the record below to name.
        keep_personal_record(tx)?;
        // A computer that left and joined again starts its counter over. What it signs now
        // matters more than a kept record with the same counter, and must not fail on it.
        tx.execute(
            "DELETE FROM membership_records WHERE signer = ?1 AND counter = ?2",
            params![
                record.signer(),
                i64::try_from(record.counter()).map_err(|_| WRITE)?
            ],
        )
        .map_err(|_| WRITE)?;
    }
    let (subject, kind) = match &record.body {
        RecordBody::Introduction { newcomer, .. } => (newcomer, "introduction"),
        RecordBody::Removal { subject, .. } => (subject, "removal"),
    };
    tx.execute(
        "INSERT INTO membership_records (signer, counter, subject, kind, held, record, under) VALUES (?1, ?2, ?3, ?4, ?5, ?6, (SELECT seq FROM fleet_records ORDER BY seq DESC LIMIT 1))",
        params![record.signer(), i64::try_from(record.counter()).map_err(|_| WRITE)?, subject, kind, held, serde_json::to_string(record).map_err(|_| WRITE)?],
    ).map_err(|_| WRITE)?;
    let seq = tx.last_insert_rowid();
    if !held && is_founder_store(tx)? {
        let fleet = load_fleet(tx)?.ok_or(READ)?;
        for relay in &fleet.body.relays {
            tx.execute(
                "INSERT OR IGNORE INTO relay_outbox (relay, seq) VALUES (?1, ?2)",
                params![relay, seq],
            )
            .map_err(|_| WRITE)?;
            tx.execute(
                "INSERT OR IGNORE INTO relay_push (relay, record_due) VALUES (?1, 0)",
                [relay],
            )
            .map_err(|_| WRITE)?;
            tx.execute(
                "UPDATE relay_push SET next_at = 0 WHERE relay = ?1",
                [relay],
            )
            .map_err(|_| WRITE)?;
        }
    }
    Ok(())
}

fn seen(
    tx: &Transaction<'_>,
    signer: &str,
    counter: u64,
    kind: &str,
    now: f64,
) -> Result<(), &'static str> {
    tx.execute(
        "INSERT INTO records VALUES (?1, ?2, ?3, ?4)",
        params![
            signer,
            i64::try_from(counter).map_err(|_| WRITE)?,
            kind,
            now
        ],
    )
    .map_err(|_| WRITE)?;
    Ok(())
}

fn list_codes(conn: &Connection, now: f64) -> Result<Vec<CodeRow>, &'static str> {
    let mut stmt = conn.prepare(
        "SELECT id, name, created, expires_at, uses FROM codes WHERE expires_at > ?1 ORDER BY created, id",
    ).map_err(|_| READ)?;
    stmt.query_map([now], code_row)
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| READ)
}

fn code_row(row: &Row<'_>) -> rusqlite::Result<CodeRow> {
    Ok(CodeRow {
        id: row.get(0)?,
        name: row.get(1)?,
        created: row.get(2)?,
        expires_at: row.get(3)?,
        uses: row.get(4)?,
    })
}

fn drop_expired(conn: &Connection, now: f64) -> Result<(), &'static str> {
    conn.execute("DELETE FROM codes WHERE expires_at <= ?1", [now])
        .map(|_| ())
        .map_err(|_| WRITE)
}

fn same(a: &[u8], b: &[u8]) -> bool {
    let mut difference = 0;
    for index in 0..32 {
        difference |= a[index] ^ b[index];
    }
    difference == 0
}

/// Whether opening the existing store at `path` would migrate it, read without migrating it.
pub fn store_is_older(path: &Path) -> Result<bool, &'static str> {
    Ok(stored_version(path)? < SCHEMA_VERSION)
}

/// Reads the schema version of an existing store at `path`, without creating or migrating it.
pub fn stored_version(path: &Path) -> Result<i64, &'static str> {
    let folder = path
        .parent()
        .ok_or(OPEN)?
        .canonicalize()
        .map_err(|_| OPEN)?;
    let conn = Connection::open_with_flags(
        folder.join(path.file_name().ok_or(OPEN)?),
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| OPEN)?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(|_| READ)?;
    conn.pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|_| READ)
}

fn migrate(conn: &mut Connection) -> Result<(), &'static str> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| WRITE)?;
    let version: i64 = tx
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|_| READ)?;
    match version {
        0 => {
            tx.execute_batch(SCHEMA_1).map_err(|_| WRITE)?;
            tx.execute_batch(SCHEMA_2).map_err(|_| WRITE)?;
            tx.execute_batch(SCHEMA_3).map_err(|_| WRITE)?;
        }
        1 => {
            tx.execute_batch(SCHEMA_2).map_err(|_| WRITE)?;
            tx.execute(
                "INSERT INTO local SELECT 1, 1, NULL WHERE EXISTS (SELECT 1 FROM fleet)",
                [],
            )
            .map_err(|_| WRITE)?;
            tx.execute_batch(SCHEMA_3).map_err(|_| WRITE)?;
        }
        2 => tx.execute_batch(SCHEMA_3).map_err(|_| WRITE)?,
        3..=42 => {}
        SCHEMA_VERSION => return Ok(()),
        value if value > SCHEMA_VERSION => return Err("fleet.db is newer than this build"),
        _ => return Err(READ),
    }
    if version < 4 {
        tx.execute_batch(SCHEMA_4).map_err(|_| WRITE)?;
    }
    if version < 5 {
        tx.execute_batch(SCHEMA_5).map_err(|_| WRITE)?;
    }
    if version < 6 {
        tx.execute_batch(SCHEMA_6).map_err(|_| WRITE)?;
    }
    if version < 7 {
        tx.execute_batch(SCHEMA_7).map_err(|_| WRITE)?;
    }
    if version < 8 {
        tx.execute_batch(SCHEMA_8).map_err(|_| WRITE)?;
        if let Some(fleet) = load_fleet(&tx)? {
            insert_network(&tx, &fleet.body.id, &fleet.body.name, Scope::Personal)?;
        }
    }
    if version < 9 {
        tx.execute_batch(SCHEMA_9).map_err(|_| WRITE)?;
    }
    if version < 10 {
        tx.execute_batch(SCHEMA_10).map_err(|_| WRITE)?;
    }
    if version < 11 {
        tx.execute_batch(SCHEMA_11).map_err(|_| WRITE)?;
    }
    if version < 12 {
        tx.execute_batch(SCHEMA_12).map_err(|_| WRITE)?;
    }
    if version < 14 {
        tx.execute_batch(SCHEMA_14).map_err(|_| WRITE)?;
    }
    if version < 13 {
        tx.execute_batch(SCHEMA_13).map_err(|_| WRITE)?;
        if is_founder_store(&tx)? {
            let record = load_fleet(&tx)?.ok_or(READ)?;
            for relay in &record.body.relays {
                tx.execute(
                    "INSERT INTO relay_push (relay, record_due) VALUES (?1, 1)",
                    [relay],
                )
                .map_err(|_| WRITE)?;
                tx.execute("INSERT INTO relay_outbox (relay, seq) SELECT ?1, seq FROM membership_records WHERE held = 0", [relay]).map_err(|_| WRITE)?;
            }
        }
    }
    if version < 15 {
        tx.execute_batch(SCHEMA_15).map_err(|_| WRITE)?;
    }
    if version < 16 {
        tx.execute_batch(SCHEMA_16).map_err(|_| WRITE)?;
    }
    if version < 17 {
        tx.execute_batch(SCHEMA_17).map_err(|_| WRITE)?;
    }
    if version < 18 {
        tx.execute_batch(SCHEMA_18).map_err(|_| WRITE)?;
    }
    if version < 19 {
        tx.execute_batch(SCHEMA_19).map_err(|_| WRITE)?;
    }
    if version < 20 {
        tx.execute_batch(SCHEMA_20).map_err(|_| WRITE)?;
    }
    if version < 21 {
        tx.execute_batch(SCHEMA_21).map_err(|_| WRITE)?;
    }
    if version < 22 {
        tx.execute_batch(SCHEMA_22).map_err(|_| WRITE)?;
    }
    if version < 23 {
        tx.execute_batch(SCHEMA_23).map_err(|_| WRITE)?;
    }
    if version < 24 {
        tx.execute_batch(SCHEMA_24).map_err(|_| WRITE)?;
    }
    if version < 25 {
        tx.execute_batch(SCHEMA_25).map_err(|_| WRITE)?;
    }
    if version < 26 {
        tx.execute_batch(SCHEMA_26).map_err(|_| WRITE)?;
    }
    if version < 27 {
        tx.execute_batch(SCHEMA_27).map_err(|_| WRITE)?;
    }
    if version < 28 {
        tx.execute_batch(SCHEMA_28).map_err(|_| WRITE)?;
    }
    if version < 29 {
        tx.execute_batch(SCHEMA_29).map_err(|_| WRITE)?;
    }
    if version < 30 {
        tx.execute_batch(SCHEMA_30).map_err(|_| WRITE)?;
    }
    if version < 31 {
        tx.execute_batch(participants::SCHEMA_31)
            .map_err(|_| WRITE)?;
    }
    if version < 32 {
        tx.execute_batch(participants::SCHEMA_32)
            .map_err(|_| WRITE)?;
    }
    if version < 33 {
        tx.execute_batch(SCHEMA_33).map_err(|_| WRITE)?;
    }
    if version < 34 {
        tx.execute_batch(SCHEMA_34).map_err(|_| WRITE)?;
    }
    if version < 35 {
        tx.execute_batch(link_asks::SCHEMA_35).map_err(|_| WRITE)?;
    }
    if version < 36 && network_store(&tx)? {
        tx.execute_batch(NAMES_FROM_KEYS_36).map_err(|_| WRITE)?;
    }
    if version < 37 {
        tx.execute_batch(participants::SCHEMA_37)
            .map_err(|_| WRITE)?;
    }
    if version < 38 {
        tx.execute_batch(link_marks::SCHEMA_38).map_err(|_| WRITE)?;
    }
    if version < 39 {
        tx.execute_batch(linked_members::SCHEMA_39)
            .map_err(|_| WRITE)?;
    }
    if version < 40 {
        tx.execute_batch(unsaid_scopes::SCHEMA_40)
            .map_err(|_| WRITE)?;
    }
    if version < 41 {
        tx.execute_batch(SCHEMA_41).map_err(|_| WRITE)?;
    }
    if version < 42 {
        tx.execute_batch(SCHEMA_42).map_err(|_| WRITE)?;
    }
    if version < 43 {
        tx.execute_batch(linked_names::SCHEMA_43)
            .map_err(|_| WRITE)?;
    }
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)
        .map_err(|_| WRITE)?;
    tx.commit().map_err(|_| WRITE)
}

#[cfg(test)]
mod tests {
    include!("fleet_db_tests.rs");

    mod history_tests {
        include!("fleet_db_history_tests.rs");
    }

    mod catch_up_tests {
        include!("fleet_db_catch_up_tests.rs");
    }

    mod relay_out_tests {
        include!("fleet_db_relay_out_tests.rs");
    }

    mod moderation_tests {
        include!("fleet_db_moderation_tests.rs");
    }

    mod blocks_tests {
        include!("fleet_db_blocks_tests.rs");
    }

    mod linked_tests {
        include!("fleet_db_linked_tests.rs");
    }

    mod linked_member_tests {
        include!("fleet_db_linked_member_tests.rs");
    }

    mod linked_name_tests {
        include!("fleet_db_linked_name_tests.rs");
    }

    mod link_mark_tests {
        include!("fleet_db_link_mark_tests.rs");
    }

    mod link_ask_tests {
        include!("fleet_db_link_ask_tests.rs");
    }

    mod participant_tests {
        include!("fleet_db_participant_tests.rs");
    }

    mod join_name_tests {
        include!("fleet_db_join_name_tests.rs");
    }

    mod short_name_tests {
        include!("fleet_db_short_name_tests.rs");
    }

    mod personal_record_tests {
        include!("fleet_db_personal_record_tests.rs");
    }
}

#[cfg(test)]
#[path = "fleet_db_network_rule_tests.rs"]
mod network_rule_tests;

fn delivery_folder_row(row: &Row<'_>) -> rusqlite::Result<DeliveryFolder> {
    Ok(DeliveryFolder {
        path: PathBuf::from(row.get::<_, String>(0)?),
        dev: row.get::<_, i64>(1)? as u64,
        ino: row.get::<_, i64>(2)? as u64,
        personal_only: row.get(3)?,
    })
}
