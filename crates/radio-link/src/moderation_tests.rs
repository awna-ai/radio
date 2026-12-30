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
    room_name("", &"a".repeat(64), &home(), "garden-1")
}

fn message() -> String {
    "c".repeat(64)
}

/// What a mute calls somebody of the linked network.
fn linked() -> String {
    linked_subject(&"b".repeat(64), &room(), &subject())
}

fn acts() -> [Act; 5] {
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
            after: 0,
        },
        Act::MuteLinked {
            room: room(),
            subject: linked(),
            after: 0,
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
    let [remove, hide, mute, mute_linked, lift] = acts();
    let linked = linked();
    for (act, expected) in [
        (
            mute_linked,
            format!(r#"{{"kind":"mute_linked","room":"{room}","subject":"{linked}","after":0}}"#),
        ),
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
            format!(r#"{{"kind":"mute","room":"{room}","subject":"{subject}","after":0}}"#),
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
    let [remove, hide, mute, mute_linked, lift] = acts();
    for (act, changes) in [
        (
            mute_linked,
            vec![
                ("/body/act/room", json!("a".repeat(64))),
                ("/body/act/subject", json!("a".repeat(64))),
                ("/body/act/after", json!(1)),
                ("/body/act/kind", json!("mute")),
            ],
        ),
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
                ("/body/act/after", json!(1)),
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
            after: 0,
        },
        Act::Mute {
            room: "garden-1".into(),
            subject: subject(),
            after: 0,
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
        "6b9dc72cbd2c076812705c096728813f99c6d628e3fb7c8073bdb4d5cba5e00e"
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
            after: i64::MAX as u64,
        },
        Act::MuteLinked {
            room: room(),
            subject: linked(),
            after: i64::MAX as u64,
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

#[test]
fn a_rooms_name_and_a_messages_hash_change_with_each_part() {
    let network = "a".repeat(64);
    let said = shared_message();
    let name = room_name(said.secret, &network, said.home, said.room);
    for (network, home, room) in [
        ("b".repeat(64), said.home.to_owned(), said.room),
        (network.clone(), subject(), said.room),
        (network, said.home.to_owned(), "garden-2"),
    ] {
        assert_ne!(room_name(said.secret, &network, &home, room), name);
    }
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

fn shared_message() -> SharedMessage<'static> {
    SharedMessage {
        secret: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        home: "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
        room: "garden-1",
        seq: 7,
        author: "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
        kind: "post",
        sent_at: 1_700_000_000_123,
        body: "hello",
    }
}

#[test]
fn a_rooms_name_requires_its_secret() {
    let message = shared_message();
    let network = "a".repeat(64);
    let name = room_name(message.secret, &network, message.home, message.room);
    for secret in [
        "",
        "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
    ] {
        assert_ne!(
            room_name(secret, &network, message.home, message.room),
            name
        );
    }
}

#[test]
fn a_messages_hash_requires_its_secret() {
    let message = shared_message();
    for secret in [
        "",
        "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
    ] {
        let changed = SharedMessage {
            secret,
            ..message.clone()
        };
        assert_ne!(changed.hash(), message.hash());
    }
}

// Once a release signs a record, these fixed digests must never change.
#[test]
fn a_rooms_secret_digest_is_fixed() {
    let message = shared_message();
    assert_eq!(
        room_name(message.secret, &"a".repeat(64), message.home, message.room),
        "b0ed25f3041ff42b9e003ce7c08b4d8b411e2276bf5fefb9475ad4a0d16c71cb"
    );
}

#[test]
fn a_messages_secret_digest_is_fixed() {
    assert_eq!(
        shared_message().hash(),
        "bdae07a1f4078b53778c28e03a2bd3c431778d242a95a29b9e2d909d40effa0f"
    );
}

#[test]
fn what_a_mute_calls_somebody_of_the_linked_network_is_fixed_and_changes_with_each_part() {
    let (secret, room, key) = ("b".repeat(64), "c".repeat(64), "d".repeat(64));
    let name = linked_subject(&secret, &room, &key);
    assert_eq!(
        name,
        "ed9464c1c7a6ed60b6241acb1f450199f3790734aba5317c12dd16f385d021f8"
    );
    let other = "a".repeat(64);
    for changed in [
        linked_subject(&other, &room, &key),
        linked_subject(&secret, &other, &key),
        linked_subject(&secret, &room, &other),
    ] {
        assert_ne!(changed, name);
    }
}

/// So a flood of hides never uses up the place of a mute, whichever way it names whom it mutes.
#[test]
fn removals_and_both_kinds_of_mute_are_counted_as_of_a_participant() {
    let counted = acts().map(|act| act.of_a_participant());
    assert_eq!(counted, [true, false, true, true, false]);
}

#[test]
fn a_mute_of_somebody_of_the_linked_network_names_no_key() {
    let muted = |subject: &str| Act::MuteLinked {
        room: room(),
        subject: subject.into(),
        after: 0,
    };
    assert_eq!(muted(&linked()).subject(), None);
    // Whatever hash its signer makes up, a key among them, it is another target than the key's.
    let key = subject();
    assert_eq!(muted(&key).subject(), None);
    assert_ne!(muted(&key).target(), Target::mute(&room(), &key));
    for malformed in ["", "linked:", &linked()[1..], &"G".repeat(64)] {
        let record = sign(body(muted(malformed)), &self::key());
        assert_eq!(record.verify(), Err(INVALID), "{malformed}");
    }
}

#[test]
fn a_mute_without_the_last_seen_number_does_not_parse() {
    for kind in ["mute", "mute_linked"] {
        let act = json!({"kind": kind, "room": room(), "subject": subject()});
        assert!(serde_json::from_value::<Act>(act).is_err(), "{kind}");
    }
}

#[test]
fn a_mutes_last_seen_number_fits_the_store() {
    for after in [0, i64::MAX as u64, i64::MAX as u64 + 1, u64::MAX] {
        let mute = Act::Mute {
            room: room(),
            subject: subject(),
            after,
        };
        let linked = Act::MuteLinked {
            room: room(),
            subject: linked(),
            after,
        };
        for act in [mute, linked] {
            let record = sign(body(act), &key());
            assert_eq!(record.verify().is_ok(), after <= i64::MAX as u64, "{after}");
            let text = serde_json::to_string(&record).unwrap();
            assert_eq!(
                serde_json::from_str::<ModerationRecord>(&text).unwrap(),
                record
            );
        }
    }
}
