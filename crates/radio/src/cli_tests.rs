use super::{BodySource, CONFIRMING, Command, confirm_here, parse, write_answer};
use radio_client::{Member, REQUEST_MAX_BYTES, Request};
use std::{
    fs,
    io::{self, Cursor, Read, Write},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).into()).collect()
}

fn member(kind: &str, name: &str) -> Member {
    Member {
        kind: kind.into(),
        name: name.into(),
    }
}

fn post() -> Request {
    Request::Post {
        network: None,
        networks: false,
        room: "garden".into(),
        author: member("helper", "juniper"),
        body: String::new(),
        drafted_from: None,
        leak_check: None,
    }
}

#[test]
fn valid_commands_preserve_requests_and_body_sources() {
    let cases = vec![
        (vec!["hello"], Request::Hello {}, None),
        (
            vec!["room", "create", "--garden", "--title", "Garden"],
            Request::CreateRoom {
                shared_with: None,
                network: None,
                room: "--garden".into(),
                title: "Garden".into(),
                author: None,
                drafted_from: None,
                leak_check: None,
            },
            None,
        ),
        (
            vec!["read", "--garden"],
            Request::Read {
                networks: false,
                room: "--garden".into(),
                since: None,
                limit: None,
                reader: None,
            },
            None,
        ),
        (
            vec!["line", "clear", "garden", "--k", "--as", "human:sam"],
            Request::StatusClear {
                network: None,
                networks: false,
                room: "garden".into(),
                key: "--k".into(),
                author: member("human", "sam"),
            },
            None,
        ),
        (
            vec!["register", "--app", "lantern", "--app-version", "1.0.0"],
            Request::Register {
                app: "lantern".into(),
                app_version: "1.0.0".into(),
                members: vec![],
            },
            None,
        ),
        (
            vec![
                "register",
                "--app-version",
                "1.0.0",
                "--member",
                "helper:juniper",
                "--app",
                "lantern",
                "--member",
                "human:sam:scribe",
            ],
            Request::Register {
                app: "lantern".into(),
                app_version: "1.0.0".into(),
                members: vec![
                    member("helper", "juniper").into(),
                    member("human", "sam:scribe").into(),
                ],
            },
            None,
        ),
        (
            vec!["room", "create", "garden", "--title", "Garden"],
            Request::CreateRoom {
                shared_with: None,
                network: None,
                room: "garden".into(),
                title: "Garden".into(),
                author: None,
                drafted_from: None,
                leak_check: None,
            },
            None,
        ),
        (
            vec!["rooms"],
            Request::ListRooms {
                networks: false,
                after: None,
                limit: None,
            },
            None,
        ),
        (
            vec!["rooms", "--after", "garden", "--limit", "2"],
            Request::ListRooms {
                networks: false,
                after: Some("garden".into()),
                limit: Some(2),
            },
            None,
        ),
        (
            vec!["rooms", "--limit", "0", "--after", "--garden"],
            Request::ListRooms {
                networks: false,
                after: Some("--garden".into()),
                limit: Some(0),
            },
            None,
        ),
        (
            vec!["rooms", "--limit", "501"],
            Request::ListRooms {
                networks: false,
                after: None,
                limit: Some(501),
            },
            None,
        ),
        (
            vec!["rooms", "--limit", "4294967295"],
            Request::ListRooms {
                networks: false,
                after: None,
                limit: Some(u32::MAX),
            },
            None,
        ),
        (
            vec![
                "post",
                "garden",
                "--as",
                "helper:juniper",
                "--body",
                "Hello garden",
            ],
            post(),
            Some(BodySource::Text("Hello garden".into())),
        ),
        (
            vec![
                "post",
                "garden",
                "--body",
                "--hello",
                "--as",
                "helper:juniper",
            ],
            post(),
            Some(BodySource::Text("--hello".into())),
        ),
        (
            vec![
                "post",
                "garden",
                "--as",
                "helper:juniper",
                "--body-file",
                "draft.txt",
            ],
            post(),
            Some(BodySource::File(PathBuf::from("draft.txt"))),
        ),
        (
            vec![
                "post",
                "garden",
                "--body-file",
                "-",
                "--as",
                "helper:juniper",
            ],
            post(),
            Some(BodySource::File(PathBuf::from("-"))),
        ),
        (
            vec!["read", "garden"],
            Request::Read {
                networks: false,
                room: "garden".into(),
                since: None,
                limit: None,
                reader: None,
            },
            None,
        ),
        (
            vec!["read", "garden", "--since", "2", "--limit", "1"],
            Request::Read {
                networks: false,
                room: "garden".into(),
                since: Some(2),
                limit: Some(1),
                reader: None,
            },
            None,
        ),
        (
            vec![
                "read",
                "garden",
                "--limit",
                "501",
                "--since",
                "18446744073709551615",
            ],
            Request::Read {
                networks: false,
                room: "garden".into(),
                since: Some(u64::MAX),
                limit: Some(501),
                reader: None,
            },
            None,
        ),
        (
            vec!["read", "garden", "--since", "0"],
            Request::Read {
                networks: false,
                room: "garden".into(),
                since: Some(0),
                limit: None,
                reader: None,
            },
            None,
        ),
        (
            vec!["line", "list", "garden"],
            Request::Status {
                networks: false,
                room: "garden".into(),
            },
            None,
        ),
        (
            vec![
                "line",
                "set",
                "garden",
                "mood",
                "--Ready",
                "--as",
                "helper:juniper",
            ],
            Request::StatusSet {
                network: None,
                networks: false,
                room: "garden".into(),
                key: "mood".into(),
                line: "--Ready".into(),
                author: member("helper", "juniper"),
                expires_at: None,
                drafted_from: None,
                leak_check: None,
            },
            None,
        ),
        (
            vec![
                "line",
                "set",
                "garden",
                "mood",
                "Ready",
                "--as",
                "human:sam",
            ],
            Request::StatusSet {
                network: None,
                networks: false,
                room: "garden".into(),
                key: "mood".into(),
                line: "Ready".into(),
                author: member("human", "sam"),
                expires_at: None,
                drafted_from: None,
                leak_check: None,
            },
            None,
        ),
        (
            vec![
                "line",
                "set",
                "garden",
                "mood",
                "Ready",
                "--as",
                "human:sam",
                "--expires-at",
                "4102444800",
            ],
            Request::StatusSet {
                network: None,
                networks: false,
                room: "garden".into(),
                key: "mood".into(),
                line: "Ready".into(),
                author: member("human", "sam"),
                expires_at: Some(4102444800.0),
                drafted_from: None,
                leak_check: None,
            },
            None,
        ),
        (
            vec![
                "line",
                "set",
                "garden",
                "mood",
                "Ready",
                "--expires-at",
                "-1.5e2",
                "--as",
                "helper:juniper:scribe",
            ],
            Request::StatusSet {
                network: None,
                networks: false,
                room: "garden".into(),
                key: "mood".into(),
                line: "Ready".into(),
                author: member("helper", "juniper:scribe"),
                expires_at: Some(-150.0),
                drafted_from: None,
                leak_check: None,
            },
            None,
        ),
        (
            vec!["line", "clear", "garden", "mood", "--as", "helper:juniper"],
            Request::StatusClear {
                network: None,
                networks: false,
                room: "garden".into(),
                key: "mood".into(),
                author: member("helper", "juniper"),
            },
            None,
        ),
    ];
    for (words, request, body) in cases {
        assert_eq!(
            parse(&args(&words)),
            Ok(Command { request, body }),
            "{words:?}"
        );
    }
}

#[test]
fn id_parses_to_its_request() {
    assert_eq!(
        parse(&args(&["id"])),
        Ok(Command {
            request: Request::Id {},
            body: None,
        })
    );
}

#[test]
fn id_arguments_are_usage_errors() {
    for words in [vec!["id", "extra"], vec!["id", "--v", "2"]] {
        assert_eq!(parse(&args(&words)), Err(()), "{words:?}");
    }
}

#[test]
fn invalid_commands_are_usage_errors() {
    let cases: &[&[&str]] = &[
        &[],
        &["unknown"],
        &["room"],
        &["room", "delete", "garden"],
        &["line"],
        &["line", "drop", "garden"],
        &[
            "line",
            "set",
            "garden",
            "--expires-at",
            "1700000000",
            "--as",
            "human:sam",
        ],
        &["line", "clear", "--as", "human:sam", "--as", "human:sam"],
        &["room", "create", "--title", "--title", "Garden"],
        &[
            "line",
            "set",
            "garden",
            "--as",
            "human:sam",
            "--as",
            "human:sam",
        ],
        &["hello", "extra"],
        &["room", "create"],
        &["room", "create", "garden", "extra", "--title", "Garden"],
        &["room", "create", "garden", "--title"],
        &["room", "create", "garden", "--unknown", "Garden"],
        &[
            "room", "create", "garden", "--title", "Garden", "--title", "Changed",
        ],
        &["room", "create", "garden"],
        &["room", "create", "--title", "Garden", "garden"],
        &["register", "--app", "lantern"],
        &["register", "--app-version", "1.0.0"],
        &[
            "register",
            "--app",
            "lantern",
            "--app",
            "lantern",
            "--app-version",
            "1.0.0",
        ],
        &[
            "register",
            "--app",
            "lantern",
            "--app-version",
            "1.0.0",
            "--app-version",
            "1.0.0",
        ],
        &["post", "garden", "--as", "helper:juniper"],
        &["post", "garden", "--body", "hello"],
        &[
            "post",
            "garden",
            "--as",
            "helper:juniper",
            "--body",
            "hello",
            "--body-file",
            "draft.txt",
        ],
        &[
            "post",
            "garden",
            "--as",
            "helper:juniper",
            "--body",
            "hello",
            "--body",
            "hello",
        ],
        &[
            "post",
            "garden",
            "--as",
            "helper:juniper",
            "--body-file",
            "draft.txt",
            "--body-file",
            "draft.txt",
        ],
        &[
            "post",
            "garden",
            "--as",
            "helper:juniper",
            "--as",
            "helper:juniper",
            "--body",
            "hello",
        ],
        &["read"],
        &["read", "garden", "extra"],
        &["line", "list"],
        &["line", "set", "garden", "mood"],
        &["line", "set", "garden", "mood", "Ready"],
        &["line", "clear", "garden", "mood"],
        &["rooms", "--limit", "1", "--limit", "2"],
        &["rooms", "--after", "garden", "--after", "garden"],
        &["read", "garden", "--since", "1", "--since", "2"],
        &[
            "line",
            "set",
            "garden",
            "mood",
            "Ready",
            "--as",
            "helper:juniper",
            "--expires-at",
            "1",
            "--expires-at",
            "2",
        ],
    ];
    for words in cases {
        assert_eq!(parse(&args(words)), Err(()), "{words:?}");
    }
    for value in ["", "-1", "+1", "1.0", " 1", "1 ", "١", "4294967296"] {
        for mut words in [vec!["rooms"], vec!["read", "garden"]] {
            words.extend(["--limit", value]);
            assert_eq!(parse(&args(&words)), Err(()), "{words:?}");
        }
    }
    for value in [
        "",
        "-1",
        "+1",
        "1.0",
        " 1",
        "1 ",
        "١",
        "18446744073709551616",
    ] {
        let words = ["read", "garden", "--since", value];
        assert_eq!(parse(&args(&words)), Err(()), "{words:?}");
    }
    for value in ["", "later", "NaN", "inf", "-inf", "1e999"] {
        let words = [
            "line",
            "set",
            "garden",
            "mood",
            "Ready",
            "--as",
            "helper:juniper",
            "--expires-at",
            value,
        ];
        assert_eq!(parse(&args(&words)), Err(()), "{words:?}");
    }
    for value in ["helper", "Helper:juniper", ":juniper", "helper:"] {
        for mut words in [
            vec![
                "register",
                "--app",
                "lantern",
                "--app-version",
                "1.0.0",
                "--member",
            ],
            vec!["post", "garden", "--body", "hello", "--as"],
            vec!["line", "set", "garden", "mood", "Ready", "--as"],
            vec!["line", "clear", "garden", "mood", "--as"],
        ] {
            words.push(value);
            assert_eq!(parse(&args(&words)), Err(()), "{words:?}");
        }
    }
    for mut words in [
        vec!["hello"],
        vec!["register", "--app", "lantern", "--app-version", "1.0.0"],
        vec!["room", "create", "garden", "--title", "Garden"],
        vec!["rooms"],
        vec![
            "post",
            "garden",
            "--as",
            "helper:juniper",
            "--body",
            "hello",
        ],
        vec!["read", "garden"],
        vec!["line", "list", "garden"],
        vec![
            "line",
            "set",
            "garden",
            "mood",
            "Ready",
            "--as",
            "helper:juniper",
        ],
        vec!["line", "clear", "garden", "mood", "--as", "helper:juniper"],
    ] {
        words.extend(["--v", "2"]);
        assert_eq!(parse(&args(&words)), Err(()), "{words:?}");
    }
}

#[test]
fn body_files_have_a_fresh_private_directory_and_remove_it_on_drop() {
    let file = BodyFile::new(b"body");
    let directory = file.0.parent().unwrap().to_path_buf();
    assert!(
        directory
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("rd-body-")
    );
    assert_eq!(
        fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(fs::read(&file.0).unwrap(), b"body");
    drop(file);
    assert!(!directory.exists());
}

struct BodyFile(PathBuf);

impl BodyFile {
    fn new(bytes: &[u8]) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = PathBuf::from(format!(
            "/tmp/rd-body-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let file = path.join("body");
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file)
            .unwrap()
            .write_all(bytes)
            .unwrap();
        Self(file)
    }
}

impl Drop for BodyFile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.parent().unwrap());
    }
}

fn resolve(source: BodySource, stdin: impl Read) -> Result<Request, (i32, String)> {
    Command {
        request: post(),
        body: Some(source),
    }
    .resolve(stdin)
}

#[test]
fn body_sources_preserve_text_and_apply_the_cli_byte_bound() {
    for size in [4097, REQUEST_MAX_BYTES] {
        let text = "x".repeat(size);
        let file = BodyFile::new(text.as_bytes());
        for source in [
            BodySource::Text(text.clone()),
            BodySource::File(file.0.clone()),
            BodySource::File("-".into()),
        ] {
            assert_eq!(
                resolve(source, Cursor::new(text.as_bytes())),
                Ok(Request::Post {
                    network: None,
                    networks: false,
                    room: "garden".into(),
                    author: member("helper", "juniper"),
                    body: text.clone(),
                    drafted_from: None,
                    leak_check: None,
                })
            );
        }
    }
    let text = "x".repeat(REQUEST_MAX_BYTES + 1);
    let file = BodyFile::new(text.as_bytes());
    for source in [
        BodySource::Text(text.clone()),
        BodySource::File(file.0.clone()),
        BodySource::File("-".into()),
    ] {
        assert_eq!(
            resolve(source, Cursor::new(text.as_bytes())),
            Err((1, "radio: the message is empty or too long".into()))
        );
    }
    let text = "\n--Hello garden\r\n";
    assert_eq!(
        resolve(BodySource::Text(text.into()), io::empty()),
        Ok(Request::Post {
            network: None,
            networks: false,
            room: "garden".into(),
            author: member("helper", "juniper"),
            body: text.into(),
            drafted_from: None,
            leak_check: None,
        })
    );
}

#[test]
fn invalid_body_files_report_read_and_encoding_errors() {
    let invalid = BodyFile::new(&[0xff, b'\n']);
    assert_eq!(
        resolve(BodySource::File(invalid.0.clone()), io::empty()),
        Err((2, "radio: the body is not UTF-8".into()))
    );
    assert_eq!(
        resolve(BodySource::File("-".into()), Cursor::new([0xff, b'\n'])),
        Err((2, "radio: the body is not UTF-8".into()))
    );
    let missing = BodyFile::new(b"");
    let missing_path = missing.0.parent().unwrap().join("missing");
    assert_eq!(
        resolve(BodySource::File(missing_path), io::empty()),
        Err((2, "radio: the body file could not be read".into()))
    );
    struct FailingReader;
    impl Read for FailingReader {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("read failed"))
        }
    }
    assert_eq!(
        resolve(BodySource::File("-".into()), FailingReader),
        Err((2, "radio: the body file could not be read".into()))
    );
}

#[test]
fn stdin_is_never_read_beyond_the_cli_byte_bound() {
    struct BoundedReader(usize);
    impl Read for BoundedReader {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            assert!(self.0 > 0, "read beyond the request byte bound");
            let count = buffer.len().min(self.0);
            buffer[..count].fill(b'x');
            self.0 -= count;
            Ok(count)
        }
    }
    assert_eq!(
        resolve(
            BodySource::File("-".into()),
            BoundedReader(REQUEST_MAX_BYTES + 1)
        ),
        Err((1, "radio: the message is empty or too long".into()))
    );
}

fn fleet_fixture(stem: &str) -> serde_json::Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../contract/v1")
        .join(format!("{stem}.json"));
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn fleet_contract_requests_are_supported() {
    assert_eq!(radio_client::PROTOCOL_MINOR, 81);
    let response = serde_json::json!({"ok":true,"fleet":{"id":"garden","name":"garden","version":1,"founder":"orchard"},"recovery_file":"/recovery.key","code":"hidden","code_id":"garden","expires_at":1800.0,"codes":[{"id":"garden","created":1.0,"expires_at":1800.0,"uses":1}]});
    let typed: radio_client::Response = serde_json::from_value(response.clone()).unwrap();
    assert_eq!(serde_json::to_value(typed).unwrap(), response);
    for stem in [
        "18-fleet_init",
        "19-code_create",
        "20-code_list",
        "21-code_revoke",
        "22-code_create_refused",
    ] {
        let mut value = fleet_fixture(stem)["request"].clone();
        value.as_object_mut().unwrap().remove("v");
        assert!(serde_json::from_value::<Request>(value).is_ok(), "{stem}");
    }
}

#[test]
fn fleet_commands_match_contract_requests() {
    for (stem, words) in [
        ("18-fleet_init", vec!["fleet", "init", "garden"]),
        (
            "19-code_create",
            vec!["code", "create", "--name", "orchard", "--ttl", "10m"],
        ),
        ("20-code_list", vec!["code", "list"]),
        ("21-code_revoke", vec!["code", "revoke", "0000000000000000"]),
    ] {
        let parsed = parse(&args(&words));
        assert!(parsed.is_ok(), "{words:?}");
        let mut request = serde_json::to_value(parsed.unwrap().request).unwrap();
        request["v"] = 1.into();
        assert_eq!(request, fleet_fixture(stem)["request"]);
    }
    let parsed = parse(&args(&["code", "create", "--ttl", "2h"])).unwrap();
    assert_eq!(serde_json::to_value(parsed.request).unwrap()["ttl"], 7200);
    let parsed = parse(&args(&["code", "create"])).unwrap();
    assert_eq!(
        serde_json::to_value(parsed.request).unwrap(),
        serde_json::json!({"op":"code_create"})
    );
}

#[test]
fn fleet_values_are_sent_verbatim() {
    for (words, request) in [
        (
            vec!["fleet", "init", "--name"],
            Request::FleetInit {
                name: "--name".into(),
            },
        ),
        (
            vec!["code", "revoke", "--id"],
            Request::CodeRevoke { id: "--id".into() },
        ),
        (
            vec!["code", "create", "--name", "--ttl"],
            Request::CodeCreate {
                name: Some("--ttl".into()),
                ttl: None,
            },
        ),
    ] {
        assert_eq!(
            parse(&args(&words)),
            Ok(Command {
                request,
                body: None,
            }),
            "{words:?}"
        );
    }
}

#[test]
fn invalid_fleet_commands_are_usage_errors() {
    for words in [
        vec!["code", "revoke"],
        vec!["fleet", "init"],
        vec!["fleet", "init", "garden", "orchard"],
        vec!["code", "list", "extra"],
        vec!["code", "create", "--unknown", "orchard"],
        vec!["code", "create", "--name"],
        vec!["code", "create", "--name", "orchard", "--name", "garden"],
        vec!["code", "create", "--ttl", "1m", "--ttl", "2h"],
    ] {
        assert_eq!(parse(&args(&words)), Err(()), "{words:?}");
    }
    for ttl in [
        "10",
        "m",
        "10s",
        "-1m",
        "+1m",
        "١m",
        "18446744073709551615h",
        "18446744073709551616m",
    ] {
        assert_eq!(
            parse(&args(&["code", "create", "--ttl", ttl])),
            Err(()),
            "{ttl}"
        );
    }
}

#[test]
fn computer_commands_match_contract_requests() {
    for (stem, words) in [
        ("23-computer_list", vec!["computer", "list"]),
        (
            "24-computer_accept_unknown",
            vec!["computer", "accept", "meadow"],
        ),
        ("25-computer_block_bad", vec!["computer", "block", "Meadow"]),
        (
            "26-computer_trust_unknown",
            vec!["computer", "trust", "meadow"],
        ),
    ] {
        let parsed = parse(&args(&words));
        assert!(parsed.is_ok(), "{words:?}");
        let mut request = serde_json::to_value(parsed.unwrap().request).unwrap();
        request["v"] = 1.into();
        assert_eq!(request, fleet_fixture(stem)["request"]);
    }
}

#[test]
fn computer_accept_passes_flag_shaped_positionals_to_the_daemon() {
    assert_eq!(
        parse(&args(&["computer", "accept", "--name"]))
            .unwrap()
            .request,
        Request::ComputerAccept {
            computer: "--name".into(),
        }
    );
}

#[test]
fn invalid_computer_commands_are_usage_errors() {
    for words in [
        vec!["computer", "accept"],
        vec!["computer", "accept", "meadow", "lantern"],
        vec!["computer", "list", "extra"],
        vec!["computer", "block"],
        vec!["computer", "trust"],
    ] {
        assert_eq!(parse(&args(&words)), Err(()), "{words:?}");
    }
}

#[test]
fn computer_answers_preserve_fields_and_omit_absent_names() {
    let response = serde_json::json!({
        "ok": true,
        "computers": [{"id":"key", "state":"left", "trusted":false, "last_seen":null}],
        "computer": {"id":"key", "name":"meadow", "state":"accepted", "invited_by":"inviter", "trusted":true, "last_seen":null}
    });
    let typed: radio_client::Response = serde_json::from_value(response.clone()).unwrap();
    assert_eq!(serde_json::to_value(typed).unwrap(), response);
}

#[test]
fn record_commands_match_contract_requests() {
    for (stem, words) in [
        (
            "27-resign",
            vec![
                "resign",
                "--app",
                "lantern",
                "--section",
                r#"{"level":"presence"}"#,
                "--roles",
                "hub",
            ],
        ),
        (
            "30-computer_records",
            vec!["computer", "records", "--app", "lantern"],
        ),
        (
            "104-computer_records_limit_refused",
            vec![
                "computer", "records", "--app", "lantern", "--after", "garden", "--limit", "0",
            ],
        ),
    ] {
        let parsed = parse(&args(&words)).unwrap().resolve(io::empty()).unwrap();
        let mut request = serde_json::to_value(parsed).unwrap();
        request["v"] = 1.into();
        assert_eq!(request, fleet_fixture(stem)["request"]);
    }
}

#[test]
fn keep_commands_match_contract_requests() {
    for (stem, words) in [
        (
            "39-keep_unregistered",
            vec!["keep", "birch", "--app", "notes"],
        ),
        ("40-kept_unregistered", vec!["kept", "--app", "notes"]),
    ] {
        let parsed = parse(&args(&words)).unwrap().resolve(io::empty()).unwrap();
        let mut request = serde_json::to_value(parsed).unwrap();
        request["v"] = 1.into();
        assert_eq!(request, fleet_fixture(stem)["request"]);
    }
}

#[test]
fn keep_sends_its_computers_in_order() {
    for (words, expected) in [
        (
            vec!["keep", "--app", "notes"],
            serde_json::json!({"op":"keep","app":"notes","computers":[]}),
        ),
        (
            vec!["keep", "birch", "--app", "notes"],
            serde_json::json!({"op":"keep","app":"notes","computers":["birch"]}),
        ),
        (
            vec!["keep", "birch", "aspen", "--app", "notes"],
            serde_json::json!({"op":"keep","app":"notes","computers":["birch","aspen"]}),
        ),
    ] {
        let parsed = parse(&args(&words)).unwrap_or_else(|()| panic!("{words:?}"));
        assert_eq!(parsed.body, None);
        assert_eq!(serde_json::to_value(parsed.request).unwrap(), expected);
    }
}

#[test]
fn keep_commands_refuse_bad_usage() {
    for words in [
        vec!["keep"],
        vec!["keep", "birch"],
        vec!["keep", "--app", "notes", "birch"],
        vec!["keep", "birch", "--app", "notes", "--app", "notes"],
        vec!["kept"],
        vec!["kept", "birch", "--app", "notes"],
        vec!["kept", "--app", "notes", "--app", "notes"],
    ] {
        assert!(parse(&args(&words)).is_err(), "{words:?}");
    }
}

#[test]
fn resign_resolves_sections_and_preserves_optional_roles() {
    for (words, stdin, expected) in [
        (
            vec!["resign", "--app", "lantern", "--section-file", "-"],
            "section\n",
            serde_json::json!({"op":"resign","app":"lantern","section":"section\n"}),
        ),
        (
            vec!["resign", "--app", "lantern"],
            "ignored",
            serde_json::json!({"op":"resign","app":"lantern"}),
        ),
        (
            vec!["resign", "--app", "lantern", "--section", ""],
            "",
            serde_json::json!({"op":"resign","app":"lantern","section":""}),
        ),
        (
            vec!["resign", "--app", "lantern", "--roles", ""],
            "",
            serde_json::json!({"op":"resign","app":"lantern","roles":[]}),
        ),
        (
            vec!["resign", "--app", "lantern", "--roles", "hub, lander,,Hub"],
            "",
            serde_json::json!({"op":"resign","app":"lantern","roles":["hub"," lander","","Hub"]}),
        ),
    ] {
        let request = parse(&args(&words))
            .unwrap()
            .resolve(Cursor::new(stdin))
            .unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), expected);
    }
    let file = BodyFile::new(b"section from file\n");
    let request = parse(&args(&[
        "resign",
        "--app",
        "lantern",
        "--section-file",
        file.0.to_str().unwrap(),
    ]))
    .unwrap()
    .resolve(io::empty())
    .unwrap();
    assert_eq!(
        serde_json::to_value(request).unwrap(),
        serde_json::json!({"op":"resign","app":"lantern","section":"section from file\n"})
    );
}

#[test]
fn invalid_record_commands_are_usage_errors() {
    for words in [
        vec![
            "resign",
            "--app",
            "lantern",
            "--section",
            "a",
            "--section-file",
            "-",
        ],
        vec!["resign"],
        vec!["resign", "--section", "a"],
        vec!["computer", "records"],
        vec!["resign", "--app", "lantern", "--app", "meadow"],
        vec!["resign", "--app", "lantern", "--roles"],
        vec!["computer", "records", "--app", "lantern", "extra"],
    ] {
        assert_eq!(parse(&args(&words)), Err(()), "{words:?}");
    }
}

#[test]
fn record_answers_preserve_versions_and_omit_absent_sections() {
    let response = serde_json::json!({
        "ok": true,
        "record": {"id":"key", "name":"garden", "version":1700000000000_u64, "roles":["hub"], "section":"a"},
        "records": [{"id":"key", "name":"garden", "version":1700000000001_u64, "roles":[]}]
    });
    let typed: radio_client::Response = serde_json::from_value(response.clone()).unwrap();
    assert_eq!(serde_json::to_value(typed).unwrap(), response);
}

#[test]
fn resign_rejects_empty_section_files_and_stdin() {
    let file = BodyFile::new(b"");
    for path in [file.0.to_str().unwrap(), "-"] {
        let command = parse(&args(&[
            "resign",
            "--app",
            "lantern",
            "--section-file",
            path,
        ]))
        .unwrap();
        assert_eq!(
            command.resolve(io::empty()),
            Err((2, "radio: the section file is empty".into()))
        );
    }
}

#[test]
fn resign_section_files_share_the_bounded_body_reader_and_errors() {
    for (bytes, expected) in [
        (vec![0xff], (2, "radio: the body is not UTF-8")),
        (
            vec![b'x'; REQUEST_MAX_BYTES + 1],
            (1, "radio: the message is empty or too long"),
        ),
    ] {
        let file = BodyFile::new(&bytes);
        for path in ["-", file.0.to_str().unwrap()] {
            let command = parse(&args(&[
                "resign",
                "--app",
                "lantern",
                "--section-file",
                path,
            ]))
            .unwrap();
            assert_eq!(
                command.resolve(Cursor::new(&bytes)),
                Err((expected.0, expected.1.into()))
            );
        }
    }
    let file = BodyFile::new(b"");
    let missing = file.0.parent().unwrap().join("missing");
    let command = parse(&args(&[
        "resign",
        "--app",
        "lantern",
        "--section-file",
        missing.to_str().unwrap(),
    ]))
    .unwrap();
    assert_eq!(
        command.resolve(io::empty()),
        Err((2, "radio: the body file could not be read".into()))
    );
}

#[test]
fn link_address_commands_preserve_requests() {
    for (words, expected) in [
        (
            vec!["link", "address", "add", "127.0.0.1"],
            Request::LinkAddressAdd {
                address: "127.0.0.1".into(),
            },
        ),
        (vec!["link", "address", "list"], Request::LinkAddressList {}),
        (
            vec!["link", "address", "remove", "::ffff:10.0.0.2"],
            Request::LinkAddressRemove {
                address: "::ffff:10.0.0.2".into(),
            },
        ),
    ] {
        assert_eq!(parse(&args(&words)).unwrap().request, expected);
    }
}

#[test]
fn link_address_commands_refuse_bad_usage() {
    for words in [
        vec!["link", "address", "add"],
        vec!["link", "address", "list", "extra"],
        vec!["link", "address", "remove", "a", "b"],
        vec!["link", "address", "add", "127.0.0.1", "--unknown", "x"],
        vec!["link", "address", "list", "--unknown", "x"],
        vec!["link", "address", "remove", "127.0.0.1", "--unknown", "x"],
    ] {
        assert!(parse(&args(&words)).is_err(), "{words:?}");
    }
}

#[test]
fn join_reads_only_standard_input() {
    for input in ["rj1.nope", "rj1.nope\n", "rj1.nope\r\n"] {
        let command = parse(&args(&["join"])).unwrap();
        assert_eq!(command.body, Some(BodySource::File("-".into())));
        assert_eq!(
            command.resolve(input.as_bytes()).unwrap(),
            Request::Join {
                code: "rj1.nope".into()
            }
        );
    }
    for words in [vec!["join", "rj1.nope"], vec!["join", "--code", "rj1.nope"]] {
        assert!(parse(&args(&words)).is_err());
    }
    for input in ["", "\n", "\r\n"] {
        assert_eq!(
            parse(&args(&["join"])).unwrap().resolve(input.as_bytes()),
            Err((2, "radio: no join code on standard input".into()))
        );
    }
}

#[test]
fn remove_and_leave_parse() {
    assert_eq!(
        parse(&args(&["computer", "remove", "birch"]))
            .unwrap()
            .request,
        Request::ComputerRemove {
            computer: "birch".into()
        }
    );
    assert_eq!(parse(&args(&["leave"])).unwrap().request, Request::Leave {});
    assert!(parse(&args(&["leave", "birch"])).is_err());
}

#[test]
fn file_commands_preserve_requests_and_make_paths_absolute() {
    let file = std::path::absolute("letter.txt").unwrap();
    let folder = std::path::absolute("inbox").unwrap();
    for (words, expected) in [
        (
            vec!["send", "garden", "letter.txt", "--app", "notes"],
            serde_json::json!({"op":"send","computer":"garden","file":file,"app":"notes","name":"letter.txt"}),
        ),
        (
            vec![
                "send",
                "garden",
                "letter.txt",
                "--app",
                "notes",
                "--name",
                "renamed",
            ],
            serde_json::json!({"op":"send","computer":"garden","file":file,"app":"notes","name":"renamed"}),
        ),
        (
            vec!["delivery", "folder", "set", "inbox", "--app", "notes"],
            serde_json::json!({"op":"delivery_folder_set","folder":folder,"app":"notes"}),
        ),
        (
            vec![
                "delivery",
                "folder",
                "set",
                "inbox",
                "--app",
                "notes",
                "--personal-only",
                "on",
            ],
            serde_json::json!({"op":"delivery_folder_set","folder":folder,"app":"notes","personal_only":true}),
        ),
        (
            vec![
                "delivery",
                "folder",
                "set",
                "inbox",
                "--personal-only",
                "off",
                "--app",
                "notes",
            ],
            serde_json::json!({"op":"delivery_folder_set","folder":folder,"app":"notes","personal_only":false}),
        ),
        (
            vec!["delivery", "folder", "clear", "--app", "notes"],
            serde_json::json!({"op":"delivery_folder_clear","app":"notes"}),
        ),
        (
            vec!["deliveries", "--app", "notes"],
            serde_json::json!({"op":"deliveries","app":"notes"}),
        ),
        (
            vec![
                "deliveries",
                "--app",
                "notes",
                "--after",
                "7",
                "--limit",
                "2",
            ],
            serde_json::json!({"op":"deliveries","app":"notes","after":7,"limit":2}),
        ),
    ] {
        let parsed = parse(&args(&words)).unwrap_or_else(|()| panic!("{words:?}"));
        assert_eq!(parsed.body, None);
        assert_eq!(serde_json::to_value(parsed.request).unwrap(), expected);
    }
}

#[test]
fn file_commands_refuse_bad_usage_and_nameless_paths() {
    for words in [
        vec!["send", "garden", "letter.txt"],
        vec!["send", "garden", "--app", "notes"],
        vec!["send", "garden", "/", "--app", "notes"],
        vec!["send", "garden", "..", "--app", "notes"],
        vec!["send", "garden", "", "--app", "notes"],
        vec!["send", "garden", "..", "--app", "notes", "--name", "letter"],
        vec!["delivery", "folder", "set", "inbox"],
        vec![
            "delivery",
            "folder",
            "set",
            "inbox",
            "--app",
            "notes",
            "--personal-only",
            "true",
        ],
        vec![
            "delivery",
            "folder",
            "set",
            "inbox",
            "--app",
            "notes",
            "--personal-only",
        ],
        vec!["delivery", "folder", "clear"],
        vec!["delivery", "folder", "clear", "extra", "--app", "notes"],
        vec!["deliveries"],
        vec!["deliveries", "--app", "notes", "--after", "-1"],
        vec!["deliveries", "--app", "notes", "--after", "1.5"],
        vec!["deliveries", "--app", "notes", "--limit", "-1"],
        vec!["deliveries", "--app", "notes", "--limit", "4294967296"],
        vec!["deliveries", "--app", "notes", "--app", "notes"],
    ] {
        assert!(parse(&args(&words)).is_err(), "{words:?}");
    }
}

#[test]
fn file_commands_keep_final_links_unresolved() {
    let file = BodyFile::new(b"hello");
    let link = file.0.parent().unwrap().join("source-link");
    std::os::unix::fs::symlink(&file.0, &link).unwrap();
    let parsed = parse(&args(&[
        "send",
        "garden",
        link.to_str().unwrap(),
        "--app",
        "notes",
    ]))
    .unwrap();
    let value = serde_json::to_value(parsed.request).unwrap();
    assert_eq!(value["file"], link.to_str().unwrap());
    assert_eq!(value["name"], "source-link");
    let parsed = parse(&args(&[
        "delivery",
        "folder",
        "set",
        link.to_str().unwrap(),
        "--app",
        "notes",
    ]))
    .unwrap();
    assert_eq!(
        serde_json::to_value(parsed.request).unwrap()["folder"],
        link.to_str().unwrap()
    );
}

#[test]
fn send_defaults_preserve_names_for_daemon_validation() {
    for name in ["a b", "é", "a:b", &"x".repeat(129)] {
        let parsed = parse(&args(&["send", "garden", name, "--app", "notes"])).unwrap();
        assert_eq!(serde_json::to_value(parsed.request).unwrap()["name"], name);
    }
}

#[test]
fn message_reads_standard_input_and_enforces_its_byte_limit() {
    let command = parse(&args(&["message", "birch", "--app", "notes"])).unwrap();
    let request = command.resolve("hello\n".as_bytes()).unwrap();
    assert_eq!(
        serde_json::to_value(request).unwrap(),
        serde_json::json!({"op":"message","app":"notes","computer":"birch","body":"hello\n"})
    );
    for body in ["a".repeat(8192), "é".repeat(4096)] {
        let request = parse(&args(&["message", "birch", "--app", "notes"]))
            .unwrap()
            .resolve(body.as_bytes())
            .unwrap();
        assert_eq!(serde_json::to_value(request).unwrap()["body"], body);
    }
    for body in ["a".repeat(8193), "é".repeat(4097)] {
        let error = parse(&args(&["message", "birch", "--app", "notes"]))
            .unwrap()
            .resolve(body.as_bytes())
            .unwrap_err();
        assert_eq!(error, (2, "radio: the message is larger than 8 KiB".into()));
    }
    assert!(parse(&args(&["message", "birch"])).is_err());
    assert!(
        parse(&args(&[
            "message", "birch", "--app", "notes", "--body", "hello"
        ]))
        .is_err()
    );
}

#[test]
fn deliberation_commands_build_their_requests() {
    let convene = parse(&args(&[
        "deliberation",
        "convene",
        "council",
        "--title",
        "Council",
        "--as",
        "human:sam",
        "--kind",
        "list",
        "--n",
        "2",
        "--seat",
        "helper:juniper",
        "--seat",
        "helper:fern",
    ]))
    .unwrap();
    assert_eq!(
        convene,
        Command {
            request: Request::DeliberationConvene {
                shared_with: None,
                network: None,
                room: "council".into(),
                title: "Council".into(),
                author: member("human", "sam"),
                kind: "list".into(),
                n: Some(2),
                seats: vec![member("helper", "juniper"), member("helper", "fern")],
                time_box: None,
                drafted_from: None,
                leak_check: None,
            },
            body: None,
        }
    );
    let boxed = parse(&args(&[
        "deliberation",
        "convene",
        "council",
        "--title",
        "Council",
        "--as",
        "human:sam",
        "--kind",
        "text",
        "--seat",
        "helper:juniper",
        "--seat",
        "helper:fern",
        "--time-box",
        "15m",
    ]))
    .unwrap();
    assert!(matches!(
        boxed.request,
        Request::DeliberationConvene { time_box: Some(ref word), .. } if word == "15m"
    ));
    let turn = parse(&args(&[
        "deliberation",
        "turn",
        "council",
        "--as",
        "helper:juniper",
        "--body-file",
        "-",
    ]))
    .unwrap();
    assert_eq!(
        turn.resolve(Cursor::new("a turn")).unwrap(),
        Request::DeliberationTurn {
            networks: false,
            room: "council".into(),
            author: member("helper", "juniper"),
            body: "a turn".into(),
            drafted_from: None,
            leak_check: None,
        }
    );
    assert_eq!(
        parse(&args(&["deliberation", "state", "council"]))
            .unwrap()
            .request,
        Request::DeliberationState {
            networks: false,
            room: "council".into()
        }
    );
    assert_eq!(
        parse(&args(&["deliberation", "result", "council"]))
            .unwrap()
            .request,
        Request::DeliberationResult {
            networks: false,
            room: "council".into()
        }
    );
    for words in [
        &[
            "deliberation",
            "convene",
            "council",
            "--title",
            "C",
            "--as",
            "human:sam",
            "--kind",
            "text",
            "--n",
            "-1",
        ][..],
        &[
            "deliberation",
            "convene",
            "council",
            "--title",
            "C",
            "--as",
            "human:sam",
        ],
        &[
            "deliberation",
            "convene",
            "council",
            "--title",
            "C",
            "--as",
            "human:sam",
            "--kind",
            "text",
            "--seat",
            "nokind",
        ],
        &["deliberation", "turn", "council", "--as", "human:sam"],
        &[
            "deliberation",
            "turn",
            "council",
            "--as",
            "human:sam",
            "--body",
            "a",
            "--body-file",
            "-",
        ],
        &["deliberation", "state"],
        &["deliberation", "result", "council", "--as", "human:sam"],
        &["deliberation", "vote", "council"],
    ] {
        assert_eq!(parse(&args(words)), Err(()), "{words:?}");
    }
}

#[test]
fn setting_a_deliberations_time_box_requires_both_flags() {
    let words = [
        "deliberation",
        "time-box",
        "council",
        "--as",
        "human:moss",
        "--time-box",
        "15m",
    ];
    let parsed = parse(&args(&words));
    assert!(parsed.is_ok(), "{parsed:?}");
    let command = parsed.unwrap();
    assert_eq!(
        serde_json::to_value(command.request).unwrap(),
        serde_json::json!({"op":"deliberation_time_box","room":"council","author":{"kind":"human","name":"moss"},"time_box":"15m"})
    );
    assert_eq!(command.body, None);
    for missing in [3..5, 5..7] {
        let mut incomplete = words.to_vec();
        incomplete.drain(missing);
        assert!(parse(&args(&incomplete)).is_err());
    }
}

#[test]
fn stepping_a_deliberation_requires_an_author() {
    let words = ["deliberation", "step", "council", "--as", "human:moss"];
    let parsed = parse(&args(&words));
    assert!(parsed.is_ok(), "{parsed:?}");
    let command = parsed.unwrap();
    assert_eq!(
        serde_json::to_value(command.request).unwrap(),
        serde_json::json!({"op":"deliberation_step","room":"council","author":{"kind":"human","name":"moss"}})
    );
    assert_eq!(command.body, None);
    assert!(parse(&args(&words[..3])).is_err());
}

#[test]
fn network_words_parse_to_their_requests() {
    for (words, value) in [
        (
            vec!["network", "list"],
            serde_json::json!({"op":"network_list"}),
        ),
        (
            vec!["network", "scope", "garden", "external"],
            serde_json::json!({"op":"network_scope_set","network":"garden","scope":"external"}),
        ),
        (
            vec!["network", "init", "garden"],
            serde_json::json!({"op":"network_init","name":"garden"}),
        ),
        (
            vec!["network", "code", "create", "garden"],
            serde_json::json!({"op":"network_code_create","network":"garden"}),
        ),
        (
            vec![
                "network", "code", "create", "garden", "--name", "birch", "--ttl", "2h",
            ],
            serde_json::json!({"op":"network_code_create","network":"garden","name":"birch","ttl":7200}),
        ),
        (
            vec!["network", "code", "create", "garden", "--ttl", "90"],
            serde_json::json!({"op":"network_code_create","network":"garden","ttl":90}),
        ),
        (
            vec!["network", "code", "list", "garden"],
            serde_json::json!({"op":"network_code_list","network":"garden"}),
        ),
        (
            vec!["network", "code", "revoke", "garden", "code"],
            serde_json::json!({"op":"network_code_revoke","network":"garden","id":"code"}),
        ),
        (
            vec!["network", "leave", "garden"],
            serde_json::json!({"op":"network_leave","network":"garden"}),
        ),
        (
            vec!["network", "forget", "garden"],
            serde_json::json!({"op":"network_forget","network":"garden"}),
        ),
        (
            vec!["network", "computer", "list", "garden"],
            serde_json::json!({"op":"network_computer_list","network":"garden"}),
        ),
        (
            vec!["network", "computer", "accept", "garden", "birch"],
            serde_json::json!({"op":"network_computer_accept","network":"garden","computer":"birch"}),
        ),
        (
            vec!["network", "computer", "block", "garden", "birch"],
            serde_json::json!({"op":"network_computer_block","network":"garden","computer":"birch"}),
        ),
        (
            vec!["network", "computer", "trust", "garden", "birch"],
            serde_json::json!({"op":"network_computer_trust","network":"garden","computer":"birch"}),
        ),
        (
            vec!["network", "computer", "remove", "garden", "birch"],
            serde_json::json!({"op":"network_computer_remove","network":"garden","computer":"birch"}),
        ),
    ] {
        let command = parse(&args(&words)).unwrap();
        assert_eq!(
            serde_json::to_value(command.request).unwrap(),
            value,
            "{words:?}"
        );
        assert_eq!(command.body, None);
    }
}

#[test]
fn network_join_reads_only_standard_input() {
    for input in ["rj1.nope", "rj1.nope\n", "rj1.nope\r\n"] {
        let command = parse(&args(&["network", "join"])).unwrap();
        assert_eq!(command.body, Some(BodySource::File("-".into())));
        assert_eq!(
            serde_json::to_value(command.resolve(input.as_bytes()).unwrap()).unwrap(),
            serde_json::json!({"op":"network_join","code":"rj1.nope"})
        );
    }
    for words in [
        vec!["network", "join", "rj1.nope"],
        vec!["network", "join", "--code", "rj1.nope"],
    ] {
        assert!(parse(&args(&words)).is_err());
    }
    for input in ["", "\n", "\r\n"] {
        assert_eq!(
            parse(&args(&["network", "join"]))
                .unwrap()
                .resolve(input.as_bytes()),
            Err((2, "radio: no join code on standard input".into()))
        );
    }
}

#[test]
fn network_init_scope_is_optional() {
    for scope in ["internal", "external"] {
        let command = parse(&args(&["network", "init", "garden", "--scope", scope])).unwrap();
        assert_eq!(
            serde_json::to_value(command.request).unwrap(),
            serde_json::json!({"op":"network_init","name":"garden","scope":scope})
        );
    }
    let command = parse(&args(&["network", "init", "garden"])).unwrap();
    assert_eq!(
        serde_json::to_value(command.request).unwrap(),
        serde_json::json!({"op":"network_init","name":"garden"})
    );
}

#[test]
fn network_code_uses_and_role_commands_parse() {
    for (words, expected) in [
        (
            vec!["network", "code", "create", "garden", "--uses", "3"],
            serde_json::json!({"op":"network_code_create","network":"garden","uses":3}),
        ),
        (
            vec!["network", "admitter", "add", "garden", "birch"],
            serde_json::json!({"op":"network_admitter_add","network":"garden","computer":"birch"}),
        ),
        (
            vec!["network", "admitter", "remove", "garden", "birch"],
            serde_json::json!({"op":"network_admitter_remove","network":"garden","computer":"birch"}),
        ),
        (
            vec!["network", "moderator", "add", "garden", "birch"],
            serde_json::json!({"op":"network_moderator_add","network":"garden","computer":"birch"}),
        ),
        (
            vec!["network", "moderator", "remove", "garden", "birch"],
            serde_json::json!({"op":"network_moderator_remove","network":"garden","computer":"birch"}),
        ),
        (
            vec!["network", "moderate", "remove", "garden", "birch"],
            serde_json::json!({"op":"network_moderate","network":"garden","act":{"kind":"remove","computer":"birch"}}),
        ),
        (
            vec!["network", "moderate", "hide", "garden", "porch", "7"],
            serde_json::json!({"op":"network_moderate","network":"garden","act":{"kind":"hide","room":"porch","seq":7}}),
        ),
        (
            vec!["network", "moderate", "mute", "garden", "porch", "birch"],
            serde_json::json!({"op":"network_moderate","network":"garden","act":{"kind":"mute","room":"porch","computer":"birch"}}),
        ),
        (
            vec![
                "network", "moderate", "undo", "hide", "garden", "porch", "7",
            ],
            serde_json::json!({"op":"network_moderate_undo","network":"garden","act":{"kind":"hide","room":"porch","seq":7}}),
        ),
        (
            vec![
                "network", "moderate", "undo", "mute", "garden", "porch", "birch",
            ],
            serde_json::json!({"op":"network_moderate_undo","network":"garden","act":{"kind":"mute","room":"porch","computer":"birch"}}),
        ),
        (
            vec!["network", "participant", "block", "garden", "birch"],
            serde_json::json!({"op":"network_participant_block","network":"garden","computer":"birch","on":true}),
        ),
        (
            vec!["network", "participant", "unblock", "garden", "birch"],
            serde_json::json!({"op":"network_participant_block","network":"garden","computer":"birch","on":false}),
        ),
        (
            vec!["network", "participant", "blocked", "garden"],
            serde_json::json!({"op":"network_participant_block","network":"garden"}),
        ),
        (
            vec!["network", "name", "garden", "wren of the orchard"],
            serde_json::json!({"op":"network_name_set","network":"garden","name":"wren of the orchard"}),
        ),
        (
            vec!["network", "participant", "vouch", "garden", "birch", "wren"],
            serde_json::json!({"op":"network_vouch","network":"garden","computer":"birch","name":"wren"}),
        ),
        (
            vec!["network", "participant", "unvouch", "garden", "birch"],
            serde_json::json!({"op":"network_vouch_remove","network":"garden","computer":"birch"}),
        ),
        (
            vec!["network", "participant", "list", "garden"],
            serde_json::json!({"op":"network_participant_list","network":"garden"}),
        ),
        (
            vec![
                "network",
                "participant",
                "list",
                "garden",
                "--after",
                "birch",
                "--limit",
                "7",
            ],
            serde_json::json!({"op":"network_participant_list","network":"garden","after":"birch","limit":7}),
        ),
        (
            vec!["network", "left", "list"],
            serde_json::json!({"op":"network_left_list"}),
        ),
        (
            vec![
                "network", "left", "list", "--after", "garden", "--limit", "7",
            ],
            serde_json::json!({"op":"network_left_list","after":"garden","limit":7}),
        ),
        (
            vec!["network", "left", "delete", "garden"],
            serde_json::json!({"op":"network_left_delete","network":"garden"}),
        ),
        (
            vec!["network", "link", "list", "garden"],
            serde_json::json!({"op":"network_link_list","network":"garden"}),
        ),
        (
            vec!["network", "link", "request", "garden", "orchard"],
            serde_json::json!({"op":"network_link_request","network":"garden","other":"orchard"}),
        ),
        (
            vec!["network", "link", "accept", "garden", "cedar", "ab"],
            serde_json::json!({
                "op":"network_link_accept","network":"garden","computer":"cedar","entry":"ab"
            }),
        ),
        (
            vec!["network", "link", "decline", "garden", "cedar", "ab"],
            serde_json::json!({
                "op":"network_link_decline","network":"garden","computer":"cedar","entry":"ab"
            }),
        ),
        (
            vec!["network", "link", "unlink", "garden", "ab"],
            serde_json::json!({"op":"network_link_unlink","network":"garden","entry":"ab"}),
        ),
        (
            vec!["network", "link", "mark", "garden", "ab", "external"],
            serde_json::json!({
                "op":"network_link_mark","network":"garden","entry":"ab","scope":"external"
            }),
        ),
        (
            vec!["read", "porch", "--as", "human:ash", "--limit", "7"],
            serde_json::json!({"op":"read","room":"porch","limit":7,"reader":{"kind":"human","name":"ash"}}),
        ),
        (
            vec!["quote", "garden", "porch", "--as", "human:ash"],
            serde_json::json!({"op":"quote_post","from":"garden","room":"porch","author":{"kind":"human","name":"ash"}}),
        ),
        (
            vec![
                "quote",
                "garden",
                "porch",
                "--as",
                "human:ash",
                "--messages",
                "7,2",
                "--note",
                "Worth a try",
                "--assistants-may-read",
                "on",
            ],
            serde_json::json!({
                "op":"quote_post","from":"garden","room":"porch","messages":[7,2],
                "author":{"kind":"human","name":"ash"},"note":"Worth a try","assistants_may_read":true
            }),
        ),
        (
            vec![
                "quote",
                "garden",
                "porch",
                "--as",
                "human:ash",
                "--result",
                "on",
            ],
            serde_json::json!({
                "op":"quote_post","from":"garden","room":"porch","result":true,
                "author":{"kind":"human","name":"ash"}
            }),
        ),
        (
            vec![
                "quote",
                "garden",
                "porch",
                "--as",
                "human:ash",
                "--result",
                "off",
            ],
            serde_json::json!({
                "op":"quote_post","from":"garden","room":"porch","author":{"kind":"human","name":"ash"}
            }),
        ),
    ] {
        assert_eq!(
            serde_json::to_value(parse(&args(&words)).unwrap().request).unwrap(),
            expected
        );
    }
    for words in [
        vec!["quote", "garden", "--as", "human:ash"],
        vec!["quote", "garden", "porch"],
        vec!["quote", "garden", "porch", "--as", "human:ash", "--result"],
        vec![
            "quote",
            "garden",
            "porch",
            "--as",
            "human:ash",
            "--result",
            "yes",
        ],
        vec![
            "quote",
            "garden",
            "porch",
            "--as",
            "human:ash",
            "--messages",
            "",
        ],
        vec![
            "quote",
            "garden",
            "porch",
            "--as",
            "human:ash",
            "--messages",
            "2,",
        ],
        vec![
            "quote",
            "garden",
            "porch",
            "--as",
            "human:ash",
            "--assistants-may-read",
            "yes",
        ],
        vec!["read", "porch", "--as", "ash"],
        vec!["network", "participant", "garden", "birch"],
        vec!["network", "participant", "block", "garden"],
        vec![
            "network",
            "participant",
            "unblock",
            "garden",
            "birch",
            "cedar",
        ],
        vec!["network", "participant", "blocked", "garden", "birch"],
        vec!["network", "name", "garden"],
        vec!["network", "name", "garden", "wren", "maple"],
        vec!["network", "participant", "vouch", "garden", "birch"],
        vec!["network", "participant", "unvouch", "garden"],
        vec![
            "network",
            "participant",
            "unvouch",
            "garden",
            "birch",
            "wren",
        ],
        vec!["network", "participant", "list"],
        vec!["network", "left"],
        vec!["network", "left", "list", "garden"],
        vec!["network", "left", "delete"],
        vec!["network", "left", "delete", "garden", "birch"],
        vec!["network", "moderate"],
        vec!["network", "moderate", "undo"],
        vec!["network", "moderate", "ban", "garden", "birch"],
        vec!["network", "moderate", "remove", "garden"],
        vec!["network", "moderate", "remove", "garden", "birch", "cedar"],
        vec!["network", "moderate", "hide", "garden", "porch"],
        vec!["network", "moderate", "hide", "garden", "porch", "-1"],
        vec!["network", "moderator", "add", "garden"],
        vec!["network", "moderator", "remove", "garden", "birch", "cedar"],
        vec!["network", "moderator", "garden", "birch"],
    ] {
        assert!(parse(&args(&words)).is_err(), "{words:?}");
    }
    for uses in ["-1", "1.5", "many", "4294967296"] {
        assert!(
            parse(&args(&[
                "network", "code", "create", "garden", "--uses", uses
            ]))
            .is_err()
        );
    }
}

#[test]
fn network_relay_commands_read_the_token_only_from_standard_input() {
    let secret = "temporary-relay-secret";
    for input in [secret.to_owned(), format!("  {secret} \n")] {
        let command = parse(&args(&[
            "network",
            "relay",
            "add",
            "garden",
            "https://relay.example",
        ]))
        .unwrap();
        assert_eq!(command.body, Some(BodySource::File("-".into())));
        assert_eq!(
            serde_json::to_value(command.resolve(input.as_bytes()).unwrap()).unwrap(),
            serde_json::json!({"op":"network_relay_add","network":"garden","url":"https://relay.example","token":secret})
        );
    }
    for (words, value) in [
        (
            vec![
                "network",
                "relay",
                "remove",
                "garden",
                "https://relay.example",
            ],
            serde_json::json!({"op":"network_relay_remove","network":"garden","url":"https://relay.example"}),
        ),
        (
            vec!["network", "relay", "list", "garden"],
            serde_json::json!({"op":"network_relay_list","network":"garden"}),
        ),
    ] {
        assert_eq!(
            serde_json::to_value(parse(&args(&words)).unwrap().request).unwrap(),
            value
        );
    }
    for words in [
        vec![
            "network",
            "relay",
            "add",
            "garden",
            "https://relay.example",
            secret,
        ],
        vec![
            "network",
            "relay",
            "add",
            "garden",
            "https://relay.example",
            "--token",
            secret,
        ],
    ] {
        assert!(parse(&args(&words)).is_err());
    }
    for input in ["", "\n", "first\nsecond\n"] {
        assert!(
            parse(&args(&[
                "network",
                "relay",
                "add",
                "garden",
                "https://relay.example"
            ]))
            .unwrap()
            .resolve(input.as_bytes())
            .is_err()
        );
    }
}

#[test]
fn a_rate_command_takes_no_numbers_or_both() {
    for (words, expected) in [
        (
            vec!["network", "rate", "garden"],
            serde_json::json!({"op":"network_rate","network":"garden"}),
        ),
        (
            vec!["network", "rate", "garden", "40", "1200"],
            serde_json::json!({"op":"network_rate","network":"garden","minute":40,"day":1200}),
        ),
    ] {
        let command = parse(&args(&words)).unwrap();
        assert_eq!(serde_json::to_value(command.request).unwrap(), expected);
    }
    for words in [
        vec!["network", "rate"],
        vec!["network", "rate", "garden", "40"],
        vec!["network", "rate", "garden", "40", "many"],
        vec!["network", "rate", "garden", "-1", "1200"],
        vec!["network", "rate", "garden", "40", "4294967296"],
        vec!["network", "rate", "garden", "40", "1200", "1"],
    ] {
        assert!(parse(&args(&words)).is_err(), "{words:?}");
    }
}

#[test]
fn relay_weight_commands_parse_integer_weights() {
    for (words, expected) in [
        (
            vec![
                "network",
                "relay",
                "add",
                "garden",
                "https://a.example",
                "--weight",
                "3",
            ],
            serde_json::json!({"op":"network_relay_add","network":"garden","url":"https://a.example","token":"","weight":3}),
        ),
        (
            vec![
                "network",
                "relay",
                "weight",
                "garden",
                "https://a.example",
                "2",
            ],
            serde_json::json!({"op":"network_relay_weight","network":"garden","url":"https://a.example","weight":2}),
        ),
    ] {
        let command = parse(&args(&words));
        assert!(command.is_ok(), "{command:?}");
        assert_eq!(
            serde_json::to_value(command.unwrap().request).unwrap(),
            expected
        );
    }
    for weight in ["many", "1.5", "-1", "65536"] {
        assert!(
            parse(&args(&[
                "network",
                "relay",
                "add",
                "garden",
                "https://a.example",
                "--weight",
                weight
            ]))
            .is_err()
        );
        assert!(
            parse(&args(&[
                "network",
                "relay",
                "weight",
                "garden",
                "https://a.example",
                weight
            ]))
            .is_err()
        );
    }
}

#[test]
fn known_relay_commands_build_list_mark_and_unmark_requests() {
    for (words, value) in [
        (
            vec!["network", "relay", "known"],
            serde_json::json!({"op":"network_relay_known"}),
        ),
        (
            vec!["network", "relay", "known", "https://relay.example"],
            serde_json::json!({"op":"network_relay_known","url":"https://relay.example"}),
        ),
        (
            vec![
                "network",
                "relay",
                "known",
                "https://relay.example",
                "--unmark",
            ],
            serde_json::json!({"op":"network_relay_known","url":"https://relay.example","known":false}),
        ),
    ] {
        let parsed = parse(&args(&words));
        assert!(parsed.is_ok(), "{words:?}: {parsed:?}");
        let command = parsed.unwrap();
        assert_eq!(command.body, None);
        assert_eq!(serde_json::to_value(command.request).unwrap(), value);
    }
    for words in [
        vec!["network", "relay", "known", "--unmark"],
        vec![
            "network",
            "relay",
            "known",
            "https://a.example",
            "https://b.example",
        ],
        vec![
            "network",
            "relay",
            "known",
            "https://a.example",
            "--unmark",
            "--unmark",
        ],
        vec!["network", "relay", "known", "--other"],
    ] {
        assert!(parse(&args(&words)).is_err(), "{words:?}");
    }
}

#[test]
fn network_work_together_accepts_only_on_or_off() {
    for (value, on) in [("on", true), ("off", false)] {
        assert_eq!(
            parse(&args(&["network", "work-together", "garden", value]))
                .unwrap()
                .request,
            Request::NetworkWorkTogetherSet {
                network: "garden".into(),
                on
            }
        );
    }
    assert!(parse(&args(&["network", "work-together", "garden", "yes"])).is_err());
}

#[test]
fn network_direct_accepts_a_port_or_off() {
    for (value, port) in [
        ("7400", serde_json::json!(7400)),
        ("off", serde_json::Value::Null),
        ("1", serde_json::json!(1)),
        ("65535", serde_json::json!(65535)),
    ] {
        let command = parse(&args(&["network", "direct", "garden", value]));
        assert!(command.is_ok(), "{value}: {command:?}");
        assert_eq!(
            serde_json::to_value(command.unwrap().request).unwrap(),
            serde_json::json!({"op":"network_direct_set","network":"garden","port":port})
        );
    }
    for value in ["0", "65536", "-1", "bad", "1.5"] {
        assert!(parse(&args(&["network", "direct", "garden", value])).is_err());
    }
}

#[test]
fn network_join_shared_reads_stdin_and_refuses_other_words() {
    let command = parse(&args(&["network", "join", "--shared"])).unwrap();
    assert_eq!(command.body, Some(BodySource::File("-".into())));
    assert_eq!(
        serde_json::to_value(command.resolve("rj1.example\n".as_bytes()).unwrap()).unwrap(),
        serde_json::json!({"op":"network_join","code":"rj1.example","shared":true})
    );
    for words in [
        vec!["network", "join", "--shared", "--shared"],
        vec!["network", "join", "rj1.example"],
        vec!["network", "join", "--unknown"],
        vec!["network", "join", "--shared", "rj1.example"],
    ] {
        assert!(parse(&args(&words)).is_err(), "{words:?}");
    }
}

#[test]
fn network_join_shared_port_accepts_either_order() {
    for words in [
        vec!["network", "join", "--shared", "--port", "7400"],
        vec!["network", "join", "--port", "7400", "--shared"],
    ] {
        let command = parse(&args(&words)).unwrap();
        assert_eq!(command.body, Some(BodySource::File("-".into())));
        assert_eq!(
            serde_json::to_value(command.resolve("rj1.example\n".as_bytes()).unwrap()).unwrap(),
            serde_json::json!({"op":"network_join","code":"rj1.example","shared":true,"port":7400})
        );
    }
}

#[test]
fn network_join_takes_the_name_to_ask_with() {
    for (words, mut request) in [
        (
            vec!["--name", "Lee Park"],
            serde_json::json!({"name":"Lee Park"}),
        ),
        (
            vec!["--shared", "--name", "Lee Park"],
            serde_json::json!({"shared":true,"name":"Lee Park"}),
        ),
        (
            vec!["--name", "Lee Park", "--shared"],
            serde_json::json!({"shared":true,"name":"Lee Park"}),
        ),
        (
            vec!["--shared", "--port", "7400", "--name", "Lee Park"],
            serde_json::json!({"shared":true,"port":7400,"name":"Lee Park"}),
        ),
    ] {
        let words = [vec!["network", "join"], words].concat();
        let command = parse(&args(&words)).unwrap();
        assert_eq!(command.body, Some(BodySource::File("-".into())));
        request["op"] = "network_join".into();
        request["code"] = "rn1.example".into();
        let resolved = command.resolve("rn1.example\n".as_bytes()).unwrap();
        assert_eq!(serde_json::to_value(resolved).unwrap(), request);
    }
    for words in [
        vec!["--name"],
        vec!["--name", "--shared"],
        vec!["--name", "Lee", "--name", "Park"],
        vec!["--name", "Lee", "--port", "7400"],
        vec!["--name", "Lee", "Park"],
    ] {
        let words = [vec!["network", "join"], words].concat();
        assert!(parse(&args(&words)).is_err(), "{words:?}");
    }
}

#[test]
fn network_join_port_requires_shared_and_u16() {
    for words in [
        vec!["network", "join", "--port", "7400"],
        vec!["network", "join", "--shared", "--port", "x"],
        vec!["network", "join", "--shared", "--port", "-1"],
        vec!["network", "join", "--shared", "--port", "65536"],
        vec!["network", "join", "--shared", "--port"],
        vec![
            "network", "join", "--shared", "--port", "7400", "--port", "7401",
        ],
    ] {
        assert!(parse(&args(&words)).is_err(), "{words:?}");
    }
}

#[test]
fn outbox_commands_list_approve_and_decline_held_writes() {
    let id = "0".repeat(32);
    assert_eq!(
        parse(&args(&["outbox", "list"])).unwrap().request,
        Request::OutboxList { network: None }
    );
    assert_eq!(
        parse(&args(&["outbox", "list", "--network", "garden"]))
            .unwrap()
            .request,
        Request::OutboxList {
            network: Some("garden".into())
        }
    );
    assert_eq!(
        parse(&args(&["outbox", "approve", &id])).unwrap().request,
        Request::OutboxApprove {
            id: id.clone(),
            body: None,
            leak_check: None,
            as_member: None,
        }
    );
    assert_eq!(
        parse(&args(&[
            "outbox",
            "approve",
            &id,
            "--body",
            "Edited",
            "--leak-check",
            "passed",
            "--as",
            "helper:juniper",
        ]))
        .unwrap()
        .request,
        Request::OutboxApprove {
            id: id.clone(),
            body: Some("Edited".into()),
            leak_check: Some("passed".into()),
            as_member: Some(Member {
                kind: "helper".into(),
                name: "juniper".into(),
            }),
        }
    );
    assert_eq!(
        parse(&args(&["outbox", "decline", &id])).unwrap().request,
        Request::OutboxDecline { id: id.clone() }
    );
    for bad in [
        &["outbox", "approve"][..],
        &["outbox", "decline"],
        &["outbox", "approve", &id, "--as", "juniper"],
        &["outbox", "list", "--as", "helper:juniper"],
        &["outbox", "purge"],
    ] {
        assert!(parse(&args(bad)).is_err(), "{bad:?}");
    }
}

#[test]
fn a_step_waiting_for_confirmation_says_so_on_stderr() {
    let line = r#"{"ok":true,"confirming":true}"#;
    let response: radio_client::Response = serde_json::from_str(line).unwrap();
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    write_answer(&mut stdout, &mut stderr, &response, line).unwrap();
    assert_eq!(String::from_utf8(stdout).unwrap(), format!("{line}\n"));
    assert_eq!(
        String::from_utf8(stderr).unwrap(),
        "waiting for your confirmation on this computer\n"
    );
    assert_eq!(CONFIRMING, "waiting for your confirmation on this computer");
    // Any other answer, a decline's before minor 41 included, prints only its line.
    let line = r#"{"ok":true,"declined":true}"#;
    let response: radio_client::Response = serde_json::from_str(line).unwrap();
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    write_answer(&mut stdout, &mut stderr, &response, line).unwrap();
    assert_eq!(String::from_utf8(stdout).unwrap(), format!("{line}\n"));
    assert!(stderr.is_empty());
}

#[test]
fn about_and_log_parse_to_their_requests() {
    let cases: &[(&[&str], Request)] = &[
        (&["about"], Request::About {}),
        (
            &["log"],
            Request::LogRead {
                after: None,
                limit: None,
            },
        ),
        (
            &["log", "--after", "5", "--limit", "3"],
            Request::LogRead {
                after: Some(5),
                limit: Some(3),
            },
        ),
    ];
    for (words, request) in cases {
        assert_eq!(
            parse(&args(words)),
            Ok(Command {
                request: request.clone(),
                body: None,
            }),
            "{words:?}"
        );
    }
    for words in [
        vec!["about", "extra"],
        vec!["log", "extra"],
        vec!["log", "--after", "-1"],
        vec!["log", "--limit", "x"],
        vec!["log", "--since", "5"],
    ] {
        assert_eq!(parse(&args(&words)), Err(()), "{words:?}");
    }
}

#[test]
fn a_stopped_radios_question_takes_only_yes() {
    for (typed, confirmed) in [
        ("yes\n", true),
        (" yes \r\n", true),
        ("yes", true),
        ("", false),
        ("\n", false),
        ("y\n", false),
        ("YES\n", false),
        ("yes please\n", false),
        ("no\nyes\n", false),
        ("yes                          no\n", false),
    ] {
        let mut stderr = Vec::new();
        assert_eq!(
            confirm_here(
                "Change it?\n\nNow: a\nNew: b",
                &mut stderr,
                typed.as_bytes()
            ),
            confirmed,
            "{typed:?}"
        );
        assert_eq!(
            String::from_utf8(stderr).unwrap(),
            "Radio is stopped, so this changes its stores here.\n\nChange it?\n\nNow: a\nNew: b\n\nType yes to make this change: "
        );
    }
}
