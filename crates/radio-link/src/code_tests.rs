use super::*;
use data_encoding::BASE64URL_NOPAD;
use sha2::Digest;
fn code() -> JoinCode {
    JoinCode {
        fleet: "ab".repeat(32),
        inviter: iroh::SecretKey::generate().public(),
        secret: [255; 32],
        hints: Hints::default(),
    }
}
fn parts(code: &JoinCode) -> Vec<String> {
    vec![
        PREFIX.into(),
        code.fleet.clone(),
        code.inviter.to_string(),
        BASE64URL_NOPAD.encode(&code.secret),
        BASE64URL_NOPAD.encode(&serde_json::to_vec(&code.hints).unwrap()),
    ]
}
fn refused(parts: &[String]) {
    assert_eq!(
        JoinCode::parse(&parts.join(".")).err(),
        Some("not a join code")
    );
}
#[test]
fn round_trips_with_all_hint_counts_and_new_secrets() {
    for count in [0, 1, 8] {
        let direct = (0..count)
            .map(|n| {
                if n % 2 == 0 {
                    format!("192.0.2.{}:9000", n + 1)
                } else {
                    format!("[2001:db8::{}]:9000", n + 1)
                }
                .parse()
                .unwrap()
            })
            .collect();
        let original = JoinCode::new("ab".repeat(32), code().inviter, Hints { direct }).unwrap();
        assert_eq!(JoinCode::parse(&original.encode()).unwrap(), original);
        assert_ne!(
            original.secret,
            JoinCode::new(
                original.fleet.clone(),
                original.inviter,
                original.hints.clone()
            )
            .unwrap()
            .secret
        );
    }
}
#[test]
fn hash_and_debug_keep_secret_private() {
    let code = code();
    assert_eq!(
        code.hash().as_slice(),
        sha2::Sha256::digest(code.secret).as_slice()
    );
    let debug = format!("{code:?}");
    assert!(debug.contains("<hidden>"));
    assert!(!debug.contains(&BASE64URL_NOPAD.encode(&code.secret)));
    assert!(!debug.contains(&data_encoding::HEXLOWER.encode(&code.secret)));
}
#[test]
fn refuses_malformed_code_and_identity() {
    let c = code();
    let valid = parts(&c);
    for text in [
        "".into(),
        format!(" {}", c.encode()),
        format!("{}\n", c.encode()),
        "a".repeat(CODE_MAX_CHARS + 1),
    ] {
        assert!(JoinCode::parse(&text).is_err());
    }
    let mut p = valid.clone();
    p.remove(0);
    refused(&p);
    let mut p = valid.clone();
    p.push("extra".into());
    refused(&p);
    for prefix in ["rj2", ""] {
        let mut p = valid.clone();
        p[0] = prefix.into();
        refused(&p);
    }
    for fleet in ["AB".repeat(32), "a".repeat(63)] {
        let mut p = valid.clone();
        p[1] = fleet;
        refused(&p);
    }
    let invalid = (0..=255)
        .map(|n| [n; 32])
        .find(|b| iroh::PublicKey::from_bytes(b).is_err())
        .unwrap();
    let mut p = valid;
    p[2] = data_encoding::HEXLOWER.encode(&invalid);
    refused(&p);
}
#[test]
fn refuses_secret_lengths_alphabet_padding_and_trailing_bits() {
    let valid = parts(&code());
    for secret in [
        BASE64URL_NOPAD.encode(&[7; 31]),
        BASE64URL_NOPAD.encode(&[7; 33]),
        format!("{}=", valid[3]),
        "+".repeat(43),
        "/".repeat(43),
    ] {
        let mut p = valid.clone();
        p[3] = secret;
        refused(&p);
    }
    let mut p = valid;
    p[3].pop();
    p[3].push('9');
    refused(&p);
}
#[test]
fn refuses_unknown_oversized_and_unusable_hints() {
    let valid = parts(&code());
    for json in [
        "{\"direct\":[],\"extra\":true}".to_owned(),
        "not json".into(),
        serde_json::to_string(&Hints {
            direct: vec!["192.0.2.1:1".parse().unwrap(); 9],
        })
        .unwrap(),
    ] {
        let mut p = valid.clone();
        p[4] = BASE64URL_NOPAD.encode(json.as_bytes());
        refused(&p);
    }
    for addr in [
        "0.0.0.0:1",
        "[::]:1",
        "224.0.0.1:1",
        "[ff02::1]:1",
        "255.255.255.255:1",
        "[::ffff:255.255.255.255]:1",
    ] {
        let mut p = valid.clone();
        p[4] = BASE64URL_NOPAD.encode(
            &serde_json::to_vec(&Hints {
                direct: vec![addr.parse().unwrap()],
            })
            .unwrap(),
        );
        refused(&p);
    }
}

#[test]
fn hints_json_size_cap_counts_whitespace() {
    let valid = parts(&code());
    for size in [1024, 1025] {
        let json = format!("{:<size$}", r#"{"direct":[]}"#);
        assert_eq!(json.len(), size);
        let mut p = valid.clone();
        p[4] = BASE64URL_NOPAD.encode(json.as_bytes());
        if size == 1024 {
            assert_eq!(
                JoinCode::parse(&p.join(".")).unwrap().hints,
                Hints::default()
            );
        } else {
            refused(&p);
        }
    }
}

#[test]
fn refuses_hints_with_port_zero() {
    let c = code();
    for addr in ["192.0.2.1:0", "[2001:db8::1]:0"] {
        let hints = Hints {
            direct: vec![addr.parse().unwrap()],
        };
        let mut p = parts(&c);
        p[4] = BASE64URL_NOPAD.encode(&serde_json::to_vec(&hints).unwrap());
        refused(&p);
        assert_eq!(
            JoinCode::new(c.fleet.clone(), c.inviter, hints).err(),
            Some("the join code could not be made")
        );
    }
}

#[test]
fn refuses_hints_with_repeated_addresses() {
    let c = code();
    for addr in ["192.0.2.1:9000", "[2001:db8::1]:9000"] {
        let hints = Hints {
            direct: vec![addr.parse().unwrap(); 2],
        };
        let mut p = parts(&c);
        p[4] = BASE64URL_NOPAD.encode(&serde_json::to_vec(&hints).unwrap());
        refused(&p);
        assert_eq!(
            JoinCode::new(c.fleet.clone(), c.inviter, hints).err(),
            Some("the join code could not be made")
        );
    }
}

fn network_code() -> NetworkCode {
    NetworkCode {
        network: "ab".repeat(32),
        inviter: code().inviter,
        secret: [255; 32],
        hints: NetworkHints::default(),
    }
}
fn network_parts(c: &NetworkCode) -> Vec<String> {
    vec![
        NETWORK_PREFIX.into(),
        c.network.clone(),
        c.inviter.to_string(),
        BASE64URL_NOPAD.encode(&c.secret),
        BASE64URL_NOPAD.encode(&serde_json::to_vec(&c.hints).unwrap()),
    ]
}
fn network_refused(parts: &[String]) {
    assert_eq!(
        NetworkCode::parse(&parts.join(".")).err(),
        Some("not a join code")
    );
}
fn network_valid_parts() -> Vec<String> {
    let c = network_code();
    let p = network_parts(&c);
    assert_eq!(NetworkCode::parse(&p.join(".")).unwrap(), c);
    p
}
#[test]
fn network_round_trips_with_zero_and_eight_relays() {
    for count in [0, 8] {
        let hints = NetworkHints {
            relays: (0..count)
                .map(|n| format!("https://relay-{n}.example:443/path"))
                .collect(),
        };
        let c = NetworkCode::new("ab".repeat(32), code().inviter, hints).unwrap();
        assert_eq!(NetworkCode::parse(&c.encode()).unwrap(), c);
        assert_ne!(
            c.secret,
            NetworkCode::new(c.network.clone(), c.inviter, c.hints.clone())
                .unwrap()
                .secret
        );
    }
}
#[test]
fn network_refuses_other_prefixes_bad_identity_and_oversized_text() {
    let valid = network_valid_parts();
    assert_eq!(
        NetworkCode::parse(&code().encode()).err(),
        Some("not a join code")
    );
    assert_eq!(
        JoinCode::parse(&valid.join(".")).err(),
        Some("not a join code")
    );
    for prefix in ["rn2", "rj1", ""] {
        let mut p = valid.clone();
        p[0] = prefix.into();
        network_refused(&p);
    }
    for id in ["AB".repeat(32), "a".repeat(63)] {
        let mut p = valid.clone();
        p[1] = id;
        network_refused(&p);
    }
    let invalid = (0..=255)
        .map(|n| [n; 32])
        .find(|b| iroh::PublicKey::from_bytes(b).is_err())
        .unwrap();
    let mut p = valid.clone();
    p[2] = data_encoding::HEXLOWER.encode(&invalid);
    network_refused(&p);
    for text in [
        "a".repeat(CODE_MAX_CHARS + 1),
        format!("{}é", valid.join(".")),
        format!("{}.extra", valid.join(".")),
    ] {
        assert_eq!(NetworkCode::parse(&text).err(), Some("not a join code"));
    }
}
#[test]
fn network_refuses_invalid_relay_names_ports_and_paths() {
    let valid = network_valid_parts();
    let c = network_code();
    for relay in [
        "http://relay.example".into(),
        "https://192.168.1.10".into(),
        "https://[::1]".into(),
        "https://user@host".into(),
        "https://".into(),
        "https://-host.example".into(),
        "https://host-.example".into(),
        "https://host..example".into(),
        "https://Host.example".into(),
        "https://123.456".into(),
        "https://host:0".into(),
        "https://host:65536".into(),
        "https://host:01".into(),
        "https://host:".into(),
        "https://host:1:2".into(),
        "https://host/a b".into(),
        "https://host/?q".into(),
        "https://host/#part".into(),
        "https://host/@user".into(),
        "https://host/\u{7f}".into(),
        "https://host/é".into(),
        format!("https://host/{}", "a".repeat(244)),
    ] {
        let hints = NetworkHints {
            relays: vec![relay.clone()],
        };
        let mut p = valid.clone();
        p[4] = BASE64URL_NOPAD.encode(&serde_json::to_vec(&hints).unwrap());
        network_refused(&p);
        assert_eq!(
            NetworkCode::new(c.network.clone(), c.inviter, hints).err(),
            Some("the join code could not be made"),
            "{relay:?}"
        );
    }
    for relay in [
        "https://host",
        "https://a-b.example:1/",
        "https://host:65535/visible![]",
        &format!("https://host/{}", "a".repeat(243)),
    ] {
        let hints = NetworkHints {
            relays: vec![relay.into()],
        };
        let c = NetworkCode::new(c.network.clone(), c.inviter, hints).unwrap();
        assert_eq!(NetworkCode::parse(&c.encode()).unwrap(), c);
    }
}
#[test]
fn network_refuses_duplicate_ninth_and_oversized_hints() {
    let valid = network_valid_parts();
    let c = network_code();
    for relays in [
        vec!["https://relay.example".into(); 2],
        (0..9).map(|n| format!("https://r{n}.example")).collect(),
        (0..8)
            .map(|n| format!("https://r{n}.example/{}", "a".repeat(120)))
            .collect(),
    ] {
        let hints = NetworkHints { relays };
        let mut p = valid.clone();
        p[4] = BASE64URL_NOPAD.encode(&serde_json::to_vec(&hints).unwrap());
        network_refused(&p);
        assert_eq!(
            NetworkCode::new(c.network.clone(), c.inviter, hints).err(),
            Some("the join code could not be made")
        );
    }
    for json in [
        r#"{"relays":[],"extra":true}"#.into(),
        "not json".into(),
        format!("{:<1025}", r#"{"relays":[]}"#),
    ] {
        let mut p = valid.clone();
        p[4] = BASE64URL_NOPAD.encode(json.as_bytes());
        network_refused(&p);
    }
    let mut p = valid;
    p[4] = BASE64URL_NOPAD.encode(format!("{:<1024}", r#"{"relays":[]}"#).as_bytes());
    assert_eq!(
        NetworkCode::parse(&p.join(".")).unwrap().hints,
        NetworkHints::default()
    );
}
#[test]
fn network_refuses_noncanonical_base64_and_secret_lengths() {
    let valid = network_valid_parts();
    for secret in [
        BASE64URL_NOPAD.encode(&[7; 31]),
        BASE64URL_NOPAD.encode(&[7; 33]),
        format!("{}=", valid[3]),
        "+".repeat(43),
        format!("{}9", &valid[3][..42]),
    ] {
        let mut p = valid.clone();
        p[3] = secret;
        network_refused(&p);
    }
    let mut p = valid.clone();
    p[4].push('=');
    network_refused(&p);
    let mut p = valid;
    let last = p[4].pop().unwrap();
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let index = alphabet.iter().position(|b| *b == last as u8).unwrap();
    p[4].push(alphabet[index + 1] as char);
    network_refused(&p);
}
#[test]
fn network_hash_is_the_secret_digest() {
    let c = network_code();
    assert_eq!(
        c.hash().as_slice(),
        sha2::Sha256::digest(c.secret).as_slice()
    );
}
#[test]
fn network_debug_hides_the_secret() {
    let c = network_code();
    let debug = format!("{c:?}");
    assert!(debug.contains("<hidden>"));
    assert!(!debug.contains(&BASE64URL_NOPAD.encode(&c.secret)));
    assert!(!debug.contains(&data_encoding::HEXLOWER.encode(&c.secret)));
    assert!(!debug.contains(&format!("{:?}", c.secret)));
}

#[test]
fn network_refuses_ip_shaped_relay_hosts_and_accepts_names() {
    for relay in [
        "https://0x7f000001",
        "https://0x7f.0.0.1",
        "https://0x7f.1",
        "https://1.2.3.0xa",
        "https://0x",
        "https://relay.123",
        "https://a.0x1",
        "https://127.1",
        "https://017700000001",
    ] {
        let mut c = network_code();
        c.hints.relays = vec![relay.into()];
        assert_eq!(
            NetworkCode::parse(&c.encode()).err(),
            Some("not a join code"),
            "{relay}"
        );
        assert_eq!(
            NetworkCode::new(c.network, c.inviter, c.hints).err(),
            Some("the join code could not be made"),
            "{relay}"
        );
    }
    for relay in [
        "https://relay.example",
        "https://r1.example:8443/path",
        "https://xn--relay.example",
    ] {
        let hints = NetworkHints {
            relays: vec![relay.into()],
        };
        let c = NetworkCode::new("ab".repeat(32), code().inviter, hints).unwrap();
        assert_eq!(NetworkCode::parse(&c.encode()).unwrap(), c);
    }
}
