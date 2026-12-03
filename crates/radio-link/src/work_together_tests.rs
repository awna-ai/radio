use super::*;
use serde_json::json;

fn body(key: &iroh::SecretKey) -> WorkTogetherBody {
    WorkTogetherBody {
        network: "a".repeat(64),
        key: key.public().to_string(),
        version: 1,
        on: true,
        members: "b".repeat(64),
    }
}

#[test]
fn a_signed_record_verifies_and_a_changed_one_does_not() {
    let key = iroh::SecretKey::generate();
    let record = sign(body(&key), &key);
    assert_eq!(record.verify(), Ok(()));
    let value = serde_json::to_value(&record).unwrap();
    for (field, replacement) in [
        ("on", json!(false)),
        ("members", json!("c".repeat(64))),
        ("network", json!("d".repeat(64))),
        (
            "key",
            json!(iroh::SecretKey::generate().public().to_string()),
        ),
        ("version", json!(2)),
        ("network", json!("A".repeat(64))),
        ("key", json!("invalid")),
        ("members", json!("B".repeat(64))),
        ("version", json!(0)),
        ("version", json!(i64::MAX as u64 + 1)),
    ] {
        let mut changed = value.clone();
        changed["body"][field] = replacement;
        let changed: WorkTogetherRecord = serde_json::from_value(changed).unwrap();
        assert_eq!(
            changed.verify(),
            Err("not a work together record"),
            "{field}"
        );
    }
    for (field, replacement) in [
        ("network", json!("A".repeat(64))),
        ("key", json!("invalid")),
        ("members", json!("B".repeat(64))),
        ("version", json!(0)),
        ("version", json!(i64::MAX as u64 + 1)),
    ] {
        let mut changed = serde_json::to_value(body(&key)).unwrap();
        changed[field] = replacement;
        let changed = sign(serde_json::from_value(changed).unwrap(), &key);
        assert_eq!(
            changed.verify(),
            Err("not a work together record"),
            "signed {field}"
        );
    }
    let mut highest = body(&key);
    highest.version = i64::MAX as u64;
    assert_eq!(sign(highest, &key).verify(), Ok(()));
    for signature in [
        "f".repeat(127),
        "F".repeat(128),
        "z".repeat(128),
        "0".repeat(128),
    ] {
        let mut changed = record.clone();
        changed.signature = signature;
        assert_eq!(changed.verify(), Err("not a work together record"));
    }
    let mut raw = record.clone();
    raw.signature = data_encoding::HEXLOWER
        .encode(&key.sign(&serde_json::to_vec(&raw.body).unwrap()).to_bytes());
    assert_eq!(raw.verify(), Err("not a work together record"));
    assert_eq!(
        sign(body(&key), &iroh::SecretKey::generate()).verify(),
        Err("not a work together record")
    );
    assert_eq!(
        serde_json::from_value::<WorkTogetherRecord>(value.clone()).unwrap(),
        record
    );
    for inner in [false, true] {
        let mut changed = value.clone();
        if inner {
            changed["body"]["extra"] = json!(true);
        } else {
            changed["extra"] = json!(true);
        }
        assert!(serde_json::from_value::<WorkTogetherRecord>(changed).is_err());
    }
}

#[test]
fn members_hash_ignores_order() {
    let a = "a".repeat(64);
    let b = "b".repeat(64);
    assert_eq!(
        members_hash(&[b.clone(), a.clone()]),
        "913f9338fb6c17253f3a14816fc08d52522454bfc19a8c99538a197cfb23fb41"
    );
    assert_eq!(members_hash(&[a.clone(), b.clone()]), members_hash(&[b, a]));
    assert_eq!(
        members_hash(&[]),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}
