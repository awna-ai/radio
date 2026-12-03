use super::*;
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::PathBuf,
    sync::{
        Barrier,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(std::env::temp_dir().join(format!(
            "radio-key-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )))
    }
    fn key(&self) -> PathBuf {
        self.0.join(KEY_FILE)
    }
    fn write(&self, size: usize, mode: u32) {
        fs::create_dir_all(&self.0).unwrap();
        fs::write(self.key(), vec![7; size]).unwrap();
        fs::set_permissions(self.key(), fs::Permissions::from_mode(mode)).unwrap();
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

#[test]
fn creates_private_key_and_reloads_it() {
    let temp = Temp::new();
    let first = load_or_create(&temp.0).unwrap();
    assert_eq!(mode(&temp.0), 0o700);
    assert_eq!(mode(&temp.key()), 0o600);
    assert_eq!(fs::metadata(temp.key()).unwrap().len(), 32);
    assert_eq!(first.public(), load_or_create(&temp.0).unwrap().public());
}
#[test]
fn public_id_is_lowercase_hex() {
    let key = iroh::SecretKey::generate();
    let id = endpoint_id(&key);
    assert_eq!(id.len(), 64);
    assert!(
        id.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    assert_eq!(id, key.public().to_string());
}
#[test]
fn creates_missing_parents_and_tightens_existing_folder() {
    let temp = Temp::new();
    let dir = temp.0.join("parent/child");
    load_or_create(&dir).unwrap();
    assert_eq!(mode(&temp.0), 0o700);
    assert_eq!(mode(&temp.0.join("parent")), 0o700);
    assert_eq!(mode(&dir), 0o700);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    load_or_create(&dir).unwrap();
    assert_eq!(mode(&dir), 0o700);
}
#[test]
fn refuses_loose_and_damaged_files_unchanged() {
    for (size, permissions, phrase) in [
        (32, 0o644, "the link key is open to others"),
        (31, 0o600, "the link key is damaged"),
        (33, 0o600, "the link key is damaged"),
    ] {
        let temp = Temp::new();
        temp.write(size, permissions);
        let before = fs::read(temp.key()).unwrap();
        let owner = fs::metadata(temp.key()).unwrap().uid();
        assert_eq!(load_or_create(&temp.0).err(), Some(phrase));
        assert!(fs::read(temp.key()).unwrap() == before);
        assert_eq!(mode(&temp.key()), permissions);
        assert_eq!(fs::metadata(temp.key()).unwrap().uid(), owner);
        assert_no_backup_attribute(&temp.key());
    }
}
#[test]
fn refuses_key_symlink_directory_and_fifo_without_changing_them() {
    let target = Temp::new();
    target.write(32, 0o600);
    for kind in 0..3 {
        let temp = Temp::new();
        fs::create_dir_all(&temp.0).unwrap();
        match kind {
            0 => symlink(target.key(), temp.key()).unwrap(),
            1 => fs::create_dir(temp.key()).unwrap(),
            _ => {
                use std::os::unix::ffi::OsStrExt;
                let path = std::ffi::CString::new(temp.key().as_os_str().as_bytes()).unwrap();
                // SAFETY: path is a live NUL-terminated string.
                assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
            }
        }
        let before = fs::symlink_metadata(temp.key()).unwrap();
        let bytes = fs::read(target.key()).unwrap();
        assert_eq!(
            load_or_create(&temp.0).err(),
            Some("the link key is not a regular file")
        );
        let after = fs::symlink_metadata(temp.key()).unwrap();
        assert_eq!(
            (before.mode(), before.uid(), before.ino(), before.len()),
            (after.mode(), after.uid(), after.ino(), after.len())
        );
        assert_no_backup_attribute(&temp.key());
        assert_no_backup_attribute(&target.key());
        assert!(fs::read(target.key()).unwrap() == bytes);
        assert_eq!(mode(&target.key()), 0o600);
        if kind == 0 {
            assert_eq!(fs::read_link(temp.key()).unwrap(), target.key());
        }
        if kind == 1 {
            assert_eq!(fs::read_dir(temp.key()).unwrap().count(), 0);
        }
    }
}
#[test]
fn refuses_folder_symlink() {
    let temp = Temp::new();
    let target = Temp::new();
    fs::create_dir_all(&target.0).unwrap();
    symlink(&target.0, &temp.0).unwrap();
    assert_eq!(
        load_or_create(&temp.0).err(),
        Some("the link folder is not usable")
    );
    assert_eq!(fs::read_dir(&target.0).unwrap().count(), 0);
    fs::remove_file(&temp.0).unwrap();
}
#[test]
fn concurrent_creation_keeps_one_key_and_no_temporary_files() {
    for _ in 0..20 {
        let temp = Temp::new();
        let barrier = Barrier::new(2);
        let keys = thread::scope(|scope| {
            let workers: Vec<_> = (0..2)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        load_or_create(&temp.0).unwrap().public()
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|w| w.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(keys[0], keys[1]);
        let entries: Vec<_> = fs::read_dir(&temp.0)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(entries, [KEY_FILE]);
    }
}
#[cfg(target_os = "macos")]
fn backup_attribute(path: &Path) -> Option<Vec<u8>> {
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
    if length < 0 {
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ENOATTR)
        );
        None
    } else {
        Some(bytes[..length as usize].to_vec())
    }
}
fn assert_no_backup_attribute(_path: &Path) {
    #[cfg(target_os = "macos")]
    assert_eq!(backup_attribute(_path), None);
}
#[cfg(target_os = "macos")]
#[test]
fn excludes_created_and_loaded_keys_from_backups() {
    const EXPECTED: &[u8] = b"bplist00\x5f\x10\x11com.apple.backupd\x08\x00\x00\x00\x00\x00\x00\x01\x01\x00\x00\x00\x00\x00\x00\x00\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x1c";
    for existing in [false, true] {
        let temp = Temp::new();
        if existing {
            temp.write(32, 0o600);
            assert_no_backup_attribute(&temp.key());
        }
        load_or_create(&temp.0).unwrap();
        assert_eq!(backup_attribute(&temp.key()).as_deref(), Some(EXPECTED));
    }
}
fn make_old(path: &Path) {
    File::open(path)
        .unwrap()
        .set_modified(SystemTime::now() - std::time::Duration::from_secs(120))
        .unwrap();
}
#[test]
fn removes_stale_temporary_keys_and_keeps_recent_ones() {
    let temp = Temp::new();
    fs::create_dir_all(&temp.0).unwrap();
    let stale = temp.0.join(".node.key.1.1");
    let recent = temp.0.join(".node.key.1.2");
    fs::write(&stale, [7; 32]).unwrap();
    make_old(&stale);
    fs::write(&recent, [8; 32]).unwrap();
    let key = load_or_create(&temp.0).unwrap();
    assert!(!stale.exists());
    assert_eq!(fs::read(recent).unwrap(), [8; 32]);
    assert!(key.to_bytes() != [7; 32]);
    assert!(key.to_bytes() != [8; 32]);
}
#[test]
fn leaves_stale_temporary_symlinks_and_their_targets_untouched() {
    let temp = Temp::new();
    let target = Temp::new();
    target.write(32, 0o600);
    fs::create_dir_all(&temp.0).unwrap();
    let link = temp.0.join(".node.key.9.9");
    symlink(target.key(), &link).unwrap();
    let old = SystemTime::now() - std::time::Duration::from_secs(120);
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(link.as_os_str().as_bytes()).unwrap();
    let times = [libc::timespec {
        tv_sec: old.duration_since(UNIX_EPOCH).unwrap().as_secs() as libc::time_t,
        tv_nsec: 0,
    }; 2];
    // SAFETY: path is NUL-terminated and times holds two valid timestamps.
    assert_eq!(
        unsafe {
            libc::utimensat(
                libc::AT_FDCWD,
                path.as_ptr(),
                times.as_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        },
        0
    );
    let before = fs::symlink_metadata(&link).unwrap();
    let key = load_or_create(&temp.0).unwrap();
    let after = fs::symlink_metadata(&link).unwrap();
    assert!(after.is_symlink());
    assert_eq!(
        (before.ino(), before.modified().unwrap()),
        (after.ino(), after.modified().unwrap())
    );
    assert_eq!(fs::read_link(link).unwrap(), target.key());
    assert_eq!(fs::read(target.key()).unwrap(), [7; 32]);
    assert_eq!(mode(&target.key()), 0o600);
    assert_no_backup_attribute(&target.key());
    assert!(key.to_bytes() != [7; 32]);
}

fn network_id() -> String {
    "ab".repeat(32)
}
fn network_key(temp: &Temp) -> PathBuf {
    temp.0
        .join(NETWORKS_DIR)
        .join(format!("{}.key", network_id()))
}
#[test]
fn network_key_creates_private_file_and_folder_without_changing_node_key() {
    let temp = Temp::new();
    load_or_create(&temp.0).unwrap();
    let before = fs::read(temp.key()).unwrap();
    let key = create_network_key(&temp.0, &network_id()).unwrap();
    assert_eq!(mode(&temp.0.join(NETWORKS_DIR)), 0o700);
    assert_eq!(mode(&network_key(&temp)), 0o600);
    assert_eq!(fs::metadata(network_key(&temp)).unwrap().len(), 32);
    assert_eq!(
        key.public(),
        load_network_key(&temp.0, &network_id()).unwrap().public()
    );
    assert_eq!(fs::read(temp.key()).unwrap(), before);
    assert_ne!(key.public(), load_or_create(&temp.0).unwrap().public());
}
#[test]
fn network_key_second_create_refuses_and_preserves_first() {
    let temp = Temp::new();
    let first = create_network_key(&temp.0, &network_id()).unwrap();
    let before = fs::read(network_key(&temp)).unwrap();
    assert_eq!(
        create_network_key(&temp.0, &network_id()).err(),
        Some("the network key already exists")
    );
    assert_eq!(fs::read(network_key(&temp)).unwrap(), before);
    assert_eq!(
        first.public(),
        load_network_key(&temp.0, &network_id()).unwrap().public()
    );
}
#[test]
fn network_key_refuses_file_symlink_without_changing_target() {
    let temp = Temp::new();
    let target = Temp::new();
    target.write(32, 0o600);
    fs::create_dir_all(temp.0.join(NETWORKS_DIR)).unwrap();
    symlink(target.key(), network_key(&temp)).unwrap();
    assert_eq!(
        create_network_key(&temp.0, &network_id()).err(),
        Some("the network key already exists")
    );
    assert_eq!(
        load_network_key(&temp.0, &network_id()).err(),
        Some("the link key is not a regular file")
    );
    assert_eq!(fs::read_link(network_key(&temp)).unwrap(), target.key());
    assert_eq!(fs::read(target.key()).unwrap(), [7; 32]);
    assert_no_backup_attribute(&target.key());
}
#[test]
fn network_key_refuses_networks_folder_symlink() {
    let temp = Temp::new();
    let target = Temp::new();
    fs::create_dir_all(&temp.0).unwrap();
    fs::create_dir_all(&target.0).unwrap();
    symlink(&target.0, temp.0.join(NETWORKS_DIR)).unwrap();
    assert_eq!(
        create_network_key(&temp.0, &network_id()).err(),
        Some("the link folder is not usable")
    );
    assert_eq!(
        load_network_key(&temp.0, &network_id()).err(),
        Some("the link folder is not usable")
    );
    assert_eq!(fs::read_dir(&target.0).unwrap().count(), 0);
}
#[test]
fn network_key_refuses_nonhex_ids_before_writing() {
    for id in [
        String::new(),
        "../escape".to_owned(),
        "A".repeat(64),
        "g".repeat(64),
        "a".repeat(63),
        "a".repeat(65),
    ] {
        let temp = Temp::new();
        assert_eq!(
            create_network_key(&temp.0, &id).err(),
            Some("not a network id")
        );
        assert_eq!(
            load_network_key(&temp.0, &id).err(),
            Some("not a network id")
        );
        assert!(!temp.0.exists());
    }
}
#[test]
fn network_key_load_never_creates_missing_folder_or_file() {
    let temp = Temp::new();
    assert_eq!(
        load_network_key(&temp.0, &network_id()).err(),
        Some("the link folder is not usable")
    );
    assert!(!temp.0.exists());
    fs::create_dir_all(temp.0.join(NETWORKS_DIR)).unwrap();
    assert_eq!(
        load_network_key(&temp.0, &network_id()).err(),
        Some("the link key could not be read")
    );
    assert_eq!(fs::read_dir(temp.0.join(NETWORKS_DIR)).unwrap().count(), 0);
    assert!(!temp.key().exists());
}
#[test]
fn network_key_load_refuses_loose_damaged_and_nonregular_files() {
    for (size, permissions, phrase) in [
        (32, 0o644, "the link key is open to others"),
        (31, 0o600, "the link key is damaged"),
        (33, 0o600, "the link key is damaged"),
    ] {
        let temp = Temp::new();
        fs::create_dir_all(temp.0.join(NETWORKS_DIR)).unwrap();
        fs::write(network_key(&temp), vec![7; size]).unwrap();
        fs::set_permissions(network_key(&temp), fs::Permissions::from_mode(permissions)).unwrap();
        assert_eq!(load_network_key(&temp.0, &network_id()).err(), Some(phrase));
        assert_eq!(fs::read(network_key(&temp)).unwrap(), vec![7; size]);
        assert_eq!(mode(&network_key(&temp)), permissions);
        assert_no_backup_attribute(&network_key(&temp));
    }
    let temp = Temp::new();
    fs::create_dir_all(network_key(&temp)).unwrap();
    assert_eq!(
        load_network_key(&temp.0, &network_id()).err(),
        Some("the link key is not a regular file")
    );
}
#[cfg(target_os = "macos")]
#[test]
fn network_key_excludes_created_and_loaded_files_from_backups() {
    const EXPECTED: &[u8] = b"bplist00\x5f\x10\x11com.apple.backupd\x08\x00\x00\x00\x00\x00\x00\x01\x01\x00\x00\x00\x00\x00\x00\x00\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x1c";
    for existing in [false, true] {
        let temp = Temp::new();
        if existing {
            fs::create_dir_all(temp.0.join(NETWORKS_DIR)).unwrap();
            fs::write(network_key(&temp), [7; 32]).unwrap();
            fs::set_permissions(network_key(&temp), fs::Permissions::from_mode(0o600)).unwrap();
            assert_no_backup_attribute(&network_key(&temp));
            load_network_key(&temp.0, &network_id()).unwrap();
        } else {
            create_network_key(&temp.0, &network_id()).unwrap();
        }
        assert_eq!(
            backup_attribute(&network_key(&temp)).as_deref(),
            Some(EXPECTED)
        );
        assert!(!temp.key().exists());
    }
}

#[test]
fn network_key_load_refuses_link_folder_symlink() {
    let temp = Temp::new();
    let target = Temp::new();
    create_network_key(&target.0, &network_id()).unwrap();
    let before = fs::read(network_key(&target)).unwrap();
    symlink(&target.0, &temp.0).unwrap();
    assert_eq!(
        load_network_key(&temp.0, &network_id()).err(),
        Some("the link folder is not usable")
    );
    assert_eq!(fs::read(network_key(&target)).unwrap(), before);
    fs::remove_file(&temp.0).unwrap();
}

#[test]
fn network_temporary_keys_remove_only_stale_dead_writers() {
    let temp = Temp::new();
    let id = "ab".repeat(32);
    create_network_key(&temp.0, &id).unwrap();
    let dir = temp.0.join(NETWORKS_DIR);
    for load_next in [false, true] {
        let stale = dir.join(format!(".{id}.key.2147483647.1"));
        let live = dir.join(format!(".{id}.key.{}.1", std::process::id()));
        let recent = dir.join(format!(".{id}.key.2147483647.2"));
        let unrelated = dir.join(".other.key.2147483647.1");
        let target = dir.join("keep");
        let linked = dir.join(format!(".{id}.key.2147483647.3"));
        fs::write(&stale, b"stale").unwrap();
        fs::write(&live, b"live").unwrap();
        fs::write(&recent, b"recent").unwrap();
        fs::write(&unrelated, b"other").unwrap();
        fs::write(&target, b"target").unwrap();
        if !linked.exists() {
            symlink(&target, &linked).unwrap();
        }
        for path in [&stale, &live, &unrelated, &target] {
            make_old(path);
        }
        if load_next {
            load_network_key(&temp.0, &id).unwrap();
        } else {
            create_network_key(&temp.0, &"cd".repeat(32)).unwrap();
        }
        assert!(!stale.exists());
        assert_eq!(fs::read(&live).unwrap(), b"live");
        assert_eq!(fs::read(&recent).unwrap(), b"recent");
        assert_eq!(fs::read(&unrelated).unwrap(), b"other");
        assert!(fs::symlink_metadata(&linked).unwrap().is_symlink());
        assert_eq!(fs::read(&target).unwrap(), b"target");
    }
}

#[test]
fn joining_key_is_private_and_reused() {
    let temp = Temp::new();
    let id = network_id();
    let first = load_or_create_joining_key(&temp.0, &id).unwrap();
    let path = temp.0.join(JOINING_DIR).join(format!("{id}.key"));
    assert_eq!(mode(&temp.0), 0o700);
    assert_eq!(mode(&temp.0.join(JOINING_DIR)), 0o700);
    assert_eq!(mode(&path), 0o600);
    assert_eq!(
        first.public(),
        load_or_create_joining_key(&temp.0, &id).unwrap().public()
    );
    assert!(!temp.0.join(NETWORKS_DIR).exists());
}

#[test]
fn joining_key_promotes_to_membership_and_demotes_for_rollback() {
    let temp = Temp::new();
    let id = network_id();
    let key = load_or_create_joining_key(&temp.0, &id).unwrap();
    let joining = temp.0.join(JOINING_DIR).join(format!("{id}.key"));
    promote_joining_key(&temp.0, &id).unwrap();
    assert!(!joining.exists());
    assert_eq!(mode(&temp.0.join(NETWORKS_DIR)), 0o700);
    assert_eq!(
        load_network_key(&temp.0, &id).unwrap().public(),
        key.public()
    );
    demote_network_key(&temp.0, &id).unwrap();
    assert!(!network_key(&temp).exists());
    assert_eq!(
        load_or_create_joining_key(&temp.0, &id).unwrap().public(),
        key.public()
    );
}

#[test]
fn joining_key_never_overwrites_an_existing_key_in_either_direction() {
    for promote in [true, false] {
        let temp = Temp::new();
        let id = network_id();
        let joining = load_or_create_joining_key(&temp.0, &id).unwrap();
        let member = create_network_key(&temp.0, &id).unwrap();
        let result = if promote {
            promote_joining_key(&temp.0, &id)
        } else {
            demote_network_key(&temp.0, &id)
        };
        assert_eq!(result, Err("the network key already exists"));
        assert_eq!(
            load_network_key(&temp.0, &id).unwrap().public(),
            member.public()
        );
        assert_eq!(
            load_or_create_joining_key(&temp.0, &id).unwrap().public(),
            joining.public()
        );
    }
}

#[test]
fn joining_key_refuses_a_group_readable_file_for_load_and_promotion() {
    let temp = Temp::new();
    let id = network_id();
    load_or_create_joining_key(&temp.0, &id).unwrap();
    let path = temp.0.join(JOINING_DIR).join(format!("{id}.key"));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    assert_eq!(
        load_or_create_joining_key(&temp.0, &id).err(),
        Some("the link key is open to others")
    );
    assert_eq!(
        promote_joining_key(&temp.0, &id),
        Err("the link key is open to others")
    );
    assert_eq!(mode(&path), 0o640);
    assert!(!network_key(&temp).exists());
}

#[test]
fn joining_key_operations_refuse_bad_ids_before_writing() {
    for id in ["../escape".to_owned(), "A".repeat(64), "a".repeat(63)] {
        let temp = Temp::new();
        assert_eq!(
            load_or_create_joining_key(&temp.0, &id).err(),
            Some("not a network id")
        );
        assert_eq!(promote_joining_key(&temp.0, &id), Err("not a network id"));
        assert_eq!(demote_network_key(&temp.0, &id), Err("not a network id"));
        assert!(!temp.0.exists());
    }
}

#[test]
fn joining_key_operations_refuse_symlinks() {
    let temp = Temp::new();
    let target = Temp::new();
    let id = network_id();
    let key = load_or_create_joining_key(&target.0, &id).unwrap();
    let target_path = target.0.join(JOINING_DIR).join(format!("{id}.key"));
    fs::create_dir_all(&temp.0).unwrap();
    symlink(target.0.join(JOINING_DIR), temp.0.join(JOINING_DIR)).unwrap();
    assert_eq!(
        load_or_create_joining_key(&temp.0, &id).err(),
        Some("the link folder is not usable")
    );
    assert_eq!(
        promote_joining_key(&temp.0, &id),
        Err("the link folder is not usable")
    );
    fs::remove_file(temp.0.join(JOINING_DIR)).unwrap();
    fs::create_dir(temp.0.join(JOINING_DIR)).unwrap();
    symlink(
        &target_path,
        temp.0.join(JOINING_DIR).join(format!("{id}.key")),
    )
    .unwrap();
    assert_eq!(
        load_or_create_joining_key(&temp.0, &id).err(),
        Some("the link key is not a regular file")
    );
    assert_eq!(
        promote_joining_key(&temp.0, &id),
        Err("the link key is not a regular file")
    );
    assert_eq!(
        load_or_create_joining_key(&target.0, &id).unwrap().public(),
        key.public()
    );
    assert!(!temp.0.join(NETWORKS_DIR).exists());
}
