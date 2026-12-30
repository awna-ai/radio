use super::*;
use serde_json::json;

fn name_body(key: &iroh::SecretKey) -> NameBody {
    NameBody {
        network: "a".repeat(64),
        key: key.public().to_string(),
        version: 1,
        name: "Lee Park".into(),
    }
}

fn vouch_body(signer: &iroh::SecretKey, subject: &iroh::SecretKey) -> VouchBody {
    VouchBody {
        network: "a".repeat(64),
        signer: signer.public().to_string(),
        subject: subject.public().to_string(),
        version: 1,
        name: Some("Lee Park".into()),
    }
}

#[test]
fn a_signed_name_verifies_and_a_changed_one_does_not() {
    let key = iroh::SecretKey::generate();
    let other = iroh::SecretKey::generate().public().to_string();
    let record = sign_name(name_body(&key), &key);
    assert_eq!(record.verify(), Ok(()));
    let value = serde_json::to_value(&record).unwrap();
    assert_eq!(
        serde_json::from_value::<NameRecord>(value.clone()).unwrap(),
        record
    );
    for (field, other) in [
        ("network", json!("b".repeat(64))),
        ("key", json!(other)),
        ("version", json!(2)),
        ("name", json!("Lee Parks")),
    ] {
        let mut changed = value.clone();
        changed["body"][field] = other;
        let changed: NameRecord = serde_json::from_value(changed).unwrap();
        assert_eq!(changed.verify(), Err("not a name record"), "{field}");
    }
    // Signed by its own key, so only the form is wrong.
    for (field, bad) in [
        ("network", json!("A".repeat(64))),
        ("version", json!(0)),
        ("version", json!(i64::MAX as u64 + 1)),
        ("name", json!("")),
        ("name", json!(" Lee")),
        ("name", json!("Jose\u{301}")),
        ("name", json!("a".repeat(65))),
    ] {
        let mut body = serde_json::to_value(name_body(&key)).unwrap();
        body[field] = bad;
        let signed = sign_name(serde_json::from_value(body).unwrap(), &key);
        assert_eq!(signed.verify(), Err("not a name record"), "signed {field}");
    }
    for signature in ["f".repeat(127), "F".repeat(128), "0".repeat(128)] {
        let changed = NameRecord {
            signature,
            ..record.clone()
        };
        assert_eq!(changed.verify(), Err("not a name record"));
    }
    for place in ["", "/body"] {
        let mut changed = value.clone();
        changed.pointer_mut(place).unwrap()["extra"] = json!(true);
        assert!(serde_json::from_value::<NameRecord>(changed).is_err());
    }
}

#[test]
fn a_signed_vouch_verifies_and_a_changed_one_does_not() {
    let (signer, subject) = (iroh::SecretKey::generate(), iroh::SecretKey::generate());
    let other = iroh::SecretKey::generate().public().to_string();
    let record = sign_vouch(vouch_body(&signer, &subject), &signer);
    assert_eq!(record.verify(), Ok(()));
    let taken_back = VouchBody {
        name: None,
        ..vouch_body(&signer, &subject)
    };
    assert_eq!(sign_vouch(taken_back, &signer).verify(), Ok(()));
    let value = serde_json::to_value(&record).unwrap();
    for (field, other) in [
        ("network", json!("b".repeat(64))),
        ("signer", json!(other)),
        ("subject", json!(other)),
        ("version", json!(2)),
        ("name", json!("Lee Parks")),
        ("name", json!(null)),
    ] {
        let mut changed = value.clone();
        changed["body"][field] = other;
        let changed: VouchRecord = serde_json::from_value(changed).unwrap();
        assert_eq!(changed.verify(), Err("not a vouch"), "{field}");
    }
    for (field, bad) in [
        ("network", json!("A".repeat(64))),
        ("subject", json!("not a key")),
        ("subject", json!(signer.public().to_string())),
        ("version", json!(0)),
        ("name", json!("")),
        ("name", json!("Lee  Park")),
    ] {
        let mut body = serde_json::to_value(vouch_body(&signer, &subject)).unwrap();
        body[field] = bad;
        let signed = sign_vouch(serde_json::from_value(body).unwrap(), &signer);
        assert_eq!(signed.verify(), Err("not a vouch"), "signed {field}");
    }
}

#[test]
fn a_name_and_a_vouch_are_signed_under_domains_of_their_own() {
    let key = iroh::SecretKey::generate();
    let subject = iroh::SecretKey::generate();
    let bare = |body: &[u8], domain: &[u8]| {
        let bytes = [domain, body].concat();
        data_encoding::HEXLOWER.encode(&key.sign(&bytes).to_bytes())
    };
    let mut name = sign_name(name_body(&key), &key);
    let mut vouch = sign_vouch(vouch_body(&key, &subject), &key);
    let (name_bytes, vouch_bytes) = (
        serde_json::to_vec(&name.body).unwrap(),
        serde_json::to_vec(&vouch.body).unwrap(),
    );
    assert_eq!(name.signature, bare(&name_bytes, NAME_DOMAIN));
    assert_eq!(vouch.signature, bare(&vouch_bytes, VOUCH_DOMAIN));
    name.signature = bare(&name_bytes, VOUCH_DOMAIN);
    vouch.signature = bare(&vouch_bytes, NAME_DOMAIN);
    assert_eq!(name.verify(), Err("not a name record"));
    assert_eq!(vouch.verify(), Err("not a vouch"));
}

#[test]
fn a_name_is_cleaned_or_refused() {
    for (typed, clean) in [
        ("Lee Park", "Lee Park"),
        ("  Lee \t\u{a0} Park\n", "Lee Park"),
        ("Jose\u{301}", "Jos\u{e9}"),
        ("प्रिया", "प्रिया"),
        ("李 🌱", "李 🌱"),
        // As it was typed: only the comparison folds a ligature or a wide letter.
        ("ﬁn Ｌ", "ﬁn Ｌ"),
    ] {
        assert_eq!(clean_name(typed).as_deref(), Ok(clean), "{typed:?}");
        assert_eq!(clean_name(clean).as_deref(), Ok(clean), "{clean:?}");
    }
    let longest = "é".repeat(32);
    assert_eq!(clean_name(&longest), Ok(longest.clone()));
    for bad in [
        String::new(),
        " \t ".into(),
        format!("{longest}a"),
        "Lee\u{0}Park".into(),
        "Lee\u{200b}Park".into(),
        "Lee\u{202e}kraP".into(),
        "\u{3164}".into(),
        "\u{2800}".into(),
        "Lee\u{2800}Park".into(),
        "Lee\u{1d159}".into(),
        "Lee\u{fe0f}".into(),
    ] {
        assert_eq!(clean_name(&bad), Err("not a display name"), "{bad:?}");
    }
}

#[test]
fn names_that_read_the_same_compare_equal() {
    for (one, other) in [
        ("Lee Park", "lee park"),
        ("Lee Park", "LeePark"),
        ("Lee Park", "Lee-Park."),
        ("Lee Park", "Ｌｅｅ Ｐａｒｋ"),
        ("O'Brien", "O\u{2019}Brien"),
        ("O'Brien", "O\u{2bc}Brien"),
        ("Lee Park", "Lee\u{30fb}Park"),
        ("Lee-Park", "Lee\u{2e17}Park"),
        ("Strasse", "Straße"),
        ("Jos\u{e9}", "JOSE\u{301}"),
        ("Σοφίας", "ΣΟΦΊΑΣ"),
        ("🌱", "🌱"),
    ] {
        assert_eq!(compared(one), compared(other), "{one} {other}");
    }
    for (one, other) in [
        ("Lee Park", "Lee Parks"),
        ("Jose", "Jos\u{e9}"),
        ("...", "!!!"),
        ("🌱", "🌵"),
    ] {
        assert_ne!(compared(one), compared(other), "{one} {other}");
    }
}

#[test]
fn a_fingerprint_is_the_keys_first_64_bits() {
    let digits = "0123456789abcdef";
    assert_eq!(fingerprint(&digits.repeat(4)), digits);
}

#[test]
fn a_full_page_of_the_longest_records_fits_one_frame() {
    let key = iroh::SecretKey::from_bytes(&[7; 32]);
    let longest = |subject: usize| {
        let body = VouchBody {
            network: "a".repeat(64),
            signer: key.public().to_string(),
            subject: format!("{subject:064x}"),
            version: i64::MAX as u64,
            // Each quote is two bytes in the frame.
            name: Some("\"".repeat(NAME_MAX)),
        };
        Record::Vouch(sign_vouch(body, &key))
    };
    assert_eq!(longest(0).verify(), Ok(()));
    let page = |count, more| Page {
        records: (0..count).map(longest).collect(),
        through: u64::MAX,
        more,
    };
    assert!(page(PAGE_MAX, true).valid());
    assert!(!page(PAGE_MAX + 1, false).valid());
    assert!(page(0, false).valid() && !page(0, true).valid());
    let mut twice = page(2, false);
    twice.records.push(longest(0));
    assert!(!twice.valid(), "one signer said two things about one key");
    let answer = crate::wire::Answer::Participants {
        page: page(PAGE_MAX, false),
    };
    let length = serde_json::to_vec(&answer).unwrap().len();
    assert!(length <= crate::frame::RECORD_CAP, "{length}");
}

#[test]
fn as_many_names_as_one_message_holds_fit_its_frame() {
    let [signer, subject] = [(); 2].map(|()| iroh::SecretKey::generate());
    // Two bytes on the wire for each of its own.
    let name = "\"".repeat(NAME_MAX);
    assert_eq!(clean_name(&name).as_ref(), Ok(&name));
    let body = VouchBody {
        network: "a".repeat(64),
        signer: signer.public().to_string(),
        subject: subject.public().to_string(),
        version: i64::MAX as u64,
        name: Some(name),
    };
    let vouch = sign_vouch(body, &signer);
    assert_eq!(vouch.verify(), Ok(()));
    let handed = crate::wire::Request::LinkedNames {
        records: vec![Record::Vouch(vouch); NAMES_MAX],
    };
    let frame = serde_json::to_vec(&handed).unwrap();
    assert!(frame.len() <= crate::frame::CONTROL_CAP, "{}", frame.len());
}
