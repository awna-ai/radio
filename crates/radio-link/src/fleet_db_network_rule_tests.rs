use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(std::env::temp_dir().join(format!(
            "radio-network-rule-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )))
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn removals_preserve_pending_and_blocked_subject_inviter_checks() {
    for state in [State::Pending, State::Blocked] {
        for authorized in [false, true] {
            let temp = Temp::new();
            let mut db = FleetDb::open(&temp.0.join(DB_FILE)).unwrap();
            let local = iroh::SecretKey::generate();
            db.found_network(
                &local,
                &"a".repeat(64),
                "birch",
                &temp.0.join("recovery.key"),
            )
            .unwrap();
            let admitter = iroh::SecretKey::generate();
            db.add_admitter(&local, &admitter.public().to_string())
                .unwrap();
            let subject = iroh::SecretKey::generate();
            let other = iroh::SecretKey::generate();
            for (key, name, state, inviter) in [
                (
                    &admitter,
                    "maple",
                    State::Accepted,
                    local.public().to_string(),
                ),
                (
                    &subject,
                    "cedar",
                    state,
                    if authorized {
                        admitter.public().to_string()
                    } else {
                        other.public().to_string()
                    },
                ),
            ] {
                insert_computer(
                    &db.conn,
                    &Known {
                        key: key.public().to_string(),
                        name: name.into(),
                        invited_by: Some(inviter),
                        addrs: vec![],
                    },
                    state,
                    1.0,
                )
                .unwrap();
            }
            let record = membership::sign(
                RecordBody::Removal {
                    fleet: "a".repeat(64),
                    signer: admitter.public().to_string(),
                    counter: 1,
                    subject: subject.public().to_string(),
                },
                &admitter,
            );
            let before = db.conn.total_changes();
            assert_eq!(
                db.apply(&local.public(), "birch", &record, 2.0),
                if authorized {
                    Ok(Applied::Removed(subject.public()))
                } else {
                    Err(REMOVE_AUTH)
                }
            );
            assert_eq!(
                tombstoned(&db.conn, &subject.public().to_string()).unwrap(),
                authorized
            );
            if !authorized {
                assert_eq!(db.conn.total_changes(), before);
            }
        }
    }
}
