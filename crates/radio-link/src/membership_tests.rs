use super::*;
use serde_json::json;

fn introduction(node: &iroh::SecretKey) -> RecordBody {
    introduction_with(
        node,
        &iroh::SecretKey::generate(),
        vec!["127.0.0.1:7000".parse().unwrap()],
    )
}
fn introduction_with(
    node: &iroh::SecretKey,
    newcomer: &iroh::SecretKey,
    addrs: Vec<SocketAddr>,
) -> RecordBody {
    RecordBody::Introduction {
        fleet: "ab".repeat(32),
        inviter: node.public().to_string(),
        counter: 1,
        newcomer: newcomer.public().to_string(),
        name: "garden".into(),
        consent: consent(
            newcomer,
            &"ab".repeat(32),
            &node.public().to_string(),
            "garden",
            &addrs,
        ),
        addrs,
    }
}
#[test]
fn records_round_trip_and_verify() {
    let node = iroh::SecretKey::generate();
    let dual = introduction_with(
        &node,
        &iroh::SecretKey::generate(),
        vec![
            "127.0.0.1:7000".parse().unwrap(),
            "[::1]:7000".parse().unwrap(),
        ],
    );
    for body in [
        introduction(&node),
        dual,
        RecordBody::Removal {
            fleet: "ab".repeat(32),
            signer: node.public().to_string(),
            counter: 2,
            subject: node.public().to_string(),
        },
    ] {
        let record = sign(body, &node);
        assert_eq!(record.verify(), Ok(()));
        assert_eq!(record.signer(), node.public().to_string());
        assert_eq!(record.fleet(), "ab".repeat(32));
        assert!(record.counter() > 0);
        assert_eq!(
            serde_json::from_slice::<SignedRecord>(&serde_json::to_vec(&record).unwrap()).unwrap(),
            record
        );
    }
}
#[test]
fn signatures_bind_body_key_and_domain() {
    let node = iroh::SecretKey::generate();
    let body = introduction(&node);
    let mut changed = sign(body.clone(), &node);
    if let RecordBody::Introduction { counter, .. } = &mut changed.body {
        *counter = 2;
    }
    let mut raw = sign(body.clone(), &node);
    raw.signature =
        data_encoding::HEXLOWER.encode(&node.sign(&serde_json::to_vec(&body).unwrap()).to_bytes());
    for record in [changed, raw, sign(body, &iroh::SecretKey::generate())] {
        assert_eq!(
            record.verify(),
            Err("the membership record's signature does not verify")
        );
    }
}
#[test]
fn invalid_fields_are_refused() {
    let node = iroh::SecretKey::generate();
    let base = serde_json::to_value(introduction(&node)).unwrap();
    let invalid_point = (0..=255)
        .map(|b| data_encoding::HEXLOWER.encode(&[b; 32]))
        .find(|k| crate::fleet::public_key(k).is_none())
        .unwrap();
    for (field, value) in [
        ("fleet", json!("AB".repeat(32))),
        ("fleet", json!("a".repeat(63))),
        ("inviter", json!(node.public().to_string().to_uppercase())),
        ("inviter", json!(invalid_point.clone())),
        ("inviter", json!("a".repeat(63))),
        ("newcomer", json!("a".repeat(63))),
        ("newcomer", json!("AB".repeat(32))),
        ("newcomer", json!(invalid_point.clone())),
        ("newcomer", json!(node.public().to_string())),
        ("counter", json!(0)),
        ("name", json!("Garden")),
        (
            "addrs",
            json!(["127.0.0.1:7000", "[::1]:7000", "127.0.0.2:7000"]),
        ),
        ("addrs", json!(["0.0.0.0:7000"])),
        ("addrs", json!(["127.0.0.1:7000", "127.0.0.2:7000"])),
        ("addrs", json!(["[::ffff:127.0.0.1]:7000"])),
    ] {
        let mut body = base.clone();
        body[field] = value;
        assert_eq!(
            sign(serde_json::from_value(body).unwrap(), &node).verify(),
            Err("not a membership record"),
            "{field}"
        );
    }
    let empty = introduction_with(&node, &iroh::SecretKey::generate(), vec![]);
    // A personal store refuses the empty addresses when applying the introduction.
    assert_eq!(sign(empty, &node).verify(), Ok(()));
    let removal = RecordBody::Removal {
        fleet: "ab".repeat(32),
        signer: node.public().to_string(),
        counter: 1,
        subject: node.public().to_string(),
    };
    for (field, value) in [
        ("fleet", json!("a")),
        ("signer", json!("a".repeat(63))),
        ("signer", json!("AB".repeat(32))),
        ("signer", json!(invalid_point.clone())),
        ("subject", json!(invalid_point)),
        ("subject", json!("a".repeat(63))),
        ("subject", json!("F".repeat(64))),
        ("counter", json!(0)),
    ] {
        let mut body = serde_json::to_value(&removal).unwrap();
        body[field] = value;
        assert_eq!(
            sign(serde_json::from_value(body).unwrap(), &node).verify(),
            Err("not a membership record")
        );
    }
    for signature in ["f".repeat(127), "F".repeat(128), "z".repeat(128)] {
        let mut record = sign(removal.clone(), &node);
        record.signature = signature;
        assert_eq!(record.verify(), Err("not a membership record"));
    }
}
#[test]
fn unknown_fields_and_kind_are_refused() {
    let node = iroh::SecretKey::generate();
    let base = serde_json::to_value(sign(introduction(&node), &node)).unwrap();
    let mut record = base.clone();
    record["extra"] = json!(true);
    assert!(serde_json::from_value::<SignedRecord>(record).is_err());
    let mut record = base.clone();
    record["body"]["extra"] = json!(true);
    assert!(serde_json::from_value::<SignedRecord>(record).is_err());
    let mut record = base;
    record["body"]["kind"] = json!("unknown");
    assert!(serde_json::from_value::<SignedRecord>(record).is_err());
}

#[test]
fn introductions_require_the_newcomers_consent_to_every_field() {
    let inviter = iroh::SecretKey::generate();
    let newcomer = iroh::SecretKey::generate();
    let addrs = vec!["127.0.0.1:7000".parse().unwrap()];
    let body = introduction_with(&inviter, &newcomer, addrs.clone());
    let fleet = "ab".repeat(32);
    let other = iroh::SecretKey::generate();
    let inviter_id = inviter.public().to_string();
    for bad in [
        consent(&other, &fleet, &inviter_id, "garden", &addrs),
        consent(
            &newcomer,
            &fleet,
            &other.public().to_string(),
            "garden",
            &addrs,
        ),
        consent(&newcomer, &fleet, &inviter_id, "orchard", &addrs),
        consent(
            &newcomer,
            &fleet,
            &inviter_id,
            "garden",
            &["127.0.0.1:7001".parse().unwrap()],
        ),
        consent(&newcomer, &"cd".repeat(32), &inviter_id, "garden", &addrs),
        "F".repeat(128),
        "f".repeat(127),
    ] {
        let mut changed = body.clone();
        if let RecordBody::Introduction { consent, .. } = &mut changed {
            *consent = bad;
        }
        assert_eq!(
            sign(changed, &inviter).verify(),
            Err("not a membership record")
        );
    }
}
#[test]
fn consent_signs_the_domain_then_the_ordered_json() {
    let key = iroh::SecretKey::generate();
    let fleet = "ab".repeat(32);
    let inviter = iroh::SecretKey::generate().public().to_string();
    let newcomer = key.public().to_string();
    let addrs = vec!["127.0.0.1:7000".parse().unwrap()];
    let json = format!(
        "{{\"fleet\":\"{fleet}\",\"inviter\":\"{inviter}\",\"newcomer\":\"{newcomer}\",\"name\":\"garden\",\"addrs\":[\"127.0.0.1:7000\"]}}"
    );
    let bytes = consent_bytes(&fleet, &inviter, &newcomer, "garden", &addrs);
    assert!(bytes.starts_with(CONSENT_DOMAIN));
    assert_eq!(&bytes[CONSENT_DOMAIN.len()..], json.as_bytes());
    let raw = data_encoding::HEXLOWER.encode(&key.sign(json.as_bytes()).to_bytes());
    assert!(!consent_holds(
        &raw, &fleet, &inviter, &newcomer, "garden", &addrs
    ));
    assert_eq!(
        consent(&key, &fleet, &inviter, "garden", &addrs),
        data_encoding::HEXLOWER.encode(&key.sign(&bytes).to_bytes())
    );
}

#[test]
fn network_join_answers_round_trip_and_refuse_unknown_fields() {
    let founder = iroh::SecretKey::generate();
    let (fleet, _) = crate::fleet::found_network(&founder, &"a".repeat(64), "garden").unwrap();
    let view = JoinAnswer {
        chunks: 0,
        fleet,
        computers: vec![],
        removed: vec![],
        records: vec![],
    };
    for answer in [
        NetworkJoinAnswer::Waiting,
        NetworkJoinAnswer::Admitted { view },
    ] {
        let value = serde_json::to_value(&answer).unwrap();
        assert_eq!(
            serde_json::from_value::<NetworkJoinAnswer>(value.clone()).unwrap(),
            answer
        );
        let mut extra = value.clone();
        extra["extra"] = json!(true);
        assert!(serde_json::from_value::<NetworkJoinAnswer>(extra).is_err());
        if value["state"] == "admitted" {
            let mut extra = value;
            extra["view"]["extra"] = json!(true);
            assert!(serde_json::from_value::<NetworkJoinAnswer>(extra).is_err());
        }
    }
    assert!(serde_json::from_value::<NetworkJoinAnswer>(json!({"state": "unknown"})).is_err());
}

fn snapshot(computers: usize, removed: usize) -> JoinAnswer {
    let node = iroh::SecretKey::generate();
    JoinAnswer {
        fleet: crate::fleet::found(&node, "garden").unwrap().0,
        computers: (0..computers)
            .map(|n| Known {
                key: iroh::SecretKey::generate().public().to_string(),
                name: format!("computer-{n}"),
                invited_by: None,
                addrs: vec![],
            })
            .collect(),
        removed: (0..removed).map(|n| format!("{n:064x}")).collect(),
        records: vec![],
        chunks: 0,
    }
}

#[test]
fn a_large_answer_splits_into_bounded_chunks_and_assembles_back() {
    let original = snapshot(3000, 5000);
    let (first, chunks) = split_join(original.clone());
    assert_eq!(first.computers.len(), 1024);
    assert_eq!(first.removed.len(), 4096);
    assert_eq!(first.chunks, 2);
    assert_eq!(chunks.len(), 2);
    let mut assembly = JoinAssembly::new(first).unwrap();
    for chunk in chunks {
        assert!(chunk.computers.len() <= COMPUTERS_MAX);
        assert!(chunk.removed.len() <= REMOVED_MAX);
        assembly.push(chunk).unwrap();
    }
    assert_eq!(assembly.finish().unwrap(), original);
}

#[test]
fn an_answer_within_the_bounds_splits_into_itself() {
    let original = snapshot(1024, 4096);
    let (first, chunks) = split_join(original.clone());
    assert!(chunks.is_empty());
    assert_eq!(first, original);
    assert!(serde_json::to_value(first).unwrap().get("chunks").is_none());
}

#[test]
fn the_assembly_refuses_more_chunks_than_the_cap() {
    let mut first = snapshot(1, 1);
    first.chunks = JOIN_CHUNKS_MAX + 1;
    assert_eq!(JoinAssembly::new(first.clone()).err(), Some(INVALID));
    first.chunks = JOIN_CHUNKS_MAX;
    assert!(JoinAssembly::new(first).is_ok());
}

#[test]
fn the_assembly_refuses_a_chunk_that_breaks_the_bound_or_repeats_a_key() {
    let invalid = "the join answer is not valid";
    let mut first = snapshot(1, 1);
    first.chunks = 1;
    let large = snapshot(1025, 0);
    let next = JoinChunk {
        computers: vec![large.computers[0].clone()],
        removed: vec![],
    };
    for (computers, removed) in [
        (large.computers.clone(), vec![]),
        (vec![], (1..=4097).map(|n| format!("{n:064x}")).collect()),
        (first.computers.clone(), vec![]),
        (vec![], first.removed.clone()),
        (
            vec![Known {
                key: first.removed[0].clone(),
                name: "computer-x".into(),
                invited_by: None,
                addrs: vec![],
            }],
            vec![],
        ),
        (vec![], vec![first.computers[0].key.clone()]),
        (vec![], vec![]),
    ] {
        let mut assembly = JoinAssembly::new(first.clone()).unwrap();
        assert_eq!(
            assembly.push(JoinChunk { computers, removed }),
            Err(invalid)
        );
    }
    assert_eq!(
        JoinAssembly::new(first.clone()).unwrap().finish(),
        Err(invalid)
    );
    first.chunks = 0;
    assert_eq!(JoinAssembly::new(first).unwrap().push(next), Err(invalid));
    assert_eq!(JoinAssembly::new(large).err(), Some(invalid));
}
