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

fn acts() -> [Act; 3] {
    [
        Act::Remove { subject: subject() },
        Act::Hide {
            home: home(),
            room: "garden-1".into(),
            message: "c".repeat(32),
        },
        Act::Mute {
            home: home(),
            room: "garden-1".into(),
            subject: subject(),
        },
    ]
}

fn body(act: Act) -> ModerationBody {
    ModerationBody {
        network: "a".repeat(64),
        signer: key().public().to_string(),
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
    let (signer, home, subject) = (key().public().to_string(), home(), subject());
    let network = "a".repeat(64);
    let message = "c".repeat(32);
    let [remove, hide, mute] = acts();
    for (act, expected) in [
        (
            remove,
            format!(r#"{{"kind":"remove","subject":"{subject}"}}"#),
        ),
        (
            hide,
            format!(r#"{{"kind":"hide","home":"{home}","room":"garden-1","message":"{message}"}}"#),
        ),
        (
            mute,
            format!(r#"{{"kind":"mute","home":"{home}","room":"garden-1","subject":"{subject}"}}"#),
        ),
    ] {
        let expected = format!(
            "radio moderation 1\n{{\"network\":\"{network}\",\"signer\":\"{signer}\",\"act\":{expected}}}"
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
    let [remove, hide, mute] = acts();
    for (act, changes) in [
        (remove, vec![("/body/act/subject", json!(other))]),
        (
            hide,
            vec![
                ("/body/act/home", json!(other)),
                ("/body/act/room", json!("garden-2")),
                ("/body/act/message", json!("d".repeat(32))),
            ],
        ),
        (
            mute,
            vec![
                ("/body/act/home", json!(other)),
                ("/body/act/room", json!("garden-2")),
                ("/body/act/subject", json!(other)),
            ],
        ),
    ] {
        let record = serde_json::to_value(sign(body(act), &key())).unwrap();
        for (path, value) in changes.into_iter().chain([
            ("/body/network", json!("b".repeat(64))),
            ("/body/signer", json!(other)),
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
    let valid = "garden-1".to_owned();
    let long = "x".repeat(65);
    for act in [
        Act::Remove {
            subject: subject().to_uppercase(),
        },
        Act::Remove {
            subject: String::new(),
        },
        Act::Hide {
            home: home(),
            room: String::new(),
            message: "c".repeat(32),
        },
        Act::Hide {
            home: home(),
            room: "gar/den".into(),
            message: "c".repeat(32),
        },
        Act::Hide {
            home: home(),
            room: long.clone(),
            message: "c".repeat(32),
        },
        Act::Hide {
            home: home(),
            room: valid.clone(),
            message: "C".repeat(32),
        },
        Act::Hide {
            home: home(),
            room: valid.clone(),
            message: "c".repeat(31),
        },
        Act::Mute {
            home: home(),
            room: valid.clone(),
            subject: "f".repeat(63),
        },
        Act::Hide {
            home: home().to_uppercase(),
            room: valid.clone(),
            message: "c".repeat(32),
        },
        Act::Mute {
            home: String::new(),
            room: valid,
            subject: subject(),
        },
        Act::Mute {
            home: home(),
            room: long,
            subject: subject(),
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
