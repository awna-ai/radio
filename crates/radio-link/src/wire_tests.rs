use super::*;
use serde_json::{Value, json};

fn hello() -> Hello {
    Hello {
        protocol: Protocol {
            major: LINK_MAJOR,
            minor: LINK_MINOR,
        },
        fleet: "a".repeat(64),
        sha: "b".repeat(64),
        arch: "aarch64".into(),
        name: "garden".into(),
    }
}

#[test]
fn messages_round_trip() {
    for request in [
        Request::Hello { hello: hello() },
        Request::App {
            to: "c".repeat(64),
            app: "lantern".into(),
            body: "opaque\n{invalid JSON".into(),
            id: "a".repeat(32),
            sent: 0,
        },
    ] {
        assert_eq!(
            serde_json::from_slice::<Request>(&serde_json::to_vec(&request).unwrap()).unwrap(),
            request
        );
    }
    for answer in [Answer::Hello { hello: hello() }, Answer::Ok] {
        assert_eq!(
            serde_json::from_slice::<Answer>(&serde_json::to_vec(&answer).unwrap()).unwrap(),
            answer
        );
    }
}

#[test]
fn unknown_fields_and_types_are_refused() {
    let mut request = serde_json::to_value(Request::Hello { hello: hello() }).unwrap();
    for location in [vec![], vec!["hello"], vec!["hello", "protocol"]] {
        let mut extra = request.clone();
        let mut object = &mut extra;
        for part in location {
            object = &mut object[part];
        }
        object["extra"] = json!(true);
        assert!(serde_json::from_value::<Request>(extra).is_err());
    }
    for location in [vec!["hello"], vec!["hello", "protocol"]] {
        let mut extra = serde_json::to_value(Answer::Hello { hello: hello() }).unwrap();
        let mut object = &mut extra;
        for part in location {
            object = &mut object[part];
        }
        object["extra"] = json!(true);
        assert!(serde_json::from_value::<Answer>(extra).is_err());
    }
    request["type"] = json!("unknown");
    assert!(serde_json::from_value::<Request>(request).is_err());
    for answer in [
        json!({"type":"ok","extra":true}),
        json!({"type":"hello","hello":hello(),"extra":true}),
        json!({"type":"unknown"}),
    ] {
        assert!(serde_json::from_value::<Answer>(answer).is_err());
    }
    assert!(
        serde_json::from_value::<Request>(
            json!({"type":"app","to":"c".repeat(64),"app":"lantern","body":"text","extra":true})
        )
        .is_err()
    );
}

#[test]
fn hello_fields_are_checked() {
    assert!(valid_hello(&hello()));
    let mut newer_minor = hello();
    newer_minor.protocol.minor = u32::MAX;
    assert!(valid_hello(&newer_minor));
    for (field, value) in [
        ("fleet", "A".repeat(64)),
        ("fleet", "a".repeat(63)),
        ("sha", "B".repeat(64)),
        ("sha", "b".repeat(63)),
        ("arch", "".into()),
        ("arch", "a".repeat(17)),
        ("arch", "ARM64".into()),
        ("arch", "a-b".into()),
        ("name", "Garden".into()),
        ("name", "9lives".into()),
        ("name", format!("a{}", "b".repeat(32))),
    ] {
        let mut invalid = serde_json::to_value(hello()).unwrap();
        invalid[field] = Value::String(value);
        assert!(
            !valid_hello(&serde_json::from_value(invalid).unwrap()),
            "{field}"
        );
    }
    let mut wrong_major = hello();
    wrong_major.protocol.major = 2;
    assert!(!valid_hello(&wrong_major));
    let mut longest_name = hello();
    longest_name.name = format!("a{}", "b".repeat(31));
    longest_name.arch = "a0_".repeat(5);
    assert!(valid_hello(&longest_name));
}

#[test]
fn names_and_destination_are_checked() {
    for name in ["garden", "a", "a-9"] {
        assert!(member_name(name));
    }
    for name in ["", "Garden", "9lives", "a_b", "a.b", "é", "a\n"] {
        assert!(!member_name(name));
    }
    for name in ["lantern", "9lives", "a.b_c-9"] {
        assert!(app_name(name));
    }
    assert!(app_name(&"a".repeat(64)));
    for name in [
        "",
        "Lantern",
        ".lantern",
        "-lantern",
        "_lantern",
        "a/b",
        "a b",
        "é",
        &"a".repeat(65),
    ] {
        assert!(!app_name(name));
    }
    let local = iroh::SecretKey::from_bytes(&[1; 32]).public();
    let other = iroh::SecretKey::from_bytes(&[2; 32]).public();
    assert!(valid_app(&local.to_string(), "lantern", &local));
    assert!(!valid_app(&other.to_string(), "lantern", &local));
    assert!(!valid_app(&local.to_string(), "Lantern", &local));
    assert!(!valid_app(&"A".repeat(64), "lantern", &local));
}

#[test]
fn record_request_round_trips_and_refuses_unknown_fields() {
    let key = crate::SecretKey::generate();
    let record = crate::membership::sign(
        crate::membership::RecordBody::Removal {
            fleet: "a".repeat(64),
            signer: key.public().to_string(),
            counter: 1,
            subject: key.public().to_string(),
        },
        &key,
    );
    let request = Request::Record { record };
    let mut value = serde_json::to_value(&request).unwrap();
    assert_eq!(
        serde_json::from_value::<Request>(value.clone()).unwrap(),
        request
    );
    value["extra"] = json!(true);
    assert!(serde_json::from_value::<Request>(value).is_err());
    assert_eq!(LINK_MINOR, 29);
}

#[test]
fn join_request_round_trips_and_refuses_unknown_fields() {
    let request = JoinRequest {
        code: "opaque".into(),
        consent: "opaque".into(),
        name: "garden".into(),
        addrs: vec!["127.0.0.1:7000".parse().unwrap()],
        chosen: None,
    };
    let mut value = serde_json::to_value(&request).unwrap();
    assert_eq!(
        serde_json::from_value::<JoinRequest>(value.clone()).unwrap(),
        request
    );
    assert!(value.get("chosen").is_none(), "an older Radio reads it");
    value["extra"] = json!(true);
    assert!(serde_json::from_value::<JoinRequest>(value).is_err());
    let key = iroh::SecretKey::generate();
    let network = "ab".repeat(32);
    let named = JoinRequest {
        chosen: Some(crate::participant::own_name(&key, &network, "Lee Park", 1.0).unwrap()),
        ..request
    };
    let value = serde_json::to_value(&named).unwrap();
    assert_eq!(value["chosen"]["body"]["name"], "Lee Park");
    assert_eq!(serde_json::from_value::<JoinRequest>(value).unwrap(), named);
}

#[test]
fn join_request_debug_hides_code_and_consent() {
    let key = iroh::SecretKey::generate();
    let code =
        crate::code::JoinCode::new("ab".repeat(32), key.public(), crate::code::Hints::default())
            .unwrap();
    let encoded = code.encode();
    let secret = encoded.split('.').nth(3).unwrap();
    let consent = crate::membership::consent(
        &key,
        &code.fleet,
        &code.inviter.to_string(),
        "garden",
        &["127.0.0.1:7000".parse().unwrap()],
    );
    let request = JoinRequest {
        code: encoded.clone(),
        consent: consent.clone(),
        name: "garden".into(),
        addrs: vec!["127.0.0.1:7000".parse().unwrap()],
        chosen: None,
    };
    let debug = format!("{request:?}");
    assert!(!debug.contains(&encoded));
    assert!(!debug.contains(secret));
    assert!(!debug.contains(&consent));
    assert!(debug.contains("garden"));
    assert!(debug.contains("<hidden>"));
}

#[test]
fn computer_request_round_trips_and_refuses_unknown_fields() {
    let key = crate::SecretKey::generate();
    let record = crate::computer_record::sign(
        crate::computer_record::ComputerBody {
            fleet: "a".repeat(64),
            key: key.public().to_string(),
            version: 1,
            name: "garden".into(),
            roles: vec!["hub".into()],
            addrs: vec![],
            apps: [("lantern".into(), "opaque".into())].into(),
        },
        &key,
    );
    let request = Request::Computer { record };
    let mut value = serde_json::to_value(&request).unwrap();
    assert_eq!(
        serde_json::from_value::<Request>(value.clone()).unwrap(),
        request
    );
    value["extra"] = json!(true);
    assert!(serde_json::from_value::<Request>(value).is_err());
    assert_eq!(LINK_MINOR, 29);
}

#[test]
fn file_names_obey_byte_and_path_rules() {
    for name in ["report-1.final_v2.txt", &"x".repeat(128)] {
        assert!(file_name(name), "{name:?}");
    }
    for name in [
        "../x",
        "a/b",
        ".hidden",
        "",
        &"x".repeat(129),
        "a b",
        "é",
        "a:b",
        "a\n",
        "a\0",
        "a\\b",
        "a\u{7f}",
        "a\u{1f}",
    ] {
        assert!(!file_name(name), "{name:?}");
    }
}

#[test]
fn file_wire_shapes_and_minor() {
    let file =
        json!({"type":"file", "to":"c".repeat(64), "app":"notes", "name":"x", "size":67108864});
    assert!(serde_json::from_value::<Request>(file.clone()).is_ok());
    let refused = json!({"type":"refused", "reason":"busy"});
    assert!(serde_json::from_value::<Answer>(refused.clone()).is_ok());
    let request: Request = serde_json::from_value(file.clone()).unwrap();
    assert_eq!(serde_json::to_value(request).unwrap(), file);
    let answer: Answer = serde_json::from_value(refused.clone()).unwrap();
    assert_eq!(serde_json::to_value(answer).unwrap(), refused);
    assert_eq!(LINK_MINOR, 29);
}

#[test]
fn file_heads_allow_the_cap_but_refuse_one_byte_more() {
    let local = crate::SecretKey::generate().public();
    for (size, expected) in [(FILE_CAP, true), (FILE_CAP + 1, false)] {
        let head = Request::File {
            to: local.to_string(),
            app: "notes".into(),
            name: "letter".into(),
            size,
        };
        let Request::File {
            to,
            app,
            name,
            size,
        } = head
        else {
            unreachable!()
        };
        assert_eq!(
            valid_file(&to, &app, &name, size, &local),
            expected,
            "size={size}"
        );
    }
}

#[test]
fn app_envelope_and_reply_shapes_are_typed_and_strict() {
    let app = json!({"type":"app", "to":"c".repeat(64), "app":"notes", "body":"hello", "id":"a".repeat(32), "sent":1234});
    assert!(
        serde_json::from_value::<Request>(app.clone()).is_ok(),
        "app envelope fields must decode"
    );
    let reply = json!({"type":"reply", "reply":"answer", "exit":3});
    assert!(
        serde_json::from_value::<Answer>(reply.clone()).is_ok(),
        "reply answer must decode"
    );
    for (base, field, wrong) in [
        (app.clone(), "id", json!(3)),
        (app.clone(), "sent", json!("1234")),
        (app.clone(), "sent", json!(-1)),
        (app, "extra", json!(true)),
    ] {
        let mut value = base;
        value[field] = wrong;
        assert!(serde_json::from_value::<Request>(value).is_err(), "{field}");
    }
    for (field, wrong) in [
        ("reply", json!(3)),
        ("exit", json!("3")),
        ("exit", json!(2147483648_u64)),
        ("extra", json!(true)),
    ] {
        let mut value = reply.clone();
        value[field] = wrong;
        assert!(serde_json::from_value::<Answer>(value).is_err(), "{field}");
    }
}

#[test]
fn heartbeats_have_no_fields() {
    let value = json!({"type":"heartbeat"});
    let request = serde_json::from_value::<Request>(value.clone());
    assert!(request.is_ok(), "the heartbeat request must decode");
    assert_eq!(serde_json::to_value(request.unwrap()).unwrap(), value);
    assert!(serde_json::from_value::<Request>(json!({"type":"heartbeat","extra":true})).is_err());
    assert_eq!(LINK_MINOR, 29);
}

#[test]
fn fetch_request_round_trips_and_refuses_unknown_fields() {
    let value = json!({"type":"fetch", "key": crate::SecretKey::generate().public().to_string()});
    let request = serde_json::from_value::<Request>(value.clone());
    assert!(request.is_ok(), "fetch must decode");
    assert_eq!(serde_json::to_value(request.unwrap()).unwrap(), value);
    let mut extra = value;
    extra["extra"] = json!(true);
    assert!(serde_json::from_value::<Request>(extra).is_err());
}

#[test]
fn computer_answer_round_trips_and_refuses_unknown_fields() {
    let key = crate::SecretKey::generate();
    let record = crate::computer_record::sign(
        crate::computer_record::ComputerBody {
            fleet: "a".repeat(64),
            key: key.public().to_string(),
            version: 1,
            name: "alpha".into(),
            roles: vec![],
            addrs: vec![],
            apps: Default::default(),
        },
        &key,
    );
    let value = json!({"type":"computer", "record":record});
    let answer = serde_json::from_value::<Answer>(value.clone());
    assert!(answer.is_ok(), "computer answer must decode");
    assert_eq!(serde_json::to_value(answer.unwrap()).unwrap(), value);
    let mut extra = value;
    extra["extra"] = json!(true);
    assert!(serde_json::from_value::<Answer>(extra).is_err());
}

#[test]
fn work_together_requests_round_trip() {
    let key = iroh::SecretKey::generate();
    let record = crate::work_together::sign(
        crate::work_together::WorkTogetherBody {
            network: "a".repeat(64),
            key: key.public().to_string(),
            version: 1,
            on: true,
            members: "b".repeat(64),
        },
        &key,
    );
    let value = json!({"type": "work_together", "record": record});
    let parsed = serde_json::from_value::<Request>(value.clone());
    assert!(parsed.is_ok(), "{parsed:?}");
    assert_eq!(serde_json::to_value(parsed.unwrap()).unwrap(), value);
}

#[test]
fn network_record_round_trips_and_refuses_unknown_fields() {
    let (record, _) = crate::fleet::found(&crate::SecretKey::generate(), "garden").unwrap();
    let value = json!({"type": "network", "record": record});
    let request: Request = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(request).unwrap(), value);
    for location in [vec![], vec!["record"], vec!["record", "body"]] {
        let mut extra = value.clone();
        let mut object = &mut extra;
        for part in location {
            object = &mut object[part];
        }
        object["extra"] = json!(true);
        assert!(serde_json::from_value::<Request>(extra).is_err());
    }
}

#[test]
fn network_version_ask_and_answer_round_trip_and_refuse_unknown_fields() {
    let (record, _) = crate::fleet::found(&crate::SecretKey::generate(), "garden").unwrap();
    // As an older Radio writes and reads them, then with what link minor 24 adds.
    let ask = json!({"type": "network_version", "network": "a".repeat(64), "version": 7});
    let mut with_epoch = ask.clone();
    with_epoch["epoch"] = json!(2);
    for ask in [ask, with_epoch] {
        let request = serde_json::from_value::<Request>(ask.clone());
        assert!(request.is_ok(), "{request:?}");
        assert_eq!(serde_json::to_value(request.unwrap()).unwrap(), ask);
        let mut extra = ask;
        extra["extra"] = json!(true);
        assert!(serde_json::from_value::<Request>(extra).is_err());
    }
    let answer = json!({"type": "network", "record": record});
    let mut with_recovery = answer.clone();
    with_recovery["recovery"] = json!(record);
    for (answer, places) in [
        (answer, &["", "/record", "/record/body"][..]),
        (with_recovery, &["", "/recovery", "/recovery/body"]),
    ] {
        let parsed = serde_json::from_value::<Answer>(answer.clone());
        assert!(parsed.is_ok(), "{parsed:?}");
        assert_eq!(serde_json::to_value(parsed.unwrap()).unwrap(), answer);
        for at in places {
            let mut extra = answer.clone();
            extra.pointer_mut(at).unwrap()["extra"] = json!(true);
            assert!(serde_json::from_value::<Answer>(extra).is_err(), "{at}");
        }
    }
    assert_eq!((LINK_MINOR, EPOCHS_SINCE), (29, 24));
}

#[test]
fn catch_up_requests_and_answers_round_trip_and_refuse_unknown_fields() {
    let key = "a".repeat(64);
    let bucket = json!({"count": 1, "hash": "b".repeat(64)});
    let requests = [
        json!({"type": "catch_up", "digest": {"buckets": vec![bucket.clone(); 16]}}),
        json!({"type": "catch_up_entries", "buckets": [0, 15]}),
        json!({"type": "catch_up_entries", "buckets": [0], "after": key}),
        json!({"type": "catch_up_records", "wanted": [
            {"key": key}, {"key": key, "introduction": true, "removal": true, "record": true}]}),
    ];
    let answers = [
        json!({"type": "catch_up", "differing": [{"bucket": 3, "count": 2}]}),
        json!({"type": "catch_up_entries", "entries": [
            {"key": key, "version": 0,
             "membership": {"type": "introduced", "signer": key, "counter": 1}},
            {"key": key, "version": 0,
             "membership": {"type": "removed", "signer": key, "counter": 1}},
            {"key": key, "version": 2, "sections": true}]}),
        json!({"type": "catch_up_records", "reply": {"membership": [], "computers": []}}),
    ];
    let nested = ["/digest", "/digest/buckets/0", "/wanted/0", "/differing/0"]
        .into_iter()
        .chain(["/entries/0", "/entries/0/membership", "/reply", ""]);
    let extras = |value: &serde_json::Value| -> Vec<_> {
        nested
            .clone()
            .filter_map(|at| {
                let mut extra = value.clone();
                extra.pointer_mut(at)?["extra"] = json!(true);
                Some(extra)
            })
            .collect()
    };
    for value in requests {
        let request = serde_json::from_value::<Request>(value.clone());
        assert!(request.is_ok(), "{request:?}");
        assert_eq!(serde_json::to_value(request.unwrap()).unwrap(), value);
        for extra in extras(&value) {
            assert!(
                serde_json::from_value::<Request>(extra.clone()).is_err(),
                "{extra}"
            );
        }
    }
    for value in answers {
        let answer = serde_json::from_value::<Answer>(value.clone());
        assert!(answer.is_ok(), "{answer:?}");
        assert_eq!(serde_json::to_value(answer.unwrap()).unwrap(), value);
        for extra in extras(&value) {
            assert!(
                serde_json::from_value::<Answer>(extra.clone()).is_err(),
                "{extra}"
            );
        }
    }
    for (buckets, hash) in [
        (15, "b".repeat(64)),
        (16, "b".repeat(63)),
        (16, "B".repeat(64)),
    ] {
        let digest = json!({"type": "catch_up", "digest": {
            "buckets": vec![json!({"count": 1, "hash": hash}); buckets]}});
        assert!(serde_json::from_value::<Request>(digest).is_err());
    }
}

#[test]
fn room_post_shape_accepts_byte_boundaries() {
    let post = RoomPost {
        room: format!("A.{}_", "a".repeat(61)),
        id: "a".repeat(32),
        author_kind: "x".repeat(40),
        author: "x".repeat(64),
        body: "x".repeat(4096),
        sent: 0,
        at: 0,
        quote: None,
    };
    assert!(
        valid_room_post(&post),
        "valid room post byte boundaries must be accepted"
    );
    let minimal = RoomPost {
        room: "A".into(),
        id: "0".repeat(32),
        author_kind: "h".into(),
        author: "a".into(),
        body: "x".into(),
        ..post
    };
    assert!(
        valid_room_post(&minimal),
        "one-byte room post fields must be accepted"
    );
}

#[test]
fn room_post_shape_rejects_invalid_fields() {
    let post = serde_json::json!({"room":"garden", "id":"a".repeat(32),
        "author_kind":"human", "author":"a member", "body":"hello", "sent":0, "at":0});
    for (field, value) in [
        ("room", String::new()),
        ("room", "x".repeat(65)),
        ("room", "room/path".into()),
        ("room", "é".into()),
        ("id", "a".repeat(31)),
        ("id", "A".repeat(32)),
        ("id", "g".repeat(32)),
        ("author_kind", String::new()),
        ("author_kind", "x".repeat(41)),
        ("author", String::new()),
        ("author", "é".repeat(33)),
        ("body", String::new()),
        ("body", "é".repeat(2049)),
    ] {
        let mut invalid = post.clone();
        invalid[field] = value.into();
        let invalid: RoomPost = serde_json::from_value(invalid).unwrap();
        assert!(
            !valid_room_post(&invalid),
            "invalid {field} must be refused"
        );
    }
}

#[test]
fn a_quote_is_bounded_and_only_a_post_has_one() {
    for (length, fits) in [
        (0, false),
        (1, true),
        (QUOTE_MAX, true),
        (QUOTE_MAX + 1, false),
    ] {
        let quote = Some("x".repeat(length));
        let post: RoomPost = serde_json::from_value(serde_json::json!({
            "room": "garden", "id": "a".repeat(32), "author_kind": "person", "author": "Sam",
            "body": "a quote", "sent": 0, "at": 0, "quote": quote}))
        .unwrap();
        assert_eq!(valid_room_post(&post), fits, "a post of {length}");
        let lifted = LiftedMessage {
            quote: quote.clone(),
            ..lifted_message()
        };
        assert_eq!(valid_lifted_message(&lifted), fits, "lifted, {length}");
        for kind in ["post", "status", "member_joined"] {
            let push: RoomPush = serde_json::from_value(serde_json::json!({
                "room": "garden", "title": "Garden", "created": 1, "after": 0, "from_start": true,
                "at": 1, "status": [],
                "participants": {"after": 0, "keys": ["a".repeat(64)]},
                "messages": [{"seq": 1, "kind": kind, "author_host": "a".repeat(64),
                    "author_kind": "person", "author": "Sam", "body": "a quote", "sent_at": 1,
                    "delivered_at": null, "quote": quote}]}))
            .unwrap();
            assert_eq!(
                valid_network_push(&push),
                fits && kind == "post",
                "{kind}, {length}"
            );
        }
    }
}

#[test]
fn debug_hides_what_a_message_quotes() {
    let quote = Some("distinctive quoted text".to_owned());
    let post = RoomPost {
        room: "garden".into(),
        id: "a".repeat(32),
        author_kind: "person".into(),
        author: "Sam".into(),
        body: "a quote".into(),
        sent: 0,
        at: 0,
        quote: quote.clone(),
    };
    let message = PushedMessage {
        seq: 1,
        kind: "post".into(),
        author_host: "birch".into(),
        author_kind: "person".into(),
        author: "Sam".into(),
        body: "a quote".into(),
        sent_at: 1,
        delivered_at: None,
        quote: quote.clone(),
    };
    let lifted = LiftedMessage {
        quote,
        ..lifted_message()
    };
    for shown in [
        format!("{:?}", Request::Room { post }),
        format!("{message:?}"),
        format!("{:?}", Request::Lifted { message: lifted }),
    ] {
        assert!(shown.contains("quote_len: Some(23)"), "{shown}");
        assert!(!shown.contains("distinctive"));
    }
}

#[test]
fn room_request_debug_hides_body() {
    let post = RoomPost {
        room: "garden".into(),
        id: "a".repeat(32),
        author_kind: "human".into(),
        author: "wren".into(),
        body: "distinctive private room text".into(),
        sent: 0,
        at: 0,
        quote: None,
    };
    let debug = format!("{:?}", Request::Room { post });
    assert!(!debug.contains("distinctive private room text"));
    assert!(debug.contains("garden"));
    assert!(debug.contains("body_len"));
}

#[test]
fn room_status_request_round_trips_and_refuses_unknown_fields() {
    for line in [Some("a private status line"), None] {
        let value = json!({"type":"room_status", "edit": {
            "room":"garden", "id":"a".repeat(32), "author_kind":"helper",
            "author":"a member", "key":"progress", "line":line,
            "expires":null, "sent":0, "at":0
        }});
        let request = serde_json::from_value::<Request>(value.clone());
        assert!(request.is_ok(), "a room status request must be understood");
        assert_eq!(serde_json::to_value(request.unwrap()).unwrap(), value);
        for nested in [false, true] {
            let mut extra = value.clone();
            if nested {
                extra["edit"]["extra"] = json!(true);
            } else {
                extra["extra"] = json!(true);
            }
            assert!(serde_json::from_value::<Request>(extra).is_err());
        }
    }
}

fn status_edit(line: Option<&str>) -> RoomStatusEdit {
    RoomStatusEdit {
        room: "garden".into(),
        id: "a".repeat(32),
        author_kind: "helper".into(),
        author: "a member".into(),
        key: "work".into(),
        line: line.map(Into::into),
        expires: None,
        sent: 0,
        at: 0,
    }
}

#[test]
fn room_status_edit_bounds_are_inclusive() {
    assert!(valid_room_status_edit(&status_edit(Some("Ready"))));
    assert!(valid_room_status_edit(&status_edit(None)));
    for (key, ok) in [(0, false), (1, true), (160, true), (161, false)] {
        let mut edit = status_edit(Some("Ready"));
        edit.key = "k".repeat(key);
        assert_eq!(valid_room_status_edit(&edit), ok, "key of {key} bytes");
    }
    for (line, ok) in [(0, false), (1, true), (800, true), (801, false)] {
        let edit = status_edit(Some(&"x".repeat(line)));
        assert_eq!(valid_room_status_edit(&edit), ok, "line of {line} bytes");
    }
    let mut expiring_set = status_edit(Some("Ready"));
    expiring_set.expires = Some(1);
    assert!(valid_room_status_edit(&expiring_set));
    let mut expiring_clear = status_edit(None);
    expiring_clear.expires = Some(1);
    assert!(!valid_room_status_edit(&expiring_clear));
    let mut edit = status_edit(Some("Ready"));
    edit.room = "room/path".into();
    assert!(!valid_room_status_edit(&edit), "room");
    let mut edit = status_edit(Some("Ready"));
    edit.id = "A".repeat(32);
    assert!(!valid_room_status_edit(&edit), "id");
    let mut edit = status_edit(Some("Ready"));
    edit.author_kind = String::new();
    assert!(!valid_room_status_edit(&edit), "author kind");
    let mut edit = status_edit(Some("Ready"));
    edit.author = String::new();
    assert!(!valid_room_status_edit(&edit), "author");
}

#[test]
fn room_status_debug_hides_the_line_and_the_author() {
    let debug = format!(
        "{:?}",
        Request::RoomStatus {
            edit: status_edit(Some("distinctive private status line")),
        }
    );
    assert!(!debug.contains("distinctive private status line"));
    assert!(!debug.contains("a member"));
    assert!(debug.contains("garden"));
    assert!(debug.contains("line_len"));
}

#[test]
fn moderation_frames_round_trip_and_refuse_unknown_fields() {
    use crate::moderation::{Act, ModerationBody, Page, sign};
    let key = crate::SecretKey::from_bytes(&[7; 32]);
    let record = sign(
        ModerationBody {
            network: "a".repeat(64),
            signer: key.public().to_string(),
            nonce: "e".repeat(32),
            act: Act::Lift {
                record: "d".repeat(64),
            },
        },
        &key,
    );
    for (request, shape) in [
        (
            Request::Moderation {
                record: record.clone(),
            },
            json!({"type":"moderation","record":record}),
        ),
        (
            Request::ModerationAfter {
                after: 7,
                linked_mutes: false,
            },
            json!({"type":"moderation_after","after":7}),
        ),
        (
            Request::ModerationAfter {
                after: 7,
                linked_mutes: true,
            },
            json!({"type":"moderation_after","after":7,"linked_mutes":true}),
        ),
    ] {
        let mut value = serde_json::to_value(&request).unwrap();
        assert_eq!(value, shape);
        assert_eq!(
            serde_json::from_value::<Request>(value.clone()).unwrap(),
            request
        );
        value["extra"] = json!(true);
        assert!(serde_json::from_value::<Request>(value).is_err());
    }
    let answer = Answer::Moderation {
        page: Page {
            records: vec![record.clone()],
            through: 9,
            more: true,
        },
    };
    let value = serde_json::to_value(&answer).unwrap();
    assert_eq!(
        value,
        json!({"type":"moderation","page":{"records":[record],"through":9,"more":true}})
    );
    assert_eq!(
        serde_json::from_value::<Answer>(value.clone()).unwrap(),
        answer
    );
    for place in ["", "page"] {
        let mut extra = value.clone();
        let object = if place.is_empty() {
            &mut extra
        } else {
            &mut extra[place]
        };
        object["extra"] = json!(true);
        assert!(serde_json::from_value::<Answer>(extra).is_err(), "{place}");
    }
}

#[test]
fn network_link_frames_round_trip_and_refuse_unknown_fields() {
    use crate::link_ask::{LinkAskBody, LinkedCopy, Place, sign_ask};
    let key = crate::SecretKey::from_bytes(&[7; 32]);
    let (record, _) = crate::fleet::found_network(&key, &"a".repeat(64), "garden").unwrap();
    let body = LinkAskBody {
        from: key.public().to_string(),
        to: "b".repeat(64),
        record: record.clone(),
    };
    let ask = sign_ask(body, &key);
    let copy = LinkedCopy {
        record,
        ended: None,
    };
    let place = Some(Place {
        epoch: 1,
        version: 7,
    });
    let entry = "b".repeat(64);
    let round_trip = |request: Request, shape: serde_json::Value| {
        let mut value = serde_json::to_value(&request).unwrap();
        assert_eq!(value, shape);
        assert_eq!(
            serde_json::from_value::<Request>(value.clone()).unwrap(),
            request
        );
        value["extra"] = json!(true);
        assert!(serde_json::from_value::<Request>(value).is_err());
    };
    round_trip(
        Request::LinkAsk {
            ask: Box::new(ask.clone()),
        },
        json!({"type":"link_ask","ask":ask}),
    );
    round_trip(
        Request::LinkAskBack {
            network: entry.clone(),
        },
        json!({"type":"link_ask_back","network":entry}),
    );
    round_trip(
        Request::Linked {
            entry: entry.clone(),
            place,
        },
        json!({"type":"linked","entry":entry,"place":{"epoch":1,"version":7}}),
    );
    round_trip(
        Request::Linked {
            entry: entry.clone(),
            place: None,
        },
        json!({"type":"linked","entry":entry}),
    );
    let boxed = Box::new(copy.clone());
    round_trip(
        Request::LinkedCopy {
            copy: boxed.clone(),
        },
        json!({"type":"linked_copy","copy":{"record":copy.record}}),
    );
    let keys = vec![key.public().to_string()];
    round_trip(
        Request::MemberCardsFor { keys: keys.clone() },
        json!({"type":"member_cards_for","keys":keys}),
    );
    let card = crate::member_card::sign_card(entry.clone(), keys[0].clone(), 7.0, &key);
    let shape = json!([{
        "body": {"entry": entry, "signer": keys[0], "subject": keys[0], "at": 7000},
        "signature": card.signature,
    }]);
    let cards = vec![card];
    round_trip(
        Request::MemberCards {
            cards: cards.clone(),
        },
        json!({"type":"member_cards","cards":shape}),
    );
    let name = crate::participant::NameBody {
        network: "a".repeat(64),
        key: keys[0].clone(),
        version: 7,
        name: "Cedar".into(),
    };
    let name = crate::participant::sign_name(name, &key);
    let named = json!([{"name": {
        "body": {"network": "a".repeat(64), "key": keys[0], "version": 7, "name": "Cedar"},
        "signature": name.signature,
    }}]);
    round_trip(
        Request::LinkedNames {
            records: vec![crate::participant::Record::Name(name)],
        },
        json!({"type":"linked_names","records":named}),
    );
    for (answer, shape) in [
        (
            Answer::MemberCards { cards },
            json!({"type":"member_cards","cards":shape}),
        ),
        (
            Answer::LinkedCopy { copy: boxed },
            json!({"type":"linked_copy","copy":{"record":copy.record}}),
        ),
        (Answer::LinkedOlder {}, json!({"type":"linked_older"})),
    ] {
        let mut value = serde_json::to_value(&answer).unwrap();
        assert_eq!(value, shape);
        assert_eq!(
            serde_json::from_value::<Answer>(value.clone()).unwrap(),
            answer
        );
        value["extra"] = json!(true);
        assert!(serde_json::from_value::<Answer>(value).is_err());
    }
}

#[test]
fn the_longest_ask_and_copy_fit_one_control_frame() {
    use crate::fleet::{Signer, found_network, sign};
    use crate::link_ask::{LinkAskBody, LinkedCopy, sign_ask};
    let founder = crate::SecretKey::generate();
    let (record, recovery) = found_network(&founder, &"a".repeat(64), &"a".repeat(32)).unwrap();
    let keys = || -> Vec<String> {
        let key = |_| crate::SecretKey::generate().public().to_string();
        (0..64).map(key).collect()
    };
    let mut body = record.body;
    (body.version, body.admitters, body.moderators) = (u64::MAX, keys(), keys());
    body.release_key = Some(founder.public().to_string());
    body.links = keys()[..8].to_vec();
    body.relays = (0..8)
        .map(|n| format!("https://{}{n}.example.com/", "a".repeat(200)))
        .collect();
    let record = sign(body.clone(), Signer::Founder, &founder);
    body.epoch = u64::MAX;
    body.founder = crate::SecretKey::generate().public().to_string();
    let ended = Some(sign(body, Signer::Recovery, &recovery));
    // The relays above are longer than a record may name.
    let ask = LinkAskBody {
        from: founder.public().to_string(),
        to: "b".repeat(64),
        record: record.clone(),
    };
    let ask = Box::new(sign_ask(ask, &founder));
    let copy = Box::new(LinkedCopy { record, ended });
    for request in [Request::LinkAsk { ask }, Request::LinkedCopy { copy }] {
        let length = serde_json::to_vec(&request).unwrap().len();
        assert!(length < crate::frame::CONTROL_CAP, "{length}");
    }
}

fn room_secret() -> RoomSecret {
    RoomSecret {
        room: "garden-1".into(),
        secret: "b".repeat(64),
        removed: vec![1, 3],
    }
}

#[test]
fn a_room_secret_round_trips_within_the_link_minor() {
    let secret = room_secret();
    assert!(valid_room_secret(&secret));
    let request = Request::RoomSecret { secret };
    let value = serde_json::to_value(&request).unwrap();
    assert_eq!(
        value,
        json!({"type":"room_secret", "secret":{"room":"garden-1", "secret":"b".repeat(64), "removed":[1, 3]}})
    );
    assert_eq!(serde_json::from_value::<Request>(value).unwrap(), request);
    assert_eq!(LINK_MINOR, 29);
}

#[test]
fn a_room_secret_carries_removed_places() {
    let value = json!({"type":"room_secret", "secret":{
        "room":"garden-1", "secret":"b".repeat(64), "removed":[1, 3]
    }});
    let request = serde_json::from_value::<Request>(value.clone());
    assert!(request.is_ok(), "removed places belong to the room secret");
    assert_eq!(serde_json::to_value(request.unwrap()).unwrap(), value);
}

#[test]
fn a_room_secret_refuses_invalid_removed_places() {
    for removed in [vec![0], vec![1, 1], vec![2, 1], vec![ROOM_PARTICIPANTS]] {
        let value = json!({
            "room":"garden-1", "secret":"b".repeat(64), "removed":removed
        });
        let secret = serde_json::from_value::<RoomSecret>(value);
        assert!(
            secret.is_ok(),
            "places are validated after reading the frame"
        );
        assert!(!valid_room_secret(&secret.unwrap()), "{removed:?}");
    }
}

#[test]
fn a_room_secret_accepts_empty_and_all_removed_places() {
    for removed in [vec![], (1..ROOM_PARTICIPANTS).collect()] {
        let value = json!({
            "room":"garden-1", "secret":"b".repeat(64), "removed":removed
        });
        let secret = serde_json::from_value::<RoomSecret>(value);
        assert!(secret.is_ok(), "removed places belong to the room secret");
        assert!(valid_room_secret(&secret.unwrap()));
    }
}

#[test]
fn a_room_secret_requires_removed_places() {
    let value = json!({"type":"room_secret", "secret":{
        "room":"garden-1", "secret":"b".repeat(64)
    }});
    assert!(serde_json::from_value::<Request>(value).is_err());
}

#[test]
fn a_room_secrets_debug_shows_removed_places() {
    let debug = format!("{:?}", room_secret());
    assert!(debug.contains("removed: [1, 3]"));
}

#[test]
fn a_room_secret_refuses_unknown_fields() {
    let mut value = serde_json::to_value(Request::RoomSecret {
        secret: room_secret(),
    })
    .unwrap();
    value["secret"]["extra"] = json!(true);
    assert!(serde_json::from_value::<Request>(value).is_err());
    let mut value = serde_json::to_value(Request::RoomSecret {
        secret: room_secret(),
    })
    .unwrap();
    value["extra"] = json!(true);
    assert!(serde_json::from_value::<Request>(value).is_err());
}

#[test]
fn a_room_secret_refuses_malformed_rooms_and_secrets() {
    assert!(valid_room_secret(&room_secret()));
    for secret in [
        "B".repeat(64),
        "b".repeat(63),
        "b".repeat(65),
        "g".repeat(64),
        String::new(),
    ] {
        assert!(!valid_room_secret(&RoomSecret {
            secret,
            ..room_secret()
        }));
    }
    for room in [String::new(), "garden/1".into(), "a".repeat(65)] {
        assert!(!valid_room_secret(&RoomSecret {
            room,
            ..room_secret()
        }));
    }
    assert!(valid_room_secret(&RoomSecret {
        room: "a".repeat(64),
        ..room_secret()
    }));
}

#[test]
fn a_room_secrets_debug_hides_the_secret() {
    let secret = room_secret();
    let debug = format!("{secret:?}");
    assert!(debug.contains(&secret.room));
    assert!(!debug.contains(&secret.secret));
    assert!(
        !format!(
            "{:?}",
            Request::RoomSecret {
                secret: secret.clone()
            }
        )
        .contains(&secret.secret)
    );
}

#[test]
fn a_lifted_message_round_trips_within_the_link_minor() {
    let value = json!({"type":"lifted", "message":{
        "room":"garden-1", "seq":7, "author_kind":"helper", "author":"wren", "body":"hello"
    }});
    let request = serde_json::from_value::<Request>(value.clone());
    assert!(request.is_ok(), "a lifted message is part of the wire");
    assert_eq!(serde_json::to_value(request.unwrap()).unwrap(), value);
    assert_eq!(LINK_MINOR, 29);
}

fn lifted_message() -> LiftedMessage {
    LiftedMessage {
        room: "garden-1".into(),
        seq: 7,
        author_kind: "helper".into(),
        author: "wren".into(),
        body: "private message text".into(),
        quote: None,
    }
}

#[test]
fn a_lifted_message_has_the_network_push_message_bounds() {
    assert!(valid_lifted_message(&lifted_message()));
    for room in [String::new(), "garden/1".into(), "a".repeat(65)] {
        assert!(!valid_lifted_message(&LiftedMessage {
            room,
            ..lifted_message()
        }));
    }
    for author_kind in [String::new(), "x".repeat(41), "human".into()] {
        assert!(!valid_lifted_message(&LiftedMessage {
            author_kind,
            ..lifted_message()
        }));
    }
    for author in [String::new(), "🌲".repeat(65)] {
        assert!(!valid_lifted_message(&LiftedMessage {
            author,
            ..lifted_message()
        }));
    }
    for body in [String::new(), "x".repeat(4097)] {
        assert!(!valid_lifted_message(&LiftedMessage {
            body,
            ..lifted_message()
        }));
    }
    assert!(!valid_lifted_message(&LiftedMessage {
        seq: 0,
        ..lifted_message()
    }));
    assert!(valid_lifted_message(&LiftedMessage {
        room: "a".repeat(64),
        seq: u64::MAX,
        author_kind: "x".repeat(40),
        author: "🌲".repeat(64),
        body: "x".repeat(4096),
        quote: None,
    }));
}

#[test]
fn a_lifted_message_refuses_extra_or_missing_fields() {
    let value = serde_json::to_value(Request::Lifted {
        message: lifted_message(),
    })
    .unwrap();
    for field in ["room", "seq", "author_kind", "author", "body"] {
        let mut missing = value.clone();
        missing["message"].as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<Request>(missing).is_err(),
            "{field}"
        );
    }
    for field in [
        "extra",
        "author_host",
        "author_key",
        "kind",
        "sent_at",
        "delivered_at",
    ] {
        let mut extra = value.clone();
        extra["message"][field] = json!(true);
        assert!(serde_json::from_value::<Request>(extra).is_err(), "{field}");
    }
    let mut extra = value.clone();
    extra["extra"] = json!(true);
    assert!(serde_json::from_value::<Request>(extra).is_err());
    let mut negative = value;
    negative["message"]["seq"] = json!(-1);
    assert!(serde_json::from_value::<Request>(negative).is_err());
}

#[test]
fn a_lifted_messages_debug_hides_its_body() {
    let message = lifted_message();
    let debug = format!("{message:?}");
    assert!(debug.contains(&message.room));
    assert!(!debug.contains(&message.body));
    assert!(
        !format!(
            "{:?}",
            Request::Lifted {
                message: message.clone()
            }
        )
        .contains(&message.body)
    );
}

fn room_check() -> RoomCheck {
    RoomCheck {
        room: "garden-1".into(),
        home: "a".repeat(64),
        proof: Proof("b".repeat(64)),
    }
}

#[test]
fn a_room_check_round_trips_within_the_link_minor() {
    let request = Request::RoomCheck {
        check: room_check(),
    };
    let value = serde_json::to_value(&request).unwrap();
    assert!(serde_json::from_value::<Request>(value.clone()).unwrap() == request);
    assert_eq!(value["type"], "room_check");
    assert_eq!(value["check"]["proof"], "b".repeat(64));
    let answer = Answer::RoomCheck {
        proof: room_check().proof,
    };
    assert!(
        serde_json::from_value::<Answer>(serde_json::to_value(&answer).unwrap()).unwrap() == answer
    );
    assert_eq!(
        serde_json::to_value(&answer).unwrap()["proof"],
        "b".repeat(64)
    );
    assert_eq!(LINK_MINOR, 29);
}

#[test]
fn a_room_check_refuses_unknown_fields() {
    let request = serde_json::to_value(Request::RoomCheck {
        check: room_check(),
    })
    .unwrap();
    for nested in [true, false] {
        let mut extra = request.clone();
        if nested {
            extra["check"]["extra"] = json!(true);
        } else {
            extra["extra"] = json!(true);
        }
        assert!(serde_json::from_value::<Request>(extra).is_err());
    }
    assert!(
        serde_json::from_value::<Answer>(
            json!({"type":"room_check", "proof":"b".repeat(64), "extra":true})
        )
        .is_err()
    );
}

#[test]
fn a_room_check_enforces_rooms_and_both_hex_fields() {
    assert!(valid_room_check(&room_check()));
    for room in [String::new(), "garden/1".into(), "a".repeat(65), "é".into()] {
        assert!(!valid_room_check(&RoomCheck {
            room,
            ..room_check()
        }));
    }
    for value in [
        String::new(),
        "a".repeat(63),
        "a".repeat(65),
        "A".repeat(64),
        "g".repeat(64),
    ] {
        assert!(!valid_room_check(&RoomCheck {
            home: value.clone(),
            ..room_check()
        }));
        assert!(!valid_room_check(&RoomCheck {
            proof: Proof(value),
            ..room_check()
        }));
    }
    assert!(valid_room_check(&RoomCheck {
        room: "a".repeat(64),
        ..room_check()
    }));
}

#[test]
fn a_room_checks_debug_hides_every_proof() {
    let check = room_check();
    assert_eq!(format!("{:?}", check.proof), "<hidden>");
    assert!(!format!("{check:?}").contains(&check.proof.0));
    assert!(
        !format!(
            "{:?}",
            Request::RoomCheck {
                check: check.clone()
            }
        )
        .contains(&check.proof.0)
    );
    assert!(
        !format!(
            "{:?}",
            Answer::RoomCheck {
                proof: check.proof.clone()
            }
        )
        .contains(&check.proof.0)
    );
}

#[test]
fn name_and_vouch_frames_round_trip_and_refuse_unknown_fields() {
    use crate::participant::{NameBody, Page, Record, VouchBody, sign_name, sign_vouch};
    let key = crate::SecretKey::from_bytes(&[7; 32]);
    let name = sign_name(
        NameBody {
            network: "a".repeat(64),
            key: key.public().to_string(),
            version: 5,
            name: "Lee Park".into(),
        },
        &key,
    );
    let vouch = sign_vouch(
        VouchBody {
            network: "a".repeat(64),
            signer: key.public().to_string(),
            subject: "b".repeat(64),
            version: 5,
            name: None,
        },
        &key,
    );
    let shapes = json!([{"name": name}, {"vouch": vouch}]);
    let records = vec![Record::Name(name), Record::Vouch(vouch)];
    assert_eq!(serde_json::to_value(&records).unwrap(), shapes);
    let mut requests: Vec<_> = records
        .iter()
        .zip(shapes.as_array().unwrap())
        .map(|(record, shape)| {
            let record = record.clone();
            let shape = json!({"type":"participant","record":shape});
            (Request::Participant { record }, shape)
        })
        .collect();
    requests.push((
        Request::ParticipantsAfter { after: 7 },
        json!({"type":"participants_after","after":7}),
    ));
    for (request, shape) in requests {
        let mut value = serde_json::to_value(&request).unwrap();
        assert_eq!(value, shape);
        let read = serde_json::from_value::<Request>(value.clone());
        assert_eq!(read.unwrap(), request);
        value["extra"] = json!(true);
        assert!(serde_json::from_value::<Request>(value).is_err());
    }
    let mut extra = json!({"type":"participant","record":shapes[0]});
    extra["record"]["name"]["body"]["extra"] = json!(true);
    assert!(serde_json::from_value::<Request>(extra).is_err());
    let answer = Answer::Participants {
        page: Page {
            records,
            through: 9,
            more: true,
        },
    };
    let mut value = serde_json::to_value(&answer).unwrap();
    assert_eq!(
        value,
        json!({"type":"participants","page":{"records":shapes,"through":9,"more":true}})
    );
    let read = serde_json::from_value::<Answer>(value.clone());
    assert_eq!(read.unwrap(), answer);
    value["page"]["extra"] = json!(true);
    assert!(serde_json::from_value::<Answer>(value).is_err());
}

#[test]
fn a_shared_rooms_records_round_trip_and_a_full_message_fits_a_control_frame() {
    use crate::moderation::{Act, ModerationBody, sign};
    let key = iroh::SecretKey::from_bytes(&[7; 32]);
    let largest = Act::Mute {
        room: "d".repeat(64),
        subject: "e".repeat(64),
        after: i64::MAX as u64,
    };
    let body = ModerationBody {
        network: "a".repeat(64),
        signer: key.public().to_string(),
        nonce: "c".repeat(32),
        act: largest,
    };
    let record = sign(body, &key);
    let moderation = |records| SharedModeration {
        room: "r".repeat(64),
        records,
        undone: vec![],
    };
    let full = moderation(vec![record.clone(); SHARED_RECORDS_MAX]);
    assert!(valid_shared_moderation(&full));
    let request = Request::SharedModeration { moderation: full };
    let bytes = serde_json::to_vec(&request).unwrap();
    assert!(bytes.len() < crate::frame::CONTROL_CAP, "{}", bytes.len());
    assert_eq!(serde_json::from_slice::<Request>(&bytes).unwrap(), request);
    assert!(!valid_shared_moderation(&moderation(vec![])));
    let past = vec![record.clone(); SHARED_RECORDS_MAX + 1];
    assert!(!valid_shared_moderation(&moderation(past)));
    let undone = |records: usize, ids: Vec<String>| SharedModeration {
        undone: ids,
        ..moderation(vec![record.clone(); records])
    };
    assert!(valid_shared_moderation(&undone(0, vec!["a".repeat(64)])));
    let ids = vec!["a".repeat(64); SHARED_RECORDS_MAX];
    assert!(valid_shared_moderation(&undone(0, ids.clone())));
    assert!(!valid_shared_moderation(&undone(1, ids)));
    assert!(!valid_shared_moderation(&undone(1, vec!["A".repeat(64)])));
    let mut unknown = serde_json::to_value(Request::SharedModeration {
        moderation: moderation(vec![record]),
    })
    .unwrap();
    unknown["moderation"]["extra"] = true.into();
    assert!(serde_json::from_value::<Request>(unknown).is_err());
}
