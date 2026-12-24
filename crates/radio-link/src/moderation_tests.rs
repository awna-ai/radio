use super::*;
use serde_json::json;

fn key() -> iroh::SecretKey {
    iroh::SecretKey::from_bytes(&[7; 32])
}

fn subject() -> String {
    iroh::SecretKey::from_bytes(&[8; 32]).public().to_string()
}

fn home() -> String {
    iroh::SecretKey::from_bytes(&[6; 32]).public().to_string()
}

fn room() -> String {
    room_name(&"a".repeat(64), &home(), "garden-1")
}

fn message() -> String {
    "c".repeat(64)
}

fn acts() -> [Act; 4] {
    [
        Act::Remove { subject: subject() },
        Act::Hide {
            room: room(),
            seq: 7,
            message: message(),
        },
        Act::Mute {
            room: room(),
            subject: subject(),
        },
        Act::Lift {
            record: "d".repeat(64),
        },
    ]
}

fn body(act: Act) -> ModerationBody {
    ModerationBody {
        network: "a".repeat(64),
        signer: key().public().to_string(),
        nonce: "e".repeat(32),
        act,
    }
}

#[test]
fn each_act_verifies_and_round_trips() {
    for act in acts() {
        let record = sign(body(act), &key());
        assert_eq!(record.verify(), Ok(()));
        let text = serde_json::to_string(&record).unwrap();
        assert_eq!(
            serde_json::from_str::<ModerationRecord>(&text).unwrap(),
            record
        );
    }
}

/// Other computers rebuild these bytes to check a signature, so they may never change.
#[test]
fn the_signed_bytes_are_fixed() {
    let (signer, room, subject) = (key().public().to_string(), room(), subject());
    let message = message();
    let network = "a".repeat(64);
    let (nonce, undone) = ("e".repeat(32), "d".repeat(64));
    let [remove, hide, mute, lift] = acts();
    for (act, expected) in [
        (
            remove,
            format!(r#"{{"kind":"remove","subject":"{subject}"}}"#),
        ),
        (
            hide,
            format!(r#"{{"kind":"hide","room":"{room}","seq":7,"message":"{message}"}}"#),
        ),
        (lift, format!(r#"{{"kind":"lift","record":"{undone}"}}"#)),
        (
            mute,
            format!(r#"{{"kind":"mute","room":"{room}","subject":"{subject}"}}"#),
        ),
    ] {
        let expected = format!(
            "radio moderation 1\n{{\"network\":\"{network}\",\"signer\":\"{signer}\",\"nonce\":\"{nonce}\",\"act\":{expected}}}"
        );
        assert_eq!(
            String::from_utf8(signed_bytes(&body(act))).unwrap(),
            expected
        );
    }
}

#[test]
fn a_changed_field_breaks_the_signature() {
    let other = iroh::SecretKey::from_bytes(&[9; 32]).public().to_string();
    let [remove, hide, mute, lift] = acts();
    for (act, changes) in [
        (remove, vec![("/body/act/subject", json!(other))]),
        (
            hide,
            vec![
                ("/body/act/room", json!("a".repeat(64))),
                ("/body/act/seq", json!(8)),
                ("/body/act/message", json!("a".repeat(64))),
            ],
        ),
        (lift, vec![("/body/act/record", json!("a".repeat(64)))]),
        (
            mute,
            vec![
                ("/body/act/room", json!("a".repeat(64))),
                ("/body/act/subject", json!(other)),
            ],
        ),
    ] {
        let record = serde_json::to_value(sign(body(act), &key())).unwrap();
        for (path, value) in changes.into_iter().chain([
            ("/body/network", json!("b".repeat(64))),
            ("/body/signer", json!(other)),
            ("/body/nonce", json!("a".repeat(32))),
        ]) {
            let mut changed = record.clone();
            *changed.pointer_mut(path).unwrap() = value;
            let changed: ModerationRecord = serde_json::from_value(changed).unwrap();
            assert_eq!(changed.verify(), Err(INVALID), "{path}");
        }
    }
}

#[test]
fn a_badly_formed_record_is_refused_even_when_signed() {
    let hide = |room: &str, seq, message: &str| Act::Hide {
        room: room.into(),
        seq,
        message: message.into(),
    };
    for act in [
        Act::Remove {
            subject: subject().to_uppercase(),
        },
        Act::Remove {
            subject: String::new(),
        },
        hide("", 7, &message()),
        hide("garden-1", 7, &message()),
        hide(&room().to_uppercase(), 7, &message()),
        hide(&room(), 0, &message()),
        hide(&room(), i64::MAX as u64 + 1, &message()),
        hide(&room(), 7, ""),
        hide(&room(), 7, &message().to_uppercase()),
        Act::Mute {
            room: room(),
            subject: "f".repeat(63),
        },
        Act::Mute {
            room: "garden-1".into(),
            subject: subject(),
        },
        Act::Lift {
            record: "D".repeat(64),
        },
        Act::Lift {
            record: "d".repeat(63),
        },
    ] {
        assert_eq!(
            sign(body(act.clone()), &key()).verify(),
            Err(INVALID),
            "{act:?}"
        );
    }
    let [act, ..] = acts();
    let mut network = body(act.clone());
    network.network = "A".repeat(64);
    assert_eq!(sign(network, &key()).verify(), Err(INVALID));
    for nonce in ["", &"e".repeat(31), &"E".repeat(32)] {
        let mut changed = body(act.clone());
        changed.nonce = nonce.into();
        assert_eq!(sign(changed, &key()).verify(), Err(INVALID), "{nonce}");
    }
    let mut signer = body(act.clone());
    signer.signer = signer.signer.to_uppercase();
    assert_eq!(sign(signer, &key()).verify(), Err(INVALID));
    let record = sign(body(act), &key());
    for signature in [
        String::new(),
        record.signature[..126].to_owned(),
        format!("{}00", record.signature),
        record.signature.to_uppercase(),
        "g".repeat(128),
    ] {
        let changed = ModerationRecord {
            signature,
            ..record.clone()
        };
        assert_eq!(changed.verify(), Err(INVALID));
    }
}

#[test]
fn a_field_that_is_not_known_is_refused() {
    let [act, ..] = acts();
    let record = serde_json::to_value(sign(body(act), &key())).unwrap();
    for path in ["", "/body", "/body/act"] {
        let mut extra = record.clone();
        extra.pointer_mut(path).unwrap()["extra"] = json!(true);
        assert!(
            serde_json::from_value::<ModerationRecord>(extra).is_err(),
            "{path}"
        );
    }
    let mut unknown = record;
    unknown["body"]["act"]["kind"] = json!("ban");
    assert!(serde_json::from_value::<ModerationRecord>(unknown).is_err());
}

#[test]
fn a_signature_for_another_kind_of_message_is_refused() {
    let [act, ..] = acts();
    let body = body(act);
    let json = serde_json::to_vec(&body).unwrap();
    for domain in [
        &b""[..],
        crate::membership::MEMBERSHIP_DOMAIN,
        crate::work_together::WORK_TOGETHER_DOMAIN,
        crate::fleet::RECORD_DOMAIN,
    ] {
        let bytes = [domain, &json].concat();
        let record = ModerationRecord {
            body: body.clone(),
            signature: data_encoding::HEXLOWER.encode(&key().sign(&bytes).to_bytes()),
        };
        assert_eq!(record.verify(), Err(INVALID));
    }
}

/// An undo names a record by it on every computer, so it may never change either.
#[test]
fn a_records_id_is_the_hash_of_what_was_signed() {
    let [_, hide, ..] = acts();
    let record = sign(body(hide), &key());
    assert_eq!(
        record.id(),
        "0c9203c77d7b8e45e758a78243bfb52344f04d2d8c3b02e2cd164da485e6b7ed"
    );
    let mut again = record.body.clone();
    again.nonce = "f".repeat(32);
    assert_ne!(sign(again, &key()).id(), record.id());
}

#[test]
fn the_same_act_signed_twice_is_two_records() {
    let [act, ..] = acts();
    let new =
        || ModerationBody::new("a".repeat(64), key().public().to_string(), act.clone()).unwrap();
    let (first, second) = (sign(new(), &key()), sign(new(), &key()));
    assert_eq!((first.verify(), second.verify()), (Ok(()), Ok(())));
    assert_ne!(first.id(), second.id());
}

#[test]
fn a_full_page_of_the_longest_records_fits_one_frame() {
    let longest = [
        Act::Mute {
            room: room(),
            subject: subject(),
        },
        Act::Hide {
            room: room(),
            seq: i64::MAX as u64,
            message: message(),
        },
    ]
    .map(|act| sign(body(act), &key()))
    .into_iter()
    .max_by_key(|record| serde_json::to_string(record).unwrap().len())
    .unwrap();
    longest.verify().unwrap();
    let page = |records, more| Page {
        records,
        through: 1,
        more,
    };
    assert!(page(vec![longest.clone(); PAGE_MAX], true).valid());
    assert!(!page(vec![longest.clone(); PAGE_MAX + 1], false).valid());
    assert!(page(vec![], false).valid() && !page(vec![], true).valid());
    let answer = crate::wire::Answer::Moderation {
        page: Page {
            records: vec![longest; PAGE_MAX],
            through: u64::MAX,
            more: false,
        },
    };
    let bytes = serde_json::to_vec(&answer).unwrap().len();
    assert!(bytes <= crate::frame::RECORD_CAP, "{bytes}");
}

/// Every computer computes both for itself, so once a release signs a record they may never change.
#[test]
fn a_rooms_name_and_a_messages_hash_are_fixed_and_each_part_changes_them() {
    let network = "a".repeat(64);
    let name = room_name(&network, &home(), "garden-1");
    assert_eq!(
        name,
        "7dc8d8d03b446a77480b6135c99dbe5eecb4b41c9965a6d9a9c0b4fb7022ab28"
    );
    for (network, home, room) in [
        ("b".repeat(64), home(), "garden-1"),
        (network.clone(), subject(), "garden-1"),
        (network, home(), "garden-2"),
    ] {
        assert_ne!(room_name(&network, &home, room), name);
    }
    let (home, author) = (home(), subject());
    let said = SharedMessage {
        home: &home,
        room: "garden-1",
        seq: 7,
        author: &author,
        kind: "post",
        sent_at: 1_700_000_000_123,
        body: "hello",
    };
    assert_eq!(
        said.hash(),
        "89a5cbaa166e229cb0bace5ebc4dc8ef1ea514beaa5fec74fdb2063b900e5fb8"
    );
    let changed: [fn(&mut SharedMessage); 7] = [
        |said| said.home = said.author,
        |said| said.room = "garden-2",
        |said| said.seq = 8,
        |said| said.author = said.home,
        |said| said.kind = "status_set",
        |said| said.sent_at += 1,
        |said| said.body = "hello!",
    ];
    for (field, change) in changed.into_iter().enumerate() {
        let mut other = said.clone();
        change(&mut other);
        assert_ne!(other.hash(), said.hash(), "{field}");
    }
}
