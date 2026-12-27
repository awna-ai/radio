use super::*;

fn keys() -> (iroh::SecretKey, iroh::SecretKey) {
    (iroh::SecretKey::generate(), iroh::SecretKey::generate())
}
fn body(node: &iroh::SecretKey, recovery: &iroh::SecretKey) -> FleetBody {
    FleetBody {
        id: "ab".repeat(32),
        name: "lantern".into(),
        version: 1,
        epoch: 0,
        founder: node.public().to_string(),
        recovery: recovery.public().to_string(),
        release_key: None,
        relays: vec![],
        relay_weights: vec![],
        admitters: vec![],
        moderators: vec![],
        links: vec![],
        rate: None,
    }
}
fn invalid_point() -> String {
    (0..=255)
        .map(|n| [n; 32])
        .find(|b| iroh::PublicKey::from_bytes(b).is_err())
        .unwrap()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
#[test]
fn founding_record_has_fresh_id_and_distinct_recovery() {
    let node = iroh::SecretKey::generate();
    let (record, recovery) = found(&node, "juniper").unwrap();
    assert_eq!(record.verify(), Ok(()));
    assert_eq!(record.body.founder, node.public().to_string());
    assert_eq!(record.body.recovery, recovery.public().to_string());
    assert_ne!(record.body.founder, record.body.recovery);
    assert_eq!(record.body.version, 1);
    assert_eq!(record.body.epoch, 0);
    assert!(record.body.relays.is_empty());
    assert_eq!(record.body.release_key, None);
    assert!(crate::wire::hex64(&record.body.id));
    assert_ne!(record.body.id, found(&node, "juniper").unwrap().0.body.id);
    assert_eq!(found(&node, "Juniper").err(), Some("not a fleet name"));
    assert_eq!(accept(None, &record), Ok(()));
}
#[test]
fn signature_is_bound_to_body_signer_and_domain() {
    let (node, recovery) = keys();
    let b = body(&node, &recovery);
    let mut record = sign(b.clone(), Signer::Founder, &node);
    record.body.name = "garden".into();
    assert_eq!(
        record.verify(),
        Err("the fleet record's signature does not verify")
    );
    assert!(
        sign(b.clone(), Signer::Founder, &recovery)
            .verify()
            .is_err()
    );
    assert!(sign(b.clone(), Signer::Recovery, &node).verify().is_err());
    assert!(signed_bytes(&b).starts_with(RECORD_DOMAIN));
    let mut record = sign(b.clone(), Signer::Founder, &node);
    record.signature = node
        .sign(&serde_json::to_vec(&b).unwrap())
        .to_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert!(record.verify().is_err());
}
#[test]
fn acceptance_checks_identity_version_and_authority() {
    let (node, recovery) = keys();
    let b = body(&node, &recovery);
    let current = sign(b.clone(), Signer::Founder, &node);
    for version in [0, 1] {
        let mut next = b.clone();
        next.version = version;
        assert!(accept(Some(&current), &sign(next, Signer::Founder, &node)).is_err());
    }
    let mut newer = b.clone();
    newer.version = 3;
    let newer = sign(newer, Signer::Founder, &node);
    for version in [2, 3] {
        let mut next = b.clone();
        next.version = version;
        assert_eq!(
            accept(Some(&newer), &sign(next, Signer::Founder, &node)),
            Err("the fleet record is not newer")
        );
    }
    let mut next = b.clone();
    next.version = 2;
    next.id = "cd".repeat(32);
    assert_eq!(
        accept(Some(&current), &sign(next, Signer::Founder, &node)),
        Err("the fleet record is for another fleet")
    );
    let replacement = iroh::SecretKey::generate();
    let mut next = b.clone();
    next.version = 2;
    next.name = "garden".into();
    next.release_key = Some(replacement.public().to_string());
    assert_eq!(
        accept(Some(&current), &sign(next, Signer::Founder, &node)),
        Ok(())
    );
    let mut next = b.clone();
    next.version = 2;
    next.founder = replacement.public().to_string();
    assert_eq!(
        accept(Some(&current), &sign(next.clone(), Signer::Founder, &node)),
        Err("the fleet record's signature does not verify")
    );
    assert_eq!(
        accept(
            Some(&current),
            &sign(next.clone(), Signer::Founder, &replacement)
        ),
        Err("only the recovery key names a new founding member")
    );
    next.epoch = 1;
    next.release_key = Some(iroh::SecretKey::generate().public().to_string());
    let replaced = sign(next.clone(), Signer::Recovery, &recovery);
    assert_eq!(accept(Some(&current), &replaced), Ok(()));
    next.version = 3;
    assert_eq!(
        accept(Some(&replaced), &sign(next, Signer::Founder, &replacement)),
        Ok(())
    );
    let mut next = b.clone();
    next.version = 2;
    next.epoch = 1;
    next.name = "orchard".into();
    assert_eq!(
        accept(Some(&current), &sign(next, Signer::Recovery, &recovery)),
        Err("the recovery key changes only the founding member and the release key")
    );
    let mut next = b;
    next.version = 2;
    next.recovery = replacement.public().to_string();
    assert_eq!(
        accept(Some(&current), &sign(next, Signer::Recovery, &replacement)),
        Err("the fleet record changes its recovery key")
    );
}
#[test]
fn invalid_fields_and_unknown_fields_are_refused() {
    let (node, recovery) = keys();
    let b = body(&node, &recovery);
    let mut invalid = vec![];
    let mut x = b.clone();
    x.relays.push("garden".into());
    invalid.push(x);
    let mut x = b.clone();
    x.id = x.id.to_uppercase();
    invalid.push(x);
    let mut x = b.clone();
    x.release_key = Some(invalid_point());
    invalid.push(x);
    let mut x = b.clone();
    x.recovery = x.founder.clone();
    invalid.push(x);
    let mut x = b.clone();
    x.version = 0;
    invalid.push(x);
    let mut x = b.clone();
    x.founder = x.founder.to_uppercase();
    invalid.push(x);
    let mut x = b.clone();
    x.recovery = x.recovery.to_uppercase();
    invalid.push(x);
    let mut x = b.clone();
    x.release_key = Some(node.public().to_string().to_uppercase());
    invalid.push(x);

    let mut x = b.clone();
    x.name = "Garden".into();
    invalid.push(x);
    for x in invalid {
        assert_eq!(
            sign(x, Signer::Founder, &node).verify(),
            Err("not a fleet record")
        );
    }
    for signature in ["f".repeat(127), "F".repeat(128), "z".repeat(128)] {
        let mut record = sign(b.clone(), Signer::Founder, &node);
        record.signature = signature;
        assert_eq!(record.verify(), Err("not a fleet record"));
    }
    let mut json = serde_json::to_value(sign(b, Signer::Founder, &node)).unwrap();
    json["extra"] = true.into();
    assert!(serde_json::from_value::<FleetRecord>(json.clone()).is_err());
    json.as_object_mut().unwrap().remove("extra");
    json["body"]["extra"] = true.into();
    assert!(serde_json::from_value::<FleetRecord>(json).is_err());
}

#[test]
fn recovery_starts_new_epoch_after_maximum_founder_version() {
    let (node, recovery) = keys();
    let b = body(&node, &recovery);
    let current = sign(b.clone(), Signer::Founder, &node);
    let mut next = b;
    next.version = u64::MAX;
    let poisoned = sign(next.clone(), Signer::Founder, &node);
    assert_eq!(accept(Some(&current), &poisoned), Ok(()));

    let replacement = iroh::SecretKey::generate();
    next.epoch += 1;
    next.version = 1;
    next.founder = replacement.public().to_string();
    let recovered = sign(next.clone(), Signer::Recovery, &recovery);
    assert_eq!(accept(Some(&poisoned), &recovered), Ok(()));

    next.version = 2;
    assert_eq!(
        accept(Some(&recovered), &sign(next, Signer::Founder, &replacement)),
        Ok(())
    );
    assert_eq!(
        accept(Some(&recovered), &poisoned),
        Err("only the recovery key starts a new epoch")
    );
}

#[test]
fn founder_cannot_start_another_epoch() {
    let (node, recovery) = keys();
    let mut next = body(&node, &recovery);
    let current = sign(next.clone(), Signer::Founder, &node);
    next.version = 2;
    next.epoch = 1;
    assert_eq!(
        accept(Some(&current), &sign(next, Signer::Founder, &node)),
        Err("only the recovery key starts a new epoch")
    );
}

#[test]
fn recovery_cannot_reuse_or_lower_an_epoch_even_with_a_newer_version() {
    let (node, recovery) = keys();
    let mut next = body(&node, &recovery);
    next.epoch = 1;
    let current = sign(next.clone(), Signer::Recovery, &recovery);
    for epoch in [0, 1] {
        next.epoch = epoch;
        next.version = 2;
        assert_eq!(
            accept(
                Some(&current),
                &sign(next.clone(), Signer::Recovery, &recovery)
            ),
            Err("the fleet record is not newer")
        );
    }
}

#[test]
fn empty_network_lists_preserve_legacy_json_and_signature() {
    #[derive(serde::Serialize)]
    struct LegacyBody<'a> {
        id: &'a str,
        name: &'a str,
        version: u64,
        epoch: u64,
        founder: &'a str,
        recovery: &'a str,
        release_key: Option<String>,
        relays: Vec<String>,
    }
    let (node, recovery) = keys();
    let b = body(&node, &recovery);
    let legacy = LegacyBody {
        id: &b.id,
        name: &b.name,
        version: b.version,
        epoch: b.epoch,
        founder: &b.founder,
        recovery: &b.recovery,
        release_key: None,
        relays: vec![],
    };
    let old_json = serde_json::to_vec(&legacy).unwrap();
    let mut json = serde_json::to_value(&b).unwrap();
    for field in ["admitters", "moderators", "links"] {
        json[field] = serde_json::json!([]);
    }
    let decoded = serde_json::from_value::<FleetBody>(json);
    assert!(decoded.is_ok(), "empty network lists must be accepted");
    assert_eq!(serde_json::to_vec(&decoded.unwrap()).unwrap(), old_json);
    let record = sign(b, Signer::Founder, &node);
    let mut old_bytes = RECORD_DOMAIN.to_vec();
    old_bytes.extend(&old_json);
    let old_signature = data_encoding::HEXLOWER.encode(&node.sign(&old_bytes).to_bytes());
    assert_eq!(record.signature, old_signature);
    assert_eq!(record.verify(), Ok(()));
    let old_record = format!(
        "{{\"body\":{},\"signer\":\"founder\",\"signature\":\"{}\"}}",
        String::from_utf8(old_json).unwrap(),
        old_signature
    );
    assert_eq!(
        serde_json::from_str::<FleetRecord>(&old_record).unwrap(),
        record
    );
    assert_eq!(serde_json::to_string(&record).unwrap(), old_record);
}

#[test]
fn network_lists_refuse_each_invalid_shape() {
    let (node, recovery) = keys();
    let b = body(&node, &recovery);
    let mut valid = b.clone();
    valid.admitters = (0..64)
        .map(|_| iroh::SecretKey::generate().public().to_string())
        .collect();
    valid.moderators = valid.admitters.clone();
    valid.links = (0..8).map(|n| format!("{n:064x}")).collect();
    assert_eq!(sign(valid, Signer::Founder, &node).verify(), Ok(()));
    for field in 0..3 {
        let limit = if field == 2 { 8 } else { 64 };
        let mut oversized = b.clone();
        let entries: Vec<_> = (0..=limit)
            .map(|n| {
                if field == 2 {
                    format!("{n:064x}")
                } else {
                    iroh::SecretKey::generate().public().to_string()
                }
            })
            .collect();
        match field {
            0 => oversized.admitters = entries,
            1 => oversized.moderators = entries,
            _ => oversized.links = entries,
        }
        assert_eq!(
            sign(oversized, Signer::Founder, &node).verify(),
            Err("not a fleet record"),
            "list {field} cap"
        );
        let good = if field == 2 {
            "cd".repeat(32)
        } else {
            node.public().to_string()
        };
        let mut cases = vec![
            vec![good.clone(), good.clone()],
            vec![good.to_uppercase()],
            vec!["z".repeat(64)],
            vec!["a".repeat(63)],
        ];
        if field != 2 {
            cases.push(vec![invalid_point()]);
        } else {
            cases.push(vec![b.id.clone()]);
        }
        for entries in cases {
            let mut invalid = b.clone();
            match field {
                0 => invalid.admitters = entries,
                1 => invalid.moderators = entries,
                _ => invalid.links = entries,
            }
            assert_eq!(
                sign(invalid, Signer::Founder, &node).verify(),
                Err("not a fleet record"),
                "list {field}"
            );
        }
    }
}

#[test]
fn founding_network_uses_the_given_id_and_empty_lists() {
    let node = iroh::SecretKey::generate();
    let id = "cd".repeat(32);
    let (record, recovery) = found_network(&node, &id, "garden").unwrap();
    assert_eq!(record.body.id, id);
    assert_eq!(record.body.founder, node.public().to_string());
    assert_eq!(record.body.recovery, recovery.public().to_string());
    assert_eq!(record.verify(), Ok(()));
    assert!(record.body.admitters.is_empty());
    assert!(record.body.moderators.is_empty());
    assert!(record.body.links.is_empty());
    assert_eq!(
        found_network(&node, "invalid", "garden").err(),
        Some("not a fleet record")
    );
    assert_eq!(
        found_network(&node, &id, "Garden").err(),
        Some("not a fleet name")
    );
}

#[test]
fn only_founder_may_change_network_lists() {
    let (node, recovery) = keys();
    let b = body(&node, &recovery);
    let current = sign(b.clone(), Signer::Founder, &node);
    for field in 0..3 {
        let mut next = b.clone();
        next.version += 1;
        match field {
            0 => next.admitters.push(node.public().to_string()),
            1 => next.moderators.push(node.public().to_string()),
            _ => next.links.push("cd".repeat(32)),
        }
        let founder_record = sign(next.clone(), Signer::Founder, &node);
        assert_eq!(accept(Some(&current), &founder_record), Ok(()));
        next.epoch += 1;
        assert_eq!(
            accept(
                Some(&current),
                &sign(next.clone(), Signer::Recovery, &recovery)
            ),
            Err("the recovery key changes only the founding member and the release key"),
            "recovery may not add to list {field}",
        );
        let mut removed = b.clone();
        removed.epoch += 1;
        assert_eq!(
            accept(
                Some(&founder_record),
                &sign(removed, Signer::Recovery, &recovery)
            ),
            Err("the recovery key changes only the founding member and the release key"),
            "recovery may not clear list {field}",
        );
        next.founder = iroh::SecretKey::generate().public().to_string();
        assert_eq!(
            accept(
                Some(&founder_record),
                &sign(next, Signer::Recovery, &recovery)
            ),
            Ok(())
        );
    }
}

#[test]
fn network_lists_refuse_recovery_as_admitter_or_moderator() {
    let (node, recovery) = keys();
    for moderator in [false, true] {
        let mut b = body(&node, &recovery);
        if moderator {
            b.moderators.push(b.recovery.clone());
        } else {
            b.admitters.push(b.recovery.clone());
        }
        assert_eq!(
            sign(b, Signer::Founder, &node).verify(),
            Err("not a fleet record")
        );
    }
}

#[test]
fn relay_lists_accept_one_and_eight_names() {
    let (node, recovery) = keys();
    for count in [1, 8] {
        let mut b = body(&node, &recovery);
        b.relays = (0..count)
            .map(|n| format!("https://relay{n}.example"))
            .collect();
        assert_eq!(sign(b, Signer::Founder, &node).verify(), Ok(()));
    }
}

#[test]
fn relay_lists_refuse_invalid_names_duplicates_and_ninth_entry() {
    let (node, recovery) = keys();
    for relays in [
        vec!["http://relay.example".into()],
        vec!["https://192.168.1.10".into()],
        (0..9)
            .map(|n| format!("https://relay{n}.example"))
            .collect(),
        vec!["https://relay.example".into(); 2],
    ] {
        let mut b = body(&node, &recovery);
        b.relays = relays;
        assert_eq!(
            sign(b, Signer::Founder, &node).verify(),
            Err("not a fleet record")
        );
    }
}

#[test]
fn relay_lists_must_fit_join_code_hints() {
    let (node, recovery) = keys();
    let mut b = body(&node, &recovery);
    b.relays = (0..RELAYS_MAX)
        .map(|n| format!("https://relay{n}.example/{}", "a".repeat(200)))
        .collect();
    assert!(b.relays.iter().all(|relay| crate::code::relay_name(relay)));
    let hints = crate::code::NetworkHints {
        relays: b.relays.clone(),
    };
    assert!(serde_json::to_vec(&hints).unwrap().len() > 1024);
    assert_eq!(
        sign(b, Signer::Founder, &node).verify(),
        Err("not a fleet record")
    );
}

#[test]
fn recovery_may_keep_relays_unchanged() {
    let (node, recovery) = keys();
    let mut b = body(&node, &recovery);
    b.relays.push("https://relay.example".into());
    let current = sign(b.clone(), Signer::Founder, &node);
    b.epoch += 1;
    b.founder = iroh::SecretKey::generate().public().to_string();
    assert_eq!(
        accept(Some(&current), &sign(b, Signer::Recovery, &recovery)),
        Ok(())
    );
}

#[test]
fn founder_may_remove_a_relay() {
    let (node, recovery) = keys();
    let mut b = body(&node, &recovery);
    b.relays = vec![
        "https://first.example".into(),
        "https://second.example".into(),
    ];
    let current = sign(b.clone(), Signer::Founder, &node);
    b.version += 1;
    b.relays.remove(0);
    assert_eq!(
        accept(Some(&current), &sign(b, Signer::Founder, &node)),
        Ok(())
    );
}

#[test]
fn only_the_founder_changes_relays() {
    let (node, recovery) = keys();
    let b = body(&node, &recovery);
    let current = sign(b.clone(), Signer::Founder, &node);
    let mut next = b;
    next.version += 1;
    next.relays.push("https://relay.example".into());
    assert_eq!(
        accept(Some(&current), &sign(next.clone(), Signer::Founder, &node)),
        Ok(())
    );
    next.epoch += 1;
    assert_eq!(
        accept(Some(&current), &sign(next, Signer::Recovery, &recovery)),
        Err("the recovery key changes only the founding member and the release key")
    );
}

#[test]
fn weighted_record_is_signed_and_unweighted_bytes_stay_unchanged() {
    let node = iroh::SecretKey::from_bytes(&[1; 32]);
    let recovery = iroh::SecretKey::from_bytes(&[2; 32]);
    let b = body(&node, &recovery);
    let old_json = serde_json::to_value(&b).unwrap();
    assert!(old_json.get("relay_weights").is_none());
    // Preserve field order from the pre-weights body when checking the signature.
    let old_body = format!(
        "{{\"id\":\"{}\",\"name\":\"lantern\",\"version\":1,\"epoch\":0,\"founder\":\"{}\",\"recovery\":\"{}\",\"release_key\":null,\"relays\":[]}}",
        b.id, b.founder, b.recovery
    );
    let mut old_bytes = RECORD_DOMAIN.to_vec();
    old_bytes.extend(old_body.as_bytes());
    assert_eq!(signed_bytes(&b), old_bytes);
    assert_eq!(
        sign(b.clone(), Signer::Founder, &node).signature,
        data_encoding::HEXLOWER.encode(&node.sign(&old_bytes).to_bytes())
    );
    let mut json = serde_json::to_value(&b).unwrap();
    json["relays"] = serde_json::json!(["https://a.example", "https://b.example"]);
    json["relay_weights"] = serde_json::json!([1, 2]);
    let decoded = serde_json::from_value::<FleetBody>(json);
    assert!(decoded.is_ok(), "valid relay weights must decode");
    assert_eq!(
        sign(decoded.unwrap(), Signer::Founder, &node).verify(),
        Ok(())
    );
}

macro_rules! invalid_weights {
    ($name:ident, $weights:expr) => {
        #[test]
        fn $name() {
            let (node, recovery) = keys();
            let mut b = body(&node, &recovery);
            b.relays = vec!["https://a.example".into(), "https://b.example".into()];
            b.relay_weights = $weights;
            assert_eq!(
                sign(b, Signer::Founder, &node).verify(),
                Err("not a fleet record")
            );
        }
    };
}
invalid_weights!(relay_weights_wrong_length, vec![2]);
invalid_weights!(relay_weights_zero, vec![0, 2]);
invalid_weights!(relay_weights_above_max, vec![1, 101]);
invalid_weights!(relay_weights_all_one, vec![1, 1]);

#[test]
fn recovery_cannot_change_only_relay_weights() {
    let (node, recovery) = keys();
    let mut b = body(&node, &recovery);
    b.relays = vec!["https://a.example".into(), "https://b.example".into()];
    b.relay_weights = vec![1, 2];
    let current = sign(b.clone(), Signer::Founder, &node);
    b.epoch += 1;
    b.relay_weights = vec![2, 1];
    let next = sign(b, Signer::Recovery, &recovery);
    assert_eq!(next.verify(), Ok(()));
    assert_eq!(
        accept(Some(&current), &next),
        Err("the recovery key changes only the founding member and the release key")
    );
}

const fn rate(minute: u32, day: u32) -> Rate {
    Rate { minute, day }
}

#[test]
fn a_body_without_a_rate_has_the_default_and_the_same_bytes() {
    let (node, recovery) = keys();
    let b = body(&node, &recovery);
    assert!(serde_json::to_value(&b).unwrap().get("rate").is_none());
    assert_eq!((b.rate(), b.highest_rate()), (Rate::DEFAULT, Rate::DEFAULT));
    assert_eq!(Rate::DEFAULT, rate(20, 600));
}

#[test]
fn a_rate_is_signed_and_the_highest_is_kept() {
    let (node, recovery) = keys();
    let mut b = body(&node, &recovery);
    for (set, highest) in [
        (rate(5, 100), rate(20, 600)),
        (rate(40, 500), rate(40, 600)),
        (rate(30, 900), rate(40, 900)),
        (rate(20, 600), rate(40, 900)),
    ] {
        b.set_rate(set);
        assert_eq!((b.rate(), b.highest_rate()), (set, highest));
        assert_eq!(sign(b.clone(), Signer::Founder, &node).verify(), Ok(()));
    }
    let mut lowered = body(&node, &recovery);
    lowered.set_rate(rate(5, 100));
    lowered.set_rate(Rate::DEFAULT);
    assert_eq!(lowered.rate, None, "one spelling for a rate never raised");
}

#[test]
fn a_record_above_the_ceiling_is_held_to_it() {
    let (node, recovery) = keys();
    let mut b = body(&node, &recovery);
    for (now, held) in [
        (rate(101, 3001), Rate::CEILING),
        (rate(10, 4000), rate(10, 3000)),
        (rate(u32::MAX, u32::MAX), Rate::CEILING),
    ] {
        let highest = rate(now.minute.max(20), now.day);
        b.rate = Some(SignedRate { now, highest });
        assert_eq!(sign(b.clone(), Signer::Founder, &node).verify(), Ok(()));
        assert_eq!(b.rate(), held);
        assert!(b.highest_rate().minute <= 100 && b.highest_rate().day == 3000);
        assert!(!now.may_be_set());
    }
    assert!(Rate::CEILING.may_be_set() && rate(1, 1).may_be_set());
}

#[test]
fn a_rate_that_means_nothing_is_not_a_record() {
    let (node, recovery) = keys();
    for (now, highest) in [
        (rate(0, 600), rate(20, 600)),
        (rate(30, 29), rate(30, 600)),
        (rate(30, 600), rate(20, 600)),
        (rate(20, 700), rate(20, 600)),
        (rate(5, 100), rate(19, 600)),
        (rate(5, 100), rate(20, 599)),
        (rate(20, 600), rate(20, 600)),
        (rate(5, 100), rate(700, 600)),
    ] {
        let mut b = body(&node, &recovery);
        b.rate = Some(SignedRate { now, highest });
        assert_eq!(
            sign(b, Signer::Founder, &node).verify(),
            Err("not a fleet record"),
            "{now:?} {highest:?}"
        );
    }
}

#[test]
fn recovery_cannot_change_only_the_rate() {
    let (node, recovery) = keys();
    let mut b = body(&node, &recovery);
    let current = sign(b.clone(), Signer::Founder, &node);
    b.epoch += 1;
    b.set_rate(rate(40, 900));
    assert_eq!(
        accept(Some(&current), &sign(b, Signer::Recovery, &recovery)),
        Err("the recovery key changes only the founding member and the release key")
    );
}

/// The entry is signed into records, so its form never changes: SHA-256 of the domain line and the
/// JSON of the id, the epoch, the founder and the recovery key.
#[test]
fn a_link_entry_names_a_network_by_its_id_epoch_founder_and_recovery_key_alone() {
    let (record, _) = found(&iroh::SecretKey::generate(), "garden").unwrap();
    let mut body = record.body;
    body.id = "a".repeat(64);
    body.epoch = 3;
    body.founder = "b".repeat(64);
    body.recovery = "c".repeat(64);
    let entry = body.link_entry();
    assert_eq!(
        entry,
        "da64298c325c41671ad982c59c74dd2cebc846f95de57bfb8f915a35bb944fd0"
    );
    let mut later = body.clone();
    later.version += 9;
    later.name = "orchard".into();
    later.relays = vec!["https://relay.example".into()];
    later.links = vec!["d".repeat(64)];
    assert_eq!(later.link_entry(), entry);
    for change in 0..4 {
        let mut other = body.clone();
        match change {
            0 => other.id = "e".repeat(64),
            1 => other.epoch += 1,
            2 => other.founder = "e".repeat(64),
            _ => other.recovery = "e".repeat(64),
        }
        assert_ne!(other.link_entry(), entry, "{change}");
    }
}
