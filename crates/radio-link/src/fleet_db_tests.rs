use super::*;
use crate::admit::Admission;
use crate::computer_record::{
    self, APPS_MAX, ComputerBody, ComputerRecord, ROLES_MAX, SECTION_MAX, SHARED_ROLE,
};
use crate::topic::{self, Received, TOPIC_MESSAGE_MAX, TopicMessage};
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    sync::{
        Arc, Barrier,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(std::env::temp_dir().join(format!(
            "radio-fleet-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )))
    }
    fn path(&self) -> PathBuf {
        self.0.join(DB_FILE)
    }
    fn link(&self) -> PathBuf {
        self.0.join("link")
    }
    fn open(&self) -> FleetDb {
        FleetDb::open(&self.path()).unwrap()
    }
    fn found(&self) -> (FleetDb, iroh::SecretKey) {
        let mut db = self.open();
        let node = iroh::SecretKey::generate();
        db.found(&node, "garden", &self.link()).unwrap();
        (db, node)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().mode() & 0o777
}
fn mint(db: &mut FleetDb, node: &iroh::SecretKey, now: f64) -> (JoinCode, CodeRow) {
    db.create_code(node, None, None, Hints::default(), now)
        .unwrap()
}

#[test]
fn opens_private_schema_and_reopens_data() {
    let temp = Temp::new();
    let (db, _) = temp.found();
    assert_eq!(mode(&temp.0), 0o700);
    assert_eq!(mode(&temp.path()), 0o600);
    assert_eq!(
        db.conn
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
    let record = db.fleet().unwrap();
    drop(db);
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o644)).unwrap();
    fs::set_permissions(&temp.0, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(temp.open().fleet().unwrap(), record);
    assert_eq!(mode(&temp.path()), 0o600);
    assert_eq!(mode(&temp.0), 0o700);
}
#[test]
fn refuses_newer_and_negative_schema_versions() {
    for version in [SCHEMA_VERSION + 1, -1] {
        let temp = Temp::new();
        let db = temp.open();
        db.conn
            .pragma_update(None, "user_version", version)
            .unwrap();
        drop(db);
        assert_eq!(
            FleetDb::open(&temp.path()).err(),
            Some(if version > SCHEMA_VERSION {
                "fleet.db is newer than this build"
            } else {
                "fleet.db could not be read"
            })
        );
    }
}
#[test]
fn refuses_symlink_file_and_folder() {
    let temp = Temp::new();
    fs::create_dir_all(&temp.0).unwrap();
    fs::write(temp.0.join("target"), []).unwrap();
    symlink(temp.0.join("target"), temp.path()).unwrap();
    assert_eq!(
        FleetDb::open(&temp.path()).err(),
        Some("fleet.db could not be opened")
    );
    fs::remove_file(temp.path()).unwrap();
    let alias = temp.0.join("alias");
    symlink(&temp.0, &alias).unwrap();
    assert_eq!(
        FleetDb::open(&alias.join(DB_FILE)).err(),
        Some("the fleet folder is not usable")
    );
}
#[test]
fn founding_writes_one_private_recovery_key() {
    let temp = Temp::new();
    let mut db = temp.open();
    let node = iroh::SecretKey::generate();
    let (record, path) = db.found(&node, "garden", &temp.link()).unwrap();
    assert_eq!(path, temp.link().join(RECOVERY_FILE));
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(&temp.link()), 0o700);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        let mut bytes = [0u8; 128];
        // SAFETY: both strings are NUL-terminated and bytes spans its advertised length.
        let length = unsafe {
            libc::getxattr(
                path.as_ptr(),
                c"com.apple.metadata:com_apple_backup_excludeItem".as_ptr(),
                bytes.as_mut_ptr().cast(),
                bytes.len(),
                0,
                libc::XATTR_NOFOLLOW,
            )
        };
        assert!(length > 0, "recovery key must be excluded from backups");
    }
    let bytes = fs::read(&path).unwrap();
    assert_eq!(bytes.len(), 65);
    assert_eq!(bytes[64], b'\n');
    let hex = std::str::from_utf8(&bytes[..64]).unwrap();
    assert!(crate::wire::hex64(hex));
    let mut secret = [0; 32];
    for (i, byte) in secret.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
    }
    assert_eq!(
        iroh::SecretKey::from_bytes(&secret).public().to_string(),
        record.body.recovery
    );
    assert_eq!(db.fleet().unwrap(), Some(record));
    assert_eq!(
        db.found(&node, "orchard", &temp.link()).err(),
        Some("already in a fleet")
    );
    assert_eq!(fs::read(path).unwrap(), bytes);
}
#[test]
fn founding_network_uses_its_id_key_and_private_store_without_an_index_row() {
    let temp = Temp::new();
    let id = "a".repeat(64);
    let path = network_store_path(&temp.path(), &id).unwrap();
    assert_eq!(path, temp.0.join("networks").join(format!("{id}.db")));
    let mut db = FleetDb::open(&path).unwrap();
    assert_eq!(mode(path.parent().unwrap()), 0o700);
    let key = iroh::SecretKey::generate();
    let recovery_path = temp.0.join("keys").join(format!("{id}.recovery.key"));
    let record = db
        .found_network(&key, &id, "birch", &recovery_path)
        .unwrap();
    assert_eq!(record.body.id, id);
    assert_eq!(record.body.founder, key.public().to_string());
    assert_eq!(record.body.name, "birch");
    record.verify().unwrap();
    assert_eq!(db.fleet().unwrap(), Some(record.clone()));
    assert_eq!(db.networks().unwrap(), vec![]);
    assert_eq!(mode(&recovery_path), 0o600);
    assert_eq!(mode(recovery_path.parent().unwrap()), 0o700);
    let bytes = fs::read(&recovery_path).unwrap();
    assert_eq!(bytes.len(), 65);
    assert_eq!(bytes[64], b'\n');
    let secret: [u8; 32] = data_encoding::HEXLOWER
        .decode(&bytes[..64])
        .unwrap()
        .try_into()
        .unwrap();
    assert_eq!(
        iroh::SecretKey::from_bytes(&secret).public().to_string(),
        record.body.recovery
    );
    assert_eq!(
        db.found_network(&key, &id, "orchard", &recovery_path).err(),
        Some("already in a fleet")
    );
    assert_eq!(fs::read(&recovery_path).unwrap(), bytes);
    assert_eq!(db.fleet().unwrap(), Some(record));
    assert!(!temp.link().join(RECOVERY_FILE).exists());
}

#[test]
fn founding_network_preserves_waiting_recovery_file_and_rolls_back_failures() {
    let temp = Temp::new();
    let mut db = temp.open();
    let key = iroh::SecretKey::generate();
    let id = "a".repeat(64);
    let path = temp.0.join("keys").join("network.recovery.key");
    key::private_folder(path.parent().unwrap()).unwrap();
    fs::write(&path, b"waiting").unwrap();
    assert_eq!(
        db.found_network(&key, &id, "birch", &path).err(),
        Some("a recovery key file is waiting to be moved")
    );
    assert_eq!(fs::read(&path).unwrap(), b"waiting");
    assert_eq!(db.fleet().unwrap(), None);
    fs::remove_file(&path).unwrap();
    db.conn.execute_batch("CREATE TRIGGER refuse_fleet BEFORE INSERT ON fleet BEGIN SELECT RAISE(ABORT, 'refuse'); END;").unwrap();
    assert_eq!(
        db.found_network(&key, &id, "birch", &path).err(),
        Some("fleet.db could not be written")
    );
    assert!(!path.exists());
    assert_eq!(db.fleet().unwrap(), None);
    assert_eq!(db.networks().unwrap(), vec![]);
}

#[test]
fn refuses_waiting_recovery_file_without_storing_fleet() {
    let temp = Temp::new();
    let mut db = temp.open();
    crate::key::private_folder(&temp.link()).unwrap();
    let path = temp.link().join(RECOVERY_FILE);
    fs::write(&path, b"waiting").unwrap();
    assert_eq!(
        db.found(&iroh::SecretKey::generate(), "garden", &temp.link())
            .err(),
        Some("a recovery key file is waiting to be moved")
    );
    assert_eq!(db.fleet().unwrap(), None);
    assert_eq!(fs::read(path).unwrap(), b"waiting");
}
#[test]
fn failed_fleet_insert_removes_only_new_recovery_file() {
    let temp = Temp::new();
    let mut db = temp.open();
    db.conn.execute_batch("CREATE TRIGGER refuse_fleet BEFORE INSERT ON fleet BEGIN SELECT RAISE(ABORT, 'refuse'); END;").unwrap();
    assert_eq!(
        db.found(&iroh::SecretKey::generate(), "garden", &temp.link())
            .err(),
        Some("fleet.db could not be written")
    );
    assert!(!temp.link().join(RECOVERY_FILE).exists());
    assert_eq!(db.fleet().unwrap(), None);
}
#[test]
fn damaged_stored_record_is_refused() {
    let temp = Temp::new();
    let (db, _) = temp.found();
    db.conn
        .execute("UPDATE fleet SET record = '{}'", [])
        .unwrap();
    assert_eq!(db.fleet(), Err("fleet.db holds a damaged fleet record"));
}
#[test]
fn validates_code_names_and_lifetimes() {
    let temp = Temp::new();
    let node = iroh::SecretKey::generate();
    let mut db = temp.open();
    assert!(!db.join_open(10.0).unwrap());
    let unowned = JoinCode::new("00".repeat(32), node.public(), Hints::default()).unwrap();
    assert_eq!(
        db.consume_code(&unowned, &node.public(), 10.0),
        Err("not a live join code")
    );
    assert_eq!(
        db.create_code(&node, None, None, Hints::default(), 10.0)
            .err(),
        Some("not in a fleet")
    );
    db.found(&node, "garden", &temp.link()).unwrap();
    let (_, row) = mint(&mut db, &node, 10.0);
    assert_eq!(row.created, 10.0);
    assert_eq!(row.expires_at, 1810.0);
    assert_eq!(row.uses, 1);
    for ttl in [59, 86401] {
        assert_eq!(
            db.create_code(&node, None, Some(ttl), Hints::default(), 10.0)
                .err(),
            Some("not a code lifetime")
        );
    }
    for ttl in [60, 86400] {
        assert_eq!(
            db.create_code(&node, None, Some(ttl), Hints::default(), 10.0)
                .unwrap()
                .1
                .expires_at,
            10.0 + ttl as f64
        );
    }
    assert_eq!(
        db.create_code(&node, Some("Garden"), None, Hints::default(), 10.0)
            .err(),
        Some("not a code name")
    );
    let (_, named) = db
        .create_code(&node, Some("orchard"), None, Hints::default(), 11.0)
        .unwrap();
    assert_eq!(named.name.as_deref(), Some("orchard"));
    assert!(db.codes(11.0).unwrap().contains(&named));
}
#[test]
fn keeps_only_hash_in_database_and_journals() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let (code, row) = mint(&mut db, &node, 10.0);
    let hash: Vec<u8> = db
        .conn
        .query_row("SELECT hash FROM codes WHERE id = ?1", [&row.id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(hash, Sha256::digest(code.secret).as_slice());
    let encoded = data_encoding::BASE64URL_NOPAD.encode(&code.secret);
    for suffix in ["", "-wal", "-shm"] {
        let path = temp.0.join(format!("{DB_FILE}{suffix}"));
        assert!(path.exists());
        let bytes = fs::read(path).unwrap();
        assert!(!bytes.windows(32).any(|w| w == code.secret));
        assert!(
            !bytes
                .windows(encoded.len())
                .any(|w| w == encoded.as_bytes())
        );
    }
}
#[test]
fn caps_live_codes_and_expiry_frees_capacity() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    db.create_code(&node, None, Some(60), Hints::default(), 10.0)
        .unwrap();
    for _ in 1..CODES_MAX {
        mint(&mut db, &node, 10.0);
    }
    assert_eq!(
        db.create_code(&node, None, None, Hints::default(), 10.0)
            .err(),
        Some("too many open join codes")
    );
    mint(&mut db, &node, 70.0);
    assert_eq!(db.codes(70.0).unwrap().len(), CODES_MAX);
}
#[test]
fn lists_in_creation_and_id_order_and_drops_expired() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let (_, late) = mint(&mut db, &node, 20.0);
    let (_, early) = mint(&mut db, &node, 10.0);
    let (_, tied) = mint(&mut db, &node, 20.0);
    let rows = db.codes(10.0).unwrap();
    assert_eq!(rows[0], early);
    assert_eq!(rows[1].id, late.id.clone().min(tied.id.clone()));
    assert_eq!(rows[2].id, late.id.max(tied.id));
    assert!(db.codes(1820.0).unwrap().is_empty());
    assert_eq!(
        db.conn
            .query_row("SELECT COUNT(*) FROM codes", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}
#[test]
fn revokes_valid_ids_and_refuses_bad_ids() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    for id in ["", "a", "FFFFFFFFFFFFFFFF", "0123456789abcdeg"] {
        assert_eq!(db.revoke_code(id, 10.0), Err("not a code id"));
    }
    assert!(!db.revoke_code("0000000000000000", 10.0).unwrap());
    let (code, row) = mint(&mut db, &node, 10.0);
    assert!(db.revoke_code(&row.id, 10.0).unwrap());
    assert!(!db.revoke_code(&row.id, 10.0).unwrap());
    assert_eq!(
        db.consume_code(&code, &node.public(), 10.0),
        Err("not a live join code")
    );
}
#[test]
fn consumes_once_and_refuses_expired_wrong_fleet_inviter_and_secret() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let (code, row) = mint(&mut db, &node, 10.0);
    let mut wrong = code.clone();
    wrong.fleet = "00".repeat(32);
    assert_eq!(
        db.consume_code(&wrong, &node.public(), 10.0),
        Err("not a live join code")
    );
    wrong = code.clone();
    wrong.inviter = iroh::SecretKey::generate().public();
    assert_eq!(
        db.consume_code(&wrong, &node.public(), 10.0),
        Err("not a live join code")
    );
    wrong = code.clone();
    wrong.secret[0] ^= 1;
    assert_eq!(
        db.consume_code(&wrong, &node.public(), 10.0),
        Err("not a live join code")
    );
    assert_eq!(db.consume_code(&code, &node.public(), 10.0).unwrap(), row);
    assert_eq!(
        db.consume_code(&code, &node.public(), 10.0),
        Err("not a live join code")
    );
    let (expired, _) = mint(&mut db, &node, 10.0);
    assert_eq!(
        db.consume_code(&expired, &node.public(), 1810.0),
        Err("not a live join code")
    );
}
#[test]
fn join_open_tracks_expiry_consumption_and_revocation() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    assert!(!db.join_open(10.0).unwrap());
    let (code, _) = mint(&mut db, &node, 10.0);
    assert!(db.join_open(10.0).unwrap());
    assert!(!db.join_open(1810.0).unwrap());
    db.consume_code(&code, &node.public(), 10.0).unwrap();
    assert!(!db.join_open(10.0).unwrap());
    let (_, row) = mint(&mut db, &node, 10.0);
    db.revoke_code(&row.id, 10.0).unwrap();
    assert!(!db.join_open(10.0).unwrap());
}
#[test]
fn multiple_use_column_decrements_without_reaching_zero() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let (code, row) = mint(&mut db, &node, 10.0);
    db.conn
        .execute("UPDATE codes SET uses = 2 WHERE id = ?1", [&row.id])
        .unwrap();
    assert_eq!(
        db.consume_code(&code, &node.public(), 10.0).unwrap().uses,
        2
    );
    assert_eq!(
        db.consume_code(&code, &node.public(), 10.0).unwrap().uses,
        1
    );
    assert!(!db.join_open(10.0).unwrap());
}
#[test]
fn two_consumers_race_fifty_codes_with_exactly_one_success_each() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    for _ in 0..50 {
        let (code, _) = mint(&mut db, &node, 10.0);
        let second = temp.open();
        let barrier = Arc::new(Barrier::new(2));
        let other_barrier = barrier.clone();
        let other_code = code.clone();
        let own = node.public();
        let worker = thread::spawn(move || {
            let mut db = second;
            other_barrier.wait();
            db.consume_code(&other_code, &own, 10.0)
        });
        barrier.wait();
        let first = db.consume_code(&code, &own, 10.0);
        let second = worker.join().unwrap();
        assert_eq!(usize::from(first.is_ok()) + usize::from(second.is_ok()), 1);
        assert_eq!(first.err().or(second.err()), Some("not a live join code"));
    }
}

#[test]
fn revoking_an_unswept_expired_code_returns_false() {
    for elapsed in [0.0, 1.0] {
        let temp = Temp::new();
        let (mut db, node) = temp.found();
        let (_, row) = mint(&mut db, &node, 10.0);
        assert!(!db.revoke_code(&row.id, row.expires_at + elapsed).unwrap());
    }
}

#[test]
fn schema_four_has_every_table_and_found_local() {
    let temp = Temp::new();
    let (db, _) = temp.found();
    assert_eq!(
        db.conn
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
    for table in [
        "fleet",
        "codes",
        "local",
        "computers",
        "tombstones",
        "held",
        "records",
        "computer_records",
        "link_addresses",
        "announcements",
    ] {
        assert_eq!(
            db.conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_schema WHERE type = 'table' AND name = ?1",
                    [table],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            1
        );
    }
    assert_eq!(
        db.conn
            .query_row("SELECT one, next_counter, invited_by FROM local", [], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })
            .unwrap(),
        (1, 1, None)
    );
}
#[test]
fn migrates_version_one_with_and_without_fleet() {
    for populated in [false, true] {
        let temp = Temp::new();
        key::private_folder(&temp.0).unwrap();
        let conn = Connection::open(temp.path()).unwrap();
        conn.execute_batch(SCHEMA_1).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        let node = iroh::SecretKey::generate();
        let record = fleet::found(&node, "garden").unwrap().0;
        if populated {
            conn.execute(
                "INSERT INTO fleet VALUES (1, ?1)",
                [serde_json::to_string(&record).unwrap()],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO codes VALUES ('0123456789abcdef', ?1, NULL, 1.0, 100.0, 1)",
                [vec![7u8; 32]],
            )
            .unwrap();
        }
        drop(conn);
        let db = temp.open();
        assert_eq!(
            db.conn
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            SCHEMA_VERSION
        );
        assert_eq!(
            db.conn
                .query_row("SELECT COUNT(*) FROM local", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            i64::from(populated)
        );
        assert_eq!(
            db.conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_schema WHERE type = 'table' AND name = ?1",
                    ["link_addresses"],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap(),
            1
        );
        if populated {
            assert_eq!(db.fleet().unwrap(), Some(record));
            assert!(db.join_open(10.0).unwrap());
            assert_eq!(
                db.conn
                    .query_row("SELECT next_counter, invited_by FROM local", [], |r| Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, Option<String>>(1)?
                    )))
                    .unwrap(),
                (1, None)
            );
        }
    }
}

fn computer(
    db: &FleetDb,
    key: &iroh::EndpointId,
    name: &str,
    state: State,
    inviter: Option<&iroh::EndpointId>,
    addrs: &[SocketAddr],
) {
    db.conn
        .execute(
            "INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added) VALUES (?1, ?2, ?3, ?4, 0, ?5, 10.0)",
            params![
                key.to_string(),
                name,
                state.as_str(),
                inviter.map(|k| k.to_string()),
                serde_json::to_string(addrs).unwrap()
            ],
        )
        .unwrap();
}
fn tombstone(db: &FleetDb, key: &iroh::EndpointId, signer: &iroh::EndpointId) {
    db.conn
        .execute(
            "INSERT INTO tombstones VALUES (?1, NULL, ?2, 10.0)",
            params![key.to_string(), signer.to_string()],
        )
        .unwrap();
}
fn addr() -> Vec<SocketAddr> {
    vec!["127.0.0.1:7000".parse().unwrap()]
}
#[test]
fn readings_standing_list_and_recipients() {
    let temp = Temp::new();
    let (db, node) = temp.found();
    let keys: Vec<_> = (0..6)
        .map(|_| iroh::SecretKey::generate().public())
        .collect();
    computer(
        &db,
        &keys[0],
        "orchard",
        State::Accepted,
        Some(&node.public()),
        &addr(),
    );
    computer(&db, &keys[1], "garden", State::Pending, None, &addr());
    computer(&db, &keys[2], "meadow", State::Blocked, None, &addr());
    computer(&db, &keys[3], "harbor", State::Accepted, None, &[]);
    tombstone(&db, &keys[4], &node.public());
    tombstone(&db, &keys[5], &keys[5]);
    for (key, expected) in keys.iter().zip([
        Standing::Accepted,
        Standing::Unknown,
        Standing::Refused,
        Standing::Accepted,
        Standing::Refused,
        Standing::Refused,
    ]) {
        assert_eq!(db.standing(key), Ok(expected));
    }
    assert_eq!(db.standing(&node.public()), Ok(Standing::Unknown));
    let list = db.computers().unwrap();
    assert_eq!(
        list[..4]
            .iter()
            .map(|c| c.name.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ["garden", "harbor", "meadow", "orchard"]
    );
    assert_eq!(
        list[..4].iter().map(|c| c.state).collect::<Vec<_>>(),
        [
            State::Pending,
            State::Accepted,
            State::Blocked,
            State::Accepted
        ]
    );
    assert!(list[4].key < list[5].key);
    for c in &list[4..] {
        assert_eq!(
            c.state,
            if c.key == keys[5].to_string() {
                State::Left
            } else {
                State::Removed
            }
        );
        assert!(!c.trusted);
        assert!(c.invited_by.is_none() && c.addrs.is_empty());
    }
    assert_eq!(
        db.recipients(&node.public()).unwrap(),
        vec![(keys[0], addr())]
    );
    assert!(db.recipients(&keys[0]).unwrap().is_empty());
}
#[test]
fn readings_admission_tracks_db_and_fails_closed() {
    let temp = Temp::new();
    let (db, node) = temp.found();
    let peer = iroh::SecretKey::generate().public();
    computer(&db, &peer, "orchard", State::Accepted, None, &addr());
    let fleet = db.fleet().unwrap().unwrap().body.id;
    let book = std::sync::Mutex::new(db);
    assert_eq!(Admission::standing(&book, &peer), Standing::Accepted);
    assert!(!Admission::join_open(&book));
    assert_eq!(Admission::fleet(&book), Some(fleet));
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    mint(&mut book.lock().unwrap(), &node, now);
    assert!(Admission::join_open(&book));
    book.lock()
        .unwrap()
        .conn
        .execute_batch("DROP TABLE computers")
        .unwrap();
    assert_eq!(Admission::standing(&book, &peer), Standing::Refused);
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _lock = book.lock().unwrap();
        panic!("poison");
    }));
    assert_eq!(Admission::standing(&book, &peer), Standing::Refused);
    assert!(!Admission::join_open(&book));
    assert_eq!(Admission::fleet(&book), None);
}

fn admit_new(
    db: &mut FleetDb,
    node: &iroh::SecretKey,
    newcomer: &iroh::SecretKey,
    name: &str,
    now: f64,
) -> (JoinAnswer, Option<SignedRecord>) {
    let (code, _) = mint(db, node, now);
    db.admit(
        node,
        "lantern",
        &addr(),
        &code,
        &newcomer.public(),
        name,
        &addr(),
        &membership::consent(
            newcomer,
            &code.fleet,
            &node.public().to_string(),
            name,
            &addr(),
        ),
        now,
    )
    .unwrap()
}
fn count(db: &FleetDb, table: &str) -> i64 {
    db.conn
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}
#[test]
fn admitting_new_keys_signs_counters_and_answers_with_accepted_view() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer_keys: Vec<_> = (0..5).map(|_| iroh::SecretKey::generate()).collect();
    let peers: Vec<_> = peer_keys.iter().map(|k| k.public()).collect();
    computer(&db, &peers[0], "orchard", State::Accepted, None, &addr());
    computer(&db, &peers[1], "meadow", State::Pending, None, &addr());
    computer(&db, &peers[2], "harbor", State::Blocked, None, &addr());
    tombstone(&db, &peers[3], &node.public());
    let (code, _) = mint(&mut db, &node, 10.0);
    let (answer, record) = db
        .admit(
            &node,
            "lantern",
            &addr(),
            &code,
            &peers[4],
            "juniper",
            &addr(),
            &membership::consent(
                &peer_keys[4],
                &code.fleet,
                &node.public().to_string(),
                "juniper",
                &addr(),
            ),
            10.0,
        )
        .unwrap();
    let record = record.unwrap();
    assert_eq!(record.verify(), Ok(()));
    assert_eq!(record.counter(), 1);
    assert_eq!(
        answer
            .computers
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["lantern", "orchard"]
    );
    assert_eq!(answer.removed, vec![peers[3].to_string()]);
    assert_eq!(answer.computers[0].addrs, addr());
    assert_eq!(db.standing(&peers[4]), Ok(Standing::Accepted));
    assert_eq!(
        find_computer(&db.conn, &peers[4].to_string())
            .unwrap()
            .unwrap()
            .invited_by,
        Some(node.public().to_string())
    );
    assert_eq!(
        db.admit(
            &node,
            "lantern",
            &addr(),
            &code,
            &peers[4],
            "juniper",
            &addr(),
            &membership::consent(
                &peer_keys[4],
                &code.fleet,
                &node.public().to_string(),
                "juniper",
                &addr()
            ),
            10.0
        )
        .err(),
        Some(NOT_LIVE)
    );
    assert_eq!(
        admit_new(&mut db, &node, &iroh::SecretKey::generate(), "garden", 11.0)
            .1
            .unwrap()
            .counter(),
        2
    );
}
#[test]
fn admitting_refusals_leave_code_live() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let blocked_secret = iroh::SecretKey::generate();
    let blocked = blocked_secret.public();
    let removed_secret = iroh::SecretKey::generate();
    let removed = removed_secret.public();
    computer(&db, &blocked, "orchard", State::Blocked, None, &addr());
    tombstone(&db, &removed, &node.public());
    let newcomer_secret = iroh::SecretKey::generate();
    let newcomer = newcomer_secret.public();
    let (code, _) = mint(&mut db, &node, 10.0);
    for (key, key_secret, name, addrs, phrase) in [
        (blocked, &blocked_secret, "garden", addr(), "not let in"),
        (removed, &removed_secret, "garden", addr(), "not let in"),
        (node.public(), &node, "garden", addr(), "not let in"),
        (
            newcomer,
            &newcomer_secret,
            "Garden",
            addr(),
            "not a computer name",
        ),
        (
            newcomer,
            &newcomer_secret,
            "lantern",
            addr(),
            "the name is taken",
        ),
        (
            newcomer,
            &newcomer_secret,
            "orchard",
            addr(),
            "the name is taken",
        ),
        (
            newcomer,
            &newcomer_secret,
            "garden",
            vec![],
            "the computer's addresses are not usable",
        ),
        (
            newcomer,
            &newcomer_secret,
            "garden",
            vec![addr()[0]; 3],
            "the computer's addresses are not usable",
        ),
        (
            newcomer,
            &newcomer_secret,
            "garden",
            vec!["0.0.0.0:7000".parse().unwrap()],
            "the computer's addresses are not usable",
        ),
    ] {
        assert_eq!(
            db.admit(
                &node,
                "lantern",
                &addr(),
                &code,
                &key,
                name,
                &addrs,
                &membership::consent(
                    key_secret,
                    &code.fleet,
                    &node.public().to_string(),
                    name,
                    &addrs
                ),
                10.0
            )
            .err(),
            Some(phrase)
        );
        assert!(db.join_open(10.0).unwrap());
        assert_eq!(count(&db, "records"), 0);
    }
    for wrong in [
        JoinCode {
            fleet: "ab".repeat(32),
            ..code.clone()
        },
        JoinCode {
            inviter: newcomer,
            ..code.clone()
        },
    ] {
        assert_eq!(
            db.admit(
                &node,
                "lantern",
                &addr(),
                &wrong,
                &newcomer,
                "garden",
                &addr(),
                &membership::consent(
                    &newcomer_secret,
                    &code.fleet,
                    &node.public().to_string(),
                    "garden",
                    &addr()
                ),
                10.0
            )
            .err(),
            Some(NOT_LIVE)
        );
    }
    assert!(
        db.admit(
            &node,
            "lantern",
            &addr(),
            &code,
            &newcomer,
            "garden",
            &addr(),
            &membership::consent(
                &newcomer_secret,
                &code.fleet,
                &node.public().to_string(),
                "garden",
                &addr()
            ),
            10.0
        )
        .is_ok()
    );
}
#[test]
fn admitting_rejoins_update_without_introductions() {
    for state in [State::Accepted, State::Pending] {
        let temp = Temp::new();
        let (mut db, node) = temp.found();
        let peer_secret = iroh::SecretKey::generate();
        let peer = peer_secret.public();
        let inviter = iroh::SecretKey::generate().public();
        computer(
            &db,
            &peer,
            "orchard",
            state,
            Some(&inviter),
            &["127.0.0.1:7001".parse().unwrap()],
        );
        assert!(
            admit_new(&mut db, &node, &peer_secret, "garden", 10.0)
                .1
                .is_none()
        );
        let c = find_computer(&db.conn, &peer.to_string()).unwrap().unwrap();
        assert_eq!(c.name.as_deref(), Some("garden"));
        assert_eq!(c.addrs, addr());
        assert_eq!(c.invited_by, Some(inviter.to_string()));
        assert_eq!(c.state, State::Accepted);
        assert_eq!(count(&db, "records"), 0);
    }
}
#[test]
fn admitting_daily_limit_rolls_back_consumption() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    for (n, name) in ["garden", "orchard", "meadow"].iter().enumerate() {
        admit_new(
            &mut db,
            &node,
            &iroh::SecretKey::generate(),
            name,
            10.0 + n as f64,
        );
    }
    let peer_secret = iroh::SecretKey::generate();
    let peer = peer_secret.public();
    let (code, _) = db
        .create_code(&node, None, Some(86400), Hints::default(), 13.0)
        .unwrap();
    assert_eq!(
        db.admit(
            &node,
            "lantern",
            &addr(),
            &code,
            &peer,
            "harbor",
            &addr(),
            &membership::consent(
                &peer_secret,
                &code.fleet,
                &node.public().to_string(),
                "harbor",
                &addr()
            ),
            13.0
        )
        .err(),
        Some("too many introductions today")
    );
    assert!(db.join_open(13.0).unwrap());
    assert!(
        db.admit(
            &node,
            "lantern",
            &addr(),
            &code,
            &peer,
            "harbor",
            &addr(),
            &membership::consent(
                &peer_secret,
                &code.fleet,
                &node.public().to_string(),
                "harbor",
                &addr()
            ),
            10.0 + DAY + 1.0
        )
        .is_ok()
    );
}

fn answer(node: &iroh::SecretKey) -> (JoinCode, JoinAnswer) {
    let fleet = fleet::found(node, "garden").unwrap().0;
    let code = JoinCode::new(fleet.body.id.clone(), node.public(), Hints::default()).unwrap();
    let answer = JoinAnswer {
        chunks: 0,
        fleet,
        computers: vec![
            Known {
                key: node.public().to_string(),
                name: "lantern".into(),
                invited_by: None,
                addrs: addr(),
            },
            Known {
                key: iroh::SecretKey::generate().public().to_string(),
                name: "orchard".into(),
                invited_by: Some(node.public().to_string()),
                addrs: vec![],
            },
        ],
        removed: vec![iroh::SecretKey::generate().public().to_string()],
        records: vec![],
    };
    (code, answer)
}
#[test]
fn joining_stores_view_and_local_inviter() {
    let temp = Temp::new();
    let mut db = temp.open();
    let inviter = iroh::SecretKey::generate();
    let node = iroh::SecretKey::generate().public();
    let (code, answer) = answer(&inviter);
    db.joined(&node, &code, &answer, 10.0).unwrap();
    assert_eq!(db.fleet().unwrap(), Some(answer.fleet.clone()));
    for known in &answer.computers {
        let c = find_computer(&db.conn, &known.key).unwrap().unwrap();
        assert_eq!(c.state, State::Accepted);
        assert!(!c.trusted);
        assert_eq!(c.addrs, known.addrs);
        assert_eq!(c.invited_by, known.invited_by);
    }
    assert!(tombstoned(&db.conn, &answer.removed[0]).unwrap());
    assert_eq!(
        db.conn
            .query_row("SELECT next_counter, invited_by FROM local", [], |r| Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?
            )))
            .unwrap(),
        (1, inviter.public().to_string())
    );
    assert_eq!(
        db.joined(&node, &code, &answer, 10.0),
        Err("already in a fleet")
    );
}
#[test]
fn joining_invalid_answers_leave_no_state() {
    let inviter = iroh::SecretKey::generate();
    let node = iroh::SecretKey::generate().public();
    let (code, base) = answer(&inviter);
    let mut invalid = vec![];
    let mut a = base.clone();
    a.fleet.signature = "00".repeat(64);
    invalid.push(a);
    let mut a = base.clone();
    a.fleet = fleet::found(&inviter, "garden").unwrap().0;
    invalid.push(a);
    let mut a = base.clone();
    a.computers = vec![a.computers[0].clone(); COMPUTERS_MAX + 1];
    invalid.push(a);
    let mut a = base.clone();
    a.removed = vec![a.removed[0].clone(); REMOVED_MAX + 1];
    invalid.push(a);
    let mut a = base.clone();
    a.computers[1].key = node.to_string();
    invalid.push(a);
    let mut a = base.clone();
    a.computers[1].key = a.computers[0].key.clone();
    invalid.push(a);
    let mut a = base.clone();
    a.computers[1].name = a.computers[0].name.clone();
    invalid.push(a);
    let mut a = base.clone();
    a.computers.remove(0);
    invalid.push(a);
    for removed in [
        "AB".repeat(32),
        "a".repeat(63),
        node.to_string(),
        base.computers[0].key.clone(),
    ] {
        let mut a = base.clone();
        a.removed = vec![removed];
        invalid.push(a);
    }
    for (field, value) in [
        ("key", serde_json::json!("AB".repeat(32))),
        ("key", serde_json::json!("a".repeat(63))),
        ("name", serde_json::json!("Garden")),
        ("invited_by", serde_json::json!("z".repeat(64))),
        (
            "addrs",
            serde_json::json!(["127.0.0.1:7000", "127.0.0.2:7000"]),
        ),
        ("addrs", serde_json::json!(["[::ffff:127.0.0.1]:7000"])),
        ("addrs", serde_json::json!(["0.0.0.0:7000"])),
        (
            "addrs",
            serde_json::json!(["127.0.0.1:7000", "[::1]:7000", "127.0.0.2:7000"]),
        ),
    ] {
        let mut a = base.clone();
        let mut known = serde_json::to_value(&a.computers[1]).unwrap();
        known[field] = value;
        a.computers[1] = serde_json::from_value(known).unwrap();
        invalid.push(a);
    }
    for a in invalid {
        let temp = Temp::new();
        let mut db = temp.open();
        assert_eq!(
            db.joined(&node, &code, &a, 10.0),
            Err("the join answer is not valid")
        );
        assert_eq!(db.fleet().unwrap(), None);
        for table in ["computers", "local", "tombstones"] {
            assert_eq!(count(&db, table), 0);
        }
    }
}

fn intro(
    db: &FleetDb,
    inviter: &iroh::SecretKey,
    key: &iroh::SecretKey,
    name: &str,
    counter: u64,
) -> SignedRecord {
    membership::sign(
        RecordBody::Introduction {
            fleet: db.fleet().unwrap().unwrap().body.id,
            inviter: inviter.public().to_string(),
            counter,
            newcomer: key.public().to_string(),
            consent: membership::consent(
                key,
                &db.fleet().unwrap().unwrap().body.id,
                &inviter.public().to_string(),
                name,
                &addr(),
            ),
            name: name.into(),
            addrs: addr(),
        },
        inviter,
    )
}
fn removal(
    db: &FleetDb,
    signer: &iroh::SecretKey,
    subject: &iroh::EndpointId,
    counter: u64,
) -> SignedRecord {
    membership::sign(
        RecordBody::Removal {
            fleet: db.fleet().unwrap().unwrap().body.id,
            signer: signer.public().to_string(),
            counter,
            subject: subject.to_string(),
        },
        signer,
    )
}
#[test]
fn applying_introductions_respects_trust_replay_and_block() {
    for trusted in [false, true] {
        let temp = Temp::new();
        let (mut db, node) = temp.found();
        let inviter = iroh::SecretKey::generate();
        let peer_secret = iroh::SecretKey::generate();
        let peer = peer_secret.public();
        computer(
            &db,
            &inviter.public(),
            "orchard",
            State::Accepted,
            None,
            &addr(),
        );
        db.conn
            .execute("UPDATE computers SET trusted = ?1", [trusted])
            .unwrap();
        let record = intro(&db, &inviter, &peer_secret, "garden", 1);
        assert_eq!(
            db.apply(&node.public(), "lantern", &record, 10.0),
            Ok(Applied::Added { pending: !trusted })
        );
        assert_eq!(
            db.standing(&peer),
            Ok(if trusted {
                Standing::Accepted
            } else {
                Standing::Unknown
            })
        );
        let c = find_computer(&db.conn, &peer.to_string()).unwrap().unwrap();
        assert_eq!(c.invited_by, Some(inviter.public().to_string()));
        assert_eq!(c.addrs, addr());
        db.conn
            .execute(
                "UPDATE computers SET state = 'blocked' WHERE key = ?1",
                [peer.to_string()],
            )
            .unwrap();
        assert_eq!(
            db.apply(&node.public(), "lantern", &record, 11.0),
            Err("the record was already seen")
        );
        assert_eq!(db.standing(&peer), Ok(Standing::Refused));
        assert_eq!(count(&db, "records"), 1);
    }
}
#[test]
fn applying_invalid_or_unauthorized_records_drops_every_write() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let inviter = iroh::SecretKey::generate();
    let peer_secret = iroh::SecretKey::generate();
    let record = intro(&db, &inviter, &peer_secret, "garden", 1);
    assert_eq!(
        db.apply(&node.public(), "lantern", &record, 10.0),
        Err("the inviter is not accepted here")
    );
    computer(
        &db,
        &inviter.public(),
        "orchard",
        State::Pending,
        None,
        &addr(),
    );
    assert_eq!(
        db.apply(&node.public(), "lantern", &record, 10.0),
        Err("the inviter is not accepted here")
    );
    db.conn
        .execute("UPDATE computers SET state = 'accepted'", [])
        .unwrap();
    let wrong_signature = membership::sign(record.body.clone(), &node);
    assert_eq!(
        db.apply(&node.public(), "lantern", &wrong_signature, 10.0),
        Err("the membership record's signature does not verify")
    );
    let own = intro(&db, &node, &peer_secret, "garden", 1);
    assert_eq!(
        db.apply(&node.public(), "lantern", &own, 10.0),
        Err("the record is this computer's own")
    );
    let mut body = record.body.clone();
    if let RecordBody::Introduction { fleet, consent, .. } = &mut body {
        *fleet = "ab".repeat(32);
        *consent = membership::consent(
            &peer_secret,
            fleet,
            &inviter.public().to_string(),
            "garden",
            &addr(),
        );
    }
    assert_eq!(
        db.apply(
            &node.public(),
            "lantern",
            &membership::sign(body, &inviter),
            10.0
        ),
        Err("the record is for another fleet")
    );
    let taken = intro(&db, &inviter, &peer_secret, "orchard", 1);
    assert_eq!(
        db.apply(&node.public(), "lantern", &taken, 10.0),
        Err("the name is taken here")
    );
    assert_eq!(count(&db, "records"), 0);
    assert_eq!(count(&db, "computers"), 1);
}
#[test]
fn applying_known_introductions_never_stores_records() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let inviter = iroh::SecretKey::generate();
    computer(
        &db,
        &inviter.public(),
        "orchard",
        State::Accepted,
        None,
        &addr(),
    );
    let removed_secret = iroh::SecretKey::generate();
    let removed = removed_secret.public();
    tombstone(&db, &removed, &node.public());
    let known_secret = iroh::SecretKey::generate();
    let known = known_secret.public();
    computer(&db, &known, "harbor", State::Blocked, None, &addr());
    for key_secret in [&node, &removed_secret, &known_secret] {
        for counter in 1..=100 {
            assert_eq!(
                db.apply(
                    &node.public(),
                    "lantern",
                    &intro(&db, &inviter, key_secret, "garden", counter),
                    10.0
                ),
                Err("the computer is already known")
            );
            assert_eq!(count(&db, "records"), 0);
        }
    }
}
#[test]
fn applying_introductions_daily_limit() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let inviter = iroh::SecretKey::generate();
    computer(
        &db,
        &inviter.public(),
        "orchard",
        State::Accepted,
        None,
        &addr(),
    );
    for (n, name) in ["garden", "meadow", "harbor"].iter().enumerate() {
        let record = intro(
            &db,
            &inviter,
            &iroh::SecretKey::generate(),
            name,
            n as u64 + 1,
        );
        assert_eq!(
            db.apply(&node.public(), "lantern", &record, 10.0),
            Ok(Applied::Added { pending: true })
        );
    }
    let record = intro(&db, &inviter, &iroh::SecretKey::generate(), "juniper", 4);
    assert_eq!(
        db.apply(&node.public(), "lantern", &record, 11.0),
        Err("too many introductions from that computer today")
    );
    assert_eq!(count(&db, "records"), 3);
    assert_eq!(
        db.apply(&node.public(), "lantern", &record, 10.0 + DAY + 1.0),
        Ok(Applied::Added { pending: true })
    );
}
#[test]
fn applying_tombstoned_removals_never_stores_records() {
    for leaving in [false, true] {
        let temp = Temp::new();
        let (mut db, node) = temp.found();
        let signer = iroh::SecretKey::generate();
        let subject = if leaving {
            signer.public()
        } else {
            iroh::SecretKey::generate().public()
        };
        computer(
            &db,
            &signer.public(),
            "orchard",
            State::Accepted,
            None,
            &addr(),
        );
        tombstone(&db, &subject, &node.public());
        for counter in 1..=100 {
            assert_eq!(
                db.apply(
                    &node.public(),
                    "lantern",
                    &removal(&db, &signer, &subject, counter),
                    10.0
                ),
                Err("the computer was already removed")
            );
            assert_eq!(count(&db, "records"), 0);
        }
    }
}
#[test]
fn applying_only_inviter_or_founder_removes_a_known_computer() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let inviter = iroh::SecretKey::generate();
    let stranger = iroh::SecretKey::generate();
    let peer = iroh::SecretKey::generate().public();
    computer(
        &db,
        &inviter.public(),
        "orchard",
        State::Accepted,
        None,
        &addr(),
    );
    computer(
        &db,
        &stranger.public(),
        "meadow",
        State::Accepted,
        None,
        &addr(),
    );
    computer(
        &db,
        &peer,
        "garden",
        State::Accepted,
        Some(&inviter.public()),
        &addr(),
    );
    assert_eq!(
        db.apply(
            &node.public(),
            "lantern",
            &removal(&db, &stranger, &peer, 1),
            10.0
        ),
        Err("only its inviter or the founding member removes a computer")
    );
    assert_eq!(db.standing(&peer), Ok(Standing::Accepted));
    assert_eq!(count(&db, "records"), 0);
    assert_eq!(
        db.apply(
            &node.public(),
            "lantern",
            &removal(&db, &inviter, &peer, 1),
            10.0
        ),
        Ok(Applied::Removed(peer))
    );
    assert_eq!(db.standing(&peer), Ok(Standing::Refused));
    let record = removal(&db, &stranger, &peer, 1);
    assert_eq!(
        db.apply(&node.public(), "lantern", &record, 10.0),
        Err("the computer was already removed")
    );
    let other = iroh::SecretKey::generate().public();
    computer(
        &db,
        &other,
        "garden",
        State::Accepted,
        Some(&stranger.public()),
        &addr(),
    );
    let founder_record = removal(&db, &node, &other, 1);
    assert_eq!(
        db.apply(
            &iroh::SecretKey::generate().public(),
            "lantern",
            &founder_record,
            10.0
        ),
        Ok(Applied::Removed(other))
    );
}
#[test]
fn a_blocked_founder_cannot_remove_computers_but_can_leave() {
    let temp = Temp::new();
    let mut db = temp.open();
    let founder = iroh::SecretKey::generate();
    let node = iroh::SecretKey::generate();
    let (code, answer) = answer(&founder);
    db.joined(&node.public(), &code, &answer, 10.0).unwrap();
    db.block(&founder.public().to_string()).unwrap();
    let inviter = iroh::SecretKey::generate().public();
    let peer = iroh::SecretKey::generate().public();
    computer(&db, &inviter, "birch", State::Accepted, None, &addr());
    computer(
        &db,
        &peer,
        "cedar",
        State::Accepted,
        Some(&inviter),
        &addr(),
    );
    let fleet = db.fleet().unwrap();
    let computers = db.computers().unwrap();
    let writes = db.conn.total_changes();
    let records = count(&db, "records");
    let tombstones = count(&db, "tombstones");
    let held = count(&db, "held");
    for subject in [peer, node.public(), iroh::SecretKey::generate().public()] {
        assert_eq!(
            db.apply(
                &node.public(),
                "garden",
                &removal(&db, &founder, &subject, 1),
                11.0
            ),
            Err("the signer is not accepted here")
        );
        assert_eq!(db.conn.total_changes(), writes);
        assert_eq!(db.fleet().unwrap(), fleet);
        assert_eq!(db.computers().unwrap(), computers);
        assert_eq!(count(&db, "records"), records);
        assert_eq!(count(&db, "tombstones"), tombstones);
        assert_eq!(count(&db, "held"), held);
    }
    assert_eq!(
        db.apply(
            &node.public(),
            "garden",
            &removal(&db, &founder, &founder.public(), 1),
            11.0
        ),
        Ok(Applied::Removed(founder.public()))
    );
    assert_eq!(
        db.computers()
            .unwrap()
            .into_iter()
            .find(|c| c.key == founder.public().to_string())
            .unwrap()
            .state,
        State::Left
    );
    assert_eq!(db.fleet().unwrap(), fleet);
}
#[test]
fn applying_held_removals_and_leaves_win_only_for_their_invitee() {
    for signer_kind in 0..3 {
        let temp = Temp::new();
        let (mut db, node) = temp.found();
        let inviter = iroh::SecretKey::generate();
        let newcomer = iroh::SecretKey::generate();
        let stranger = iroh::SecretKey::generate();
        computer(
            &db,
            &inviter.public(),
            "orchard",
            State::Accepted,
            None,
            &addr(),
        );
        computer(
            &db,
            &stranger.public(),
            "meadow",
            State::Accepted,
            None,
            &addr(),
        );
        let signer = match signer_kind {
            0 => &inviter,
            1 => &newcomer,
            _ => &stranger,
        };
        assert_eq!(
            db.apply(
                &node.public(),
                "lantern",
                &removal(&db, signer, &newcomer.public(), 1),
                10.0
            ),
            Ok(Applied::Held)
        );
        let record = intro(&db, &inviter, &newcomer, "garden", 2);
        assert_eq!(
            db.apply(&node.public(), "lantern", &record, 11.0),
            Ok(if signer_kind == 2 {
                Applied::Added { pending: true }
            } else {
                Applied::Removed(newcomer.public())
            })
        );
        assert_eq!(count(&db, "held"), 0);
        if signer_kind != 2 {
            let c = db
                .computers()
                .unwrap()
                .into_iter()
                .find(|c| c.key == newcomer.public().to_string())
                .unwrap();
            assert_eq!(
                c.state,
                if signer_kind == 1 {
                    State::Left
                } else {
                    State::Removed
                }
            );
            assert_eq!(c.name.as_deref(), Some("garden"));
        }
    }
}
#[test]
fn applying_founder_tombstones_unknown_and_unknown_signer_is_refused() {
    let temp = Temp::new();
    let (mut db, founder) = temp.found();
    let node = iroh::SecretKey::generate().public();
    let peer = iroh::SecretKey::generate().public();
    let stranger = iroh::SecretKey::generate();
    assert_eq!(
        db.apply(&node, "lantern", &removal(&db, &stranger, &peer, 1), 10.0),
        Err("the signer is not accepted here")
    );
    assert_eq!(
        db.apply(&node, "lantern", &removal(&db, &founder, &peer, 1), 10.0),
        Ok(Applied::Removed(peer))
    );
    assert_eq!(db.standing(&peer), Ok(Standing::Refused));
}
#[test]
fn applying_held_removals_are_bounded_and_errors_not_seen() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let signer = iroh::SecretKey::generate();
    computer(
        &db,
        &signer.public(),
        "orchard",
        State::Accepted,
        None,
        &addr(),
    );
    for counter in 1..=64 {
        assert_eq!(
            db.apply(
                &node.public(),
                "lantern",
                &removal(&db, &signer, &iroh::SecretKey::generate().public(), counter),
                10.0
            ),
            Ok(Applied::Held)
        );
    }
    assert_eq!(
        db.apply(
            &node.public(),
            "lantern",
            &removal(&db, &signer, &iroh::SecretKey::generate().public(), 65),
            10.0
        ),
        Err("too many held removals from that computer")
    );
    assert_eq!(count(&db, "records"), 64);
    db.conn.execute("DELETE FROM held", []).unwrap();
    for n in 0..HELD_MAX {
        db.conn
            .execute(
                "INSERT INTO held VALUES (?1, ?2, 10.0)",
                params![format!("{n:064x}"), format!("{:064x}", n + 1)],
            )
            .unwrap();
    }
    assert_eq!(
        db.apply(
            &node.public(),
            "lantern",
            &removal(&db, &signer, &iroh::SecretKey::generate().public(), 65),
            10.0
        ),
        Err("too many held removals")
    );
    assert_eq!(count(&db, "records"), 64);
}
#[test]
fn applying_leave_of_known_computer_and_tombstone_is_final() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = iroh::SecretKey::generate();
    computer(
        &db,
        &peer.public(),
        "orchard",
        State::Blocked,
        None,
        &addr(),
    );
    let record = removal(&db, &peer, &peer.public(), 1);
    assert_eq!(
        db.apply(&node.public(), "lantern", &record, 10.0),
        Ok(Applied::Removed(peer.public()))
    );
    assert_eq!(db.computers().unwrap()[0].state, State::Left);
    assert_eq!(
        db.apply(
            &node.public(),
            "lantern",
            &removal(&db, &peer, &peer.public(), 2),
            11.0
        ),
        Err("the computer was already removed")
    );
}
#[test]
fn applying_own_removal_clears_every_table_and_cannot_be_repeated() {
    let inviter = iroh::SecretKey::generate();
    let node = iroh::SecretKey::generate();
    let (code, answer) = answer(&inviter);
    let temp = Temp::new();
    let mut db = temp.open();
    db.joined(&node.public(), &code, &answer, 10.0).unwrap();
    mint(&mut db, &node, 10.0);
    let stranger = iroh::SecretKey::generate();
    computer(
        &db,
        &stranger.public(),
        "meadow",
        State::Accepted,
        None,
        &addr(),
    );
    let announced = computer_record(&db, &stranger, "meadow", 1);
    db.apply_announcement(&node.public(), &topic::announce(&announced, &stranger))
        .unwrap();
    assert_eq!(count(&db, "announcements"), 1);
    assert_eq!(
        db.apply(
            &node.public(),
            "lantern",
            &removal(&db, &stranger, &node.public(), 1),
            10.0
        ),
        Err("only its inviter or the founding member removes a computer")
    );
    let record = removal(&db, &inviter, &node.public(), 1);
    assert_eq!(
        db.apply(&node.public(), "lantern", &record, 10.0),
        Ok(Applied::LeftFleet)
    );
    for table in [
        "fleet",
        "codes",
        "computers",
        "tombstones",
        "records",
        "held",
        "local",
        "announcements",
    ] {
        assert_eq!(count(&db, table), 0);
    }
    assert_eq!(
        db.apply(&node.public(), "lantern", &record, 11.0),
        Err("not in a fleet")
    );
}

#[test]
fn local_accept_block_trust_and_target_rules() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let peer = iroh::SecretKey::generate().public();
    computer(&db, &peer, "orchard", State::Pending, None, &addr());
    assert_eq!(
        db.trust("orchard"),
        Err("only an accepted computer can be trusted")
    );
    let c = db.accept("orchard").unwrap();
    assert_eq!(c.state, State::Accepted);
    assert!(!c.trusted);
    assert_eq!(db.accept(&peer.to_string()).unwrap(), c);
    assert!(db.trust("orchard").unwrap().trusted);
    let c = db.block(&peer.to_string()).unwrap();
    assert_eq!(c.state, State::Blocked);
    assert!(!c.trusted);
    assert_eq!(
        db.trust("orchard"),
        Err("only an accepted computer can be trusted")
    );
    assert_eq!(db.accept("orchard").unwrap().state, State::Accepted);
    assert_eq!(count(&db, "records"), 0);
    for (target, phrase) in [
        ("garden".to_string(), "no such computer"),
        ("a".repeat(65), "not a computer"),
        ("AB".repeat(32), "not a computer"),
        ("Garden".into(), "not a computer"),
    ] {
        assert_eq!(db.block(&target), Err(phrase));
    }
    let unknown = iroh::SecretKey::generate().public();
    assert_eq!(db.block(&unknown.to_string()), Err("no such computer"));
    tombstone(&db, &unknown, &peer);
    assert_eq!(
        db.block(&unknown.to_string()),
        Err("the computer was removed")
    );
}
#[test]
fn local_changes_need_a_fleet() {
    let temp = Temp::new();
    let mut db = temp.open();
    let node = iroh::SecretKey::generate();
    assert_eq!(db.accept("orchard"), Err("not in a fleet"));
    assert_eq!(db.block("orchard"), Err("not in a fleet"));
    assert_eq!(db.trust("orchard"), Err("not in a fleet"));
    assert_eq!(
        db.removable(&node.public(), "orchard"),
        Err("not in a fleet")
    );
    assert_eq!(db.remove(&node, "orchard", 10.0), Err("not in a fleet"));
    assert_eq!(db.leave(&node, 11.0), Err("not in a fleet"));
    assert_eq!(db.forget(), Err("not in a fleet"));
}
#[test]
fn local_remove_signs_next_counter_and_tombstones_invitee() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer_secret = iroh::SecretKey::generate();
    let peer = peer_secret.public();
    admit_new(&mut db, &node, &peer_secret, "orchard", 10.0);
    db.conn
        .execute(
            "INSERT INTO held VALUES (?1, ?2, 10.0)",
            params![node.public().to_string(), peer.to_string()],
        )
        .unwrap();
    let (record, key) = db.remove(&node, "orchard", 11.0).unwrap();
    assert_eq!(key, peer);
    assert_eq!(record.verify(), Ok(()));
    assert_eq!(record.counter(), 2);
    assert!(
        matches!(record.body, RecordBody::Removal {subject, ..} if subject == peer.to_string())
    );
    assert_eq!(count(&db, "held"), 0);
    assert_eq!(count(&db, "records"), 2);
    assert_eq!(db.standing(&peer), Ok(Standing::Refused));
    assert_eq!(db.computers().unwrap()[0].state, State::Removed);
    assert_eq!(
        db.remove(&node, &peer.to_string(), 12.0).err(),
        Some("the computer was removed")
    );
}
#[test]
fn local_remove_requires_inviter_or_founder() {
    let inviter = iroh::SecretKey::generate();
    let node = iroh::SecretKey::generate();
    let other = iroh::SecretKey::generate().public();
    let (code, answer) = answer(&inviter);
    let temp = Temp::new();
    let mut db = temp.open();
    db.joined(&node.public(), &code, &answer, 10.0).unwrap();
    computer(
        &db,
        &other,
        "meadow",
        State::Pending,
        Some(&inviter.public()),
        &addr(),
    );
    assert_eq!(
        db.remove(&node, "meadow", 10.0).err(),
        Some("only its inviter or the founding member removes a computer")
    );
    assert_eq!(count(&db, "records"), 0);
    db.conn
        .execute(
            "UPDATE computers SET invited_by = ?1 WHERE key = ?2",
            params![node.public().to_string(), other.to_string()],
        )
        .unwrap();
    assert!(db.remove(&node, "meadow", 10.0).is_ok());
    let temp = Temp::new();
    let (mut db, founder) = temp.found();
    computer(
        &db,
        &other,
        "meadow",
        State::Blocked,
        Some(&node.public()),
        &addr(),
    );
    assert!(db.remove(&founder, "meadow", 10.0).is_ok());
}
#[test]
fn removable_checks_authority_without_writing() {
    let inviter = iroh::SecretKey::generate();
    let node = iroh::SecretKey::generate();
    let other = iroh::SecretKey::generate().public();
    let (code, answer) = answer(&inviter);
    let temp = Temp::new();
    let mut db = temp.open();
    db.joined(&node.public(), &code, &answer, 10.0).unwrap();
    computer(
        &db,
        &other,
        "meadow",
        State::Pending,
        Some(&inviter.public()),
        &addr(),
    );
    let row = db.computer("meadow").unwrap();
    let changes = db.conn.total_changes();
    assert_eq!(
        db.removable(&node.public(), "meadow"),
        Err("only its inviter or the founding member removes a computer")
    );
    assert_eq!(db.conn.total_changes(), changes);
    assert_eq!(db.computer("meadow").unwrap(), row);
    db.conn
        .execute(
            "UPDATE computers SET invited_by = ?1 WHERE key = ?2",
            params![node.public().to_string(), other.to_string()],
        )
        .unwrap();
    let row = db.computer("meadow").unwrap();
    let changes = db.conn.total_changes();
    assert_eq!(db.removable(&node.public(), "meadow"), Ok(row));
    assert_eq!(db.conn.total_changes(), changes);

    let temp = Temp::new();
    let (db, founder) = temp.found();
    computer(
        &db,
        &other,
        "meadow",
        State::Blocked,
        Some(&node.public()),
        &addr(),
    );
    let row = db.computer("meadow").unwrap();
    let changes = db.conn.total_changes();
    assert_eq!(db.removable(&founder.public(), &other.to_string()), Ok(row));
    assert_eq!(db.conn.total_changes(), changes);
}
#[test]
fn local_leave_keeps_state_until_forgotten() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer_secret = iroh::SecretKey::generate();
    let peer = peer_secret.public();
    admit_new(&mut db, &node, &peer_secret, "orchard", 10.0);
    let pending = iroh::SecretKey::generate().public();
    computer(&db, &pending, "meadow", State::Pending, None, &addr());
    let blocked = iroh::SecretKey::generate().public();
    computer(&db, &blocked, "harbor", State::Blocked, None, &addr());
    let no_addr = iroh::SecretKey::generate().public();
    computer(&db, &no_addr, "juniper", State::Accepted, None, &[]);
    mint(&mut db, &node, 10.0);
    let fleet = db.fleet().unwrap();
    let computers = db.computers().unwrap();
    let codes = db.codes(10.0).unwrap();
    let (record, recipients) = db.leave(&node, 11.0).unwrap();
    assert_eq!(record.verify(), Ok(()));
    assert_eq!(record.counter(), 2);
    assert!(
        matches!(record.body, RecordBody::Removal {signer, subject, ..} if signer == subject && signer == node.public().to_string())
    );
    assert_eq!(recipients, vec![(peer, addr())]);
    assert_eq!(db.fleet().unwrap(), fleet);
    assert_eq!(db.computers().unwrap(), computers);
    assert_eq!(db.codes(10.0).unwrap(), codes);
    assert_eq!(count(&db, "records"), 2);
    let kind: String = db
        .conn
        .query_row(
            "SELECT kind FROM records WHERE signer = ?1 AND counter = ?2",
            params![node.public().to_string(), 2i64],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(kind, "removal");
    let at: f64 = db
        .conn
        .query_row("SELECT at FROM records WHERE counter = 2", [], |r| r.get(0))
        .unwrap();
    assert_eq!(at, 11.0);
    db.forget().unwrap();
    assert_eq!(db.fleet().unwrap(), None);
    assert!(db.computers().unwrap().is_empty());
    assert!(db.codes(10.0).unwrap().is_empty());
    for table in [
        "fleet",
        "codes",
        "computers",
        "tombstones",
        "records",
        "held",
        "local",
    ] {
        assert_eq!(count(&db, table), 0);
    }
}

#[test]
fn admitting_into_a_fleet_past_the_old_bounds_gives_the_whole_view() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let newcomer_secret = iroh::SecretKey::generate();
    let newcomer = newcomer_secret.public();
    let tx = db.conn.transaction().unwrap();
    for n in 0..3000 {
        tx.execute(
            "INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added)
                    VALUES (?1, ?2, 'accepted', NULL, 0, '[]', 10.0)",
            params![
                iroh::SecretKey::generate().public().to_string(),
                format!("computer-{n}")
            ],
        )
        .unwrap();
    }
    insert_removed(&tx, &node);
    tx.commit().unwrap();
    let (code, _) = mint(&mut db, &node, 10.0);
    let (view, _) = db
        .admit(
            &node,
            "lantern",
            &addr(),
            &code,
            &newcomer,
            "orchard",
            &addr(),
            &membership::consent(
                &newcomer_secret,
                &code.fleet,
                &node.public().to_string(),
                "orchard",
                &addr(),
            ),
            10.0,
        )
        .unwrap();
    assert_eq!(view.computers.len(), 3001);
    assert_eq!(view.computers[0].key, node.public().to_string());
    assert_eq!(view.removed.len(), 5000);
}

fn insert_removed(tx: &Transaction<'_>, signer: &iroh::SecretKey) {
    let key = signer.public().to_string();
    for n in 0..5000 {
        tx.execute(
            "INSERT INTO tombstones VALUES (?1, NULL, ?2, 10.0)",
            params![format!("{n:064x}"), key],
        )
        .unwrap();
    }
}

#[test]
fn admitting_a_network_newcomer_past_the_bounds_is_still_refused() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let newcomer = iroh::SecretKey::generate();
    let (code, _) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    network_ask(&mut db, &founder, &code, &newcomer, "cedar").unwrap();
    db.admit_accept(&founder, &waiter(&db, "cedar"), 10.0).unwrap();
    let tx = db.conn.transaction().unwrap();
    insert_removed(&tx, &founder);
    tx.commit().unwrap();
    assert_eq!(
        network_ask(&mut db, &founder, &code, &newcomer, "cedar"),
        Err("the fleet is too large to join")
    );
}

#[test]
fn applying_and_local_removal_roll_back_when_record_cannot_be_written() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let inviter = iroh::SecretKey::generate();
    let newcomer_secret = iroh::SecretKey::generate();
    let newcomer = newcomer_secret.public();
    computer(
        &db,
        &inviter.public(),
        "orchard",
        State::Accepted,
        None,
        &addr(),
    );
    db.conn.execute_batch("CREATE TRIGGER refuse_record BEFORE INSERT ON records BEGIN SELECT RAISE(ABORT, 'refuse'); END;").unwrap();
    let introduction = intro(&db, &inviter, &newcomer_secret, "garden", 1);
    assert_eq!(
        db.apply(&node.public(), "lantern", &introduction, 10.0),
        Err(WRITE)
    );
    assert_eq!(count(&db, "computers"), 1);
    assert_eq!(count(&db, "records"), 0);
    computer(
        &db,
        &newcomer,
        "garden",
        State::Accepted,
        Some(&inviter.public()),
        &addr(),
    );
    let record = removal(&db, &inviter, &newcomer, 1);
    assert_eq!(
        db.apply(&node.public(), "lantern", &record, 10.0),
        Err(WRITE)
    );
    assert_eq!(db.standing(&newcomer), Ok(Standing::Accepted));
    assert_eq!(count(&db, "tombstones"), 0);
    assert_eq!(db.remove(&node, "garden", 10.0).err(), Some(WRITE));
    assert_eq!(db.standing(&newcomer), Ok(Standing::Accepted));
    assert_eq!(count(&db, "tombstones"), 0);
    assert_eq!(
        db.conn
            .query_row("SELECT next_counter FROM local", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn a_founder_that_left_cannot_remove_any_computer() {
    for subject_kind in 0..3 {
        let inviter = iroh::SecretKey::generate();
        let node = iroh::SecretKey::generate();
        let (code, answer) = answer(&inviter);
        let temp = Temp::new();
        let mut db = temp.open();
        db.joined(&node.public(), &code, &answer, 10.0).unwrap();
        let peer = iroh::SecretKey::generate().public();
        computer(
            &db,
            &peer,
            "meadow",
            State::Accepted,
            Some(&inviter.public()),
            &addr(),
        );
        let leave = removal(&db, &inviter, &inviter.public(), 1);
        assert_eq!(
            db.apply(&node.public(), "lantern", &leave, 10.0),
            Ok(Applied::Removed(inviter.public()))
        );
        let before = db.computers().unwrap();
        let records = count(&db, "records");
        let subject = match subject_kind {
            0 => peer,
            1 => node.public(),
            _ => iroh::SecretKey::generate().public(),
        };
        let record = removal(&db, &inviter, &subject, 2);
        assert_eq!(
            db.apply(&node.public(), "lantern", &record, 11.0),
            Err("the signer is not accepted here")
        );
        assert_eq!(db.computers().unwrap(), before);
        assert_eq!(count(&db, "records"), records);
        assert!(db.fleet().unwrap().is_some());
    }
}

#[test]
fn a_founder_tombstone_clears_held_removals() {
    let temp = Temp::new();
    let (mut db, founder) = temp.found();
    let node = iroh::SecretKey::generate().public();
    let signer = iroh::SecretKey::generate();
    let subject = iroh::SecretKey::generate().public();
    computer(
        &db,
        &signer.public(),
        "orchard",
        State::Accepted,
        None,
        &addr(),
    );
    assert_eq!(
        db.apply(&node, "lantern", &removal(&db, &signer, &subject, 1), 10.0),
        Ok(Applied::Held)
    );
    assert_eq!(count(&db, "held"), 1);
    assert_eq!(
        db.apply(&node, "lantern", &removal(&db, &founder, &subject, 1), 11.0),
        Ok(Applied::Removed(subject))
    );
    assert_eq!(count(&db, "held"), 0);
}

#[test]
fn an_introduction_cannot_take_this_computers_name() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let inviter = iroh::SecretKey::generate();
    let peer_secret = iroh::SecretKey::generate();
    computer(
        &db,
        &inviter.public(),
        "orchard",
        State::Accepted,
        None,
        &addr(),
    );
    db.trust("orchard").unwrap();
    let before = db.computers().unwrap();
    let record = intro(&db, &inviter, &peer_secret, "lantern", 1);
    assert_eq!(
        db.apply(&node.public(), "lantern", &record, 10.0),
        Err("the name is taken here")
    );
    assert_eq!(db.computers().unwrap(), before);
    assert_eq!(count(&db, "records"), 0);
    let (answer, _) = admit_new(&mut db, &node, &peer_secret, "meadow", 11.0);
    let names: HashSet<_> = answer.computers.iter().map(|c| &c.name).collect();
    assert_eq!(names.len(), answer.computers.len());
}

#[test]
fn admitting_requires_the_newcomers_signed_request_and_keeps_the_code_open() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let newcomer = iroh::SecretKey::generate();
    let other = iroh::SecretKey::generate();
    let (code, _) = mint(&mut db, &node, 10.0);
    for bad in [
        membership::consent(
            &other,
            &code.fleet,
            &node.public().to_string(),
            "orchard",
            &addr(),
        ),
        membership::consent(
            &newcomer,
            &code.fleet,
            &node.public().to_string(),
            "meadow",
            &addr(),
        ),
    ] {
        assert_eq!(
            db.admit(
                &node,
                "lantern",
                &addr(),
                &code,
                &newcomer.public(),
                "orchard",
                &addr(),
                &bad,
                10.0
            ),
            Err("the join request is not signed")
        );
        assert!(db.join_open(10.0).unwrap());
        assert_eq!(count(&db, "computers"), 0);
        assert_eq!(count(&db, "records"), 0);
    }
}
#[test]
fn a_hostile_computer_cannot_claim_another_inviters_newcomer() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let inviter = iroh::SecretKey::generate();
    let hostile = iroh::SecretKey::generate();
    let newcomer = iroh::SecretKey::generate();
    computer(
        &db,
        &inviter.public(),
        "orchard",
        State::Accepted,
        None,
        &addr(),
    );
    computer(
        &db,
        &hostile.public(),
        "meadow",
        State::Accepted,
        None,
        &addr(),
    );
    let real = intro(&db, &inviter, &newcomer, "harbor", 1);
    let mut body = real.body.clone();
    if let RecordBody::Introduction { inviter, .. } = &mut body {
        *inviter = hostile.public().to_string();
    }
    let forged = membership::sign(body, &hostile);
    assert_eq!(
        db.apply(&node.public(), "lantern", &forged, 10.0),
        Err("not a membership record")
    );
    assert_eq!(count(&db, "records"), 0);
    assert_eq!(
        db.apply(&node.public(), "lantern", &real, 10.0),
        Ok(Applied::Added { pending: true })
    );
    assert_eq!(
        db.computer("harbor").unwrap().invited_by,
        Some(inviter.public().to_string())
    );
    assert_eq!(
        db.apply(
            &node.public(),
            "lantern",
            &removal(&db, &hostile, &newcomer.public(), 2),
            11.0
        ),
        Err(REMOVE_AUTH)
    );
}

#[test]
fn joining_takes_an_assembled_answer_past_the_old_bounds() {
    let inviter = iroh::SecretKey::generate();
    let node = iroh::SecretKey::generate();
    let (code, mut answer) = answer(&inviter);
    answer.computers.truncate(1);
    for n in 0..COMPUTERS_MAX {
        answer.computers.push(Known {
            key: iroh::SecretKey::generate().public().to_string(),
            name: format!("computer-{n}"),
            invited_by: Some(inviter.public().to_string()),
            addrs: addr(),
        });
    }
    assert_eq!(answer.computers.len(), COMPUTERS_MAX + 1);
    let temp = Temp::new();
    let mut db = temp.open();
    answer.removed = (0..5000).map(|n| format!("{n:064x}")).collect();
    db.joined(&node.public(), &code, &answer, 10.0).unwrap();
    assert_eq!(count(&db, "computers"), 1025);
    assert_eq!(count(&db, "tombstones"), 5000);
}

fn computer_record(
    db: &FleetDb,
    key: &iroh::SecretKey,
    name: &str,
    version: u64,
) -> ComputerRecord {
    computer_record::sign(
        ComputerBody {
            fleet: db.fleet().unwrap().unwrap().body.id,
            key: key.public().to_string(),
            version,
            name: name.into(),
            roles: vec![],
            addrs: vec![],
            apps: Default::default(),
        },
        key,
    )
}

#[test]
fn served_record_returns_own_record() {
    let temp = Temp::new();
    let (db, node) = temp.found();
    let record = computer_record(&db, &node, "alpha", 1);
    store_computer_record(&db.conn, &record).unwrap();
    assert_eq!(
        db.served_record(&node.public(), &node.public()),
        Ok(Some(record))
    );
}

#[test]
fn served_record_requires_acceptance_and_matching_name() {
    for (state, name, served) in [
        (State::Accepted, "beta", true),
        (State::Pending, "beta", false),
        (State::Blocked, "beta", false),
        (State::Accepted, "gamma", false),
    ] {
        let temp = Temp::new();
        let (db, node) = temp.found();
        let peer = iroh::SecretKey::generate();
        computer(&db, &peer.public(), "beta", state, None, &[]);
        let record = computer_record(&db, &peer, name, 1);
        store_computer_record(&db.conn, &record).unwrap();
        assert_eq!(
            db.served_record(&node.public(), &peer.public()),
            Ok(served.then_some(record)),
            "{state:?}, {name}"
        );
    }
}

#[test]
fn served_record_withholds_unknown_and_removed_keys() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = iroh::SecretKey::generate();
    assert_eq!(db.served_record(&node.public(), &peer.public()), Ok(None));
    admit_new(&mut db, &node, &peer, "beta", 10.0);
    db.remove(&node, "beta", 11.0).unwrap();
    assert!(
        find_computer(&db.conn, &peer.public().to_string())
            .unwrap()
            .is_none()
    );
    assert!(tombstoned(&db.conn, &peer.public().to_string()).unwrap());
    let record = computer_record(&db, &peer, "beta", 1);
    store_computer_record(&db.conn, &record).unwrap();
    assert_eq!(db.served_record(&node.public(), &peer.public()), Ok(None));
}

#[test]
fn computer_records_require_the_computers_signature_and_a_newer_version() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = iroh::SecretKey::generate();
    computer(
        &db,
        &peer.public(),
        "birch",
        State::Accepted,
        Some(&node.public()),
        &addr(),
    );
    let first = computer_record(&db, &peer, "birch", 5);
    let forged = computer_record::sign(first.body.clone(), &iroh::SecretKey::generate());
    assert_eq!(
        db.apply_computer(&node.public(), &forged),
        Err("the computer record's signature does not verify")
    );
    assert!(db.computer_records().unwrap().is_empty());
    db.apply_computer(&node.public(), &first).unwrap();
    for version in [3, 5] {
        let older = computer_record(&db, &peer, "birch", version);
        assert_eq!(
            db.apply_computer(&node.public(), &older),
            Err("the computer record is not newer")
        );
        assert_eq!(
            db.computer_record(&peer.public()).unwrap(),
            Some(first.clone())
        );
    }
    let newer = computer_record(&db, &peer, "birch", 6);
    db.apply_computer(&node.public(), &newer).unwrap();
    assert_eq!(db.computer_records().unwrap(), vec![newer]);
}

#[test]
fn computer_record_refusals_leave_no_records() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = iroh::SecretKey::generate();
    computer(&db, &peer.public(), "birch", State::Accepted, None, &addr());
    let base = computer_record(&db, &peer, "birch", 1);
    let mut wrong_fleet = base.body.clone();
    wrong_fleet.fleet = "ab".repeat(32);
    let own = computer_record(&db, &node, "garden", 1);
    let unknown = computer_record(&db, &iroh::SecretKey::generate(), "cedar", 1);
    let mut wrong_name = base.body.clone();
    wrong_name.name = "cedar".into();
    for (record, phrase) in [
        (
            computer_record::sign(wrong_fleet, &peer),
            "the record is for another fleet",
        ),
        (own, "the record is this computer's own"),
        (unknown, "no such computer"),
        (
            computer_record::sign(wrong_name, &peer),
            "the record's name is not the computer's",
        ),
    ] {
        assert_eq!(db.apply_computer(&node.public(), &record), Err(phrase));
        assert!(db.computer_records().unwrap().is_empty());
    }
    tombstone(&db, &peer.public(), &node.public());
    assert_eq!(
        db.apply_computer(&node.public(), &base),
        Err("the computer was removed")
    );
    let empty_temp = Temp::new();
    let mut empty = empty_temp.open();
    assert_eq!(
        empty.apply_computer(&node.public(), &base),
        Err("not in a fleet")
    );
}

#[test]
fn pending_and_blocked_computers_keep_records_and_addresses() {
    for state in [State::Pending, State::Blocked] {
        let temp = Temp::new();
        let (mut db, node) = temp.found();
        let peer = iroh::SecretKey::generate();
        computer(&db, &peer.public(), "birch", state, None, &addr());
        let mut body = computer_record(&db, &peer, "birch", 1).body;
        body.addrs = vec!["127.0.0.1:7001".parse().unwrap()];
        let first = computer_record::sign(body.clone(), &peer);
        db.apply_computer(&node.public(), &first).unwrap();
        assert_eq!(db.computers().unwrap()[0].addrs, body.addrs);
        body.version = 2;
        body.addrs.clear();
        let second = computer_record::sign(body, &peer);
        db.apply_computer(&node.public(), &second).unwrap();
        assert_eq!(db.computers().unwrap()[0].addrs, first.body.addrs);
        assert_eq!(db.computer_record(&peer.public()).unwrap(), Some(second));
    }
}

#[test]
fn resign_versions_only_changes_and_keeps_omitted_roles_and_addresses() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let roles = vec!["lander".into(), "hub".into(), "hub".into()];
    let first = db
        .resign(
            &node,
            "garden",
            &addr(),
            "lantern",
            Some("one"),
            Some(&roles),
            10.125,
        )
        .unwrap();
    assert_eq!(first.body.version, 10125);
    assert_eq!(first.body.roles, ["hub", "lander"]);
    assert_eq!(first.verify(), Ok(()));
    assert_eq!(
        db.computer_record(&node.public()).unwrap(),
        Some(first.clone())
    );
    let second = db
        .resign(&node, "garden", &[], "lantern", Some("two"), None, 10.125)
        .unwrap();
    assert_eq!(second.body.version, 10126);
    assert_eq!(second.body.roles, first.body.roles);
    assert_eq!(second.body.addrs, first.body.addrs);
    let writes = db.conn.total_changes();
    assert_eq!(
        db.resign(&node, "garden", &[], "lantern", Some("two"), None, 99.0),
        Ok(second.clone())
    );
    assert_eq!(db.conn.total_changes(), writes);
    assert_eq!(db.computer_records().unwrap(), vec![second.clone()]);
    assert_eq!(
        db.resign(&node, "garden", &[], "lantern", None, None, 99.0),
        Ok(second.clone())
    );
    assert_eq!(db.conn.total_changes(), writes);
    let roles_only = db
        .resign(&node, "garden", &[], "lantern", None, Some(&[]), 10.125)
        .unwrap();
    assert_eq!(roles_only.body.apps, second.body.apps);
    assert!(roles_only.body.roles.is_empty());
    assert_eq!(roles_only.body.version, 10127);
    let removed = db
        .resign(&node, "garden", &[], "lantern", Some(""), None, 10.125)
        .unwrap();
    assert_eq!(removed.body.version, 10128);
    assert!(removed.body.apps.is_empty());
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    assert_eq!(
        db.resign(&node, "garden", &[], "lantern", None, None, 0.0)
            .unwrap()
            .body
            .version,
        1
    );
}

/// Lets a new computer called `name` into `db`'s network and hands over the record it signs there.
fn with_role(db: &mut FleetDb, node: &iroh::SecretKey, name: &str, role: &str) -> iroh::SecretKey {
    let peer = iroh::SecretKey::generate();
    computer(db, &peer.public(), name, State::Accepted, None, &[]);
    let body = ComputerBody {
        fleet: db.fleet().unwrap().unwrap().body.id,
        key: peer.public().to_string(),
        version: 1,
        name: name.into(),
        roles: vec![role.into()],
        addrs: vec![],
        apps: BTreeMap::new(),
    };
    db.apply_computer(&node.public(), &computer_record::sign(body, &peer))
        .unwrap();
    peer
}

#[test]
fn a_shared_computer_says_so_once_in_its_own_record() {
    let temp = Temp::new();
    let mut db = temp.open();
    let node = iroh::SecretKey::generate();
    assert_eq!(
        db.sign_shared(&node, "garden", 10.0),
        Ok(None),
        "in no network"
    );
    db.found(&node, "garden", &temp.link()).unwrap();
    let said = db.sign_shared(&node, "garden", 10.0).unwrap().unwrap();
    assert_eq!(said.verify(), Ok(()));
    assert_eq!(said.body.roles, [SHARED_ROLE]);
    assert_eq!((said.body.name.as_str(), said.body.version), ("garden", 10000));
    // Its addresses went with its join, and no app has a section on a shared computer.
    assert!(said.body.addrs.is_empty() && said.body.apps.is_empty());
    assert_eq!(db.computer_record(&node.public()), Ok(Some(said.clone())));
    assert_eq!(db.sign_shared(&node, "garden", 99.0), Ok(None));
    assert_eq!(db.computer_record(&node.public()), Ok(Some(said)));
}

#[test]
fn a_shared_computer_says_so_again_under_the_name_it_goes_by() {
    // The others take a record under the name they know alone, so one signed while the computer had
    // another name must not be the last.
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    for (name, now) in [("meadow", 10.0), ("garden", 20.0)] {
        let said = db.sign_shared(&node, name, now).unwrap().unwrap();
        assert_eq!(said.body.name, name);
        assert_eq!(said.body.roles, [SHARED_ROLE]);
        assert_eq!(said.body.version, (now * 1000.0) as u64);
        assert_eq!(db.sign_shared(&node, name, 99.0), Ok(None));
    }
}

#[test]
fn a_role_an_older_radio_let_an_app_set_goes_with_the_next_change() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    // What such a Radio kept: the role beside one of the app's own.
    let hub = ["hub".into()];
    db.resign(&node, "garden", &[], "lantern", None, Some(&hub), 5.0)
        .unwrap();
    db.sign_shared(&node, "garden", 10.0).unwrap().unwrap();
    let next = db
        .resign(&node, "garden", &[], "lantern", Some("one"), None, 20.0)
        .unwrap();
    assert_eq!(next.body.roles, ["hub"]);
}

#[test]
fn a_shared_computer_keeps_what_its_record_said_before() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let roles = ["hub".into(), "steward".into()];
    let before = db
        .resign(&node, "garden", &addr(), "lantern", Some("one"), Some(&roles), 10.0)
        .unwrap();
    let said = db.sign_shared(&node, "garden", 5.0).unwrap().unwrap();
    assert_eq!(said.verify(), Ok(()));
    assert_eq!(said.body.roles, ["hub", SHARED_ROLE, "steward"]);
    assert_eq!(said.body.version, before.body.version + 1);
    assert_eq!(said.body.apps, before.body.apps);
    assert_eq!(said.body.addrs, before.body.addrs);
}

#[test]
fn a_shared_computer_says_so_in_no_network_but_a_personal_one() {
    let temp = Temp::new();
    let mut db = temp.open();
    let key = iroh::SecretKey::generate();
    let id = "a".repeat(64);
    db.found_network(&key, &id, "garden", &temp.0.join("recovery.key"))
        .unwrap();
    assert_eq!(db.sign_shared(&key, "garden", 10.0), Ok(None));
    assert_eq!(db.computer_record(&key.public()), Ok(None));
}

#[test]
fn only_an_accepted_computer_that_says_so_is_a_shared_one() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    assert_eq!(db.shared_computers(), Ok(HashSet::new()));
    let shared = with_role(&mut db, &node, "meadow", SHARED_ROLE).public();
    with_role(&mut db, &node, "birch", "hub");
    let silent = iroh::SecretKey::generate().public();
    computer(&db, &silent, "cedar", State::Accepted, None, &[]);
    let only = HashSet::from([shared.to_string()]);
    assert_eq!(db.shared_computers(), Ok(only.clone()));
    // Its own record is not one of the others'.
    db.sign_shared(&node, "garden", 10.0).unwrap().unwrap();
    assert_eq!(db.shared_computers(), Ok(only.clone()));
    // Nobody is helped to let one in, or back in, by its own word.
    for state in ["pending", "blocked"] {
        db.conn
            .execute("UPDATE computers SET state = ?1", [state])
            .unwrap();
        assert_eq!(db.shared_computers(), Ok(HashSet::new()), "{state}");
    }
    db.conn
        .execute("UPDATE computers SET state = 'accepted'", [])
        .unwrap();
    assert_eq!(db.shared_computers(), Ok(only));
}

#[test]
fn an_app_gives_no_computer_radios_own_role() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    for roles in [
        vec![SHARED_ROLE.to_owned()],
        vec!["hub".into(), SHARED_ROLE.into()],
    ] {
        assert_eq!(
            db.resign(&node, "garden", &[], "lantern", None, Some(&roles), 10.0),
            Err("that role is Radio's own")
        );
        assert_eq!(db.computer_record(&node.public()), Ok(None));
    }
}

#[test]
fn resign_refuses_invalid_inputs_and_limits_without_writing() {
    let temp = Temp::new();
    let mut db = temp.open();
    let node = iroh::SecretKey::generate();
    assert_eq!(
        db.resign(&node, "garden", &[], "lantern", Some("one"), None, 10.0)
            .err(),
        Some("not in a fleet")
    );
    db.found(&node, "garden", &temp.link()).unwrap();
    let large = "x".repeat(SECTION_MAX + 1);
    let bad_roles = vec!["Hub".into()];
    let many_roles: Vec<_> = (0..=ROLES_MAX).map(|i| format!("role{i}")).collect();
    for (name, app, section, roles, phrase) in [
        ("garden", "Lantern", Some("one"), None, "not an app name"),
        (
            "garden",
            "lantern",
            Some(large.as_str()),
            None,
            "the section is too large",
        ),
        (
            "garden",
            "lantern",
            Some("one"),
            Some(bad_roles.as_slice()),
            "not a role",
        ),
        (
            "garden",
            "lantern",
            Some("one"),
            Some(many_roles.as_slice()),
            "too many roles",
        ),
        (
            "Garden",
            "lantern",
            Some("one"),
            None,
            "not a computer name",
        ),
    ] {
        assert_eq!(
            db.resign(&node, name, &[], app, section, roles, 10.0).err(),
            Some(phrase)
        );
        assert!(db.computer_records().unwrap().is_empty());
    }
    for i in 0..APPS_MAX {
        db.resign(
            &node,
            "garden",
            &[],
            &format!("app{i}"),
            Some("one"),
            None,
            10.0,
        )
        .unwrap();
    }
    assert_eq!(
        db.resign(&node, "garden", &[], "harbor", Some("one"), None, 10.0)
            .err(),
        Some("too many app sections")
    );
    db.forget().unwrap();
    db.found(&node, "garden", &temp.0.join("fresh")).unwrap();
    let escaped = "\u{1}".repeat(SECTION_MAX);
    db.resign(&node, "garden", &[], "lantern", Some(&escaped), None, 10.0)
        .unwrap();
    assert_eq!(
        db.resign(&node, "garden", &[], "harbor", Some(&escaped), None, 10.0)
            .err(),
        Some("the computer record is too large")
    );
}

#[test]
fn removals_and_forgetting_drop_computer_records() {
    for received in [false, true] {
        let temp = Temp::new();
        let (mut db, node) = temp.found();
        let peer = iroh::SecretKey::generate();
        admit_new(&mut db, &node, &peer, "birch", 10.0);
        let record = computer_record(&db, &peer, "birch", 1);
        db.apply_computer(&node.public(), &record).unwrap();
        if received {
            let removal = removal(&db, &node, &peer.public(), 2);
            let observer = iroh::SecretKey::generate().public();
            db.apply(&observer, "cedar", &removal, 11.0).unwrap();
        } else {
            db.remove(&node, "birch", 11.0).unwrap();
        }
        assert!(db.computer_records().unwrap().is_empty());
        db.resign(&node, "lantern", &[], "harbor", Some("one"), None, 12.0)
            .unwrap();
        db.forget().unwrap();
        assert!(db.computer_records().unwrap().is_empty());
    }
}

#[test]
fn migrates_schema_two_preserving_rows() {
    let temp = Temp::new();
    key::private_folder(&temp.0).unwrap();
    let conn = Connection::open(temp.path()).unwrap();
    conn.execute_batch(SCHEMA_1).unwrap();
    conn.execute_batch(SCHEMA_2).unwrap();
    conn.pragma_update(None, "user_version", 2).unwrap();
    let node = iroh::SecretKey::generate();
    let record = fleet::found(&node, "garden").unwrap().0;
    conn.execute(
        "INSERT INTO fleet VALUES (1, ?1)",
        [serde_json::to_string(&record).unwrap()],
    )
    .unwrap();
    conn.execute("INSERT INTO local VALUES (1, 7, NULL)", [])
        .unwrap();
    let peer = iroh::SecretKey::generate().public();
    let old = FleetDb {
        conn,
        folder: temp.0.clone(),
    };
    computer(
        &old,
        &peer,
        "birch",
        State::Accepted,
        Some(&node.public()),
        &addr(),
    );
    drop(old);
    let db = temp.open();
    assert_eq!(
        db.conn
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
    assert_eq!(db.fleet().unwrap(), Some(record));
    assert_eq!(db.computers().unwrap()[0].key, peer.to_string());
    assert_eq!(
        db.conn
            .query_row("SELECT next_counter FROM local", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        7
    );
    assert_eq!(
        db.conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_schema WHERE type = 'table' AND name = ?1",
                ["link_addresses"],
                |r| r.get::<_, i64>(0),
            )
            .unwrap(),
        1
    );
    assert!(db.computer_records().unwrap().is_empty());
}

#[test]
fn join_record_budget_keeps_the_inviter_and_a_prefix() {
    assert_eq!(JOIN_RECORDS_MAX, 256 * 1024);
    assert_eq!(
        select_records([
            ("inviter", 1024),
            ("birch", 100 * 1024),
            ("cedar", 100 * 1024),
            ("harbor", 100 * 1024)
        ]),
        ["inviter", "birch", "cedar"]
    );
    assert_eq!(
        select_records([("inviter", 1024), ("birch", JOIN_RECORDS_MAX), ("cedar", 1)]),
        ["inviter"]
    );
    assert_eq!(select_records([("inviter", JOIN_RECORDS_MAX)]), ["inviter"]);
}

#[test]
fn admitting_carries_records_and_joining_stores_them() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let own = db
        .resign(&node, "lantern", &addr(), "harbor", Some("one"), None, 10.0)
        .unwrap();
    let peer = iroh::SecretKey::generate();
    admit_new(&mut db, &node, &peer, "birch", 10.0);
    let peer_record = computer_record(&db, &peer, "birch", 1);
    db.apply_computer(&node.public(), &peer_record).unwrap();
    let newcomer = iroh::SecretKey::generate();
    let (code, _) = mint(&mut db, &node, 11.0);
    let (answer, _) = db
        .admit(
            &node,
            "lantern",
            &addr(),
            &code,
            &newcomer.public(),
            "cedar",
            &addr(),
            &membership::consent(
                &newcomer,
                &code.fleet,
                &node.public().to_string(),
                "cedar",
                &addr(),
            ),
            11.0,
        )
        .unwrap();
    assert!(!own.body.apps.is_empty());
    assert_eq!(answer.records, [own.clone(), peer_record.clone()]);
    let joined_temp = Temp::new();
    let mut joined = joined_temp.open();
    joined
        .joined(&newcomer.public(), &code, &answer, 11.0)
        .unwrap();
    assert_eq!(joined.computer_record(&node.public()).unwrap(), Some(own));
    assert_eq!(
        joined.computer_record(&peer.public()).unwrap(),
        Some(peer_record)
    );
}

#[test]
fn a_shared_personal_store_admits_without_sectioned_records() {
    for shared in [false, true] {
        let temp = Temp::new();
        let (mut db, node) = temp.found();
        let own = db
            .resign(&node, "lantern", &addr(), "harbor", Some("one"), None, 10.0)
            .unwrap();
        let peer = iroh::SecretKey::generate();
        admit_new(&mut db, &node, &peer, "birch", 10.0);
        let peer_record = computer_record(&db, &peer, "birch", 1);
        db.apply_computer(&node.public(), &peer_record).unwrap();
        assert!(peer_record.body.apps.is_empty());
        if shared {
            db.set_shared_computer(true).unwrap();
        }
        let newcomer = iroh::SecretKey::generate();
        let (code, _) = mint(&mut db, &node, 11.0);
        let (answer, _) = db
            .admit(
                &node,
                "lantern",
                &addr(),
                &code,
                &newcomer.public(),
                "cedar",
                &addr(),
                &membership::consent(
                    &newcomer,
                    &code.fleet,
                    &node.public().to_string(),
                    "cedar",
                    &addr(),
                ),
                11.0,
            )
            .unwrap();
        assert!(!own.body.apps.is_empty());
        if shared {
            assert_eq!(answer.records, std::slice::from_ref(&peer_record));
        } else {
            assert_eq!(answer.records, [own.clone(), peer_record.clone()]);
        }
        assert_eq!(
            answer
                .computers
                .iter()
                .map(|c| (&c.key, &c.addrs))
                .collect::<Vec<_>>(),
            [
                (&node.public().to_string(), &addr()),
                (&peer.public().to_string(), &addr())
            ]
        );
    }
}

#[test]
fn joining_refuses_invalid_computer_records_atomically() {
    let inviter = iroh::SecretKey::generate();
    let newcomer = iroh::SecretKey::generate();
    let (code, mut base) = answer(&inviter);
    let temp = Temp::new();
    let source = temp.open();
    source
        .conn
        .execute(
            "INSERT INTO fleet VALUES (1, ?1)",
            [serde_json::to_string(&base.fleet).unwrap()],
        )
        .unwrap();
    let valid = computer_record(&source, &inviter, "lantern", 1);
    base.records = vec![valid.clone()];
    let mut invalid = Vec::new();
    let mut a = base.clone();
    a.records = vec![computer_record(
        &source,
        &iroh::SecretKey::generate(),
        "cedar",
        1,
    )];
    invalid.push(a);
    let mut a = base.clone();
    let mut body = valid.body.clone();
    body.name = "cedar".into();
    a.records = vec![computer_record::sign(body, &inviter)];
    invalid.push(a);
    let mut a = base.clone();
    a.records = vec![computer_record::sign(valid.body.clone(), &newcomer)];
    invalid.push(a);
    let mut a = base.clone();
    a.records.push(valid.clone());
    invalid.push(a);
    let mut a = base.clone();
    let mut body = valid.body.clone();
    body.fleet = "ab".repeat(32);
    a.records = vec![computer_record::sign(body, &inviter)];
    invalid.push(a);
    let mut a = base;
    a.records = vec![computer_record(&source, &newcomer, "cedar", 1)];
    invalid.push(a);
    for answer in invalid {
        let temp = Temp::new();
        let mut db = temp.open();
        assert_eq!(
            db.joined(&newcomer.public(), &code, &answer, 10.0),
            Err("the join answer is not valid")
        );
        assert!(db.fleet().unwrap().is_none());
        assert!(db.computers().unwrap().is_empty());
        assert!(db.computer_records().unwrap().is_empty());
    }
}

#[test]
fn damaged_computer_records_are_read_errors() {
    for malformed in [true, false] {
        let temp = Temp::new();
        let (mut db, node) = temp.found();
        let mut record = db
            .resign(&node, "garden", &[], "lantern", Some("one"), None, 10.0)
            .unwrap();
        record.signature = "00".repeat(64);
        let text = if malformed {
            "{".into()
        } else {
            serde_json::to_string(&record).unwrap()
        };
        db.conn
            .execute("UPDATE computer_records SET record = ?1", [text])
            .unwrap();
        assert_eq!(
            db.computer_record(&node.public()),
            Err("fleet.db could not be read")
        );
        assert_eq!(db.computer_records(), Err("fleet.db could not be read"));
        assert_eq!(
            db.listed_records(&node.public().to_string(), None, Some(1)),
            Err("fleet.db could not be read")
        );
    }
}

#[test]
fn computer_records_are_listed_by_key() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let own = db
        .resign(&node, "garden", &[], "lantern", Some("one"), None, 10.0)
        .unwrap();
    let peer = iroh::SecretKey::generate();
    computer(&db, &peer.public(), "birch", State::Accepted, None, &[]);
    let peer_record = computer_record(&db, &peer, "birch", 1);
    db.apply_computer(&node.public(), &peer_record).unwrap();
    let mut expected = vec![own, peer_record];
    expected.sort_by(|a, b| a.body.key.cmp(&b.body.key));
    assert_eq!(db.computer_records().unwrap(), expected);
}

#[test]
fn rejoining_never_returns_the_newcomers_own_stored_record() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let own = db
        .resign(&node, "lantern", &[], "harbor", Some("one"), None, 10.0)
        .unwrap();
    let newcomer = iroh::SecretKey::generate();
    admit_new(&mut db, &node, &newcomer, "birch", 10.0);
    let record = computer_record(&db, &newcomer, "birch", 1);
    db.apply_computer(&node.public(), &record).unwrap();
    let (answer, _) = admit_new(&mut db, &node, &newcomer, "birch", 11.0);
    assert_eq!(answer.records, vec![own]);
    assert_eq!(
        db.computer_record(&newcomer.public()).unwrap(),
        Some(record)
    );
}

#[test]
fn admitting_skips_records_signed_before_a_computer_was_renamed() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    db.resign(&node, "garden", &addr(), "lantern", Some("one"), None, 10.0)
        .unwrap();
    let newcomer = iroh::SecretKey::generate();
    let (code, _) = mint(&mut db, &node, 11.0);
    let (answer, _) = db
        .admit(
            &node,
            "grove",
            &addr(),
            &code,
            &newcomer.public(),
            "meadow",
            &addr(),
            &membership::consent(
                &newcomer,
                &code.fleet,
                &node.public().to_string(),
                "meadow",
                &addr(),
            ),
            11.0,
        )
        .unwrap();
    assert!(answer.records.is_empty());
    let joined_temp = Temp::new();
    joined_temp
        .open()
        .joined(&newcomer.public(), &code, &answer, 11.0)
        .unwrap();
}

#[test]
fn readmitting_under_a_new_name_drops_the_old_computer_record() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = iroh::SecretKey::generate();
    admit_new(&mut db, &node, &peer, "birch", 10.0);
    let record = computer_record(&db, &peer, "birch", 1);
    db.apply_computer(&node.public(), &record).unwrap();
    db.apply_announcement(
        &node.public(),
        &topic::announce(&computer_record(&db, &peer, "birch", 5), &peer),
    )
    .unwrap();
    admit_new(&mut db, &node, &peer, "cedar", 11.0);
    assert!(db.computer_records().unwrap().is_empty());
    assert_eq!(count(&db, "announcements"), 0);
    let other = iroh::SecretKey::generate();
    admit_new(&mut db, &node, &other, "birch", 12.0);
    let record = computer_record(&db, &other, "birch", 1);
    db.apply_computer(&node.public(), &record).unwrap();
    assert_eq!(db.computer_records().unwrap(), vec![record]);
}

#[test]
fn own_link_addresses_are_canonical_ordered_and_persist_without_a_fleet() {
    let temp = Temp::new();
    let mut db = temp.open();
    let v4: std::net::IpAddr = "10.0.0.2".parse().unwrap();
    let v6 = "fd00::2".parse().unwrap();
    assert!(db.link_addresses().unwrap().is_empty());
    assert_eq!(db.add_link_address(v4).unwrap(), vec![v4]);
    assert_eq!(db.add_link_address(v4).unwrap(), vec![v4]);
    assert_eq!(
        db.conn
            .query_row("SELECT COUNT(*) FROM link_addresses", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        db.add_link_address("10.0.0.3".parse().unwrap()),
        Err(FAMILY_TAKEN)
    );
    assert_eq!(db.link_addresses().unwrap(), vec![v4]);
    assert_eq!(db.add_link_address(v6).unwrap(), vec![v4, v6]);
    assert_eq!(
        db.direct_addrs().unwrap(),
        vec![
            "10.0.0.2:7341".parse::<SocketAddr>().unwrap(),
            "[fd00::2]:7341".parse().unwrap()
        ]
    );
    assert!(db.remove_link_address(v4).unwrap());
    let mapped = "::ffff:10.0.0.9".parse().unwrap();
    let canonical = "10.0.0.9".parse().unwrap();
    assert_eq!(db.add_link_address(mapped).unwrap(), vec![canonical, v6]);
    assert_eq!(db.add_link_address(canonical).unwrap(), vec![canonical, v6]);
    assert!(db.remove_link_address(canonical).unwrap());
    assert!(!db.remove_link_address(canonical).unwrap());
    db.add_link_address(mapped).unwrap();
    assert!(db.remove_link_address(mapped).unwrap());
    let node = iroh::SecretKey::generate();
    db.found(&node, "garden", &temp.link()).unwrap();
    db.forget().unwrap();
    assert_eq!(db.link_addresses().unwrap(), vec![v6]);
    drop(db);
    assert_eq!(temp.open().link_addresses().unwrap(), vec![v6]);
}

#[test]
fn own_link_addresses_refuse_unusable_and_scoped_ips() {
    let temp = Temp::new();
    let mut db = temp.open();
    for address in [
        "0.0.0.0",
        "::",
        "224.0.0.1",
        "255.255.255.255",
        "ff02::1",
        "fe80::1",
        "febf::1",
    ] {
        let ip = address.parse().unwrap();
        assert_eq!(db.add_link_address(ip), Err(NOT_LINK_ADDRESS), "{address}");
        assert!(!db.remove_link_address(ip).unwrap());
        assert!(db.link_addresses().unwrap().is_empty());
    }
}

#[test]
fn own_link_addresses_report_damaged_rows() {
    let temp = Temp::new();
    let db = temp.open();
    db.conn
        .execute("INSERT INTO link_addresses VALUES ('garden.local', 4)", [])
        .unwrap();
    assert_eq!(db.link_addresses(), Err(READ));
    assert_eq!(db.direct_addrs(), Err(READ));
}

fn damaged_link_address(address: &str, family: i64) {
    let temp = Temp::new();
    let db = temp.open();
    db.conn
        .execute(
            "INSERT INTO link_addresses VALUES (?1, ?2)",
            params![address, family],
        )
        .unwrap();
    assert_eq!(db.link_addresses(), Err(READ));
    assert_eq!(db.direct_addrs(), Err(READ));
}

#[test]
fn own_link_addresses_report_damaged_scope() {
    damaged_link_address("fe80::1", 6);
}

#[test]
fn own_link_addresses_report_damaged_family() {
    damaged_link_address("10.0.0.2", 6);
}

#[test]
fn own_link_addresses_report_damaged_mapped() {
    damaged_link_address("::ffff:10.0.0.2", 6);
}

#[test]
fn own_link_addresses_report_damaged_text() {
    damaged_link_address("FD00::2", 6);
}

#[test]
fn own_link_addresses_remove_damaged_scope() {
    let temp = Temp::new();
    let mut db = temp.open();
    db.conn
        .execute("INSERT INTO link_addresses VALUES ('fe80::1', 6)", [])
        .unwrap();
    assert!(db.remove_link_address("fe80::1".parse().unwrap()).unwrap());
    assert!(db.link_addresses().unwrap().is_empty());
}

#[test]
fn own_link_addresses_remove_damaged_mapped() {
    let temp = Temp::new();
    let mut db = temp.open();
    db.conn
        .execute(
            "INSERT INTO link_addresses VALUES ('::ffff:10.0.0.2', 6)",
            [],
        )
        .unwrap();
    assert!(db.remove_link_address("10.0.0.2".parse().unwrap()).unwrap());
    assert!(db.link_addresses().unwrap().is_empty());
}

#[test]
fn own_link_addresses_remove_damaged_text() {
    let temp = Temp::new();
    let mut db = temp.open();
    let ip = "fd00::2".parse().unwrap();
    for text in ["FD00::2", "fd00:0:0:0:0:0:0:2"] {
        db.conn
            .execute("INSERT INTO link_addresses VALUES (?1, 6)", [text])
            .unwrap();
        assert!(db.remove_link_address(ip).unwrap(), "{text}");
        assert!(db.link_addresses().unwrap().is_empty());
    }
    assert_eq!(db.add_link_address(ip).unwrap(), vec![ip]);
}

#[test]
fn own_link_addresses_add_rolls_back_on_a_damaged_row() {
    let temp = Temp::new();
    let mut db = temp.open();
    db.conn
        .execute("INSERT INTO link_addresses VALUES ('fe80::1', 6)", [])
        .unwrap();
    assert_eq!(db.add_link_address("10.0.0.2".parse().unwrap()), Err(READ));
    db.conn
        .execute("DELETE FROM link_addresses WHERE ip = 'fe80::1'", [])
        .unwrap();
    assert!(db.link_addresses().unwrap().is_empty());
}

#[test]
fn migrates_schema_three_preserving_fleet_and_computers() {
    let temp = Temp::new();
    key::private_folder(&temp.0).unwrap();
    let conn = Connection::open(temp.path()).unwrap();
    for schema in [SCHEMA_1, SCHEMA_2, SCHEMA_3] {
        conn.execute_batch(schema).unwrap();
    }
    conn.pragma_update(None, "user_version", 3).unwrap();
    let node = iroh::SecretKey::generate();
    let record = fleet::found(&node, "garden").unwrap().0;
    conn.execute(
        "INSERT INTO fleet VALUES (1, ?1)",
        [serde_json::to_string(&record).unwrap()],
    )
    .unwrap();
    conn.execute("INSERT INTO local VALUES (1, 7, NULL)", [])
        .unwrap();
    let peer = iroh::SecretKey::generate().public();
    let old = FleetDb {
        conn,
        folder: temp.0.clone(),
    };
    computer(
        &old,
        &peer,
        "birch",
        State::Accepted,
        Some(&node.public()),
        &addr(),
    );
    drop(old);
    let mut db = temp.open();
    assert_eq!(
        db.conn
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
    assert_eq!(db.fleet().unwrap(), Some(record));
    assert_eq!(db.computers().unwrap()[0].key, peer.to_string());
    let ip = "10.0.0.2".parse().unwrap();
    assert_eq!(db.add_link_address(ip).unwrap(), vec![ip]);
}

#[test]
fn migrates_schema_four_preserving_addresses() {
    let temp = Temp::new();
    key::private_folder(&temp.0).unwrap();
    let conn = Connection::open(temp.path()).unwrap();
    for schema in [SCHEMA_1, SCHEMA_2, SCHEMA_3, SCHEMA_4] {
        conn.execute_batch(schema).unwrap();
    }
    conn.execute("INSERT INTO link_addresses VALUES ('10.0.0.2', 4)", [])
        .unwrap();
    conn.pragma_update(None, "user_version", 4).unwrap();
    drop(conn);
    let db = temp.open();
    assert_eq!(
        db.conn
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
    assert_eq!(
        db.link_addresses().unwrap(),
        vec!["10.0.0.2".parse::<IpAddr>().unwrap()]
    );
    for table in ["delivery_folders", "arrivals"] {
        assert_eq!(
            db.conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_schema WHERE type='table' AND name=?1",
                    [table],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            1
        );
    }
}

#[test]
fn migrates_schema_sixteen_arrivals_without_guessing_network() {
    for has_fleet in [true, false] {
        let temp = Temp::new();
        key::private_folder(&temp.0).unwrap();
        let conn = Connection::open(temp.path()).unwrap();
        for schema in [
            SCHEMA_1, SCHEMA_2, SCHEMA_3, SCHEMA_4, SCHEMA_5, SCHEMA_6, SCHEMA_7, SCHEMA_8,
            SCHEMA_9, SCHEMA_10, SCHEMA_11, SCHEMA_12, SCHEMA_13, SCHEMA_14, SCHEMA_15, SCHEMA_16,
        ] {
            conn.execute_batch(schema).unwrap();
        }
        let record = fleet::found(&iroh::SecretKey::generate(), "garden")
            .unwrap()
            .0;
        if has_fleet {
            conn.execute(
                "INSERT INTO fleet VALUES (1, ?1)",
                [serde_json::to_string(&record).unwrap()],
            )
            .unwrap();
        }
        conn.execute("INSERT INTO arrivals (app, name, size, computer, key, at) VALUES ('notes', 'letter', 5, 'birch', ?1, 2.0)", ["b".repeat(64)]).unwrap();
        conn.pragma_update(None, "user_version", 16).unwrap();
        drop(conn);
        let db = temp.open();
        assert_eq!(
            db.conn
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            SCHEMA_VERSION
        );
        let arrival = db
            .conn
            .query_row("SELECT network, scope FROM arrivals", [], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .unwrap();
        assert_eq!(arrival, (String::new(), "personal".into()));
        let rows = db.arrivals("notes", 0, 10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "letter");
    }
}

#[test]
fn delivery_folder_sets_replaces_clears_and_survives_forgetting() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let first = temp.0.join("first");
    let second = temp.0.join("second");
    assert_eq!(db.delivery_folder("notes").unwrap(), None);
    assert_eq!(db.set_delivery_folder("notes", &first, None), Ok(()));
    assert_eq!(
        db.delivery_folder("notes").unwrap().map(|f| f.path),
        Some(first.clone())
    );
    assert_eq!(db.set_delivery_folder("notes", &second, None), Ok(()));
    db.forget().unwrap();
    drop(db);
    let mut db = temp.open();
    assert_eq!(
        db.delivery_folder("notes").unwrap().map(|f| f.path),
        Some(second.clone())
    );
    assert!(db.clear_delivery_folder("notes").unwrap());
    assert!(!db.clear_delivery_folder("notes").unwrap());
    assert!(first.is_dir());
    assert!(second.is_dir());
    assert_eq!(db.delivery_folder("notes").unwrap(), None);
}

#[test]
fn delivery_folder_keeps_the_apps_personal_only_choice() {
    let temp = Temp::new();
    let mut db = temp.open();
    let first = temp.0.join("first");
    let second = temp.0.join("second");
    let choice = |db: &FleetDb| {
        let folder = db.delivery_folder("notes").unwrap().unwrap();
        let (_, listed) = db.delivery_folders().unwrap().remove(0);
        assert_eq!(listed, folder);
        folder.personal_only
    };
    db.set_delivery_folder("notes", &first, None).unwrap();
    assert!(!choice(&db), "the choice starts as false");
    // The folder Radio already made takes the choice in place, and one left out keeps it.
    db.set_delivery_folder("notes", &first, Some(true)).unwrap();
    assert!(choice(&db));
    db.set_delivery_folder("notes", &first, None).unwrap();
    assert!(choice(&db));
    drop(db);
    let mut db = temp.open();
    assert!(choice(&db));
    // A new folder for the same app keeps it too.
    db.set_delivery_folder("notes", &second, None).unwrap();
    assert!(choice(&db));
    db.set_delivery_folder("notes", &second, Some(false)).unwrap();
    assert!(!choice(&db));
    db.set_delivery_folder("notes", &temp.0.join("third"), Some(true))
        .unwrap();
    assert!(choice(&db));
    // A folder that is refused changes nothing.
    fs::create_dir(temp.0.join("taken")).unwrap();
    assert_eq!(
        db.set_delivery_folder("notes", &temp.0.join("taken"), Some(false)),
        Err("the folder already exists; name a new one")
    );
    assert!(choice(&db));
    // Clearing forgets the choice.
    assert!(db.clear_delivery_folder("notes").unwrap());
    db.set_delivery_folder("notes", &temp.0.join("fourth"), None)
        .unwrap();
    assert!(!choice(&db));
}

#[test]
fn migrates_schema_twenty_one_keeping_folders_open_to_networks() {
    let temp = Temp::new();
    let mut db = temp.open();
    let folder = temp.0.join("folder");
    db.set_delivery_folder("notes", &folder, None).unwrap();
    let before = db.delivery_folder("notes").unwrap();
    db.conn
        .execute_batch(
            "DROP TABLE linked_networks; DROP TABLE blocked_participants; DROP TABLE out_notice; DROP TABLE relay_out; ALTER TABLE relay_outbox DROP COLUMN answered; DROP TABLE moderation; ALTER TABLE delivery_folders DROP COLUMN personal_only; PRAGMA user_version = 21;",
        )
        .unwrap();
    drop(db);
    let db = temp.open();
    assert_eq!(stored_version(&temp.path()).unwrap(), SCHEMA_VERSION);
    assert_eq!(db.delivery_folder("notes").unwrap(), before);
    assert!(!before.unwrap().personal_only);
}

#[test]
fn delivery_folder_rejects_bad_app_name() {
    let temp = Temp::new();
    let mut db = temp.open();
    assert_eq!(
        db.set_delivery_folder("Bad/name", &temp.0, None),
        Err("not an app name")
    );
    assert_eq!(db.delivery_folder("Bad/name").unwrap(), None);
}

#[test]
fn delivery_folder_requires_absolute_path() {
    let temp = Temp::new();
    let mut db = temp.open();
    assert_eq!(
        db.set_delivery_folder("notes", Path::new("relative"), None),
        Err("the folder must be an absolute path")
    );
    assert_eq!(db.delivery_folder("notes").unwrap(), None);
}

#[test]
fn delivery_folder_reregisters_same_identity_and_refuses_other_app() {
    let temp = Temp::new();
    let mut db = temp.open();
    let folder = temp.0.join("folder");
    db.set_delivery_folder("notes", &folder, None).unwrap();
    let first = db.delivery_folder("notes").unwrap();
    assert_eq!(db.set_delivery_folder("notes", &folder, None), Ok(()));
    assert_eq!(db.delivery_folder("notes").unwrap(), first);
    assert_eq!(
        db.set_delivery_folder("garden", &folder, None),
        Err("that folder is another app's")
    );
    assert_eq!(
        db.set_delivery_folder("garden", &folder.join(".."), None),
        Err("not a folder name")
    );
}

#[test]
fn arrivals_list_in_id_order_after_cursor_and_survive_forgetting() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    assert_eq!(
        db.add_arrival("notes", "first.txt", 19, "birch", &"a".repeat(64), 30.0, "", "personal"),
        Ok(1)
    );
    assert_eq!(
        db.add_arrival("other", "other.txt", 1, "cedar", &"a".repeat(64), 0.0, "", "personal"),
        Ok(2)
    );
    assert_eq!(
        db.add_arrival("notes", "second.txt", 20, "cedar", &"a".repeat(64), 10.0, "", "personal"),
        Ok(3)
    );
    assert_eq!(
        db.arrivals("notes", 0, 10).unwrap(),
        vec![
            Arrival {
                id: 1,
                app: "notes".into(),
                name: "first.txt".into(),
                size: 19,
                computer: "birch".into(),
                key: "a".repeat(64),
                network: "".into(),
                scope: "personal".into(),
                at: 30.0
            },
            Arrival {
                id: 3,
                app: "notes".into(),
                name: "second.txt".into(),
                size: 20,
                computer: "cedar".into(),
                key: "a".repeat(64),
                network: "".into(),
                scope: "personal".into(),
                at: 10.0
            },
        ]
    );
    db.forget().unwrap();
    drop(db);
    let db = temp.open();
    assert_eq!(
        db.arrivals("notes", 1, 10)
            .unwrap()
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        vec![3]
    );
    assert!(db.arrivals("notes", 3, 10).unwrap().is_empty());
}

#[test]
fn arrivals_clamp_page_limit() {
    let temp = Temp::new();
    let mut db = temp.open();
    for _ in 0..501 {
        db.add_arrival("notes", "note.txt", 1, "birch", &"a".repeat(64), 0.0, "", "personal")
            .unwrap();
    }
    assert_eq!(db.arrivals("notes", 0, 0).unwrap().len(), 1);
    assert_eq!(db.arrivals("notes", 0, usize::MAX).unwrap().len(), 500);
}

#[test]
fn arrivals_keep_ten_thousand_per_app() {
    let temp = Temp::new();
    let mut db = temp.open();
    db.add_arrival("other", "kept.txt", 1, "cedar", &"a".repeat(64), 0.0, "", "personal")
        .unwrap();
    for _ in 0..10_005 {
        db.add_arrival("notes", "note.txt", 1, "birch", &"a".repeat(64), 0.0, "", "personal")
            .unwrap();
    }
    let first = db.arrivals("notes", 0, 1).unwrap();
    assert_eq!(first[0].id, 7);
    let mut after = 0;
    let mut count = 0;
    loop {
        let rows = db.arrivals("notes", after, 500).unwrap();
        if rows.is_empty() {
            break;
        }
        count += rows.len();
        after = rows.last().unwrap().id;
    }
    assert_eq!(count, 10_000);
    assert_eq!(db.arrivals("other", 0, 10).unwrap()[0].name, "kept.txt");
}

#[test]
fn delivery_make_new_path_private() {
    let temp = Temp::new();
    let mut db = temp.open();
    let folder = temp.0.join("new-folder");
    assert_eq!(db.set_delivery_folder("notes", &folder, None), Ok(()));
    assert_eq!(fs::metadata(folder).unwrap().mode() & 0o7777, 0o700);
}
#[test]
fn delivery_make_refuses_existing_paths() {
    let temp = Temp::new();
    let mut db = temp.open();
    assert_eq!(
        db.set_delivery_folder("notes", &temp.0, None),
        Err("the folder already exists; name a new one")
    );
}

#[test]
fn delivery_make_refuses_file_link_and_dot_components() {
    let temp = Temp::new();
    let mut db = temp.open();
    let file = temp.0.join("file");
    fs::write(&file, []).unwrap();
    let link = temp.0.join("link");
    std::os::unix::fs::symlink(&temp.0, &link).unwrap();
    for path in [&file, &link] {
        assert_eq!(
            db.set_delivery_folder("notes", path, None),
            Err("the folder already exists; name a new one")
        );
    }
    for path in [temp.0.join("."), temp.0.join(".."), PathBuf::from("/")] {
        assert_eq!(
            db.set_delivery_folder("notes", &path, None),
            Err("not a folder name")
        );
    }
}
#[test]
fn delivery_make_reregistration_refuses_a_replaced_folder() {
    let temp = Temp::new();
    let mut db = temp.open();
    let path = temp.0.join("folder");
    db.set_delivery_folder("notes", &path, None).unwrap();
    fs::rename(&path, temp.0.join("moved")).unwrap();
    fs::create_dir(&path).unwrap();
    assert_eq!(
        db.set_delivery_folder("notes", &path, None),
        Err("the folder already exists; name a new one")
    );
}

#[test]
fn delivery_make_trailing_slashes_share_the_same_path() {
    let temp = Temp::new();
    let mut db = temp.open();
    let path = temp.0.join("folder");
    let slashed = PathBuf::from(format!("{}///", path.display()));
    db.set_delivery_folder("notes", &slashed, None).unwrap();
    let first = db.delivery_folder("notes").unwrap().unwrap();
    assert_eq!(first.path, path);
    assert_eq!(db.set_delivery_folder("notes", &path, None), Ok(()));
    assert_eq!(db.delivery_folder("notes").unwrap(), Some(first));
    assert_eq!(
        db.set_delivery_folder("garden", &slashed, None),
        Err("that folder is another app's")
    );
}

#[test]
fn a_failed_delivery_folder_row_leaves_no_new_folder() {
    let temp = Temp::new();
    let mut db = temp.open();
    let original = temp.0.join("original");
    db.set_delivery_folder("notes", &original, None).unwrap();
    db.conn.execute_batch("CREATE TRIGGER refuse_folder BEFORE INSERT ON delivery_folders BEGIN SELECT RAISE(ABORT, 'refuse'); END;").unwrap();
    let replacement = temp.0.join("replacement");
    assert_eq!(db.set_delivery_folder("notes", &replacement, None), Err(WRITE));
    assert!(!replacement.exists());
    assert!(original.is_dir());
    assert_eq!(db.delivery_folder("notes").unwrap().unwrap().path, original);
}

fn insert_computer(db: &FleetDb, key: &str, addrs: &[SocketAddr]) {
    db.conn
        .execute(
            "INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added) VALUES (?1, 'birch', 'accepted', NULL, 0, ?2, 0)",
            params![key, serde_json::to_string(addrs).unwrap()],
        )
        .unwrap();
}

#[test]
fn migrates_schema_five_adding_the_last_address() {
    let temp = Temp::new();
    key::private_folder(&temp.0).unwrap();
    let conn = Connection::open(temp.path()).unwrap();
    for schema in [SCHEMA_1, SCHEMA_2, SCHEMA_3, SCHEMA_4, SCHEMA_5] {
        conn.execute_batch(schema).unwrap();
    }
    let key = "a".repeat(64);
    conn.execute(
        "INSERT INTO computers VALUES (?1, 'birch', 'accepted', NULL, 0, '[\"10.0.0.2:7341\"]', 0)",
        [&key],
    )
    .unwrap();
    conn.pragma_update(None, "user_version", 5).unwrap();
    drop(conn);
    let db = temp.open();
    assert_eq!(
        db.conn
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
    assert_eq!(
        find_computer(&db.conn, &key).unwrap().unwrap().addrs,
        vec!["10.0.0.2:7341".parse::<SocketAddr>().unwrap()]
    );
    assert_eq!(db.last_addr(&key).unwrap(), None);
}

#[test]
fn the_address_that_last_worked_is_listed_first() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let key = iroh::SecretKey::generate().public().to_string();
    let stale: SocketAddr = "10.0.0.9:7341".parse().unwrap();
    let good: SocketAddr = "10.0.0.2:7341".parse().unwrap();
    insert_computer(&db, &key, &[stale, good]);
    assert_eq!(db.computer(&key).unwrap().addrs, vec![stale, good]);
    assert_eq!(db.used(&key, good), Ok(true));
    assert_eq!(db.last_addr(&key).unwrap(), Some(good));
    assert_eq!(db.computer(&key).unwrap().addrs, vec![good, stale]);
    assert_eq!(db.computer("birch").unwrap().addrs, vec![good, stale]);
    assert_eq!(db.computers().unwrap()[0].addrs, vec![good, stale]);
    let none = iroh::SecretKey::generate().public();
    assert_eq!(db.recipients(&none).unwrap()[0].1, vec![good, stale]);
    drop(db);
    let mut db = temp.open();
    assert_eq!(db.computer(&key).unwrap().addrs, vec![good, stale]);
    assert_eq!(db.used(&key, stale), Ok(true));
    assert_eq!(db.computer(&key).unwrap().addrs, vec![stale, good]);
}

#[test]
fn an_address_the_computer_never_gave_is_not_kept() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let key = iroh::SecretKey::generate().public().to_string();
    let first: SocketAddr = "10.0.0.9:7341".parse().unwrap();
    let second: SocketAddr = "10.0.0.2:7341".parse().unwrap();
    insert_computer(&db, &key, &[first, second]);
    assert_eq!(db.used(&key, "10.0.0.7:7341".parse().unwrap()), Ok(false));
    assert_eq!(db.last_addr(&key).unwrap(), None);
    assert_eq!(db.computer(&key).unwrap().addrs, vec![first, second]);
    let unknown = iroh::SecretKey::generate().public().to_string();
    assert_eq!(db.used(&unknown, second), Ok(false));
    db.conn
        .execute(
            "UPDATE computers SET state = 'blocked' WHERE key = ?1",
            [&key],
        )
        .unwrap();
    assert_eq!(db.used(&key, second), Ok(false));
    assert_eq!(db.last_addr(&key).unwrap(), None);
}

#[test]
fn a_last_address_the_computer_no_longer_gives_is_not_listed() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let key = iroh::SecretKey::generate().public().to_string();
    let old: SocketAddr = "10.0.0.9:7341".parse().unwrap();
    let new: SocketAddr = "10.0.0.2:7341".parse().unwrap();
    insert_computer(&db, &key, &[new, old]);
    assert_eq!(db.used(&key, old), Ok(true));
    db.conn
        .execute(
            "UPDATE computers SET addrs = ?2 WHERE key = ?1",
            params![key, serde_json::to_string(&[new]).unwrap()],
        )
        .unwrap();
    assert_eq!(db.computer(&key).unwrap().addrs, vec![new]);
}

#[test]
fn the_status_file_sits_beside_the_fleet_store() {
    let temp = Temp::new();
    let db = temp.open();
    assert_eq!(
        db.status_path(),
        temp.0.canonicalize().unwrap().join(STATUS_FILE)
    );
}

#[test]
fn announcements_are_kept_only_when_signed_for_this_fleet_by_a_member_and_newer() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = iroh::SecretKey::generate();
    computer(&db, &peer.public(), "birch", State::Accepted, None, &addr());
    let at = |db: &FleetDb, version| {
        topic::announce(&computer_record(db, &peer, "birch", version), &peer)
    };
    let mut forged = topic::announce(
        &computer_record(&db, &peer, "birch", 5),
        &iroh::SecretKey::generate(),
    );
    forged.key = peer.public().to_string();
    let mut other_fleet = computer_record(&db, &peer, "birch", 5).body;
    other_fleet.fleet = "ab".repeat(32);
    let stranger = iroh::SecretKey::generate();
    for (announcement, phrase) in [
        (forged, "the announcement's signature does not verify"),
        (
            topic::announce(&computer_record::sign(other_fleet, &peer), &peer),
            "the announcement's signature does not verify",
        ),
        (
            topic::announce(&computer_record(&db, &stranger, "cedar", 5), &stranger),
            "no such computer",
        ),
        (
            topic::announce(&computer_record(&db, &node, "garden", 5), &node),
            "the announcement is this computer's own",
        ),
    ] {
        assert_eq!(
            db.apply_announcement(&node.public(), &announcement),
            Err(phrase)
        );
        assert_eq!(count(&db, "announcements"), 0);
    }
    let fifth = at(&db, 5);
    db.apply_announcement(&node.public(), &fifth).unwrap();
    assert_eq!(db.announcement(&peer.public()), Ok(Some(fifth.clone())));
    for version in [4, 5] {
        assert_eq!(
            db.apply_announcement(&node.public(), &at(&db, version)),
            Err("the announcement is not newer")
        );
        assert_eq!(db.announcement(&peer.public()), Ok(Some(fifth.clone())));
    }
    db.apply_computer(&node.public(), &computer_record(&db, &peer, "birch", 7))
        .unwrap();
    for version in [6, 7] {
        assert_eq!(
            db.apply_announcement(&node.public(), &at(&db, version)),
            Err("the announcement is not newer")
        );
    }
    let eighth = at(&db, 8);
    db.apply_announcement(&node.public(), &eighth).unwrap();
    assert_eq!(db.announcement(&peer.public()), Ok(Some(eighth)));
    assert_eq!(count(&db, "announcements"), 1);
}

#[test]
fn announcements_of_removed_computers_are_dropped_and_forgotten() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = iroh::SecretKey::generate();
    computer(
        &db,
        &peer.public(),
        "birch",
        State::Accepted,
        Some(&node.public()),
        &addr(),
    );
    let first = topic::announce(&computer_record(&db, &peer, "birch", 1), &peer);
    db.apply_announcement(&node.public(), &first).unwrap();
    assert_eq!(
        db.apply(
            &node.public(),
            "garden",
            &removal(&db, &peer, &peer.public(), 1),
            10.0
        ),
        Ok(Applied::Removed(peer.public()))
    );
    assert_eq!(count(&db, "announcements"), 0);
    assert_eq!(
        db.apply_announcement(
            &node.public(),
            &topic::announce(&computer_record(&db, &peer, "birch", 2), &peer)
        ),
        Err("the computer was removed")
    );
    let empty_temp = Temp::new();
    let mut empty = empty_temp.open();
    assert_eq!(
        empty.apply_announcement(&node.public(), &first),
        Err("not in a fleet")
    );
}

#[test]
fn fetched_records_are_refused_unless_the_computer_is_accepted() {
    for state in [State::Accepted, State::Pending] {
        let temp = Temp::new();
        let (mut db, node) = temp.found();
        let peer = iroh::SecretKey::generate();
        computer(&db, &peer.public(), "birch", state, None, &addr());
        let fifth = computer_record(&db, &peer, "birch", 5);
        db.apply_announcement(&node.public(), &topic::announce(&fifth, &peer))
            .unwrap();
        if state == State::Accepted {
            db.block("birch").unwrap();
        }
        assert_eq!(
            db.apply_fetched(&node.public(), &fifth),
            Err("the computer is not accepted")
        );
        assert!(db.computer_records().unwrap().is_empty());
    }
}

#[test]
fn fetched_records_are_applied_only_when_they_match_the_newest_announcement() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = iroh::SecretKey::generate();
    let other = iroh::SecretKey::generate();
    computer(&db, &peer.public(), "birch", State::Accepted, None, &addr());
    computer(
        &db,
        &other.public(),
        "cedar",
        State::Accepted,
        None,
        &addr(),
    );
    let fifth = computer_record(&db, &peer, "birch", 5);
    assert_eq!(
        db.apply_fetched(&node.public(), &fifth),
        Err("no announcement for that record")
    );
    db.apply_announcement(&node.public(), &topic::announce(&fifth, &peer))
        .unwrap();
    let mut changed = fifth.body.clone();
    changed.addrs = addr();
    db.apply_announcement(
        &node.public(),
        &topic::announce(&computer_record(&db, &other, "cedar", 5), &other),
    )
    .unwrap();
    for (record, phrase) in [
        (
            computer_record::sign(changed, &peer),
            "the record is not the one announced",
        ),
        (
            computer_record(&db, &peer, "birch", 4),
            "the record is not the one announced",
        ),
        (
            computer_record(&db, &peer, "birch", 6),
            "the record is not the one announced",
        ),
        (
            computer_record(&db, &other, "cedar", 6),
            "the record is not the one announced",
        ),
    ] {
        assert_eq!(db.apply_fetched(&node.public(), &record), Err(phrase));
        assert!(db.computer_records().unwrap().is_empty());
    }
    db.apply_fetched(&node.public(), &fifth).unwrap();
    assert_eq!(db.computer_record(&peer.public()), Ok(Some(fifth.clone())));
    assert_eq!(
        db.apply_fetched(&node.public(), &fifth),
        Err("the computer record is not newer")
    );
    let sixth = computer_record(&db, &peer, "birch", 6);
    db.apply_announcement(&node.public(), &topic::announce(&sixth, &peer))
        .unwrap();
    assert_eq!(
        db.apply_fetched(&node.public(), &fifth),
        Err("the record is not the one announced")
    );
    db.apply_fetched(&node.public(), &sixth).unwrap();
    assert_eq!(db.computer_records().unwrap(), vec![sixth]);
}

#[test]
fn topic_messages_are_checked_before_they_are_applied() {
    let mut bar = topic::ReceiveBar::new();
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let inviter = iroh::SecretKey::generate();
    computer(
        &db,
        &inviter.public(),
        "orchard",
        State::Accepted,
        None,
        &addr(),
    );
    let mut oversized = TopicMessage::Announcement(topic::announce(
        &computer_record(&db, &inviter, "orchard", 1),
        &inviter,
    ))
    .encode()
    .unwrap();
    oversized.resize(TOPIC_MESSAGE_MAX + 1, b' ');
    let mut forged = topic::announce(&computer_record(&db, &inviter, "orchard", 1), &node);
    forged.key = inviter.public().to_string();
    for (bytes, phrase) in [
        (oversized, "the topic message is too large"),
        (b"{}".to_vec(), "not a topic message"),
        (
            TopicMessage::Announcement(forged).encode().unwrap(),
            "the announcement's signature does not verify",
        ),
    ] {
        assert_eq!(
            topic::receive(&mut db, &mut bar, &node.public(), "garden", &bytes, 10.0),
            Err(phrase)
        );
        assert_eq!(count(&db, "announcements"), 0);
        assert_eq!(count(&db, "records"), 0);
    }
    let newcomer = iroh::SecretKey::generate();
    let introduction = TopicMessage::Record(intro(&db, &inviter, &newcomer, "willow", 1))
        .encode()
        .unwrap();
    assert_eq!(
        topic::receive(
            &mut db,
            &mut bar,
            &node.public(),
            "garden",
            &introduction,
            10.0
        ),
        Ok(Received::Record(Applied::Added { pending: true }))
    );
    assert_eq!(
        topic::receive(
            &mut db,
            &mut bar,
            &node.public(),
            "garden",
            &introduction,
            11.0
        ),
        Err("the record was already seen")
    );
    let announcement = TopicMessage::Announcement(topic::announce(
        &computer_record(&db, &newcomer, "willow", 1),
        &newcomer,
    ))
    .encode()
    .unwrap();
    assert_eq!(
        topic::receive(
            &mut db,
            &mut bar,
            &node.public(),
            "garden",
            &announcement,
            12.0
        ),
        Ok(Received::Announcement(
            db.announcement(&newcomer.public()).unwrap().unwrap()
        ))
    );
    assert_eq!(
        topic::receive(
            &mut db,
            &mut bar,
            &node.public(),
            "garden",
            &announcement,
            312.0
        ),
        Err("the announcement is not newer")
    );
}

#[test]
fn a_removal_beats_its_introduction_in_either_order() {
    let mut bar = topic::ReceiveBar::new();
    for removal_first in [false, true] {
        let temp = Temp::new();
        let (mut db, node) = temp.found();
        let inviter = iroh::SecretKey::generate();
        computer(
            &db,
            &inviter.public(),
            "orchard",
            State::Accepted,
            None,
            &addr(),
        );
        let newcomer = iroh::SecretKey::generate();
        let introduction = TopicMessage::Record(intro(&db, &inviter, &newcomer, "willow", 1))
            .encode()
            .unwrap();
        let removed = TopicMessage::Record(removal(&db, &inviter, &newcomer.public(), 2))
            .encode()
            .unwrap();
        let order = if removal_first {
            [&removed, &introduction]
        } else {
            [&introduction, &removed]
        };
        for (i, bytes) in order.into_iter().enumerate() {
            topic::receive(
                &mut db,
                &mut bar,
                &node.public(),
                "garden",
                bytes,
                10.0 + i as f64,
            )
            .unwrap();
        }
        assert_eq!(db.standing(&newcomer.public()), Ok(Standing::Refused));
        assert!(tombstoned(&db.conn, &newcomer.public().to_string()).unwrap());
        assert_eq!(
            find_computer(&db.conn, &newcomer.public().to_string()),
            Ok(None)
        );
    }
}

#[test]
fn migrates_version_six_with_an_announcements_table() {
    let temp = Temp::new();
    let (db, _) = temp.found();
    db.conn
        .execute_batch("DROP TABLE linked_networks; DROP TABLE blocked_participants; DROP TABLE out_notice; DROP TABLE relay_out; DROP TABLE moderation; ALTER TABLE delivery_folders DROP COLUMN personal_only; ALTER TABLE computers DROP COLUMN last_seen; ALTER TABLE arrivals DROP COLUMN network; ALTER TABLE arrivals DROP COLUMN scope; DROP TABLE IF EXISTS later_personal; DROP TABLE IF EXISTS shared_computer; DROP TABLE work_together; DROP TABLE known_relays; DROP TABLE relay_outbox; DROP TABLE relay_push; DROP TABLE IF EXISTS membership_records; DROP TABLE fleet_records; ALTER TABLE local DROP COLUMN own_key; DROP TABLE code_issues; DROP TABLE networks; DROP TABLE announcements; PRAGMA user_version = 6;")
        .unwrap();
    drop(db);
    let db = temp.open();
    assert_eq!(
        db.conn
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
    assert_eq!(count(&db, "announcements"), 0);
    assert!(db.fleet().unwrap().is_some());
}

fn announcement_bytes(db: &FleetDb, peer: &iroh::SecretKey, version: u64) -> Vec<u8> {
    TopicMessage::Announcement(topic::announce(
        &computer_record(db, peer, "beta", version),
        peer,
    ))
    .encode()
    .unwrap()
}

fn accepted_peer(db: &FleetDb) -> iroh::SecretKey {
    let peer = iroh::SecretKey::generate();
    computer(db, &peer.public(), "beta", State::Accepted, None, &addr());
    peer
}

const WINDOW_ERROR: &str = "an announcement from this computer was kept less than 5 minutes ago";

#[test]
fn receive_bar_opens_at_exactly_five_minutes() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = accepted_peer(&db);
    let mut bar = topic::ReceiveBar::new();
    let first = announcement_bytes(&db, &peer, 1);
    let newer = announcement_bytes(&db, &peer, 2);
    topic::receive(&mut db, &mut bar, &node.public(), "alpha", &first, 0.0).unwrap();
    let held = db.announcement(&peer.public()).unwrap();
    assert_eq!(
        topic::receive(&mut db, &mut bar, &node.public(), "alpha", &newer, 299.0),
        Err(WINDOW_ERROR)
    );
    assert_eq!(db.announcement(&peer.public()).unwrap(), held);
    assert!(topic::receive(&mut db, &mut bar, &node.public(), "alpha", &newer, 300.0).is_ok());
    assert_eq!(db.announcement(&peer.public()).unwrap().unwrap().version, 2);
}

#[test]
fn receive_bar_refuses_a_clock_that_is_not_finite() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = accepted_peer(&db);
    let mut bar = topic::ReceiveBar::new();
    let first = announcement_bytes(&db, &peer, 1);
    for now in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(
            topic::receive(&mut db, &mut bar, &node.public(), "alpha", &first, now),
            Err("the clock is not a finite number")
        );
        assert_eq!(db.announcement(&peer.public()).unwrap(), None);
    }
    topic::receive(&mut db, &mut bar, &node.public(), "alpha", &first, 100.0).unwrap();
    let held = db.announcement(&peer.public()).unwrap();
    let newer = announcement_bytes(&db, &peer, 2);
    for now in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(
            topic::receive(&mut db, &mut bar, &node.public(), "alpha", &newer, now),
            Err("the clock is not a finite number")
        );
    }
    assert_eq!(
        topic::receive(&mut db, &mut bar, &node.public(), "alpha", &newer, 101.0),
        Err(WINDOW_ERROR)
    );
    assert_eq!(db.announcement(&peer.public()).unwrap(), held);
}

#[test]
fn receive_bar_forgery_cannot_start_or_extend_a_window() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = accepted_peer(&db);
    let mut bar = topic::ReceiveBar::new();
    let forged = TopicMessage::Announcement(topic::announce(
        &computer_record(&db, &peer, "beta", 3),
        &node,
    ))
    .encode()
    .unwrap();
    assert_eq!(
        topic::receive(&mut db, &mut bar, &node.public(), "alpha", &forged, 0.0),
        Err("the announcement's signature does not verify")
    );
    assert_eq!(db.announcement(&peer.public()).unwrap(), None);
    let first = announcement_bytes(&db, &peer, 1);
    topic::receive(&mut db, &mut bar, &node.public(), "alpha", &first, 1.0).unwrap();
    let held = db.announcement(&peer.public()).unwrap();
    assert_eq!(
        topic::receive(&mut db, &mut bar, &node.public(), "alpha", &forged, 299.0),
        Err(WINDOW_ERROR)
    );
    assert_eq!(db.announcement(&peer.public()).unwrap(), held);
    let newer = announcement_bytes(&db, &peer, 2);
    topic::receive(&mut db, &mut bar, &node.public(), "alpha", &newer, 301.0).unwrap();
}

#[test]
fn receive_bar_not_newer_cannot_start_a_window() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = accepted_peer(&db);
    let first = topic::announce(&computer_record(&db, &peer, "beta", 1), &peer);
    db.apply_announcement(&node.public(), &first).unwrap();
    let mut bar = topic::ReceiveBar::new();
    let stale = TopicMessage::Announcement(first).encode().unwrap();
    assert_eq!(
        topic::receive(&mut db, &mut bar, &node.public(), "alpha", &stale, 0.0),
        Err("the announcement is not newer")
    );
    let newer = announcement_bytes(&db, &peer, 2);
    topic::receive(&mut db, &mut bar, &node.public(), "alpha", &newer, 1.0).unwrap();
    let newest = announcement_bytes(&db, &peer, 3);
    assert_eq!(
        topic::receive(&mut db, &mut bar, &node.public(), "alpha", &newest, 300.0),
        Err(WINDOW_ERROR)
    );
    topic::receive(&mut db, &mut bar, &node.public(), "alpha", &newest, 301.0).unwrap();
}

#[test]
fn receive_bar_keys_have_independent_windows() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = accepted_peer(&db);
    let other = iroh::SecretKey::generate();
    computer(
        &db,
        &other.public(),
        "gamma",
        State::Accepted,
        None,
        &addr(),
    );
    let mut bar = topic::ReceiveBar::new();
    for (key, now) in [(&peer, 0.0), (&other, 1.0)] {
        let bytes = announcement_bytes(&db, key, 1);
        assert!(topic::receive(&mut db, &mut bar, &node.public(), "alpha", &bytes, now).is_ok());
        assert_eq!(db.announcement(&key.public()).unwrap().unwrap().version, 1);
    }
    let bytes = announcement_bytes(&db, &peer, 2);
    assert_eq!(
        topic::receive(&mut db, &mut bar, &node.public(), "alpha", &bytes, 2.0),
        Err(WINDOW_ERROR)
    );
}

#[test]
fn receive_bar_never_holds_back_a_record() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = accepted_peer(&db);
    let mut bar = topic::ReceiveBar::new();
    let bytes = announcement_bytes(&db, &peer, 1);
    topic::receive(&mut db, &mut bar, &node.public(), "alpha", &bytes, 0.0).unwrap();
    let newcomer = iroh::SecretKey::generate();
    let bytes = TopicMessage::Record(intro(&db, &peer, &newcomer, "gamma", 1))
        .encode()
        .unwrap();
    assert_eq!(
        topic::receive(&mut db, &mut bar, &node.public(), "alpha", &bytes, 1.0),
        Ok(Received::Record(Applied::Added { pending: true }))
    );
    let bytes = announcement_bytes(&db, &peer, 2);
    assert_eq!(
        topic::receive(&mut db, &mut bar, &node.public(), "alpha", &bytes, 2.0),
        Err(WINDOW_ERROR)
    );
}

#[test]
fn receive_bar_clock_backwards_and_restart_clear_the_window() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = accepted_peer(&db);
    let mut bar = topic::ReceiveBar::new();
    for (version, now) in [(1, 100.0), (2, 99.0)] {
        let bytes = announcement_bytes(&db, &peer, version);
        topic::receive(&mut db, &mut bar, &node.public(), "alpha", &bytes, now).unwrap();
    }
    let bytes = announcement_bytes(&db, &peer, 3);
    assert_eq!(
        topic::receive(&mut db, &mut bar, &node.public(), "alpha", &bytes, 100.0),
        Err(WINDOW_ERROR)
    );
    drop(db);
    let mut db = temp.open();
    let mut bar = topic::ReceiveBar::new();
    assert!(topic::receive(&mut db, &mut bar, &node.public(), "alpha", &bytes, 100.0).is_ok());
}

#[test]
fn fetch_wanted_only_for_an_accepted_computer() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = iroh::SecretKey::generate();
    computer(&db, &peer.public(), "beta", State::Pending, None, &addr());
    let announcement = topic::announce(&computer_record(&db, &peer, "beta", 2), &peer);
    db.apply_announcement(&node.public(), &announcement)
        .unwrap();
    assert_eq!(db.fetch_wanted(&peer.public()), Ok(None));
    db.accept("beta").unwrap();
    assert_eq!(
        db.fetch_wanted(&peer.public()),
        Ok(Some(announcement.clone()))
    );
    db.block("beta").unwrap();
    assert_eq!(db.fetch_wanted(&peer.public()), Ok(None));
    db.accept("beta").unwrap();
    assert_eq!(db.fetch_wanted(&peer.public()), Ok(Some(announcement)));
    db.remove(&node, "beta", 10.0).unwrap();
    assert_eq!(db.fetch_wanted(&peer.public()), Ok(None));
}

#[test]
fn fetch_wanted_only_when_the_record_is_behind() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = accepted_peer(&db);
    let record = computer_record(&db, &peer, "beta", 2);
    let announcement = topic::announce(&record, &peer);
    db.apply_announcement(&node.public(), &announcement)
        .unwrap();
    assert_eq!(
        db.fetch_wanted(&peer.public()),
        Ok(Some(announcement.clone()))
    );
    db.apply_computer(&node.public(), &computer_record(&db, &peer, "beta", 1))
        .unwrap();
    assert_eq!(db.fetch_wanted(&peer.public()), Ok(Some(announcement)));
    db.apply_fetched(&node.public(), &record).unwrap();
    assert_eq!(db.fetch_wanted(&peer.public()), Ok(None));
    db.apply_computer(&node.public(), &computer_record(&db, &peer, "beta", 3))
        .unwrap();
    assert_eq!(db.fetch_wanted(&peer.public()), Ok(None));
}

#[test]
fn fetch_wanted_needs_a_held_announcement_and_a_known_computer() {
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = accepted_peer(&db);
    assert_eq!(db.fetch_wanted(&peer.public()), Ok(None));
    assert_eq!(
        db.fetch_wanted(&iroh::SecretKey::generate().public()),
        Ok(None)
    );
    let announcement = topic::announce(&computer_record(&db, &peer, "beta", 1), &peer);
    db.apply_announcement(&node.public(), &announcement)
        .unwrap();
    assert_eq!(db.fetch_wanted(&peer.public()), Ok(Some(announcement)));
}

#[test]
fn fetch_wanted_excludes_terminal_states_and_tombstones() {
    for left in [false, true] {
        let temp = Temp::new();
        let (mut db, node) = temp.found();
        let peer = accepted_peer(&db);
        let announcement = topic::announce(&computer_record(&db, &peer, "beta", 1), &peer);
        db.apply_announcement(&node.public(), &announcement)
            .unwrap();
        assert_eq!(db.fetch_wanted(&peer.public()), Ok(Some(announcement)));
        if left {
            let record = removal(&db, &peer, &peer.public(), 1);
            db.apply(&node.public(), "alpha", &record, 10.0).unwrap();
        } else {
            db.remove(&node, "beta", 10.0).unwrap();
        }
        assert_eq!(
            db.computers().unwrap()[0].state,
            if left { State::Left } else { State::Removed }
        );
        assert_eq!(db.fetch_wanted(&peer.public()), Ok(None));
    }
    let temp = Temp::new();
    let (mut db, node) = temp.found();
    let peer = accepted_peer(&db);
    let announcement = topic::announce(&computer_record(&db, &peer, "beta", 1), &peer);
    db.apply_announcement(&node.public(), &announcement)
        .unwrap();
    assert_eq!(
        db.fetch_wanted(&peer.public()),
        Ok(Some(announcement.clone()))
    );
    tombstone(&db, &peer.public(), &node.public());
    assert_eq!(db.announcement(&peer.public()), Ok(Some(announcement)));
    assert_eq!(db.fetch_wanted(&peer.public()), Ok(None));
}

#[test]
fn networks_follow_founding_forgetting_and_joining() {
    let temp = Temp::new();
    let mut db = temp.open();
    assert_eq!(count(&db, "networks"), 0);
    let node = iroh::SecretKey::generate();
    let (fleet, _) = db.found(&node, "garden", &temp.link()).unwrap();
    assert_eq!(
        db.conn
            .query_row(
                "SELECT id, name, scope, state, work_together FROM networks",
                [],
                |r| Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, bool>(4)?
                ))
            )
            .unwrap(),
        (
            fleet.body.id,
            "garden".into(),
            "personal".into(),
            "member".into(),
            false
        )
    );
    db.forget().unwrap();
    assert_eq!(count(&db, "networks"), 0);
    let (code, answer) = answer(&iroh::SecretKey::generate());
    db.joined(&node.public(), &code, &answer, 10.0).unwrap();
    assert_eq!(
        db.conn
            .query_row("SELECT id FROM networks", [], |r| r.get::<_, String>(0))
            .unwrap(),
        answer.fleet.body.id
    );
}

fn schema_seven_store(temp: &Temp, record: Option<&str>) {
    key::private_folder(&temp.0).unwrap();
    let conn = Connection::open(temp.path()).unwrap();
    for schema in [
        SCHEMA_1, SCHEMA_2, SCHEMA_3, SCHEMA_4, SCHEMA_5, SCHEMA_6, SCHEMA_7,
    ] {
        conn.execute_batch(schema).unwrap();
    }
    if let Some(record) = record {
        conn.execute("INSERT INTO fleet VALUES (1, ?1)", [record])
            .unwrap();
    }
    conn.pragma_update(None, "user_version", 7).unwrap();
}

#[test]
fn networks_migrate_schema_eight_preserving_rows_and_other_data() {
    let temp = Temp::new();
    let fleet = fleet::found(&iroh::SecretKey::generate(), "garden")
        .unwrap()
        .0;
    let text = serde_json::to_string(&fleet).unwrap();
    schema_seven_store(&temp, Some(&text));
    let conn = Connection::open(temp.path()).unwrap();
    conn.execute_batch(SCHEMA_8).unwrap();
    conn.execute(
        "INSERT INTO networks VALUES (?1, 'personal', 'garden', 'member', 0)",
        [&fleet.body.id],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO networks VALUES (?1, 'internal', 'birch', 'member', 1)",
        [&"a".repeat(64)],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO networks VALUES (?1, 'external', 'orchard', 'member', 1)",
        [&"b".repeat(64)],
    )
    .unwrap();
    conn.execute("INSERT INTO local VALUES (1, 17, NULL)", [])
        .unwrap();
    conn.pragma_update(None, "user_version", 8).unwrap();
    drop(conn);
    let db = temp.open();
    assert_eq!(
        db.conn
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
    assert_eq!(db.fleet().unwrap(), Some(fleet.clone()));
    assert_eq!(
        db.conn
            .query_row("SELECT next_counter FROM local", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        17
    );
    assert_eq!(
        db.networks().unwrap(),
        vec![
            Network {
                id: fleet.body.id,
                name: "garden".into(),
                scope: Scope::Personal,
                state: "member",
                work_together: false,
                direct_port: None
            },
            Network {
                id: "a".repeat(64),
                name: "birch".into(),
                scope: Scope::Internal,
                state: "member",
                work_together: true,
                direct_port: None
            },
            Network {
                id: "b".repeat(64),
                name: "orchard".into(),
                scope: Scope::External,
                state: "member",
                work_together: false,
                direct_port: None
            },
        ]
    );
    assert!(
        db.conn
            .execute(
                "INSERT INTO networks (id, scope, name, state, work_together) VALUES (?1, 'personal', 'extra', 'member', 0)",
                [&"c".repeat(64)]
            )
            .is_err()
    );
}

#[test]
fn networks_schema_accepts_left() {
    let temp = Temp::new();
    let db = temp.open();
    db.conn
        .execute(
            "INSERT INTO networks (id, scope, name, state, work_together) VALUES (?1, 'internal', 'birch', 'left', 1)",
            [&"a".repeat(64)],
        )
        .unwrap();
    db.conn
        .execute(
            "INSERT INTO networks (id, scope, name, state, work_together) VALUES (?1, 'external', 'orchard', 'left', 0)",
            [&"b".repeat(64)],
        )
        .unwrap();
    let rows = db.networks().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.state == "left"));
}

#[test]
fn networks_schema_refuses_external_work_together() {
    let temp = Temp::new();
    let db = temp.open();
    assert!(
        db.conn
            .execute(
                "INSERT INTO networks (id, scope, name, state, work_together) VALUES (?1, 'external', 'orchard', 'member', 1)",
                [&"b".repeat(64)]
            )
            .is_err()
    );
}

#[test]
fn networks_migrate_schema_seven_with_and_without_fleet() {
    for has_fleet in [true, false] {
        let temp = Temp::new();
        let fleet = fleet::found(&iroh::SecretKey::generate(), "garden")
            .unwrap()
            .0;
        let text = serde_json::to_string(&fleet).unwrap();
        schema_seven_store(&temp, has_fleet.then_some(text.as_str()));
        let db = temp.open();
        assert_eq!(
            db.conn
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            SCHEMA_VERSION
        );
        assert_eq!(count(&db, "networks"), i64::from(has_fleet));
        if has_fleet {
            assert_eq!(
                db.conn
                    .query_row(
                        "SELECT id, name, scope, state, work_together FROM networks",
                        [],
                        |r| Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, bool>(4)?
                        ))
                    )
                    .unwrap(),
                (
                    fleet.body.id,
                    "garden".into(),
                    "personal".into(),
                    "member".into(),
                    false
                )
            );
        }
    }
}

#[test]
fn networks_migration_refuses_damaged_fleet_without_advancing_schema() {
    let temp = Temp::new();
    schema_seven_store(&temp, Some("{}"));
    assert_eq!(
        FleetDb::open(&temp.path()).err(),
        Some("fleet.db holds a damaged fleet record")
    );
    let conn = Connection::open(temp.path()).unwrap();
    assert_eq!(
        conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        7
    );
}

#[test]
fn networks_refuse_personal_additions_with_or_without_a_fleet() {
    for initialized in [false, true] {
        let temp = Temp::new();
        let mut db = if initialized {
            temp.found().0
        } else {
            temp.open()
        };
        db.add_network(&"b".repeat(64), "birch", Scope::Internal)
            .unwrap();
        let before = db.networks().unwrap();
        assert_eq!(
            db.add_network(&"c".repeat(64), "garden", Scope::Personal),
            Err("the personal network follows the fleet")
        );
        assert_eq!(db.networks().unwrap(), before);
    }
}

#[test]
fn networks_validate_ids_names_duplicates_and_caps() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    assert_eq!(
        db.add_network("bad", "garden", Scope::Internal),
        Err("not a network id")
    );
    assert_eq!(
        db.add_network(&"A".repeat(64), "garden", Scope::Internal),
        Err("not a network id")
    );
    assert_eq!(
        db.add_network(&"a".repeat(64), "", Scope::Internal),
        Err("not a network name")
    );
    for i in 0..NETWORKS_OTHER_MAX {
        let scope = if i % 2 == 0 {
            Scope::Internal
        } else {
            Scope::External
        };
        assert_eq!(
            db.add_network(&format!("{i:064x}"), "orchard", scope)
                .unwrap()
                .scope,
            scope
        );
    }
    assert_eq!(
        db.add_network(&format!("{:064x}", 9), "orchard", Scope::Internal),
        Err("too many networks; at most 8 besides the personal one")
    );
    assert_eq!(
        db.add_network(&format!("{:064x}", 0), "orchard", Scope::Internal),
        Err("already in that network")
    );
    assert_eq!(db.network("bad"), Err("no such network"));
}

#[test]
fn networks_scope_changes_and_personal_scope_is_fixed() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let id = "b".repeat(64);
    let personal = db.personal_network().unwrap().unwrap();
    assert_eq!(db.personal_network(), Ok(Some(personal.clone())));
    let internal = db.add_network(&id, "birch", Scope::Internal).unwrap();
    assert_eq!(db.network(&id), Ok(internal.clone()));
    assert_eq!(internal.scope, Scope::Internal);
    assert_eq!(internal.state, "member");
    assert!(!internal.work_together);
    assert_eq!(
        db.set_network_scope(&id, Scope::External).unwrap().scope,
        Scope::External
    );
    assert_eq!(
        db.set_network_scope(&id, Scope::External).unwrap().scope,
        Scope::External
    );
    assert_eq!(db.set_network_scope(&id, Scope::Internal), Ok(internal));
    assert_eq!(
        db.set_network_scope(&personal.id, Scope::Internal),
        Err("the personal network's scope is fixed")
    );
    assert_eq!(
        db.set_network_scope(&id, Scope::Personal),
        Err("a network's scope is internal or external")
    );
    assert_eq!(
        db.set_network_scope(&"c".repeat(64), Scope::Internal),
        Err("no such network")
    );
}

#[test]
fn networks_sort_personal_then_name_then_id_and_survive_forgetting() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let personal = db.personal_network().unwrap().unwrap();
    let later = db
        .add_network(&"b".repeat(64), "orchard", Scope::Internal)
        .unwrap();
    let second = db
        .add_network(&"c".repeat(64), "birch", Scope::External)
        .unwrap();
    let first = db
        .add_network(&"a".repeat(64), "birch", Scope::Internal)
        .unwrap();
    assert_eq!(
        db.networks().unwrap(),
        vec![personal, first.clone(), second.clone(), later.clone()]
    );
    db.forget().unwrap();
    assert_eq!(db.personal_network(), Ok(None));
    assert_eq!(db.networks().unwrap(), vec![first, second, later]);
}

#[test]
fn networks_empty_store_and_scope_words() {
    let temp = Temp::new();
    let db = temp.open();
    assert_eq!(db.networks(), Ok(vec![]));
    assert_eq!(db.personal_network(), Ok(None));
    assert_eq!(db.network(&"a".repeat(64)), Err("no such network"));
    for scope in [Scope::Personal, Scope::Internal, Scope::External] {
        assert_eq!(Scope::parse(scope.as_str()), Ok(scope));
    }
    assert_eq!(Scope::parse("unknown"), Err("not a scope"));
}

#[test]
fn networks_database_caps_personal_and_fleet_changes_roll_back_together() {
    let temp = Temp::new();
    let mut db = temp.open();
    db.conn.execute_batch("CREATE TRIGGER refuse_network BEFORE INSERT ON networks BEGIN SELECT RAISE(ABORT, 'refuse'); END;").unwrap();
    let node = iroh::SecretKey::generate();
    assert_eq!(db.found(&node, "garden", &temp.link()).err(), Some(WRITE));
    assert_eq!(db.fleet(), Ok(None));
    assert!(!temp.link().join(RECOVERY_FILE).exists());
    let (code, answer) = answer(&iroh::SecretKey::generate());
    assert_eq!(db.joined(&node.public(), &code, &answer, 10.0), Err(WRITE));
    assert_eq!(db.fleet(), Ok(None));
    db.conn
        .execute_batch("DROP TRIGGER refuse_network")
        .unwrap();
    db.found(&node, "garden", &temp.link()).unwrap();
    assert!(db.conn.execute("INSERT INTO networks (id, scope, name, state) VALUES (?1, 'personal', 'birch', 'member')", [&"a".repeat(64)]).is_err());
    db.conn.execute_batch("CREATE TRIGGER refuse_network_delete BEFORE DELETE ON networks BEGIN SELECT RAISE(ABORT, 'refuse'); END;").unwrap();
    assert_eq!(db.forget(), Err(WRITE));
    assert!(db.fleet().unwrap().is_some());
    assert_eq!(count(&db, "networks"), 1);
}

#[test]
fn joining_personal_network_refuses_record_lists_without_writes() {
    let inviter = iroh::SecretKey::generate();
    let node = iroh::SecretKey::generate();
    for admitter in [true, false] {
        let temp = Temp::new();
        let mut db = temp.open();
        let (code, mut answer) = answer(&inviter);
        let entry = iroh::SecretKey::generate().public().to_string();
        if admitter {
            answer.fleet.body.admitters.push(entry);
        } else {
            answer.fleet.body.moderators.push(entry);
        }
        answer.fleet = fleet::sign(answer.fleet.body, fleet::Signer::Founder, &inviter);
        answer.fleet.verify().unwrap();
        assert_eq!(
            db.joined(&node.public(), &code, &answer, 10.0),
            Err("not a fleet record")
        );
        for table in [
            "fleet",
            "networks",
            "computers",
            "local",
            "tombstones",
            "records",
            "computer_records",
        ] {
            assert_eq!(count(&db, table), 0, "{table}");
        }
    }
}

#[test]
fn network_store_path_refuses_non_hex_ids() {
    let path = Path::new("state/fleet.db");
    for id in ["../escape".to_owned(), "A".repeat(64), "a".repeat(63)] {
        assert_eq!(network_store_path(path, &id), Err("not a network id"));
    }
    assert_eq!(
        network_store_path(path, &"ab".repeat(32)),
        Ok(PathBuf::from(format!(
            "state/networks/{}.db",
            "ab".repeat(32)
        )))
    );
}

fn network_store(temp: &Temp) -> (FleetDb, iroh::SecretKey) {
    let mut db = temp.open();
    let key = iroh::SecretKey::generate();
    db.found_network(
        &key,
        &"a".repeat(64),
        "birch",
        &temp.link().join("network-recovery.key"),
    )
    .unwrap();
    (db, key)
}

#[test]
fn network_codes_carry_exactly_the_record_relays() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let relays = vec![
        "https://second.example".into(),
        "https://first.example/path".into(),
    ];
    let mut record = db.fleet().unwrap().unwrap();
    record.body.version += 1;
    record.body.relays = relays.clone();
    record = fleet::sign(record.body, fleet::Signer::Founder, &founder);
    record.verify().unwrap();
    set_network_record(&db, &record);
    let (code, _) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    assert_eq!(code.hints.relays, relays);
    assert_eq!(
        NetworkCode::parse(&code.encode()).unwrap().hints.relays,
        relays
    );
}

#[test]
fn network_codes_validate_counts_and_daily_limit() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let other = iroh::SecretKey::generate();
    let (_, row) = db
        .create_network_code(&founder, None, None, Some(1000), 10.0)
        .unwrap();
    assert_eq!(row.uses, 1000);
    for uses in [0, 1001] {
        assert_eq!(
            db.create_network_code(&founder, None, None, Some(uses), 10.0)
                .err(),
            Some("not a code use count")
        );
    }
    assert_eq!(
        db.create_network_code(&other, None, None, Some(2), 10.0)
            .err(),
        Some("only the founder or an admitter makes a code with more than one use")
    );
    assert_eq!(
        db.conn
            .query_row("SELECT COUNT(*) FROM code_issues", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    let temp = Temp::new();
    let (mut db, _) = network_store(&temp);
    for index in 0..3 {
        let (code, row) = db
            .create_network_code(&other, None, None, None, 10.0)
            .unwrap();
        assert_eq!(row.uses, 1);
        if index == 0 {
            db.revoke_code(&row.id, 10.0).unwrap();
        }
        if index == 1 {
            db.consume_network_code(&code, &other.public(), 10.0)
                .unwrap();
        }
    }
    assert_eq!(
        db.create_network_code(&other, None, None, None, 10.0).err(),
        Some("at most 3 join codes a day")
    );
    assert_eq!(
        db.conn
            .query_row("SELECT COUNT(*) FROM code_issues", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        3
    );
    assert_eq!(
        db.create_network_code(&other, None, None, None, 86410.0)
            .err(),
        Some("at most 3 join codes a day")
    );
    db.create_network_code(&other, None, None, None, 86411.0)
        .unwrap();
    assert_eq!(
        db.conn
            .query_row("SELECT COUNT(*) FROM code_issues", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn relay_record_is_signed_next_record_without_storing_it() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let admitter = iroh::SecretKey::generate().public().to_string();
    let before = db.add_admitter(&founder, &admitter).unwrap();
    let relays = vec!["https://relay.example/path/".to_owned()];
    let next = db.relay_record(&founder, relays.clone(), vec![]).unwrap();
    assert_eq!(db.fleet().unwrap(), Some(before.clone()));
    assert_eq!(next.body.version, before.body.version + 1);
    assert_eq!(next.body.relays, relays);
    assert_eq!(next.body.admitters, vec![admitter]);
    fleet::accept(Some(&before), &next).unwrap();
    db.store_record(&next).unwrap();
    assert_eq!(temp.open().fleet().unwrap(), Some(next));
}

#[test]
fn relay_record_refuses_non_founders_and_invalid_relays_without_writes() {
    let temp = Temp::new();
    let (db, founder) = network_store(&temp);
    let before = db.fleet().unwrap();
    let other = iroh::SecretKey::generate();
    assert_eq!(
        db.relay_record(&other, vec!["https://relay.example".into()], vec![])
            .err(),
        Some("only the founder changes the network's record")
    );
    for relays in [
        vec!["http://relay.example".into()],
        vec!["https://relay.example".into(); 9],
    ] {
        assert_eq!(
            db.relay_record(&founder, relays, vec![]).err(),
            Some("not a fleet record")
        );
    }
    assert_eq!(db.fleet().unwrap(), before);
}

#[test]
fn store_record_refuses_a_record_made_stale_by_another_writer() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let next = db
        .relay_record(&founder, vec!["https://relay.example".into()], vec![])
        .unwrap();
    let current = temp
        .open()
        .add_admitter(&founder, &iroh::SecretKey::generate().public().to_string())
        .unwrap();
    assert_eq!(
        db.store_record(&next),
        Err("the network's record changed meanwhile; try again")
    );
    assert_eq!(db.fleet().unwrap(), Some(current));
}

#[test]
fn relay_record_and_store_record_keep_personal_networks_without_relays() {
    let temp = Temp::new();
    let (mut db, founder) = temp.found();
    let before = db.fleet().unwrap().unwrap();
    assert_eq!(
        db.relay_record(&founder, vec!["https://relay.example".into()], vec![])
            .err(),
        Some("the personal network has no relays")
    );
    let mut body = before.body.clone();
    body.version += 1;
    body.relays.push("https://relay.example".into());
    let record = fleet::sign(body, fleet::Signer::Founder, &founder);
    assert_eq!(
        db.store_record(&record),
        Err("the personal network has no relays")
    );
    assert_eq!(db.fleet().unwrap(), Some(before));
}

#[test]
fn network_code_consumption_and_admitter_authority() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let other = iroh::SecretKey::generate();
    let current = db.fleet().unwrap().unwrap();
    let added = db
        .add_admitter(&founder, &other.public().to_string())
        .unwrap();
    assert_eq!(added.body.version, 2);
    assert_eq!(added.body.admitters, vec![other.public().to_string()]);
    fleet::accept(Some(&current), &added).unwrap();
    assert_eq!(db.fleet().unwrap(), Some(added.clone()));
    let (code, row) = db
        .create_network_code(&other, None, None, Some(5), 10.0)
        .unwrap();
    assert_eq!(db.codes(10.0).unwrap(), vec![row]);
    let mut wrong = code.clone();
    wrong.network = "b".repeat(64);
    assert_eq!(
        db.consume_network_code(&wrong, &other.public(), 10.0),
        Err(NOT_LIVE)
    );
    assert_eq!(
        db.consume_network_code(&code, &founder.public(), 10.0),
        Err(NOT_LIVE)
    );
    wrong = code.clone();
    wrong.secret[0] ^= 1;
    assert_eq!(
        db.consume_network_code(&wrong, &other.public(), 10.0),
        Err(NOT_LIVE)
    );
    for remaining in (1..=5).rev() {
        assert_eq!(
            db.consume_network_code(&code, &other.public(), 10.0)
                .unwrap()
                .uses,
            remaining
        );
        let rows = db.codes(10.0).unwrap();
        if remaining == 1 {
            assert!(rows.is_empty());
        } else {
            assert_eq!(rows[0].uses, remaining - 1);
        }
    }
    assert_eq!(
        db.consume_network_code(&code, &other.public(), 10.0),
        Err(NOT_LIVE)
    );
    for _ in 0..3 {
        db.create_network_code(&other, None, None, None, 10.0)
            .unwrap();
    }
    let removed = db
        .remove_admitter(&founder, &other.public().to_string())
        .unwrap();
    assert_eq!(removed.body.version, 3);
    assert!(removed.body.admitters.is_empty());
    fleet::accept(Some(&added), &removed).unwrap();
    assert_eq!(db.fleet().unwrap(), Some(removed));
}

#[test]
fn network_role_refusals_preserve_record_bytes() {
    for (role, founder_has_it, already, full, missing) in [
        (
            Role::Admitter,
            "the founder already admits",
            "already an admitter",
            "too many admitters; at most 64",
            "not an admitter",
        ),
        (
            Role::Moderator,
            "the founder already moderates",
            "already a moderator",
            "too many moderators; at most 64",
            "not a moderator",
        ),
    ] {
        let temp = Temp::new();
        let (mut db, founder) = network_store(&temp);
        let other = iroh::SecretKey::generate();
        let bytes = |db: &FleetDb| {
            db.conn
                .query_row("SELECT record FROM fleet", [], |r| r.get::<_, String>(0))
                .unwrap()
        };
        let before = bytes(&db);
        for add in [true, false] {
            assert_eq!(
                db.change_role(&other, &other.public().to_string(), role, add)
                    .err(),
                Some("only the founder changes the network's record")
            );
            assert_eq!(bytes(&db), before);
        }
        let recovery = db.fleet().unwrap().unwrap().body.recovery;
        for (computer, add_error, remove_error) in [
            ("invalid".to_owned(), "not a computer key", "not a computer key"),
            (recovery, "not a computer key", "not a computer key"),
            (founder.public().to_string(), founder_has_it, missing),
        ] {
            for (add, expected) in [(true, add_error), (false, remove_error)] {
                assert_eq!(
                    db.change_role(&founder, &computer, role, add).err(),
                    Some(expected)
                );
                assert_eq!(bytes(&db), before);
            }
        }
        assert_eq!(
            db.change_role(&founder, &other.public().to_string(), role, false)
                .err(),
            Some(missing)
        );
        assert_eq!(bytes(&db), before);
        db.change_role(&founder, &other.public().to_string(), role, true)
            .unwrap();
        let before = bytes(&db);
        assert_eq!(
            db.change_role(&founder, &other.public().to_string(), role, true)
                .err(),
            Some(already)
        );
        assert_eq!(bytes(&db), before);
        let newcomer = || iroh::SecretKey::generate().public().to_string();
        for _ in 1..64 {
            let previous = db.fleet().unwrap().unwrap();
            let new = db.change_role(&founder, &newcomer(), role, true).unwrap();
            assert_eq!(new.body.version, previous.body.version + 1);
            fleet::accept(Some(&previous), &new).unwrap();
            assert_eq!(db.fleet().unwrap(), Some(new));
        }
        let before = bytes(&db);
        assert_eq!(
            db.change_role(&founder, &newcomer(), role, true).err(),
            Some(full)
        );
        assert_eq!(bytes(&db), before);
    }
}

#[test]
fn each_network_role_keeps_its_own_list() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let computer = iroh::SecretKey::generate().public().to_string();
    let lists = |db: &FleetDb| {
        let body = db.fleet().unwrap().unwrap().body;
        (body.admitters, body.moderators)
    };
    let named = vec![computer.clone()];
    for (role, add, expected) in [
        (Role::Moderator, true, (vec![], named.clone())),
        (Role::Admitter, true, (named.clone(), named.clone())),
        (Role::Moderator, false, (named.clone(), vec![])),
        (Role::Admitter, false, (vec![], vec![])),
    ] {
        let previous = db.fleet().unwrap().unwrap();
        let record = db.change_role(&founder, &computer, role, add).unwrap();
        fleet::accept(Some(&previous), &record).unwrap();
        assert_eq!(record.body.version, previous.body.version + 1);
        assert_eq!(lists(&db), expected);
    }
}

#[test]
fn network_codes_keep_open_cap_and_validate_names_and_lifetimes() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    assert_eq!(
        db.create_network_code(&founder, Some("Garden"), None, None, 10.0)
            .err(),
        Some("not a code name")
    );
    for ttl in [0, 59, 86401] {
        assert_eq!(
            db.create_network_code(&founder, None, Some(ttl), None, 10.0)
                .err(),
            Some("not a code lifetime")
        );
    }
    for _ in 0..CODES_MAX {
        db.create_network_code(&founder, None, None, None, 10.0)
            .unwrap();
    }
    assert_eq!(
        db.create_network_code(&founder, None, None, None, 10.0)
            .err(),
        Some("too many open join codes")
    );
    assert_eq!(
        db.conn
            .query_row("SELECT COUNT(*) FROM code_issues", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        CODES_MAX as i64
    );
    db.create_network_code(&founder, None, None, None, 1811.0)
        .unwrap();
}

#[test]
fn migrates_schema_nine_keeping_records_and_codes() {
    let temp = Temp::new();
    let (mut db, key) = temp.found();
    let record = db.fleet().unwrap();
    let (_, row) = mint(&mut db, &key, 10.0);
    db.conn.execute_batch(SCHEMA_9).unwrap();
    db.conn
        .execute_batch("DROP TABLE linked_networks; DROP TABLE blocked_participants; DROP TABLE out_notice; DROP TABLE relay_out; DROP TABLE moderation; ALTER TABLE delivery_folders DROP COLUMN personal_only; ALTER TABLE computers DROP COLUMN last_seen; ALTER TABLE arrivals DROP COLUMN network; ALTER TABLE arrivals DROP COLUMN scope; DROP TABLE IF EXISTS later_personal; DROP TABLE IF EXISTS shared_computer; DROP TABLE work_together; DROP TABLE known_relays; DROP TABLE relay_outbox; DROP TABLE relay_push; DROP TABLE IF EXISTS membership_records; DROP TABLE fleet_records; ALTER TABLE local DROP COLUMN own_key; DROP TABLE IF EXISTS code_issues; PRAGMA user_version = 9;")
        .unwrap();
    drop(db);
    let mut db = temp.open();
    assert_eq!(
        db.conn
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
    assert_eq!(db.fleet().unwrap(), record);
    assert_eq!(db.codes(10.0).unwrap(), vec![row]);
    assert_eq!(
        db.conn
            .query_row("SELECT COUNT(*) FROM code_issues", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn schema_10_migrates_to_the_current_version() {
    let temp = Temp::new();
    let (mut db, key) = temp.found();
    let record = db.fleet().unwrap();
    let (_, row) = mint(&mut db, &key, 10.0);
    db.conn.execute_batch(SCHEMA_9).unwrap();
    db.conn
        .execute_batch("DROP TABLE linked_networks; DROP TABLE blocked_participants; DROP TABLE out_notice; DROP TABLE relay_out; DROP TABLE moderation; ALTER TABLE delivery_folders DROP COLUMN personal_only; ALTER TABLE computers DROP COLUMN last_seen; ALTER TABLE arrivals DROP COLUMN network; ALTER TABLE arrivals DROP COLUMN scope; DROP TABLE IF EXISTS later_personal; DROP TABLE IF EXISTS shared_computer; DROP TABLE work_together; DROP TABLE known_relays; DROP TABLE relay_outbox; DROP TABLE relay_push; DROP TABLE IF EXISTS membership_records; DROP TABLE fleet_records; ALTER TABLE local DROP COLUMN own_key; DROP TABLE IF EXISTS join_requests; PRAGMA user_version = 10;")
        .unwrap();
    drop(db);
    let mut db = temp.open();
    assert_eq!(
        db.conn
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
    assert_eq!(count(&db, "membership_records"), 0);
    assert_eq!(db.fleet().unwrap(), record);
    assert_eq!(db.codes(10.0).unwrap(), vec![row]);
    assert_eq!(
        db.conn
            .query_row("SELECT COUNT(*) FROM join_requests", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

fn network_ask(
    db: &mut FleetDb,
    inviter: &iroh::SecretKey,
    code: &NetworkCode,
    newcomer: &iroh::SecretKey,
    name: &str,
) -> Result<membership::NetworkJoinAnswer, &'static str> {
    let consent = membership::consent(
        newcomer,
        &code.network,
        &inviter.public().to_string(),
        name,
        &[],
    );
    db.admit_network(
        inviter,
        code,
        &newcomer.public(),
        name,
        &[],
        &consent,
        10.0,
    )
}

/// The key of the computer that asked to join as `name`, which the store calls it by nowhere else.
fn waiter(db: &FleetDb, name: &str) -> String {
    db.conn
        .query_row("SELECT key FROM join_requests WHERE name = ?1", [name], |row| row.get(0))
        .unwrap_or_else(|_| name.to_owned())
}

#[test]
fn network_join_waits_and_takes_one_use() {
    use membership::NetworkJoinAnswer::Waiting;
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let newcomer = iroh::SecretKey::generate();
    let (code, _) = db
        .create_network_code(&founder, None, None, Some(2), 10.0)
        .unwrap();
    assert_eq!(
        network_ask(&mut db, &founder, &code, &newcomer, "cedar"),
        Ok(Waiting)
    );
    assert_eq!(db.codes(10.0).unwrap()[0].uses, 1);
    let computer = db.computer(&newcomer.public().to_string()).unwrap();
    assert_eq!(computer.state, State::Pending);
    assert_eq!(computer.invited_by, Some(founder.public().to_string()));
    assert!(computer.addrs.is_empty());
    assert!(db.waiting(&newcomer.public()).unwrap());
    assert_eq!(
        db.conn
            .query_row(
                "SELECT name FROM join_requests WHERE key = ?1",
                [newcomer.public().to_string()],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        "cedar"
    );
    assert_eq!(
        network_ask(&mut db, &founder, &code, &newcomer, "cedar"),
        Ok(Waiting)
    );
    assert_eq!(db.codes(10.0).unwrap()[0].uses, 1);
    let other = iroh::SecretKey::generate();
    network_ask(&mut db, &founder, &code, &other, "maple").unwrap();
    assert!(db.codes(10.0).unwrap().is_empty());
    assert_eq!(
        network_ask(&mut db, &founder, &code, &newcomer, "cedar"),
        Ok(Waiting)
    );
    let (revoked, row) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    db.revoke_code(&row.id, 10.0).unwrap();
    assert_eq!(
        network_ask(&mut db, &founder, &revoked, &newcomer, "cedar"),
        Ok(Waiting)
    );
    db.forget().unwrap();
    assert!(!db.waiting(&newcomer.public()).unwrap());
    assert_eq!(
        db.conn
            .query_row("SELECT COUNT(*) FROM join_requests", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn network_join_refusals_leave_the_code_whole() {
    for case in 0..10 {
        let temp = Temp::new();
        let (mut db, founder) = network_store(&temp);
        let mut newcomer = iroh::SecretKey::generate();
        let (mut code, _) = db
            .create_network_code(&founder, None, None, Some(3), 10.0)
            .unwrap();
        let mut name = "cedar";
        let mut addrs = vec![];
        let expected = match case {
            0 => {
                code.inviter = iroh::SecretKey::generate().public();
                NOT_LIVE
            }
            1 => {
                code.network = "b".repeat(64);
                NOT_LIVE
            }
            2 => {
                addrs.push("127.0.0.1:7000".parse().unwrap());
                "a network join carries no address"
            }
            3 => {
                name = "Cedar";
                "not a computer name"
            }
            4 => "the join request is not signed",
            5 => {
                newcomer = founder.clone();
                "not let in"
            }
            6 => {
                let tx = db.conn.transaction().unwrap();
                store_tombstone(
                    &tx,
                    &newcomer.public().to_string(),
                    None,
                    &founder.public().to_string(),
                    1.0,
                )
                .unwrap();
                tx.commit().unwrap();
                "not let in"
            }
            7 | 8 => {
                super::insert_computer(
                    &db.conn,
                    &Known {
                        key: newcomer.public().to_string(),
                        name: "cedar".into(),
                        invited_by: Some(founder.public().to_string()),
                        addrs: vec![],
                    },
                    if case == 7 {
                        State::Blocked
                    } else {
                        State::Accepted
                    },
                    1.0,
                )
                .unwrap();
                if case == 7 {
                    "not let in"
                } else {
                    "the computer is already known"
                }
            }
            _ => {
                code.secret[0] ^= 1;
                NOT_LIVE
            }
        };
        let rows = db.codes(10.0).unwrap();
        let computers = db.computers().unwrap();
        let requests: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM join_requests", [], |r| r.get(0))
            .unwrap();
        let consent = if case == 4 {
            String::new()
        } else {
            membership::consent(
                &newcomer,
                &code.network,
                &founder.public().to_string(),
                name,
                &addrs,
            )
        };
        assert_eq!(
            db.admit_network(
                &founder,
                &code,
                &newcomer.public(),
                name,
                &addrs,
                &consent,
                10.0
            ),
            Err(expected),
            "case {case}"
        );
        assert_eq!(db.codes(10.0).unwrap(), rows, "case {case}");
        assert_eq!(db.computers().unwrap(), computers, "case {case}");
        assert_eq!(
            db.conn
                .query_row("SELECT COUNT(*) FROM join_requests", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            requests
        );
    }
    let temp = Temp::new();
    let mut db = temp.open();
    let key = iroh::SecretKey::generate();
    let code = NetworkCode::new("a".repeat(64), key.public(), NetworkHints::default()).unwrap();
    assert_eq!(
        network_ask(&mut db, &key, &code, &iroh::SecretKey::generate(), "cedar"),
        Err("not a network store")
    );
}

fn set_network_record(db: &FleetDb, record: &FleetRecord) {
    if super::network_store(&db.conn).unwrap() {
        db.conn.execute("UPDATE fleet_records SET epoch = ?1, version = ?2, record = ?3 WHERE seq = (SELECT seq FROM fleet_records ORDER BY seq DESC LIMIT 1)", params![i64::try_from(record.body.epoch).unwrap(), i64::try_from(record.body.version).unwrap(), serde_json::to_string(record).unwrap()]).unwrap();
    }
    db.conn
        .execute(
            "UPDATE fleet SET record = ?1",
            [serde_json::to_string(record).unwrap()],
        )
        .unwrap();
}
fn pending_network(db: &mut FleetDb, signer: &iroh::SecretKey) -> iroh::SecretKey {
    let newcomer = iroh::SecretKey::generate();
    let (code, _) = db
        .create_network_code(signer, None, None, None, 10.0)
        .unwrap();
    network_ask(db, signer, &code, &newcomer, "cedar").unwrap();
    newcomer
}

#[test]
fn only_the_founder_or_an_admitter_accepts() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let ordinary = iroh::SecretKey::generate();
    let newcomer = pending_network(&mut db, &ordinary);
    assert_eq!(
        db.admit_accept(&ordinary, &waiter(&db, "cedar"), 10.0).err(),
        Some("only the founder or an admitter lets a computer into a network")
    );
    assert_eq!(
        db.computer(&newcomer.public().to_string()).unwrap().state,
        State::Pending
    );
    let added = db
        .add_admitter(&founder, &ordinary.public().to_string())
        .unwrap();
    assert_eq!(
        db.admit_accept(&ordinary, &waiter(&db, "cedar"), 10.0).unwrap().0.state,
        State::Accepted
    );
    assert_eq!(
        db.admit_accept(&ordinary, &waiter(&db, "cedar"), 10.0).err(),
        Some("that computer is not waiting to join here")
    );
    db.forget().unwrap();
    db.found_network(
        &founder,
        &added.body.id,
        "birch",
        &temp.link().join("other-recovery.key"),
    )
    .unwrap();
    set_network_record(&db, &added);
    pending_network(&mut db, &ordinary);
    let removed = db
        .remove_admitter(&founder, &ordinary.public().to_string())
        .unwrap();
    set_network_record(&db, &removed);
    assert_eq!(
        db.admit_accept(&ordinary, &waiter(&db, "cedar"), 10.0).err(),
        Some("only the founder or an admitter lets a computer into a network")
    );
    assert_eq!(
        db.admit_accept(&founder, &waiter(&db, "cedar"), 10.0).err(),
        Some("the join request is not signed")
    );
    db.forget().unwrap();
    db.found_network(
        &founder,
        &added.body.id,
        "birch",
        &temp.link().join("third-recovery.key"),
    )
    .unwrap();
    pending_network(&mut db, &founder);
    assert_eq!(
        db.admit_accept(&founder, &waiter(&db, "cedar"), 10.0).unwrap().0.state,
        State::Accepted
    );
    let other = iroh::SecretKey::generate();
    super::insert_computer(
        &db.conn,
        &Known {
            key: other.public().to_string(),
            name: "maple".into(),
            invited_by: Some(founder.public().to_string()),
            addrs: vec![],
        },
        State::Pending,
        1.0,
    )
    .unwrap();
    assert_eq!(
        db.admit_accept(&founder, &waiter(&db, "maple"), 10.0).err(),
        Some("that computer is not waiting to join here")
    );
}

#[test]
fn an_accept_signs_an_introduction_with_the_stored_consent() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let newcomer = pending_network(&mut db, &founder);
    let stored: String = db
        .conn
        .query_row("SELECT consent FROM join_requests", [], |r| r.get(0))
        .unwrap();
    let (computer, record) = db
        .admit_accept(&founder, &newcomer.public().to_string(), 10.0)
        .unwrap();
    assert_eq!(record.verify(), Ok(()));
    assert_eq!(computer.state, State::Accepted);
    assert_eq!(record.signer(), founder.public().to_string());
    assert_eq!(record.counter(), 1);
    let RecordBody::Introduction {
        consent,
        addrs,
        newcomer: key,
        name,
        ..
    } = record.body
    else {
        panic!("not an introduction")
    };
    assert_eq!(consent, stored);
    assert!(addrs.is_empty());
    assert_eq!(key, newcomer.public().to_string());
    assert_eq!(name, "cedar");
    assert_eq!(
        db.conn
            .query_row("SELECT next_counter FROM local", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        2
    );
    assert_eq!(
        introductions(&db.conn, &founder.public().to_string(), 10.0).unwrap(),
        1
    );
}

fn seed_admissions(db: &mut FleetDb, signer: &iroh::SecretKey, now: f64) {
    let tx = db.conn.transaction().unwrap();
    for counter in 1..=1_000 {
        seen(
            &tx,
            &signer.public().to_string(),
            counter,
            "introduction",
            now,
        )
        .unwrap();
    }
    tx.execute("UPDATE local SET next_counter = 1001", [])
        .unwrap();
    tx.commit().unwrap();
}

#[test]
fn accepts_stop_at_the_admitter_rate() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let newcomer = pending_network(&mut db, &founder);
    seed_admissions(&mut db, &founder, 4000.0);
    assert_eq!(
        db.admit_accept(&founder, &waiter(&db, "cedar"), 4000.0).err(),
        Some("too many admissions this hour")
    );
    assert_eq!(
        db.computer(&newcomer.public().to_string()).unwrap().state,
        State::Pending
    );
    assert_eq!(
        db.conn
            .query_row("SELECT next_counter FROM local", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1001
    );
    db.conn
        .execute("UPDATE records SET at = 399 WHERE counter = 1", [])
        .unwrap();
    let (_, record) = db.admit_accept(&founder, &waiter(&db, "cedar"), 4000.0).unwrap();
    assert_eq!(record.counter(), 1001);
}

fn network_introduction(
    record: &FleetRecord,
    signer: &iroh::SecretKey,
    newcomer: &iroh::SecretKey,
    counter: u64,
    addrs: Vec<SocketAddr>,
) -> SignedRecord {
    membership::sign(
        RecordBody::Introduction {
            fleet: record.body.id.clone(),
            inviter: signer.public().to_string(),
            counter,
            newcomer: newcomer.public().to_string(),
            name: "cedar".into(),
            consent: membership::consent(
                newcomer,
                &record.body.id,
                &signer.public().to_string(),
                "cedar",
                &addrs,
            ),
            addrs,
        },
        signer,
    )
}
#[test]
fn a_network_introduction_needs_an_admitter_signer() {
    for case in 0..10 {
        let temp = Temp::new();
        let (mut db, local) = network_store(&temp);
        let founder = iroh::SecretKey::generate();
        let admitter = iroh::SecretKey::generate();
        let ordinary = iroh::SecretKey::generate();
        let (mut record, _) = fleet::found_network(&founder, &"a".repeat(64), "garden").unwrap();
        record.body.admitters.push(admitter.public().to_string());
        record = fleet::sign(record.body, fleet::Signer::Founder, &founder);
        set_network_record(&db, &record);
        let signer = match case {
            0 => &founder,
            2 => &ordinary,
            _ => &admitter,
        };
        if case != 4 {
            super::insert_computer(
                &db.conn,
                &Known {
                    key: signer.public().to_string(),
                    name: "maple".into(),
                    invited_by: None,
                    addrs: vec![],
                },
                State::Accepted,
                1.0,
            )
            .unwrap();
        }
        if case == 3 {
            seed_admissions(&mut db, signer, 4000.0);
        }
        let newcomer = if case == 6 {
            local.clone()
        } else {
            iroh::SecretKey::generate()
        };
        if case == 7 {
            let tx = db.conn.transaction().unwrap();
            store_tombstone(
                &tx,
                &newcomer.public().to_string(),
                None,
                &founder.public().to_string(),
                1.0,
            )
            .unwrap();
            tx.commit().unwrap();
        }
        if case == 8 {
            super::insert_computer(
                &db.conn,
                &Known {
                    key: newcomer.public().to_string(),
                    name: "cedar".into(),
                    invited_by: None,
                    addrs: vec![],
                },
                State::Blocked,
                1.0,
            )
            .unwrap();
        }
        if case == 9 {
            db.conn
                .execute(
                    "INSERT INTO held VALUES (?1, ?2, 1)",
                    params![signer.public().to_string(), newcomer.public().to_string()],
                )
                .unwrap();
        }
        let intro = network_introduction(
            &record,
            signer,
            &newcomer,
            1001,
            if case == 5 {
                vec!["127.0.0.1:7000".parse().unwrap()]
            } else {
                vec![]
            },
        );
        assert_eq!(intro.verify(), Ok(()));
        let before = db.computers().unwrap();
        let expected = match case {
            0 | 1 => Ok(Applied::Added { pending: false }),
            2 => Err("only the founder or an admitter introduces a computer to a network"),
            3 => Err("too many admissions from that computer this hour"),
            4 => Err("the inviter is not accepted here"),
            5 => Err("a network join carries no address"),
            6..=8 => Err("the computer is already known"),
            _ => Ok(Applied::Removed(newcomer.public())),
        };
        assert_eq!(
            db.apply(&local.public(), "birch", &intro, 4000.0),
            expected,
            "case {case}"
        );
        if expected.is_err() {
            assert_eq!(db.computers().unwrap(), before);
            assert_eq!(
                db.conn
                    .query_row(
                        "SELECT COUNT(*) FROM records WHERE counter = 1001",
                        [],
                        |r| r.get::<_, i64>(0)
                    )
                    .unwrap(),
                0
            );
        } else if case != 9 {
            assert_eq!(
                db.computer(&newcomer.public().to_string()).unwrap().state,
                State::Accepted
            );
        }
        if case == 3 {
            db.conn
                .execute("UPDATE records SET at = 399 WHERE counter = 1", [])
                .unwrap();
            assert_eq!(
                db.apply(&local.public(), "birch", &intro, 4000.0),
                Ok(Applied::Added { pending: false })
            );
        }
    }
}

#[test]
fn an_accepted_newcomer_takes_the_view_whole() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let admitter = iroh::SecretKey::generate();
    let mut record = db
        .add_admitter(&founder, &admitter.public().to_string())
        .unwrap();
    record.body.moderators.push(admitter.public().to_string());
    record.body.links.push("b".repeat(64));
    record = fleet::sign(record.body, fleet::Signer::Founder, &founder);
    set_network_record(&db, &record);
    let own_card = db
        .resign(&founder, "birch", &[], "garden", None, None, 10.0)
        .unwrap();
    let removed = iroh::SecretKey::generate().public().to_string();
    {
        let tx = db.conn.transaction().unwrap();
        store_tombstone(&tx, &removed, None, &founder.public().to_string(), 1.0).unwrap();
        tx.commit().unwrap();
    }
    let newcomer = iroh::SecretKey::generate();
    let (code, _) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    network_ask(&mut db, &founder, &code, &newcomer, "cedar").unwrap();
    db.admit_accept(&founder, &waiter(&db, "cedar"), 10.0).unwrap();
    let membership::NetworkJoinAnswer::Admitted { view } =
        network_ask(&mut db, &founder, &code, &newcomer, "cedar").unwrap()
    else {
        panic!("still waiting")
    };
    assert_eq!(view.fleet, record);
    assert_eq!(view.computers.len(), 1);
    assert_eq!(view.computers[0].key, founder.public().to_string());
    assert_eq!(
        view.computers[0].name,
        crate::wire::short_name(&founder.public().to_string())
    );
    assert!(view.computers.iter().all(|c| c.addrs.is_empty()));
    assert_eq!(view.records, vec![own_card.clone()]);
    assert_eq!(view.removed, vec![removed.clone()]);
    let joined_temp = Temp::new();
    let mut joined = joined_temp.open();
    joined
        .joined_network(&newcomer.public(), &code, &view, 10.0)
        .unwrap();
    // The view carries no introduction, so the code issuer remains the fallback.
    assert_eq!(
        joined
            .conn
            .query_row("SELECT invited_by FROM local", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        founder.public().to_string()
    );
    assert_eq!(joined.fleet().unwrap(), Some(record));
    assert_eq!(
        joined
            .computer(&founder.public().to_string())
            .unwrap()
            .state,
        State::Accepted
    );
    assert!(joined.networks().unwrap().is_empty());
    assert_eq!(
        joined.computer_record(&founder.public()).unwrap(),
        Some(own_card)
    );
    assert!(tombstoned(&joined.conn, &removed).unwrap());
    assert_eq!(
        joined.joined_network(&newcomer.public(), &code, &view, 10.0),
        Err("already in a fleet")
    );
    for case in 0..6 {
        let empty_temp = Temp::new();
        let mut empty = empty_temp.open();
        let mut invalid = view.clone();
        let mut wrong_code = code.clone();
        match case {
            0 => wrong_code.network = "c".repeat(64),
            1 => {
                invalid.computers.clear();
                invalid.records.clear();
            }
            2 => invalid.computers[0]
                .addrs
                .push("127.0.0.1:7000".parse().unwrap()),
            3 => invalid.fleet.signature = "0".repeat(128),
            4 => invalid.chunks = 1,
            _ => {
                empty
                    .add_network(&"d".repeat(64), "maple", Scope::Internal)
                    .unwrap();
            }
        }
        let expected = if case == 5 {
            "already in a fleet"
        } else {
            "the join answer is not valid"
        };
        assert_eq!(
            empty.joined_network(&newcomer.public(), &wrong_code, &invalid, 10.0),
            Err(expected),
            "case {case}"
        );
        assert!(empty.fleet().unwrap().is_none());
        assert!(empty.computers().unwrap().is_empty());
    }
}

#[test]
fn personal_store_refuses_network_joins() {
    let temp = Temp::new();
    let (mut db, founder) = temp.found();
    let newcomer = iroh::SecretKey::generate();
    let record = db.fleet().unwrap().unwrap();
    let code = NetworkCode::new(
        record.body.id.clone(),
        founder.public(),
        NetworkHints::default(),
    )
    .unwrap();
    assert_eq!(
        network_ask(&mut db, &founder, &code, &newcomer, "cedar"),
        Err("not a network store")
    );
    assert_eq!(
        db.admit_accept(&founder, &waiter(&db, "cedar"), 10.0).err(),
        Some("not a network store")
    );
    let view = JoinAnswer {
        chunks: 0,
        fleet: record,
        computers: vec![],
        removed: vec![],
        records: vec![],
    };
    assert_eq!(
        db.joined_network(&newcomer.public(), &code, &view, 10.0),
        Err("already in a fleet")
    );
    assert_eq!(
        db.conn
            .query_row("SELECT COUNT(*) FROM join_requests", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn a_network_code_cannot_skip_waiting_as_a_personal_code() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let newcomer = iroh::SecretKey::generate();
    let (code, _) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    let wrapped = JoinCode {
        fleet: code.network.clone(),
        inviter: code.inviter,
        secret: code.secret,
        hints: Hints { direct: addr() },
    };
    assert_eq!(wrapped.hash(), code.hash());
    let before = db.codes(10.0).unwrap();
    assert_eq!(
        db.admit(
            &founder,
            "birch",
            &addr(),
            &wrapped,
            &newcomer.public(),
            "cedar",
            &addr(),
            &membership::consent(
                &newcomer,
                &code.network,
                &founder.public().to_string(),
                "cedar",
                &addr()
            ),
            10.0
        )
        .err(),
        Some("not a personal fleet")
    );
    assert_eq!(db.codes(10.0).unwrap(), before);
    assert!(db.computers().unwrap().is_empty());
}

#[test]
fn an_accept_refuses_consent_bound_to_another_inviter() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let admitter = iroh::SecretKey::generate();
    db.add_admitter(&founder, &admitter.public().to_string())
        .unwrap();
    let newcomer = pending_network(&mut db, &admitter);
    assert_eq!(
        db.admit_accept(&founder, &waiter(&db, "cedar"), 10.0).err(),
        Some("the join request is not signed")
    );
    assert_eq!(
        db.computer(&newcomer.public().to_string()).unwrap().state,
        State::Pending
    );
    assert_eq!(
        introductions(&db.conn, &founder.public().to_string(), 10.0).unwrap(),
        0
    );
    let (_, record) = db.admit_accept(&admitter, &waiter(&db, "cedar"), 10.0).unwrap();
    assert_eq!(record.verify(), Ok(()));
}

#[test]
fn network_join_views_withhold_sectioned_records() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let sectioned = iroh::SecretKey::generate();
    let plain = iroh::SecretKey::generate();
    for (key, name) in [(&sectioned, "maple"), (&plain, "pine")] {
        computer(
            &db,
            &key.public(),
            name,
            State::Accepted,
            Some(&founder.public()),
            &[],
        );
    }
    db.resign(
        &founder,
        "birch",
        &[],
        "garden",
        Some("section"),
        None,
        10.0,
    )
    .unwrap();
    let mut body = computer_record(&db, &sectioned, "maple", 1).body;
    body.apps.insert("garden".into(), "section".into());
    store_computer_record(&db.conn, &computer_record::sign(body, &sectioned)).unwrap();
    let plain_record = computer_record(&db, &plain, "pine", 1);
    store_computer_record(&db.conn, &plain_record).unwrap();
    let newcomer = iroh::SecretKey::generate();
    let (code, _) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    network_ask(&mut db, &founder, &code, &newcomer, "cedar").unwrap();
    db.admit_accept(&founder, &waiter(&db, "cedar"), 10.0).unwrap();
    for together in [false, true] {
        if together {
            db.set_work_together(&founder, true, 10.0).unwrap();
            for key in [&sectioned, &plain, &newcomer] {
                let record = crate::work_together::sign(
                    crate::work_together::WorkTogetherBody {
                        network: code.network.clone(),
                        key: key.public().to_string(),
                        version: 1,
                        on: true,
                        members: crate::work_together::members_hash(&db.network_members().unwrap()),
                    },
                    key,
                );
                db.apply_work_together(&record, &key.public()).unwrap();
            }
        }
        assert_eq!(db.works_together(), Ok(together));
        let membership::NetworkJoinAnswer::Admitted { view } =
            network_ask(&mut db, &founder, &code, &newcomer, "cedar").unwrap()
        else {
            panic!("still waiting")
        };
        assert_eq!(view.computers.len(), 3);
        let own = crate::wire::short_name(&founder.public().to_string());
        for (key, name) in [(&founder, own.as_str()), (&sectioned, "maple"), (&plain, "pine")] {
            assert!(
                view.computers
                    .iter()
                    .any(|c| c.key == key.public().to_string() && c.name == name)
            );
        }
        assert_eq!(view.records, vec![plain_record.clone()]);
    }
}

#[test]
fn joined_network_skips_sectioned_records() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let peer = iroh::SecretKey::generate();
    let peer_name = crate::wire::short_name(&peer.public().to_string());
    computer(
        &db,
        &peer.public(),
        &peer_name,
        State::Accepted,
        Some(&founder.public()),
        &[],
    );
    let plain = db
        .resign(&founder, "birch", &[], "garden", None, None, 10.0)
        .unwrap();
    let newcomer = iroh::SecretKey::generate();
    let (code, _) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    network_ask(&mut db, &founder, &code, &newcomer, "cedar").unwrap();
    db.admit_accept(&founder, &waiter(&db, "cedar"), 10.0).unwrap();
    let membership::NetworkJoinAnswer::Admitted { mut view } =
        network_ask(&mut db, &founder, &code, &newcomer, "cedar").unwrap()
    else {
        panic!("still waiting")
    };
    let mut body = computer_record(&db, &peer, &peer_name, 1).body;
    body.apps.insert("garden".into(), "section".into());
    let sectioned = computer_record::sign(body, &peer);
    assert_eq!(sectioned.verify(), Ok(()));
    view.records.push(sectioned.clone());
    let fresh = Temp::new();
    let mut joined = fresh.open();
    assert_eq!(
        joined.joined_network(&newcomer.public(), &code, &view, 10.0),
        Ok(())
    );
    assert_eq!(joined.fleet().unwrap(), Some(view.fleet.clone()));
    assert_eq!(joined.computers().unwrap().len(), 2);
    for known in &view.computers {
        let stored = joined.computer(&known.key).unwrap();
        assert_eq!(stored.name, Some(crate::wire::short_name(&known.key)));
        assert_eq!(stored.state, State::Accepted);
    }
    assert_eq!(
        joined.computer_record(&founder.public()).unwrap(),
        Some(plain)
    );
    assert_eq!(joined.computer_record(&peer.public()).unwrap(), None);

    let mut forged = sectioned;
    forged.signature = "00".repeat(64);
    assert!(forged.verify().is_err());
    *view.records.last_mut().unwrap() = forged;
    let fresh = Temp::new();
    let mut joined = fresh.open();
    assert_eq!(
        joined.joined_network(&newcomer.public(), &code, &view, 10.0),
        Err("the join answer is not valid")
    );
    for table in [
        "fleet",
        "fleet_records",
        "computers",
        "computer_records",
        "local",
        "tombstones",
    ] {
        assert_eq!(count(&joined, table), 0);
    }
}

#[test]
fn network_join_views_never_export_an_address() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let peer = iroh::SecretKey::generate();
    super::insert_computer(
        &db.conn,
        &Known {
            key: peer.public().to_string(),
            name: "maple".into(),
            invited_by: Some(founder.public().to_string()),
            addrs: addr(),
        },
        State::Accepted,
        1.0,
    )
    .unwrap();
    let card = db
        .resign(&founder, "birch", &addr(), "garden", None, None, 10.0)
        .unwrap();
    let newcomer = iroh::SecretKey::generate();
    let (code, _) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    network_ask(&mut db, &founder, &code, &newcomer, "cedar").unwrap();
    db.admit_accept(&founder, &waiter(&db, "cedar"), 10.0).unwrap();
    let membership::NetworkJoinAnswer::Admitted { mut view } =
        network_ask(&mut db, &founder, &code, &newcomer, "cedar").unwrap()
    else {
        panic!("still waiting")
    };
    assert!(view.computers.iter().all(|c| c.addrs.is_empty()));
    assert!(view.records.is_empty());
    view.records.push(card);
    let fresh = Temp::new();
    let mut fresh = fresh.open();
    assert_eq!(
        fresh.joined_network(&newcomer.public(), &code, &view, 10.0),
        Err("the join answer is not valid")
    );
    assert!(fresh.fleet().unwrap().is_none());
    assert!(fresh.computers().unwrap().is_empty());
}

#[test]
fn personal_ops_refuse_a_network_store() {
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let newcomer = iroh::SecretKey::generate();
    let (code, _) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    network_ask(&mut db, &founder, &code, &newcomer, "cedar").unwrap();
    let writes = db.conn.total_changes();
    assert_eq!(db.accept("cedar"), Err("not a personal fleet"));
    assert_eq!(db.trust("cedar"), Err("not a personal fleet"));
    assert_eq!(db.conn.total_changes(), writes);
    assert_eq!(
        network_ask(&mut db, &founder, &code, &newcomer, "cedar"),
        Ok(NetworkJoinAnswer::Waiting)
    );
    assert_eq!(db.block(&waiter(&db, "cedar")).unwrap().state, State::Blocked);
    assert!(!db.waiting(&newcomer.public()).unwrap());
}

#[test]
fn a_personal_store_refuses_an_introduction_with_no_address() {
    let temp = Temp::new();
    let (mut db, local) = temp.found();
    let inviter = iroh::SecretKey::generate();
    super::insert_computer(
        &db.conn,
        &Known {
            key: inviter.public().to_string(),
            name: "maple".into(),
            invited_by: Some(local.public().to_string()),
            addrs: vec!["127.0.0.1:7000".parse().unwrap()],
        },
        State::Accepted,
        1.0,
    )
    .unwrap();
    db.trust("maple").unwrap();
    let newcomer = iroh::SecretKey::generate();
    let intro = network_introduction(
        &db.fleet().unwrap().unwrap(),
        &inviter,
        &newcomer,
        1,
        vec![],
    );
    assert_eq!(intro.verify(), Ok(()));
    let writes = db.conn.total_changes();
    assert_eq!(
        db.apply(&local.public(), "garden", &intro, 10.0),
        Err("not a membership record")
    );
    assert_eq!(db.conn.total_changes(), writes);
    assert!(db.computer(&newcomer.public().to_string()).is_err());
    assert_eq!(
        db.conn
            .query_row(
                "SELECT COUNT(*) FROM records WHERE signer = ?1",
                [inviter.public().to_string()],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
}

#[test]
fn an_introduction_accepts_a_request_waiting_here() {
    for case in 0..4 {
        let temp = Temp::new();
        let (mut db, local) = network_store(&temp);
        let admitter = iroh::SecretKey::generate();
        db.add_admitter(&local, &admitter.public().to_string())
            .unwrap();
        insert_computer(&db, &admitter.public().to_string(), &[]);
        let newcomer = pending_network(&mut db, &local);
        match case {
            1 => {
                db.conn.execute("DELETE FROM join_requests", []).unwrap();
            }
            2 => {
                db.conn
                    .execute(
                        "UPDATE computers SET state = 'accepted' WHERE key = ?1",
                        [newcomer.public().to_string()],
                    )
                    .unwrap();
            }
            3 => {
                db.block(&waiter(&db, "cedar")).unwrap();
            }
            _ => {}
        }
        let intro = network_introduction(
            &db.fleet().unwrap().unwrap(),
            &admitter,
            &newcomer,
            1,
            vec![],
        );
        let writes = db.conn.total_changes();
        let result = db.apply(&local.public(), "birch", &intro, 10.0);
        if case == 0 || case == 3 {
            assert_eq!(result, Ok(Applied::Added { pending: false }));
            let computer = db.computer(&waiter(&db, "cedar")).unwrap();
            assert_eq!(computer.state, State::Accepted);
            assert_eq!(computer.invited_by, Some(admitter.public().to_string()));
            assert!(db.waiting(&newcomer.public()).unwrap());
        } else {
            assert_eq!(result, Err("the computer is already known"));
            assert_eq!(db.conn.total_changes(), writes);
        }
    }
}

/// The stranger asked to join here under the very name the newcomer was introduced under.
#[test]
fn an_introduction_leaves_a_waiting_stranger_of_the_same_name_alone() {
    for refused in [false, true] {
        let temp = Temp::new();
        let (mut db, local) = network_store(&temp);
        let admitter = iroh::SecretKey::generate();
        db.add_admitter(&local, &admitter.public().to_string())
            .unwrap();
        insert_computer(&db, &admitter.public().to_string(), &[]);
        let stranger = pending_network(&mut db, &local);
        if refused {
            db.conn.execute_batch("CREATE TRIGGER refuse_newcomer BEFORE INSERT ON computers BEGIN SELECT RAISE(ABORT, 'refuse'); END;").unwrap();
        }
        let newcomer = iroh::SecretKey::generate();
        let intro = network_introduction(
            &db.fleet().unwrap().unwrap(),
            &admitter,
            &newcomer,
            1,
            vec![],
        );
        let before = db.computers().unwrap();
        let result = db.apply(&local.public(), "birch", &intro, 10.0);
        if refused {
            assert_eq!(result, Err(WRITE));
            assert_eq!(db.computers().unwrap(), before);
        } else {
            assert_eq!(result, Ok(Applied::Added { pending: false }));
            let computer = db.computer(&newcomer.public().to_string()).unwrap();
            assert_eq!(computer.state, State::Accepted);
            assert_eq!(computer.invited_by, Some(admitter.public().to_string()));
        }
        let waiting = db.computer(&stranger.public().to_string()).unwrap();
        assert_eq!(waiting.state, State::Pending);
        assert!(db.waiting(&stranger.public()).unwrap());
    }
}

#[test]
fn a_network_store_never_takes_an_index_row() {
    let temp = Temp::new();
    let (mut db, local) = network_store(&temp);
    let newcomer = pending_network(&mut db, &local);
    let writes = db.conn.total_changes();
    for scope in [Scope::Internal, Scope::External] {
        assert_eq!(
            db.add_network(&"b".repeat(64), "maple", scope),
            Err("not a personal fleet")
        );
        assert_eq!(db.conn.total_changes(), writes);
        assert!(db.networks().unwrap().is_empty());
        assert_eq!(db.accept("cedar"), Err("not a personal fleet"));
        assert_eq!(db.trust("cedar"), Err("not a personal fleet"));
        assert_eq!(
            db.computer(&newcomer.public().to_string()).unwrap().state,
            State::Pending
        );
    }
}

#[test]
fn waiting_requests_stop_at_the_cap() {
    let temp = Temp::new();
    let (mut db, local) = network_store(&temp);
    let waiting = iroh::SecretKey::generate();
    let newcomer = iroh::SecretKey::generate();
    let (code, _) = db
        .create_network_code(&local, None, None, Some(2), 10.0)
        .unwrap();
    let consent = membership::consent(
        &waiting,
        &code.network,
        &local.public().to_string(),
        "waiting0",
        &[],
    );
    let tx = db.conn.transaction().unwrap();
    for i in 0..256 {
        let key = if i == 0 {
            waiting.public().to_string()
        } else {
            format!("{i:064x}")
        };
        let name = format!("waiting{i}");
        super::insert_computer(
            &tx,
            &Known {
                key: key.clone(),
                name: name.clone(),
                invited_by: Some(local.public().to_string()),
                addrs: vec![],
            },
            State::Pending,
            1.0,
        )
        .unwrap();
        tx.execute(
            "INSERT INTO join_requests VALUES (?1, ?2, ?3, 1)",
            params![key, name, consent],
        )
        .unwrap();
    }
    tx.commit().unwrap();
    let codes = db.codes(10.0).unwrap();
    let writes = db.conn.total_changes();
    assert_eq!(
        network_ask(&mut db, &local, &code, &newcomer, "cedar"),
        Err("too many computers waiting to join")
    );
    assert_eq!(db.conn.total_changes(), writes);
    assert_eq!(db.codes(10.0).unwrap(), codes);
    assert!(db.computer(&newcomer.public().to_string()).is_err());
    assert!(!db.waiting(&newcomer.public()).unwrap());
    assert_eq!(
        network_ask(&mut db, &local, &code, &waiting, "waiting0"),
        Ok(NetworkJoinAnswer::Waiting)
    );
    assert_eq!(db.conn.total_changes(), writes);
    db.admit_accept(&local, &waiter(&db, "waiting0"), 10.0).unwrap();
    assert_eq!(
        network_ask(&mut db, &local, &code, &newcomer, "cedar"),
        Ok(NetworkJoinAnswer::Waiting)
    );
    assert_eq!(db.codes(10.0).unwrap()[0].uses, 1);
    assert_eq!(
        db.conn
            .query_row("SELECT COUNT(*) FROM join_requests", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        257
    );
}

#[test]
fn scoped_acceptance_records_the_accepting_admitter() {
    for received in [false, true] {
        let temp = Temp::new();
        let (mut db, founder) = network_store(&temp);
        let admitter = iroh::SecretKey::generate();
        db.add_admitter(&founder, &admitter.public().to_string())
            .unwrap();
        computer(&db, &admitter.public(), "maple", State::Accepted, None, &[]);
        let newcomer = pending_network(&mut db, &admitter);
        db.conn
            .execute(
                "UPDATE computers SET invited_by = ?1 WHERE key = ?2",
                params![founder.public().to_string(), newcomer.public().to_string()],
            )
            .unwrap();
        if received {
            let introduction = network_introduction(
                &db.fleet().unwrap().unwrap(),
                &admitter,
                &newcomer,
                42,
                vec![],
            );
            db.apply(&founder.public(), "birch", &introduction, 11.0)
                .unwrap();
        } else {
            let (accepted, _) = db.admit_accept(&admitter, &waiter(&db, "cedar"), 11.0).unwrap();
            assert_eq!(accepted.invited_by, Some(admitter.public().to_string()));
        }
        assert_eq!(
            db.computer(&waiter(&db, "cedar")).unwrap().invited_by,
            Some(admitter.public().to_string())
        );
    }
}

#[test]
fn scoped_removal_signing_requires_current_authority_and_invitation() {
    fn join(
        inviter_db: &mut FleetDb,
        inviter: &iroh::SecretKey,
        newcomer: &iroh::SecretKey,
        name: &str,
        temp: &Temp,
    ) -> (FleetDb, SignedRecord) {
        let (code, _) = inviter_db
            .create_network_code(inviter, None, None, None, 10.0)
            .unwrap();
        let consent = membership::consent(
            newcomer,
            &code.network,
            &inviter.public().to_string(),
            name,
            &[],
        );
        let ask = |db: &mut FleetDb| {
            db.admit_network(
                inviter,
                &code,
                &newcomer.public(),
                name,
                &[],
                &consent,
                10.0,
            )
        };
        assert_eq!(ask(inviter_db), Ok(NetworkJoinAnswer::Waiting));
        let (_, introduction) = inviter_db.admit_accept(inviter, &waiter(inviter_db, name), 10.0).unwrap();
        let NetworkJoinAnswer::Admitted { view } = ask(inviter_db).unwrap() else {
            panic!("still waiting")
        };
        let mut db = temp.open();
        db.joined_network(&newcomer.public(), &code, &view, 10.0)
            .unwrap();
        assert!(db.computer(&newcomer.public().to_string()).is_err());
        (db, introduction)
    }

    for case in ["founder", "plain", "own", "other", "demoted"] {
        let temp = Temp::new();
        let (mut founder_db, founder) = network_store(&temp);
        let signer = iroh::SecretKey::generate();
        let other = iroh::SecretKey::generate();
        founder_db
            .add_admitter(&founder, &other.public().to_string())
            .unwrap();
        if case != "plain" {
            founder_db
                .add_admitter(&founder, &signer.public().to_string())
                .unwrap();
        }
        let other_temp = Temp::new();
        let (mut other_db, _) = join(
            &mut founder_db,
            &founder,
            &other,
            "elm",
            &other_temp,
        );
        let joined_temp = Temp::new();
        let (mut db, _) = join(
            &mut founder_db,
            &founder,
            &signer,
            "oak",
            &joined_temp,
        );
        let subject = iroh::SecretKey::generate();
        let subject_temp = Temp::new();
        let own_invitee = matches!(case, "own" | "demoted");
        let (_, introduction) = if own_invitee {
            join(&mut db, &signer, &subject, "cedar", &subject_temp)
        } else {
            join(
                &mut other_db,
                &other, &subject,
                "cedar",
                &subject_temp,
            )
        };
        if case == "founder" {
            founder_db
                .apply(&founder.public(), "birch", &introduction, 10.0)
                .unwrap();
        } else if !own_invitee {
            db.apply(&signer.public(), "oak", &introduction, 10.0)
                .unwrap();
        }
        if case == "demoted" {
            let record = founder_db
                .remove_admitter(&founder, &signer.public().to_string())
                .unwrap();
            set_network_record(&db, &record);
            assert!(
                !db.fleet()
                    .unwrap()
                    .unwrap()
                    .body
                    .admitters
                    .contains(&signer.public().to_string())
            );
        }
        let (db, key) = if case == "founder" {
            (&mut founder_db, &founder)
        } else {
            (&mut db, &signer)
        };
        assert!(db.computer(&key.public().to_string()).is_err());
        let before = db.conn.total_changes();
        let target = subject.public().to_string();
        if matches!(case, "founder" | "own") {
            assert!(db.removable(&key.public(), &target).is_ok(), "{case}");
            let (record, removed) = db.remove(key, &target, 11.0).unwrap();
            assert_eq!(record.verify(), Ok(()));
            assert_eq!(record.signer(), key.public().to_string());
            assert_eq!(removed, subject.public());
            assert!(tombstoned(&db.conn, &subject.public().to_string()).unwrap());
        } else {
            assert_eq!(
                db.remove(key, &target, 11.0).err(),
                Some(REMOVE_AUTH),
                "{case}"
            );
            assert_eq!(
                db.removable(&key.public(), &target),
                Err(REMOVE_AUTH),
                "{case}"
            );
            assert_eq!(db.conn.total_changes(), before, "{case}");
        }
    }
}

#[test]
fn scoped_removal_requires_current_authority_and_invitation() {
    for case in 0..9 {
        let temp = Temp::new();
        let (mut db, founder) = network_store(&temp);
        let inviter = iroh::SecretKey::generate();
        let other = iroh::SecretKey::generate();
        let plain = iroh::SecretKey::generate();
        let stranger = iroh::SecretKey::generate();
        let subject = iroh::SecretKey::generate();
        for key in [&inviter, &other] {
            db.add_admitter(&founder, &key.public().to_string())
                .unwrap();
        }
        for (key, name) in [(&inviter, "oak"), (&other, "elm"), (&plain, "pine")] {
            computer(&db, &key.public(), name, State::Accepted, None, &[]);
        }
        computer(
            &db,
            &subject.public(),
            "cedar",
            State::Accepted,
            Some(&inviter.public()),
            &[],
        );
        if case == 6 {
            db.remove_admitter(&founder, &inviter.public().to_string())
                .unwrap();
        }
        if case == 7 {
            tombstone(&db, &inviter.public(), &founder.public());
        }
        if case == 8 {
            db.block("oak").unwrap();
        }
        let signer = match case {
            0 => &founder,
            1 | 6 | 7 | 8 => &inviter,
            2 => &other,
            3 => &plain,
            4 => &stranger,
            _ => &subject,
        };
        let allowed = matches!(case, 0 | 1 | 5);
        let before = db.conn.total_changes();
        let record = removal(&db, signer, &subject.public(), 42);
        let result = db.apply(
            &iroh::SecretKey::generate().public(),
            "birch",
            &record,
            11.0,
        );
        if allowed {
            assert!(result.is_ok(), "case {case}: {result:?}");
        } else {
            assert_eq!(result, Err(REMOVE_AUTH), "case {case}");
        }
        if !allowed {
            assert_eq!(db.conn.total_changes(), before);
        }
    }
}

#[test]
fn scoped_removal_ends_waiting_and_replay_is_final() {
    for tombstone_only in [false, true] {
        let temp = Temp::new();
        let (mut db, founder) = network_store(&temp);
        let subject = pending_network(&mut db, &founder);
        let record = removal(&db, &subject, &subject.public(), 42);
        if tombstone_only {
            let tx = db.conn.transaction().unwrap();
            store_tombstone(
                &tx,
                &subject.public().to_string(),
                None,
                &founder.public().to_string(),
                11.0,
            )
            .unwrap();
            tx.commit().unwrap();
        } else {
            db.apply(&founder.public(), "birch", &record, 11.0).unwrap();
            assert_eq!(
                db.apply(&founder.public(), "birch", &record, 12.0),
                Err("the record was already seen")
            );
        }
        assert_eq!(count(&db, "join_requests"), 0);
        let later = removal(&db, &subject, &subject.public(), 43);
        assert_eq!(
            db.apply(&founder.public(), "birch", &later, 12.0),
            Err("the computer was already removed")
        );
    }
}

#[test]
fn scoped_index_leave_and_forget_touch_only_the_selected_row() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let personal = db.personal_network().unwrap().unwrap();
    let member = db
        .add_network(&"b".repeat(64), "orchard", Scope::Internal)
        .unwrap();
    let other = db
        .add_network(&"c".repeat(64), "garden", Scope::External)
        .unwrap();
    let before = db.conn.total_changes();
    assert_eq!(
        db.forget_network(&member.id),
        Err("leave the network first")
    );
    assert_eq!(
        db.forget_network(&personal.id),
        Err("the personal network is never forgotten; leave it instead")
    );
    assert_eq!(db.forget_network(&"d".repeat(64)), Err("no such network"));
    assert_eq!(
        db.leave_network(&personal.id),
        Err("the personal network is left through its link")
    );
    assert_eq!(db.leave_network(&"d".repeat(64)), Err("no such network"));
    assert_eq!(db.conn.total_changes(), before);
    assert_eq!(db.leave_network(&member.id), Ok(member.clone()));
    assert_eq!(db.conn.total_changes(), before + 1);
    let left = db.network(&member.id).unwrap();
    assert_eq!(left.state, "left");
    assert_eq!(db.leave_network(&member.id), Err("that network was left"));
    assert_eq!(db.conn.total_changes(), before + 1);
    assert_eq!(db.forget_network(&member.id), Ok(left));
    assert_eq!(db.conn.total_changes(), before + 2);
    assert_eq!(db.networks().unwrap(), vec![personal, other]);
    assert!(db.fleet().unwrap().is_some());
}

/// Leaves and forgets `id`, as a person who wants it gone does.
fn leave_and_forget(db: &mut FleetDb, id: &str) {
    db.leave_network(id).unwrap();
    db.forget_network(id).unwrap();
}

/// Every table of the store whose rows hold `text`.
fn tables_holding(db: &FleetDb, text: &str) -> Vec<String> {
    let mut stmt = db
        .conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap();
    let tables: Vec<String> = stmt
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    tables
        .into_iter()
        .filter(|table| {
            let mut stmt = db
                .conn
                .prepare(&format!("SELECT * FROM {table}"))
                .unwrap();
            let columns = stmt.column_count();
            let mut rows = stmt.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                let held = |i| {
                    let value = row.get::<_, rusqlite::types::Value>(i).unwrap();
                    format!("{value:?}").contains(text)
                };
                if (0..columns).any(held) {
                    return true;
                }
            }
            false
        })
        .collect()
}

#[test]
fn a_forgotten_external_network_is_added_back_external() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let (id, other) = ("b".repeat(64), "c".repeat(64));
    db.add_network(&id, "orchard", Scope::Internal).unwrap();
    db.set_network_scope(&id, Scope::External).unwrap();
    leave_and_forget(&mut db, &id);
    drop(db);

    let mut db = temp.open();
    assert_eq!(db.network(&id), Err("no such network"));
    // Another network is not held to it, and does not use it up.
    let row = db.add_network(&other, "garden", Scope::Internal).unwrap();
    assert_eq!(row.scope, Scope::Internal);
    let row = db.add_network(&id, "orchard", Scope::Internal).unwrap();
    assert_eq!((row.scope, row.state), (Scope::External, "member"));
    assert_eq!(db.network(&id), Ok(row));
    // Forgotten again without a change, it is still external.
    leave_and_forget(&mut db, &id);
    let row = db.add_network(&id, "orchard", Scope::Internal).unwrap();
    assert_eq!(row.scope, Scope::External);
}

#[test]
fn a_forgotten_network_comes_back_as_it_was_last_marked() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let id = "b".repeat(64);
    // Never external, so forgetting keeps nothing.
    db.add_network(&id, "orchard", Scope::Internal).unwrap();
    leave_and_forget(&mut db, &id);
    assert_eq!(tables_holding(&db, &id), Vec::<String>::new());
    let row = db.add_network(&id, "orchard", Scope::Internal).unwrap();
    assert_eq!(row.scope, Scope::Internal);
    // External once, then internal again: the last mark is the one that counts.
    db.set_network_scope(&id, Scope::External).unwrap();
    leave_and_forget(&mut db, &id);
    db.add_network(&id, "orchard", Scope::Internal).unwrap();
    db.set_network_scope(&id, Scope::Internal).unwrap();
    leave_and_forget(&mut db, &id);
    let row = db.add_network(&id, "orchard", Scope::Internal).unwrap();
    assert_eq!(row.scope, Scope::Internal);
}

#[test]
fn forgetting_an_external_network_keeps_its_id_and_nothing_else() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let id = "b".repeat(64);
    db.add_network(&id, "orchard", Scope::External).unwrap();
    leave_and_forget(&mut db, &id);
    assert_eq!(tables_holding(&db, &id), ["forgotten_external"]);
    assert_eq!(tables_holding(&db, "orchard"), Vec::<String>::new());
    let kept: Vec<String> = db
        .conn
        .prepare("SELECT * FROM forgotten_external")
        .unwrap()
        .query_map([], |row| {
            assert_eq!(row.as_ref().column_count(), 1);
            row.get(0)
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(kept, [id]);
}

#[test]
fn leaving_the_personal_network_keeps_the_forgotten_external_ones() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let id = "b".repeat(64);
    db.add_network(&id, "orchard", Scope::External).unwrap();
    leave_and_forget(&mut db, &id);
    db.forget().unwrap();
    assert!(db.fleet().unwrap().is_none());
    let row = db.add_network(&id, "orchard", Scope::Internal).unwrap();
    assert_eq!(row.scope, Scope::External);
}

#[test]
fn an_older_index_starts_to_keep_the_mark_of_a_forgotten_network() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let id = "b".repeat(64);
    db.add_network(&id, "orchard", Scope::External).unwrap();
    db.conn
        .execute_batch("DROP TABLE forgotten_external; ALTER TABLE linked_networks DROP COLUMN ended; PRAGMA user_version = 32;")
        .unwrap();
    drop(db);
    let mut db = temp.open();
    assert_eq!(stored_version(&temp.path()).unwrap(), SCHEMA_VERSION);
    leave_and_forget(&mut db, &id);
    let row = db.add_network(&id, "orchard", Scope::Internal).unwrap();
    assert_eq!(row.scope, Scope::External);
}

#[test]
fn a_forgotten_external_network_never_comes_back_personal() {
    let temp = Temp::new();
    let mut db = temp.open();
    let inviter = iroh::SecretKey::generate();
    let node = iroh::SecretKey::generate().public();
    // Whoever knows a network's id can sign a personal network's record under it.
    let (code, answer) = answer(&inviter);
    let id = code.fleet.clone();
    db.add_network(&id, "orchard", Scope::External).unwrap();
    leave_and_forget(&mut db, &id);
    assert_eq!(
        db.joined(&node, &code, &answer, 10.0),
        Err(WAS_EXTERNAL)
    );
    assert_eq!(
        db.add_later_personal(&id, "orchard", 7400),
        Err(WAS_EXTERNAL)
    );
    assert_eq!(db.fleet().unwrap(), None);
    assert_eq!(db.networks().unwrap(), []);
    assert_eq!(db.later_personals().unwrap().len(), 0);
    let row = db.add_network(&id, "orchard", Scope::Internal).unwrap();
    assert_eq!(row.scope, Scope::External);
}

#[test]
fn a_network_marked_external_from_outside_never_comes_in_as_personal() {
    let temp = Temp::new();
    let mut db = temp.open();
    let inviter = iroh::SecretKey::generate();
    let node = iroh::SecretKey::generate().public();
    let (code, answer) = answer(&inviter);
    let (id, entry) = (code.fleet.clone(), "a".repeat(64));
    db.set_link_mark(&id, &entry, Scope::External).unwrap();
    assert_eq!(db.marked_external(&id), Ok(true));
    assert_eq!(db.was_external(&id), Ok(false));
    assert_eq!(
        db.joined(&node, &code, &answer, 10.0),
        Err(WAS_EXTERNAL)
    );
    assert_eq!(
        db.add_later_personal(&id, "orchard", 7400),
        Err(WAS_EXTERNAL)
    );
    // The person marks it internal instead, and nothing stands in the way.
    db.set_link_mark(&id, &entry, Scope::Internal).unwrap();
    assert_eq!(db.marked_external(&id), Ok(false));
    db.joined(&node, &code, &answer, 10.0).unwrap();
}

#[test]
fn a_joined_networks_scope_is_unsaid_until_the_person_says_one() {
    let temp = Temp::new();
    let mut db = temp.open();
    for (id, scope) in [("a", Scope::External), ("b", Scope::Internal)] {
        let id = id.repeat(64);
        db.add_joined_network(&id, "orchard", scope).unwrap();
        assert_eq!(db.network(&id).unwrap().scope, scope);
        assert_eq!(db.scope_unsaid(&id), Ok(true));
        // Saying the one it has already is an answer too.
        db.set_network_scope(&id, scope).unwrap();
        assert_eq!(db.scope_unsaid(&id), Ok(false));
    }
    let created = "c".repeat(64);
    db.add_network(&created, "orchard", Scope::External)
        .unwrap();
    assert_eq!(db.scope_unsaid(&created), Ok(false));
}

/// Nobody marked it external, so nothing says so once it is forgotten.
#[test]
fn a_network_forgotten_with_its_scope_unsaid_leaves_no_mark() {
    let temp = Temp::new();
    let mut db = temp.open();
    let id = "a".repeat(64);
    let forget = |db: &mut FleetDb| {
        db.leave_network(&id).unwrap();
        db.forget_network(&id).unwrap();
    };
    db.add_joined_network(&id, "orchard", Scope::External)
        .unwrap();
    forget(&mut db);
    assert_eq!(tables_holding(&db, &id), [""; 0]);
    assert_eq!(db.marked_external(&id), Ok(false));

    db.add_joined_network(&id, "orchard", Scope::External)
        .unwrap();
    db.set_network_scope(&id, Scope::External).unwrap();
    forget(&mut db);
    assert_eq!(db.marked_external(&id), Ok(true));
    // They said it, so it isn't asked again.
    db.add_joined_network(&id, "orchard", Scope::External)
        .unwrap();
    assert_eq!(db.scope_unsaid(&id), Ok(false));

    // Nor when they said it from outside.
    let id = "b".repeat(64);
    db.set_link_mark(&id, &"c".repeat(64), Scope::External)
        .unwrap();
    // A shared computer asks to have it internal, and the mark still holds.
    let joined = db.add_joined_network(&id, "orchard", Scope::Internal);
    assert_eq!(joined.unwrap().scope, Scope::External);
    assert_eq!(db.scope_unsaid(&id), Ok(false));
}

/// Nothing in an older store says which networks the person never marked, so none is asked about.
#[test]
fn a_network_joined_before_schema_forty_keeps_its_scope_as_said() {
    let temp = Temp::new();
    let mut db = temp.open();
    let id = "a".repeat(64);
    db.add_network(&id, "orchard", Scope::Internal).unwrap();
    db.conn
        .execute_batch("DROP TABLE unsaid_scopes; PRAGMA user_version = 39;")
        .unwrap();
    drop(db);
    let db = temp.open();
    assert_eq!(stored_version(&temp.path()).unwrap(), SCHEMA_VERSION);
    assert_eq!(db.scope_unsaid(&id), Ok(false));
    assert_eq!(db.network(&id).unwrap().scope, Scope::Internal);
}

/// A first record under `id` with keys of its own, and what its founder answers a join with.
fn answer_under(id: &str, founder: &iroh::SecretKey) -> (JoinCode, JoinAnswer) {
    let (_, mut answer) = answer(founder);
    answer.fleet = fleet::found_network(founder, id, "garden").unwrap().0;
    let code = JoinCode::new(id.into(), founder.public(), Hints::default()).unwrap();
    (code, answer)
}

#[test]
fn a_left_personal_network_comes_back_only_with_its_own_keys() {
    let node = iroh::SecretKey::generate().public();
    let founder = iroh::SecretKey::generate();
    let (code, real) = answer(&founder);
    let id = code.fleet.clone();
    // Left by the person, or taken out of it by its founder.
    for removed in [false, true] {
        let temp = Temp::new();
        let mut db = temp.open();
        db.joined(&node, &code, &real, 10.0).unwrap();
        if removed {
            let removal = membership::sign(
                RecordBody::Removal {
                    fleet: id.clone(),
                    signer: founder.public().to_string(),
                    counter: 1,
                    subject: node.to_string(),
                },
                &founder,
            );
            assert_eq!(
                db.apply(&node, "birch", &removal, 11.0),
                Ok(Applied::LeftFleet)
            );
        } else {
            db.forget().unwrap();
        }
        drop(db);

        let mut db = temp.open();
        let (other_code, other) = answer_under(&id, &iroh::SecretKey::generate());
        assert_eq!(
            db.joined(&node, &other_code, &other, 12.0),
            Err(OTHER_KEYS)
        );
        // The real founder's key is not enough: its recovery key is part of what was left.
        let (_, same_founder) = answer_under(&id, &founder);
        assert_eq!(
            db.joined(&node, &code, &same_founder, 12.0),
            Err(OTHER_KEYS)
        );
        for scope in [Scope::Internal, Scope::External] {
            assert_eq!(db.add_network(&id, "garden", scope), Err(WAS_PERSONAL));
        }
        assert_eq!(db.fleet().unwrap(), None);
        assert_eq!(db.networks().unwrap(), []);
        assert_eq!(tables_holding(&db, &id), ["left_personal"]);

        db.joined(&node, &code, &real, 13.0).unwrap();
        assert_eq!(db.network(&id).unwrap().scope, Scope::Personal);
    }
}

#[test]
fn a_left_network_is_known_again_after_its_recovery_key_named_another_founder() {
    let founder = iroh::SecretKey::generate();
    let (record, recovery) = fleet::found(&founder, "garden").unwrap();
    let left = LeftPersonal::of(&record);
    let next = iroh::SecretKey::generate();
    let changed = |signer, key: &iroh::SecretKey, change: &dyn Fn(&mut fleet::FleetBody)| {
        let mut body = record.body.clone();
        body.version += 1;
        change(&mut body);
        let record = fleet::sign(body, signer, key);
        record.verify().unwrap();
        record
    };
    use fleet::Signer::{Founder, Recovery};
    let named = |body: &mut fleet::FleetBody| {
        body.epoch = 1;
        body.founder = next.public().to_string();
    };
    assert!(left.is_of(&record));
    assert!(left.is_of(&changed(Founder, &founder, &|body| body.name = "orchard".into())));
    assert!(left.is_of(&changed(Recovery, &recovery, &named)));
    // A new founder's own signature proves nothing to a computer that missed the recovery key's.
    assert!(!left.is_of(&changed(Founder, &next, &named)));
    assert!(!left.is_of(&changed(Founder, &next, &|body| {
        body.founder = next.public().to_string();
    })));
    // Nor does the recovery key name one without a new epoch.
    assert!(!left.is_of(&changed(Recovery, &recovery, &|body| {
        body.founder = next.public().to_string();
    })));
    // Only the recovery key starts an epoch, so a founder it replaced can't bring the network back.
    assert!(!left.is_of(&changed(Founder, &founder, &|body| body.epoch = 1)));
    // Another recovery key is another network, whoever signed.
    let other = iroh::SecretKey::generate();
    assert!(!left.is_of(&changed(Founder, &founder, &|body| {
        body.recovery = other.public().to_string();
    })));
    assert!(!left.is_of(&changed(Recovery, &other, &|body| {
        body.recovery = other.public().to_string();
        body.epoch = 1;
    })));
    // Left after the recovery, the network is its new founder's, and an older record is not it.
    let later = LeftPersonal::of(&changed(Recovery, &recovery, &named));
    assert!(later.is_of(&changed(Founder, &next, &named)));
    assert!(!later.is_of(&record));
    assert!(!later.is_of(&changed(Recovery, &recovery, &|_| {})));
}

#[test]
fn a_network_left_with_an_epoch_past_what_the_store_holds_is_still_left() {
    let temp = Temp::new();
    let mut db = temp.open();
    let node = iroh::SecretKey::generate().public();
    let founder = iroh::SecretKey::generate();
    let (code, mut answer) = answer(&founder);
    let mut body = answer.fleet.body.clone();
    body.epoch = u64::MAX;
    answer.fleet = fleet::sign(body, fleet::Signer::Founder, &founder);
    db.joined(&node, &code, &answer, 10.0).unwrap();
    db.forget().unwrap();
    assert!(db.left_personal(&code.fleet).unwrap().is_some());
    db.joined(&node, &code, &answer, 11.0).unwrap();
}

#[test]
fn a_personal_network_never_takes_the_id_of_one_still_listed() {
    let node = iroh::SecretKey::generate().public();
    let (code, answer) = answer(&iroh::SecretKey::generate());
    for left in [false, true] {
        let temp = Temp::new();
        let mut db = temp.open();
        let row = db
            .add_network(&code.fleet, "orchard", Scope::Internal)
            .unwrap();
        if left {
            db.leave_network(&code.fleet).unwrap();
        }
        assert_eq!(
            db.joined(&node, &code, &answer, 10.0),
            Err("already in that network")
        );
        assert_eq!(db.network(&code.fleet).unwrap().scope, row.scope);
        assert_eq!(db.fleet().unwrap(), None);
    }
}

#[test]
fn a_later_personal_network_leaves_its_keys_in_the_index() {
    let (index_temp, store_temp) = (Temp::new(), Temp::new());
    let mut index = index_temp.open();
    let node = iroh::SecretKey::generate().public();
    let founder = iroh::SecretKey::generate();
    let (code, real) = answer(&founder);
    let id = code.fleet.clone();
    let mut store = store_temp.open();
    store.joined(&node, &code, &real, 10.0).unwrap();
    index.add_later_personal(&id, "garden", 7400).unwrap();
    // The same keys whether the store still holds its record or let it go first.
    let held = store.leaving_personal(&id).unwrap().unwrap();
    store.forget().unwrap();
    assert_eq!(store.leaving_personal(&id), Ok(Some(held.clone())));
    assert_eq!(store.leaving_personal(&"b".repeat(64)), Ok(None));
    assert_eq!(index.remove_later_personal(&id, Some(&held)), Ok(true));
    assert_eq!(index.left_personal(&id), Ok(Some(held.clone())));
    assert_eq!(
        index.add_network(&id, "garden", Scope::Internal),
        Err(WAS_PERSONAL)
    );

    // A new store for the same id is held to them before it joins anything.
    let fresh_temp = Temp::new();
    let mut fresh = fresh_temp.open();
    fresh.hold_to_left(&held).unwrap();
    let (other_code, other) = answer_under(&id, &iroh::SecretKey::generate());
    assert_eq!(
        fresh.joined(&node, &other_code, &other, 11.0),
        Err(OTHER_KEYS)
    );
    fresh.joined(&node, &code, &real, 12.0).unwrap();
}

#[test]
fn a_network_of_another_kind_keeps_no_keys_when_this_computer_is_out() {
    let temp = Temp::new();
    let mut db = temp.open();
    let key = iroh::SecretKey::generate();
    let id = "b".repeat(64);
    db.found_network(&key, &id, "orchard", &temp.link().join("orchard.key"))
        .unwrap();
    db.forget().unwrap();
    assert_eq!(db.left_personal(&id), Ok(None));
}

#[test]
fn an_older_index_starts_to_keep_the_keys_of_a_left_personal_network() {
    let temp = Temp::new();
    let (db, _) = temp.found();
    let id = db.fleet().unwrap().unwrap().body.id;
    db.conn
        .execute_batch("DROP TABLE left_personal; ALTER TABLE linked_networks DROP COLUMN ended; PRAGMA user_version = 33;")
        .unwrap();
    drop(db);
    let mut db = temp.open();
    assert_eq!(stored_version(&temp.path()).unwrap(), SCHEMA_VERSION);
    assert_eq!(db.left_personal(&id), Ok(None));
    db.forget().unwrap();
    assert!(db.left_personal(&id).unwrap().is_some());
}

#[test]
fn personal_join_refuses_relays_without_storing_anything() {
    let temp = Temp::new();
    let mut db = temp.open();
    let founder = iroh::SecretKey::generate();
    let (code, mut view) = answer(&founder);
    view.fleet.body.relays.push("https://relay.example".into());
    view.fleet = fleet::sign(view.fleet.body, fleet::Signer::Founder, &founder);
    assert_eq!(
        db.joined(&iroh::SecretKey::generate().public(), &code, &view, 10.0),
        Err("the personal network has no relays")
    );
    assert_eq!(db.fleet().unwrap(), None);
    for table in ["computers", "networks", "local", "tombstones"] {
        assert_eq!(
            db.conn
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
}

#[test]
fn personal_record_update_refuses_relays_without_changing_bytes() {
    let temp = Temp::new();
    let (mut db, founder) = temp.found();
    let mut record = db.fleet().unwrap().unwrap();
    record.body.relays.push("https://relay.example".into());
    record = fleet::sign(record.body, fleet::Signer::Founder, &founder);
    set_network_record(&db, &record);
    let before: String = db
        .conn
        .query_row("SELECT record FROM fleet", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        db.add_admitter(&founder, &iroh::SecretKey::generate().public().to_string())
            .err(),
        Some("the personal network has no relays")
    );
    let after: String = db
        .conn
        .query_row("SELECT record FROM fleet", [], |r| r.get(0))
        .unwrap();
    assert_eq!(after, before);
}

#[test]
fn network_join_and_record_update_take_relays() {
    let temp = Temp::new();
    let mut db = temp.open();
    let founder = iroh::SecretKey::generate();
    let (personal_code, mut view) = answer(&founder);
    for known in &mut view.computers {
        known.addrs.clear();
    }
    view.fleet.body.relays.push("https://relay.example".into());
    view.fleet = fleet::sign(view.fleet.body, fleet::Signer::Founder, &founder);
    let code = NetworkCode::new(
        personal_code.fleet,
        founder.public(),
        crate::code::NetworkHints::default(),
    )
    .unwrap();
    assert_eq!(
        db.joined_network(&iroh::SecretKey::generate().public(), &code, &view, 10.0),
        Ok(())
    );
    assert_eq!(db.fleet().unwrap(), Some(view.fleet));
    let updated = db
        .add_admitter(&founder, &iroh::SecretKey::generate().public().to_string())
        .unwrap();
    assert_eq!(updated.body.relays, vec!["https://relay.example"]);
}

#[test]
fn known_relays_are_canonical_sorted_and_idempotent() {
    let temp = Temp::new();
    let mut db = temp.open();
    assert!(db.known_relays().unwrap().is_empty());
    db.mark_relay("https://b.example", 10.0).unwrap();
    db.mark_relay("https://a.example/path", 20.0).unwrap();
    assert_eq!(
        db.known_relays().unwrap(),
        vec!["https://a.example/path", "https://b.example/"]
    );
    db.mark_relay("https://b.example/", 30.0).unwrap();
    assert_eq!(db.known_relays().unwrap().len(), 2);
    let marked: f64 = db
        .conn
        .query_row(
            "SELECT marked FROM known_relays WHERE url = ?1",
            ["https://b.example/"],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(marked, 10.0);
    db.unmark_relay("https://b.example").unwrap();
    db.unmark_relay("https://b.example/").unwrap();
    assert_eq!(db.known_relays().unwrap(), vec!["https://a.example/path"]);
    drop(db);
    assert_eq!(
        temp.open().known_relays().unwrap(),
        vec!["https://a.example/path"]
    );
}

#[test]
fn known_relays_schema_fourteen_migrates_with_no_marks() {
    let temp = Temp::new();
    key::private_folder(&temp.0).unwrap();
    let conn = Connection::open(temp.path()).unwrap();
    for schema in [
        SCHEMA_1, SCHEMA_2, SCHEMA_3, SCHEMA_4, SCHEMA_5, SCHEMA_6, SCHEMA_7, SCHEMA_8, SCHEMA_9,
        SCHEMA_10, SCHEMA_11, SCHEMA_12, SCHEMA_13, SCHEMA_14,
    ] {
        conn.execute_batch(schema).unwrap();
    }
    conn.pragma_update(None, "user_version", 14).unwrap();
    drop(conn);
    let db = temp.open();
    assert_eq!(
        db.conn
            .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
    assert!(db.known_relays().unwrap().is_empty());
}

#[test]
fn known_relays_refuse_bad_urls_and_a_sixty_fifth_mark_without_writes() {
    let temp = Temp::new();
    let mut db = temp.open();
    for url in ["http://relay.example", "https://127.0.0.1"] {
        assert_eq!(db.mark_relay(url, 1.0), Err("not a relay address"));
        assert_eq!(db.unmark_relay(url), Err("not a relay address"));
        assert!(db.known_relays().unwrap().is_empty());
    }
    for i in 0..64 {
        db.mark_relay(&format!("https://r{i}.example"), i as f64)
            .unwrap();
    }
    let before = db.known_relays().unwrap();
    assert_eq!(
        db.mark_relay("https://overflow.example", 100.0),
        Err("at most 64 relays are marked")
    );
    assert_eq!(db.known_relays().unwrap(), before);
    db.mark_relay("https://r0.example/", 200.0).unwrap();
    assert_eq!(db.known_relays().unwrap(), before);
    assert_eq!(
        db.conn
            .query_row(
                "SELECT marked FROM known_relays WHERE url = ?1",
                ["https://r0.example/"],
                |row| row.get::<_, f64>(0)
            )
            .unwrap(),
        0.0
    );
}

#[test]
fn known_relays_gate_refuses_any_unmarked_relay_and_never_writes() {
    let temp = Temp::new();
    let mut db = temp.open();
    db.mark_relay("https://a.example", 1.0).unwrap();
    let relays = ["https://a.example/", "https://b.example"].map(String::from);
    let changes = db.conn.total_changes();
    assert_eq!(db.relay_gate(&relays), Err(crate::relay_gate::REFUSED));
    assert_eq!(db.conn.total_changes(), changes);
    db.mark_relay("https://b.example/", 2.0).unwrap();
    let changes = db.conn.total_changes();
    assert_eq!(db.relay_gate(&relays), Ok(()));
    assert_eq!(db.relay_gate(&[]), Ok(()));
    assert_eq!(db.conn.total_changes(), changes);
}

#[test]
fn known_relays_gate_requires_exact_spelling_after_the_root_slash_rule() {
    let temp = Temp::new();
    let mut db = temp.open();
    db.mark_relay("https://a.example/", 1.0).unwrap();
    assert_eq!(db.relay_gate(&["https://a.example".into()]), Ok(()));
    for url in [
        "https://a.example:443/",
        "https://a.example/x",
        "https://a.example/x/",
        "https://a.example/%78",
        "https://a.example.evil.example/",
    ] {
        assert_eq!(db.relay_gate(&[url.into()]), Err(crate::relay_gate::REFUSED), "{url}");
    }
    db.mark_relay("https://a.example/x", 2.0).unwrap();
    assert_eq!(db.relay_gate(&["https://a.example/x".into()]), Ok(()));
    assert_eq!(db.relay_gate(&["https://a.example/x/".into()]), Err(crate::relay_gate::REFUSED));
}


#[test]
fn set_work_together_signs_over_todays_members_and_resends_unchanged() {
    use crate::work_together::members_hash;
    let temp = Temp::new();
    let (mut db, own) = network_store(&temp);
    assert_eq!(db.network_members(), Ok(vec![own.public().to_string()]));
    let (first, changed) = db.set_work_together(&own, true, 10.0).unwrap();
    assert!(changed);
    assert_eq!(first.verify(), Ok(()));
    assert_eq!(first.body.network, "a".repeat(64));
    assert_eq!(first.body.key, own.public().to_string());
    assert_eq!(first.body.version, 10000);
    assert_eq!(first.body.members, members_hash(&[own.public().to_string()]));
    assert!(first.body.on);
    assert_eq!(db.set_work_together(&own, true, 20.0), Ok((first.clone(), false)));
    let peer = pending_network(&mut db, &own);
    assert_eq!(db.network_members().unwrap().len(), 1);
    db.admit_accept(&own, &waiter(&db, "cedar"), 10.0).unwrap();
    let mut members = vec![own.public().to_string(), peer.public().to_string()];
    members.sort();
    assert_eq!(db.network_members(), Ok(members.clone()));
    let (next, changed) = db.set_work_together(&own, true, 1.0).unwrap();
    assert!(changed);
    assert_eq!(next.body.version, 10001);
    assert_eq!(next.body.members, members_hash(&members));
    assert_ne!(next.body.members, first.body.members);
    assert_eq!(db.set_work_together(&peer, false, 20.0), Err("that is not this computer's key"));
    assert_eq!(temp.open().set_work_together(&own, true, 20.0), Ok((next, false)));
    let other = Temp::new();
    let mut personal = other.open();
    personal.found(&own, "garden", &other.link()).unwrap();
    assert_eq!(personal.network_members(), Err("not a network store"));
    assert_eq!(personal.set_work_together(&own, true, 10.0), Err("not a network store"));
}

#[test]
fn an_agreement_is_signed_only_over_the_members_asked_about() {
    let temp = Temp::new();
    let (mut db, own) = network_store(&temp);
    let asked = db.network_members().unwrap();
    pending_network(&mut db, &own);
    db.admit_accept(&own, &waiter(&db, "cedar"), 10.0).unwrap();
    let members = db.network_members().unwrap();
    assert_eq!(members.len(), 2);
    for wrong in [&asked[..], &[], &[members[1].clone(), members[0].clone()]] {
        assert_eq!(
            db.set_work_together_with(&own, true, 20.0, Some(wrong)),
            Err("the network's members changed since this was asked")
        );
        assert_eq!(db.own_work_together(), Ok(None));
    }
    let (record, changed) = db.set_work_together_with(&own, true, 20.0, Some(&members)).unwrap();
    assert!(changed && record.body.on);
    assert_eq!(record.body.members, crate::work_together::members_hash(&members));
}

#[test]
fn schema_sixteen_migrates_work_together_from_fifteen() {
    let temp = Temp::new();
    let db = temp.open();
    assert_eq!(db.conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), SCHEMA_VERSION);
    db.conn.execute_batch(SCHEMA_9).unwrap();
    db.conn.execute_batch("DROP TABLE linked_networks; DROP TABLE blocked_participants; DROP TABLE out_notice; DROP TABLE relay_out; ALTER TABLE relay_outbox DROP COLUMN answered; DROP TABLE moderation; ALTER TABLE delivery_folders DROP COLUMN personal_only; ALTER TABLE computers DROP COLUMN last_seen; ALTER TABLE arrivals DROP COLUMN network; ALTER TABLE arrivals DROP COLUMN scope; DROP TABLE IF EXISTS later_personal; DROP TABLE IF EXISTS shared_computer; DROP TABLE work_together; PRAGMA user_version = 15;").unwrap();
    drop(db);
    let db = temp.open();
    assert_eq!(db.conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), SCHEMA_VERSION);
    assert_eq!(db.conn.query_row("SELECT COUNT(*) FROM work_together", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    assert!(db.conn.query_row("SELECT strict FROM pragma_table_list WHERE name = 'work_together'", [], |r| r.get::<_, bool>(0)).unwrap());

}

#[test]
fn apply_work_together_takes_only_a_members_newer_record() {
    use crate::work_together::{self, WorkTogetherBody};
    let temp = Temp::new();
    let (mut db, own) = network_store(&temp);
    let peer = pending_network(&mut db, &own);
    let body = WorkTogetherBody {
        network: "a".repeat(64), key: peer.public().to_string(), version: 2,
        on: true, members: "b".repeat(64),
    };
    let record = work_together::sign(body.clone(), &peer);
    assert_eq!(db.apply_work_together(&record, &peer.public()), Err("not a member"));
    db.admit_accept(&own, &waiter(&db, "cedar"), 10.0).unwrap();
    assert_eq!(db.apply_work_together(&record, &peer.public()), Ok(true));
    assert_eq!(db.apply_work_together(&record, &peer.public()), Ok(false));
    let mut older = body.clone();
    older.version = 1;
    older.on = false;
    assert_eq!(db.apply_work_together(&work_together::sign(older, &peer), &peer.public()), Ok(false));
    assert_eq!(load_work_together(&db.conn, &body.key).unwrap(), Some(record.clone()));
    let mut newer = body.clone();
    newer.version = 3;
    newer.on = false;
    let newer = work_together::sign(newer, &peer);
    assert_eq!(db.apply_work_together(&newer, &peer.public()), Ok(true));
    assert_eq!(load_work_together(&db.conn, &body.key).unwrap(), Some(newer.clone()));
    let mut wrong_network = body.clone();
    wrong_network.network = "c".repeat(64);
    assert_eq!(db.apply_work_together(&work_together::sign(wrong_network, &peer), &peer.public()), Err("not this network's record"));
    let mut own_body = body.clone();
    own_body.key = own.public().to_string();
    assert_eq!(db.apply_work_together(&work_together::sign(own_body, &own), &own.public()), Err("that is this computer's own record"));
    let mut bad = record.clone();
    bad.signature = "0".repeat(128);
    assert_eq!(db.apply_work_together(&bad, &peer.public()), Err("not a work together record"));
    assert_eq!(load_work_together(&db.conn, &body.key).unwrap(), Some(newer));
    db.block(&waiter(&db, "cedar")).unwrap();
    assert_eq!(db.apply_work_together(&record, &peer.public()), Err("not a member"));
    let other = Temp::new();
    assert_eq!(other.open().apply_work_together(&record, &peer.public()), Err("not a network store"));
}

#[test]
fn works_together_needs_every_member_on_over_todays_list() {
    use crate::work_together::{self, WorkTogetherBody};
    fn remote(db: &mut FleetDb, key: &iroh::SecretKey, on: bool, version: u64) {
        let record = work_together::sign(WorkTogetherBody {
            network: "a".repeat(64), key: key.public().to_string(), version, on,
            members: work_together::members_hash(&db.network_members().unwrap()),
        }, key);
        assert_eq!(db.apply_work_together(&record, &key.public()), Ok(true));
    }
    let temp = Temp::new();
    let (mut db, own) = network_store(&temp);
    assert_eq!(db.works_together(), Ok(false));
    db.set_work_together(&own, true, 10.0).unwrap();
    assert_eq!(db.works_together(), Ok(true));
    let peer = pending_network(&mut db, &own);
    db.admit_accept(&own, &waiter(&db, "cedar"), 10.0).unwrap();
    assert_eq!(db.works_together(), Ok(false));
    db.set_work_together(&own, false, 10.0).unwrap();
    remote(&mut db, &peer, false, 1);
    assert_eq!(db.works_together(), Ok(false));
    db.set_work_together(&own, true, 10.0).unwrap();
    assert_eq!(db.works_together(), Ok(false));
    remote(&mut db, &peer, true, 2);
    assert_eq!(db.works_together(), Ok(true));
    let transient = iroh::SecretKey::generate();
    let (code, _) = db.create_network_code(&own, None, None, None, 10.0).unwrap();
    network_ask(&mut db, &own, &code, &transient, "spruce").unwrap();
    db.admit_accept(&own, &waiter(&db, "spruce"), 10.0).unwrap();
    assert_eq!(db.works_together(), Ok(false));
    db.remove(&own, &waiter(&db, "spruce"), 10.0).unwrap();
    assert_eq!(db.works_together(), Ok(true));
    let third = iroh::SecretKey::generate();
    let (code, _) = db.create_network_code(&own, None, None, None, 10.0).unwrap();
    network_ask(&mut db, &own, &code, &third, "maple").unwrap();
    db.admit_accept(&own, &waiter(&db, "maple"), 10.0).unwrap();
    assert_eq!(db.works_together(), Ok(false));
    remote(&mut db, &third, true, 1);
    db.set_work_together(&own, true, 10.0).unwrap();
    assert_eq!(db.works_together(), Ok(false));
    remote(&mut db, &peer, true, 3);
    assert_eq!(db.works_together(), Ok(true));
    db.remove(&own, &waiter(&db, "maple"), 10.0).unwrap();
    assert_eq!(db.works_together(), Ok(false));
    db.set_work_together(&own, true, 10.0).unwrap();
    assert_eq!(db.works_together(), Ok(false));
    remote(&mut db, &peer, true, 4);
    assert_eq!(db.works_together(), Ok(true));
    let stored = load_work_together(&db.conn, &peer.public().to_string()).unwrap().unwrap();
    let mut bad = stored.clone();
    bad.signature = "0".repeat(128);
    store_work_together(&db.conn, &bad).unwrap();
    assert_eq!(db.works_together(), Err(READ));
    store_work_together(&db.conn, &stored).unwrap();
    assert_eq!(db.works_together(), Ok(true));
    let other = Temp::new();
    assert_eq!(other.open().works_together(), Err("not a network store"));
}

#[test]
fn open_reader_reads_while_a_writer_holds_the_store() {
    let temp = Temp::new();
    let (mut db, own) = network_store(&temp);
    db.set_work_together(&own, true, 10.0).unwrap();
    let writer = Connection::open(temp.path()).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let started = std::time::Instant::now();
    let answer = FleetDb::open_reader(&temp.path()).and_then(|reader| reader.works_together());
    let elapsed = started.elapsed();
    writer.execute_batch("ROLLBACK").unwrap();
    assert_eq!(answer, Ok(true));
    assert!(elapsed < Duration::from_millis(500), "reader waited {elapsed:?}");
}

#[test]
fn open_reader_never_creates_a_store() {
    let temp = Temp::new();
    assert!(FleetDb::open_reader(&temp.path()).is_err());
    assert!(!temp.path().exists());
    assert!(!temp.0.exists());
    fs::create_dir(&temp.0).unwrap();
    fs::set_permissions(&temp.0, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(FleetDb::open_reader(&temp.path()).is_err());
    assert!(!temp.path().exists());
}

#[test]
fn apply_work_together_takes_a_record_only_from_its_signer() {
    let temp = Temp::new();
    let (mut db, own) = network_store(&temp);
    let peer = pending_network(&mut db, &own);
    db.admit_accept(&own, &waiter(&db, "cedar"), 10.0).unwrap();
    let other = iroh::SecretKey::generate();
    let (code, _) = db.create_network_code(&own, None, None, None, 10.0).unwrap();
    network_ask(&mut db, &own, &code, &other, "maple").unwrap();
    db.admit_accept(&own, &waiter(&db, "maple"), 10.0).unwrap();
    let record = crate::work_together::sign(crate::work_together::WorkTogetherBody {
        network: "a".repeat(64), key: peer.public().to_string(), version: 1,
        on: true, members: crate::work_together::members_hash(&db.network_members().unwrap()),
    }, &peer);
    assert_eq!(db.apply_work_together(&record, &other.public()), Err("a record comes only from its own signer"));
    assert_eq!(load_work_together(&db.conn, &peer.public().to_string()).unwrap(), None);
    assert_eq!(db.apply_work_together(&record, &peer.public()), Ok(true));
    assert_eq!(load_work_together(&db.conn, &peer.public().to_string()).unwrap(), Some(record));
}

#[test]
fn open_reader_checks_schema_without_migrating_or_changing_permissions() {
    let temp = Temp::new();
    let db = temp.open();
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o640)).unwrap();
    let before = fs::metadata(&temp.0).unwrap();
    let reader = FleetDb::open_reader(&temp.path()).unwrap();
    assert_eq!(
        reader.conn.execute_batch("CREATE TABLE reader_write (value INTEGER)").unwrap_err().sqlite_error_code(),
        Some(rusqlite::ErrorCode::ReadOnly)
    );
    assert_eq!(mode(&temp.path()), 0o640);
    let after = fs::metadata(&temp.0).unwrap();
    assert_eq!((before.ctime(), before.ctime_nsec()), (after.ctime(), after.ctime_nsec()));
    for (version, error) in [(SCHEMA_VERSION - 1, READ), (SCHEMA_VERSION + 1, "fleet.db is newer than this build")] {
        db.conn.pragma_update(None, "user_version", version).unwrap();
        assert_eq!(FleetDb::open_reader(&temp.path()).err(), Some(error));
        assert_eq!(db.conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), version);
    }
    fs::set_permissions(&temp.0, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(FleetDb::open_reader(&temp.path()).is_err());
    assert_eq!(mode(&temp.0), 0o755);
}

#[test]
fn clear_fleet_removes_work_together_records() {
    let temp = Temp::new();
    let (mut db, own) = network_store(&temp);
    db.set_work_together(&own, true, 10.0).unwrap();
    let tx = db.conn.transaction().unwrap();
    clear_fleet(&tx).unwrap();
    tx.commit().unwrap();
    assert_eq!(db.conn.query_row("SELECT COUNT(*) FROM work_together", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
}

#[test]
fn migrates_schema_seventeen_networks_with_direct_off() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    db.add_network(&"b".repeat(64), "orchard", Scope::Internal).unwrap();
    db.add_network(&"c".repeat(64), "meadow", Scope::External).unwrap();
    db.add_network(&"d".repeat(64), "grove", Scope::Internal).unwrap();
    db.leave_network(&"d".repeat(64)).unwrap();
    db.conn.execute("UPDATE networks SET work_together = 1 WHERE id = ?1", [&"b".repeat(64)]).unwrap();
    let before = db.networks().unwrap();
    assert!(before.iter().any(|row| row.work_together));
    assert!(before.iter().any(|row| row.state == "left"));
    assert!(before.iter().any(|row| row.scope == Scope::External));
    // The table check also names direct_port, so rebuild to remove it with the column.
    db.conn.execute_batch(SCHEMA_9).unwrap();
    db.conn.execute_batch("DROP TABLE linked_networks; DROP TABLE blocked_participants; DROP TABLE out_notice; DROP TABLE relay_out; ALTER TABLE relay_outbox DROP COLUMN answered; DROP TABLE moderation; ALTER TABLE delivery_folders DROP COLUMN personal_only; ALTER TABLE computers DROP COLUMN last_seen; DROP TABLE IF EXISTS later_personal; DROP TABLE IF EXISTS shared_computer").unwrap();
    db.conn.pragma_update(None, "user_version", 17).unwrap();
    drop(db);
    let db = temp.open();
    assert_eq!(db.conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), SCHEMA_VERSION);
    assert_eq!(db.networks().unwrap(), before);
    assert_eq!(db.conn.query_row("SELECT COUNT(*) FROM networks WHERE direct_port IS NOT NULL", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
}

#[test]
fn network_direct_refusals_are_ordered_and_fixed() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let personal = db.personal_network().unwrap().unwrap().id;
    let internal = "b".repeat(64);
    let external = "c".repeat(64);
    let left = "d".repeat(64);
    db.add_network(&internal, "orchard", Scope::Internal).unwrap();
    db.add_network(&external, "meadow", Scope::External).unwrap();
    db.add_network(&left, "grove", Scope::External).unwrap();
    db.leave_network(&left).unwrap();
    for (id, port, phrase) in [
        ("e".repeat(64), Some(0), "no such network"),
        (personal.clone(), Some(0), "the personal network's connection is fixed"),
        (personal, None, "the personal network's connection is fixed"),
        (left, Some(0), "that network was left"),
        (external.clone(), Some(0), "an external network is never direct"),
        (external, None, "an external network is never direct"),
        (internal.clone(), Some(7341), crate::endpoint::NETWORK_PORT),
        (internal.clone(), Some(1023), "a network's link port is 1024 to 65535"),
        (internal.clone(), Some(0), "a network's link port is 1024 to 65535"),
    ] {
        assert_eq!(db.check_network_direct(&id, port), Err(phrase), "{id}: {port:?}");
        assert_eq!(db.set_network_direct(&id, port), Err(phrase), "{id}: {port:?}");
        assert_eq!(db.network(&internal).unwrap().direct_port, None);
    }
}

#[test]
fn network_direct_set_same_value_and_off() {
    let temp = Temp::new();
    let mut db = temp.open();
    let id = "b".repeat(64);
    db.add_network(&id, "orchard", Scope::Internal).unwrap();
    for port in [Some(7400), Some(7400), None, Some(1024), Some(65535), None] {
        let before = db.network(&id).unwrap();
        assert_eq!(db.check_network_direct(&id, port), Ok(before.clone()));
        assert_eq!(db.network(&id).unwrap(), before);
        assert_eq!(db.set_network_direct(&id, port).unwrap().direct_port, port);
        assert_eq!(db.network(&id).unwrap().direct_port, port);
        assert_eq!(db.networks().unwrap()[0].direct_port, port);
    }
    drop(db);
    assert_eq!(temp.open().network(&id).unwrap().direct_port, None);
}

#[test]
fn network_direct_ports_are_unique_and_freed_when_off() {
    let temp = Temp::new();
    let mut db = temp.open();
    let a = "a".repeat(64);
    let b = "b".repeat(64);
    db.add_network(&a, "orchard", Scope::Internal).unwrap();
    db.add_network(&b, "grove", Scope::Internal).unwrap();
    db.set_network_direct(&a, Some(7400)).unwrap();
    assert_eq!(db.check_network_direct(&b, Some(7400)), Err("another network holds that port"));
    assert_eq!(db.set_network_direct(&b, Some(7400)), Err("another network holds that port"));
    db.set_network_direct(&a, None).unwrap();
    assert_eq!(db.set_network_direct(&b, Some(7400)).unwrap().direct_port, Some(7400));
}

#[test]
fn network_direct_scope_and_leave_clear_the_port() {
    for leave in [false, true] {
        let temp = Temp::new();
        let mut db = temp.open();
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        db.add_network(&a, "orchard", Scope::Internal).unwrap();
        db.add_network(&b, "grove", Scope::Internal).unwrap();
        db.set_network_direct(&a, Some(7400)).unwrap();
        if leave { db.leave_network(&a).unwrap(); }
        else { assert_eq!(db.set_network_scope(&a, Scope::External).unwrap().direct_port, None); }
        assert_eq!(db.network(&a).unwrap().direct_port, None);
        assert_eq!(db.set_network_direct(&b, Some(7400)).unwrap().direct_port, Some(7400));
    }
}

#[test]
fn shared_computer_mark_is_persistent_and_idempotent() {
    let temp = Temp::new();
    let mut db = temp.open();
    assert!(!db.shared_computer().unwrap());
    assert!(db.set_shared_computer(true).unwrap());
    assert!(db.shared_computer().unwrap());
    assert!(!db.set_shared_computer(true).unwrap());
    drop(db);
    let mut db = temp.open();
    assert!(db.shared_computer().unwrap());
    assert!(db.set_shared_computer(false).unwrap());
    assert!(!db.shared_computer().unwrap());
    assert!(!db.set_shared_computer(false).unwrap());
}

#[test]
fn migrates_schema_eighteen_without_a_shared_mark() {
    let temp = Temp::new();
    let (db, _) = temp.found();
    let before = db.networks().unwrap();
    let fleet = db.fleet().unwrap();
    db.conn.execute_batch("DROP TABLE linked_networks; DROP TABLE blocked_participants; DROP TABLE out_notice; DROP TABLE relay_out; ALTER TABLE relay_outbox DROP COLUMN answered; DROP TABLE moderation; ALTER TABLE delivery_folders DROP COLUMN personal_only; ALTER TABLE computers DROP COLUMN last_seen; DROP TABLE IF EXISTS later_personal; DROP TABLE IF EXISTS shared_computer; PRAGMA user_version = 18;").unwrap();
    drop(db);
    let db = temp.open();
    assert_eq!(db.conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), SCHEMA_VERSION);
    assert_eq!(db.networks().unwrap(), before);
    assert_eq!(db.fleet().unwrap(), fleet);
    assert!(!db.shared_computer().unwrap());
}

#[test]
fn in_no_network_counts_fleets_and_left_networks() {
    let fresh = Temp::new();
    let mut db = fresh.open();
    assert!(db.in_no_network().unwrap());
    let founded = Temp::new();
    let (founded, _) = founded.found();
    assert!(!founded.in_no_network().unwrap());
    db.add_network(&"b".repeat(64), "orchard", Scope::Internal).unwrap();
    db.leave_network(&"b".repeat(64)).unwrap();
    assert!(!db.in_no_network().unwrap());
}

#[test]
fn migrates_schema_nineteen_preserving_rows_and_adding_later_personal() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    db.add_network(&"b".repeat(64), "orchard", Scope::Internal).unwrap();
    db.set_network_direct(&"b".repeat(64), Some(7400)).unwrap();
    db.set_shared_computer(true).unwrap();
    let networks = db.networks().unwrap();
    let fleet = db.fleet().unwrap();
    db.conn.execute_batch("DROP TABLE linked_networks; DROP TABLE blocked_participants; DROP TABLE out_notice; DROP TABLE relay_out; ALTER TABLE relay_outbox DROP COLUMN answered; DROP TABLE moderation; ALTER TABLE delivery_folders DROP COLUMN personal_only; ALTER TABLE computers DROP COLUMN last_seen; DROP TABLE IF EXISTS later_personal; PRAGMA user_version = 19;").unwrap();
    drop(db);
    let db = temp.open();
    assert_eq!(db.conn.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0)).unwrap(), SCHEMA_VERSION);
    assert_eq!(db.networks().unwrap(), networks);
    assert_eq!(db.fleet().unwrap(), fleet);
    assert!(db.shared_computer().unwrap());
    assert_eq!(db.conn.query_row("SELECT COUNT(*) FROM later_personal", [], |row| row.get::<_, i64>(0)).unwrap(), 0);
}

#[test]
fn later_personal_refuses_an_internal_networks_id() {
    let temp = Temp::new();
    let mut db = temp.open();
    let id = "a".repeat(64);
    db.add_network(&id, "orchard", Scope::Internal).unwrap();
    assert_eq!(
        db.add_later_personal(&id, "grove", 7401),
        Err("already in that personal network")
    );
    assert!(db.later_personals().unwrap().is_empty());
    assert_eq!(db.network(&id).unwrap().scope, Scope::Internal);
}

#[test]
fn later_personal_ports_and_ids_are_reserved_without_partial_rows() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let first = db.personal_network().unwrap().unwrap().id;
    let network = "a".repeat(64);
    let later = "b".repeat(64);
    db.add_network(&network, "orchard", Scope::Internal).unwrap();
    db.set_network_direct(&network, Some(7400)).unwrap();
    for (id, port, phrase) in [
        (later.as_str(), 7341, endpoint::NETWORK_PORT),
        (later.as_str(), 1023, DIRECT_PORT_RANGE),
        (later.as_str(), 7400, DIRECT_PORT_TAKEN),
        (first.as_str(), 7401, "already in that personal network"),
    ] {
        assert_eq!(db.add_later_personal(id, "grove", port), Err(phrase));
        assert!(db.later_personals().unwrap().is_empty());
    }
    db.add_later_personal(&later, "grove", 7401).unwrap();
    let before = db.later_personals().unwrap();
    assert_eq!(db.add_later_personal(&"c".repeat(64), "meadow", 7401), Err(DIRECT_PORT_TAKEN));
    assert_eq!(db.add_later_personal(&later, "meadow", 7402), Err("already in that personal network"));
    assert_eq!(db.add_later_personal(&later, "grove", 7401), Err("already in that personal network"));
    assert_eq!(db.later_personals().unwrap(), before);
    assert_eq!(db.later_personals().unwrap(), vec![LaterPersonal { id: later, name: "grove".into(), direct_port: 7401 }]);
}

#[test]
fn later_personals_are_ordered_persistent_capped_and_separate() {
    let temp = Temp::new();
    let mut db = temp.open();
    for n in (0..LATER_PERSONAL_MAX).rev() {
        db.add_later_personal(&format!("{n:064x}"), "grove", 7400 + n as u16).unwrap();
    }
    let before = db.later_personals().unwrap();
    assert_eq!(before.len(), LATER_PERSONAL_MAX);
    assert_eq!(before.first().unwrap().id, "0".repeat(64));
    assert_eq!(before.last().unwrap().id, format!("{:064x}", LATER_PERSONAL_MAX - 1));
    assert_eq!(
        db.add_later_personal(&format!("{:064x}", 99), "grove", 7499),
        Err(LATER_PERSONAL_FULL)
    );
    assert_eq!(
        db.add_later_personal(&"0".repeat(64), "grove", 7499),
        Err("already in that personal network")
    );
    assert_eq!(db.later_personals().unwrap(), before);
    assert!(db.networks().unwrap().is_empty());
    assert!(db.personal_network().unwrap().is_none());
    for n in 20..20 + NETWORKS_OTHER_MAX {
        db.add_network(&format!("{n:064x}"), "orchard", Scope::Internal).unwrap();
    }
    drop(db);
    let db = temp.open();
    assert_eq!(db.later_personals().unwrap(), before);
    assert_eq!(db.networks().unwrap().len(), NETWORKS_OTHER_MAX);
}

#[test]
fn add_network_refuses_a_later_personal_id() {
    let temp = Temp::new();
    let mut db = temp.open();
    let id = "a".repeat(64);
    db.add_later_personal(&id, "grove", 7401).unwrap();
    let before = db.later_personals().unwrap();
    assert_eq!(
        db.add_network(&id, "orchard", Scope::Internal),
        Err("already in that network")
    );
    assert!(db.networks().unwrap().is_empty());
    assert_eq!(db.later_personals().unwrap(), before);
}

#[test]
fn remove_later_personal_frees_its_port_and_membership() {
    let temp = Temp::new();
    let mut db = temp.open();
    let id = "b".repeat(64);
    assert!(!db.remove_later_personal(&id, None).unwrap());
    db.add_later_personal(&id, "grove", 7400).unwrap();
    assert!(db.remove_later_personal(&id, None).unwrap());
    assert!(db.later_personals().unwrap().is_empty());
    assert!(!db.remove_later_personal(&id, None).unwrap());
    let network = "c".repeat(64);
    db.add_network(&network, "orchard", Scope::Internal).unwrap();
    assert_eq!(db.set_network_direct(&network, Some(7400)).unwrap().direct_port, Some(7400));
    drop(db);
    assert!(temp.open().later_personals().unwrap().is_empty());
}

#[test]
fn network_direct_refuses_a_later_personals_port() {
    let temp = Temp::new();
    let mut db = temp.open();
    let network = "a".repeat(64);
    db.add_network(&network, "orchard", Scope::Internal).unwrap();
    db.set_network_direct(&network, Some(7400)).unwrap();
    db.add_later_personal(&"b".repeat(64), "grove", 7401).unwrap();
    assert_eq!(db.set_network_direct(&network, Some(7401)), Err(DIRECT_PORT_TAKEN));
    assert_eq!(db.network(&network).unwrap().direct_port, Some(7400));
}

#[test]
fn in_no_network_counts_later_personals() {
    let temp = Temp::new();
    let mut db = temp.open();
    let id = "b".repeat(64);
    assert!(db.in_no_network().unwrap());
    db.add_later_personal(&id, "grove", 7400).unwrap();
    assert!(!db.in_no_network().unwrap());
    db.remove_later_personal(&id, None).unwrap();
    assert!(db.in_no_network().unwrap());
}

#[test]
fn migrates_schema_twenty_preserving_computers() {
    let temp = Temp::new();
    key::private_folder(&temp.0).unwrap();
    let conn = Connection::open(temp.path()).unwrap();
    for schema in [SCHEMA_1, SCHEMA_2, SCHEMA_3, SCHEMA_4, SCHEMA_5, SCHEMA_6,
        SCHEMA_7, SCHEMA_8, SCHEMA_9, SCHEMA_10, SCHEMA_11, SCHEMA_12,
        SCHEMA_14, SCHEMA_13, SCHEMA_15, SCHEMA_16, SCHEMA_17, SCHEMA_18,
        SCHEMA_19, SCHEMA_20] {
        conn.execute_batch(schema).unwrap();
    }
    let key = "a".repeat(64);
    conn.execute("INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added, last_addr) VALUES (?1, 'birch', 'accepted', NULL, 1, '[\"10.0.0.2:7341\"]', 7, '10.0.0.2:7341')", [&key]).unwrap();
    conn.pragma_update(None, "user_version", 20).unwrap();
    drop(conn);
    let db = temp.open();
    assert_eq!(stored_version(&temp.path()).unwrap(), SCHEMA_VERSION);
    let row = db.computers().unwrap().remove(0);
    assert_eq!(row.name.as_deref(), Some("birch"));
    assert_eq!(row.state, State::Accepted);
    assert!(row.trusted);
    assert_eq!(row.addrs, vec!["10.0.0.2:7341".parse::<SocketAddr>().unwrap()]);
    assert_eq!(db.conn.query_row("SELECT last_seen FROM computers WHERE key = ?1", [&key], |r| r.get::<_, Option<i64>>(0)).unwrap(), None);
    assert_eq!(db.conn.query_row("SELECT added FROM computers WHERE key = ?1", [&key], |r| r.get::<_, f64>(0)).unwrap(), 7.0);
}

#[test]
fn last_seen_tracks_only_forward_on_accepted_computers() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let key = iroh::SecretKey::generate().public().to_string();
    insert_computer(&db, &key, &[]);
    assert_eq!(db.computer(&key).unwrap().last_seen, None);
    assert_eq!(db.seen(&key, 100), Ok(true));
    assert_eq!(db.computer(&key).unwrap().last_seen, Some(100));
    assert_eq!(db.computer("birch").unwrap().last_seen, Some(100));
    assert_eq!(db.computers().unwrap()[0].last_seen, Some(100));
    assert_eq!(db.seen(&key, 90), Ok(false));
    assert_eq!(db.seen(&key, 100), Ok(false));
    assert_eq!(db.computer(&key).unwrap().last_seen, Some(100));
    assert_eq!(db.seen(&key, 101), Ok(true));
    assert_eq!(db.computer(&key).unwrap().last_seen, Some(101));
}

#[test]
fn last_seen_ignores_pending_blocked_and_unknown_computers() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let key = iroh::SecretKey::generate().public().to_string();
    insert_computer(&db, &key, &[]);
    for state in ["pending", "blocked"] {
        db.conn.execute("UPDATE computers SET state = ?1 WHERE key = ?2", params![state, key]).unwrap();
        assert_eq!(db.seen(&key, 100), Ok(false));
        assert_eq!(db.computer(&key).unwrap().last_seen, None);
    }
    let unknown = iroh::SecretKey::generate().public().to_string();
    assert_eq!(db.seen(&unknown, 100), Ok(false));
    assert_eq!(db.computers().unwrap().len(), 1);
    assert!(find_computer(&db.conn, &unknown).unwrap().is_none());
}

#[test]
fn last_seen_survives_reopening_the_store() {
    let temp = Temp::new();
    let (mut db, _) = temp.found();
    let key = iroh::SecretKey::generate().public().to_string();
    insert_computer(&db, &key, &[]);
    assert_eq!(db.seen(&key, 123), Ok(true));
    drop(db);
    assert_eq!(temp.open().computer(&key).unwrap().last_seen, Some(123));
}

#[test]
fn last_seen_is_unknown_after_removal_or_leave() {
    for left in [false, true] {
        let temp = Temp::new();
        let (mut db, node) = temp.found();
        let peer = iroh::SecretKey::generate();
        let key = peer.public().to_string();
        insert_computer(&db, &key, &[]);
        assert_eq!(db.seen(&key, 123), Ok(true));
        if left {
            let record = removal(&db, &peer, &peer.public(), 1);
            db.apply(&node.public(), "garden", &record, 124.0).unwrap();
        } else {
            db.remove(&node, &key, 124.0).unwrap();
        }
        let row = db.computers().unwrap().remove(0);
        assert_eq!(row.state, if left { State::Left } else { State::Removed });
        assert_eq!(row.last_seen, None);
        assert_eq!(db.seen(&key, 125), Ok(false));
    }
}

#[test]
fn joining_refuses_an_unassembled_answer() {
    let inviter = iroh::SecretKey::generate();
    let node = iroh::SecretKey::generate();
    let (code, mut answer) = answer(&inviter);
    answer.chunks = 1;
    let temp = Temp::new();
    let mut db = temp.open();
    assert_eq!(
        db.joined(&node.public(), &code, &answer, 10.0),
        Err("the join answer is not valid")
    );
    for table in ["fleet", "computers", "local", "tombstones"] {
        assert_eq!(count(&db, table), 0);
    }
}

/// The answer with `rows` more computers, their records, and as many removed keys.
fn sized_answer(mut answer: JoinAnswer, inviter: &iroh::SecretKey, rows: usize) -> JoinAnswer {
    answer
        .computers
        .retain(|computer| computer.key == inviter.public().to_string());
    answer.records.clear();
    for _ in 0..rows {
        let key = iroh::SecretKey::generate();
        let body = ComputerBody {
            fleet: answer.fleet.body.id.clone(),
            key: key.public().to_string(),
            version: 1,
            name: crate::wire::short_name(&key.public().to_string()),
            roles: vec![],
            addrs: vec![],
            apps: Default::default(),
        };
        answer.computers.push(Known {
            key: body.key.clone(),
            name: body.name.clone(),
            invited_by: Some(inviter.public().to_string()),
            addrs: vec![],
        });
        answer.records.push(computer_record::sign(body, &key));
    }
    answer.removed = (0..rows).map(|n| format!("{n:064x}")).collect();
    answer
}

/// Joins a new store, personal or another network's, with a sized answer.
/// `before` sees the store and the answer first.
fn join_sized(
    network: bool,
    rows: usize,
    before: impl FnOnce(&FleetDb, &JoinAnswer),
) -> (Temp, FleetDb) {
    let inviter = iroh::SecretKey::generate();
    let node = iroh::SecretKey::generate().public();
    let temp = Temp::new();
    let mut db = temp.open();
    if network {
        let home = Temp::new();
        let (mut founder, inviter) = network_store(&home);
        let (code, _) = founder
            .create_network_code(&inviter, None, None, None, 10.0)
            .unwrap();
        let answer = JoinAnswer {
            chunks: 0,
            fleet: founder.fleet().unwrap().unwrap(),
            computers: vec![Known {
                key: inviter.public().to_string(),
                name: "birch".into(),
                invited_by: None,
                addrs: vec![],
            }],
            removed: vec![],
            records: vec![],
        };
        let answer = sized_answer(answer, &inviter, rows);
        before(&db, &answer);
        db.joined_network(&node, &code, &answer, 10.0).unwrap();
    } else {
        let (code, answer) = answer(&inviter);
        let answer = sized_answer(answer, &inviter, rows);
        before(&db, &answer);
        db.joined(&node, &code, &answer, 10.0).unwrap();
    }
    (temp, db)
}

/// Keeps a signed record about `subject`, queued for a relay.
fn keep_signed(db: &FleetDb, counter: i64, subject: &str, held: bool) {
    let signer = "a".repeat(64);
    db.conn
        .execute(
            "INSERT OR IGNORE INTO fleet_records (seq, epoch, version, record) VALUES (1000, 1000, 1000, '')",
            [],
        )
        .unwrap();
    db.conn
        .execute(
            "INSERT INTO membership_records (signer, counter, subject, kind, held, record, under) VALUES (?1, ?2, ?3, 'removal', ?4, '', 1000)",
            params![signer, counter, subject, held],
        )
        .unwrap();
    db.conn
        .execute(
            "INSERT INTO relay_outbox (relay, seq) VALUES ('relay', ?1)",
            [db.conn.last_insert_rowid()],
        )
        .unwrap();
    if held {
        db.conn
            .execute(
                "INSERT INTO held VALUES (?1, ?2, 1)",
                params![signer, subject],
            )
            .unwrap();
    }
}

#[test]
fn joining_prepares_statements_and_drops_holds_once_for_any_size() {
    use rusqlite::hooks::{AuthContext, Authorization};
    // What SQLite was asked to compile, and the steps it ran, while the answer was stored.
    let work = |network, rows, kept| {
        let compiled = Arc::new(AtomicU64::new(0));
        let steps = Arc::new(AtomicU64::new(0));
        let (_temp, db) = join_sized(network, rows, |db, _| {
            for n in 0..kept {
                keep_signed(db, n + 1, &format!("{n:064x}"), false);
            }
            let count = compiled.clone();
            db.conn
                .authorizer(Some(move |_: AuthContext<'_>| {
                    count.fetch_add(1, Ordering::Relaxed);
                    Authorization::Allow
                }))
                .unwrap();
            let count = steps.clone();
            db.conn
                .progress_handler(
                    1,
                    Some(move || {
                        count.fetch_add(1, Ordering::Relaxed);
                        false
                    }),
                )
                .unwrap();
        });
        let work = (
            compiled.load(Ordering::Relaxed),
            steps.load(Ordering::Relaxed),
        );
        assert_eq!(count(&db, "computers"), rows as i64 + 1);
        assert_eq!(count(&db, "computer_records"), rows as i64);
        assert_eq!(count(&db, "tombstones"), rows as i64);
        assert_eq!(count(&db, "membership_records"), kept);
        work
    };
    for network in [false, true] {
        let (few, few_steps) = work(network, 2, 0);
        let (many, many_steps) = work(network, 40, 0);
        assert!(few > 0 && many_steps > few_steps);
        assert_eq!(many, few, "network {network}: compiled per row");
        // Records already kept cost the same however many rows the answer has.
        let (_, few_kept) = work(network, 2, 100);
        let (_, many_kept) = work(network, 40, 100);
        assert!(few_kept > few_steps);
        assert_eq!(
            many_kept - many_steps,
            few_kept - few_steps,
            "network {network}: kept records read per row"
        );
    }
}

#[test]
fn joining_drops_the_holds_on_the_computers_it_names_and_keeps_the_rest() {
    for network in [false, true] {
        let stranger = "b".repeat(64);
        let mut known = String::new();
        let (_temp, db) = join_sized(network, 3, |db, answer| {
            known = answer.computers[2].key.clone();
            keep_signed(db, 1, &known, true);
            keep_signed(db, 2, &answer.removed[1], true);
            keep_signed(db, 3, &stranger, true);
            keep_signed(db, 4, &known, false);
            assert_eq!(count(db, "relay_outbox"), 4);
        });
        let rows = |sql: &str| -> Vec<(i64, String)> {
            let mut stmt = db.conn.prepare(sql).unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        let left = vec![(3, stranger.clone()), (4, known)];
        assert_eq!(
            rows("SELECT counter, subject FROM membership_records ORDER BY counter"),
            left,
            "network {network}"
        );
        assert_eq!(
            rows(
                "SELECT m.counter, m.subject FROM relay_outbox o JOIN membership_records m ON m.seq = o.seq ORDER BY m.counter"
            ),
            left
        );
        assert_eq!(count(&db, "relay_outbox"), 2);
        assert_eq!(rows("SELECT 0, subject FROM held"), [(0, stranger)]);
    }
}

#[test]
fn the_founder_sets_the_rate_and_later_changes_keep_it() {
    use crate::fleet::Rate;
    let temp = Temp::new();
    let (mut db, founder) = network_store(&temp);
    let before = db.fleet().unwrap().unwrap().body.version;
    let quick = Rate {
        minute: 60,
        day: 2000,
    };
    let record = db.set_rate(&founder, quick).unwrap();
    assert_eq!(record.body.version, before + 1);
    assert_eq!(record.body.rate(), quick);
    assert_eq!(db.fleet().unwrap(), Some(record.clone()));
    assert_eq!(db.set_rate(&founder, quick), Ok(record.clone()), "no new version");
    for (minute, day) in [(0, 10), (11, 10), (101, 3000), (100, 3001)] {
        assert_eq!(
            db.set_rate(&founder, Rate { minute, day }),
            Err(NOT_A_RATE),
            "{minute} {day}"
        );
    }
    let other = iroh::SecretKey::generate();
    assert_eq!(
        db.set_rate(&other, Rate::DEFAULT),
        Err("only the founder changes the network's record")
    );
    let member = iroh::SecretKey::generate().public().to_string();
    let added = db.add_admitter(&founder, &member).unwrap();
    assert_eq!(added.body.rate, record.body.rate);
    let lowered = db.set_rate(&founder, Rate::DEFAULT).unwrap();
    assert_eq!(lowered.body.rate(), Rate::DEFAULT);
    assert_eq!(lowered.body.highest_rate(), quick);
    let again = db.set_rate(&founder, quick).unwrap();
    assert_eq!(again.body.version, lowered.body.version + 1);
    // Held to the ceiling is not the same as signed at it.
    let mut above = again.body;
    above.version += 1;
    above.set_rate(Rate {
        minute: 5000,
        day: 90_000,
    });
    let above = fleet::sign(above, fleet::Signer::Founder, &founder);
    db.store_record(&above).unwrap();
    let ceiling = db.set_rate(&founder, Rate::CEILING).unwrap();
    assert_eq!(ceiling.body.version, above.body.version + 1);
}

#[test]
fn what_is_left_of_a_network_goes_only_with_its_rooms_and_never_under_a_row() {
    let node = iroh::SecretKey::generate().public();
    let (code, real) = answer(&iroh::SecretKey::generate());
    let id = code.fleet.clone();
    let temp = Temp::new();
    let mut db = temp.open();
    let kept = "b".repeat(64);
    let gone = || Ok(());
    let never = || panic!("a room was deleted");
    // A personal network, this computer's own, has a row until it is left.
    db.joined(&node, &code, &real, 10.0).unwrap();
    assert_eq!(
        db.drop_left(&id, never),
        Err("leave the network first".into())
    );
    db.forget().unwrap();
    // A shared computer's later personal network has one of another kind.
    let later = "c".repeat(64);
    db.add_later_personal(&later, "shed", 7400).unwrap();
    assert_eq!(
        db.drop_left(&later, never),
        Err("leave the network first".into())
    );
    // Any other has one until it is forgotten.
    db.add_network(&kept, "orchard", Scope::External).unwrap();
    assert_eq!(
        db.drop_left(&kept, never),
        Err("leave the network first".into())
    );
    db.leave_network(&kept).unwrap();
    assert_eq!(
        db.drop_left(&kept, never),
        Err("forget the network instead".into())
    );
    db.forget_network(&kept).unwrap();
    db.conn
        .execute("INSERT INTO forgotten_external (id) VALUES (?1)", [&id])
        .unwrap();
    assert_eq!(db.left_personals(), Ok(vec![id.clone()]));
    let mut both = vec![id.clone(), kept.clone()];
    both.sort();
    assert_eq!(db.forgotten_externals(), Ok(both));

    // The rooms stay, so the rows do.
    assert_eq!(db.drop_left(&id, || Err("no".into())), Err("no".into()));
    assert_eq!(
        tables_holding(&db, &id),
        ["forgotten_external", "left_personal"]
    );
    db.drop_left(&id, gone).unwrap();
    assert_eq!(tables_holding(&db, &id), Vec::<String>::new());
    assert_eq!(db.forgotten_externals(), Ok(vec![kept.clone()]));
    // The id is any network's again.
    let row = db.add_network(&id, "garden", Scope::Internal).unwrap();
    assert_eq!(row.scope, Scope::Internal);
}
