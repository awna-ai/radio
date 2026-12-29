use serde_json::Value;
use std::{
    ffi::OsStr,
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{ffi::OsStrExt, fs::PermissionsExt, net::UnixListener},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

#[path = "support/contract_match.rs"]
mod contract_match;

const USAGE: &str = "usage: radio serve [--name <name>]\n       radio install --app <name> --app-version <version> --handler <path> [--rooms <path>]\n       radio uninstall --app <name>\n       radio status\n       radio restart\n       radio hello\n       radio id\n       radio network list\n       radio network scope <network> <internal|external>\n       radio network work-together <network> on|off\n       radio outbox list [--network <network>]\n       radio outbox approve <id> [--body <text>] [--leak-check passed|flagged] [--as <kind>:<name>]\n       radio outbox decline <id>\n       radio about\n       radio log [--after <n>] [--limit <n>]\n       radio network init <name> [--scope internal|external]\n       radio network code create <network> [--name <name>] [--ttl <seconds>|<n>m|<n>h] [--uses <count>]\n       radio network code list <network>\n       radio network code revoke <network> <id>\n       radio network admitter add <network> <computer>\n       radio network admitter remove <network> <computer>\n       radio network moderator add <network> <computer>\n       radio network moderator remove <network> <computer>\n       radio network moderate remove <network> <computer>\n       radio network moderate hide <network> <room> <seq>\n       radio network moderate mute <network> <room> <computer>\n       radio network moderate undo hide <network> <room> <seq>\n       radio network moderate undo mute <network> <room> <computer>\n       radio network participant block <network> <computer>\n       radio network participant unblock <network> <computer>\n       radio network participant blocked <network>\n       radio network participant list <network> [--after <computer>] [--limit <n>]\n       radio network participant vouch <network> <computer> <name>\n       radio network participant unvouch <network> <computer>\n       radio network name <network> <name>\n       radio network rate <network> [<posts a minute> <posts a day>]\n       radio network relay add <network> <url> [--weight <n>] (reads the token on standard input)\n       radio network relay weight <network> <url> <n>\n       radio network relay remove <network> <url>\n       radio network relay list <network>\n       radio network relay known [<url>] [--unmark]\n       radio network computer list <network>\n       radio network computer accept <network> <computer>\n       radio network computer block <network> <computer>\n       radio network computer trust <network> <computer>\n       radio network join [--shared [--port <port>]] [--name <name>] (reads the code on standard input)\n       radio network computer remove <network> <computer>\n       radio network leave <network>\n       radio network forget <network>\n       radio network left list [--after <network>] [--limit <n>]\n       radio network left delete <network>\n       radio network link list <network>\n       radio network link request <network> <other>\n       radio network link accept <network> <computer> <entry>\n       radio network link decline <network> <computer> <entry>\n       radio network link unlink <network> <entry>\n       radio network link mark <network> <entry> <internal|external>\n       radio message <computer> --app <app> (reads the body on standard input)\n       radio keep [<computer>]... --app <app>\n       radio kept --app <app>\n       radio send <computer> <file> --app <app> [--name <name>]\n       radio delivery folder set <folder> --app <app> [--personal-only on|off]\n       radio delivery folder clear --app <app>\n       radio deliveries --app <app> [--after <id>] [--limit <n>]\n       radio resign --app <app> [--section <text> | --section-file <path|->] [--roles <role>,...]\n       radio computer records --app <app> [--after <id>] [--limit <n>]\n       radio link address add <address>\n       radio link address list\n       radio link address remove <address>\n       radio register --app <app> --app-version <version> [--member <kind>:<name>]...\n       radio room create <room> --title <title>\n       radio rooms [--after <room>] [--limit <n>]\n       radio post <room> --as <kind>:<name> (--body <text> | --body-file <path|->)\n       radio read <room> [--as <kind>:<name>] [--since <seq>] [--limit <n>]\n       radio quote <from> <room> --as human:<name> [--messages <seq>,<seq> | --result on|off] [--note <text>] [--assistants-may-read on|off]\n       radio line list <room>\n       radio line set <room> <key> <line> --as <kind>:<name> [--expires-at <seconds>]\n       radio line clear <room> <key> --as <kind>:<name>\n       radio deliberation convene <room> --title <title> --as <kind>:<name> --kind list|text [--n <n>] --seat <kind>:<name>... [--time-box 15m|1h|deadlock]\n       radio deliberation turn <room> --as <kind>:<name> (--body <text> | --body-file <path|->)\n       radio deliberation state <room>\n       radio deliberation time-box <room> --as <kind>:<name> --time-box 15m|1h|deadlock\n       radio deliberation step <room> --as <kind>:<name>\n       radio deliberation result <room>\n";

#[test]
fn invalid_arguments_and_names_print_only_usage() {
    for args in [
        vec![],
        vec!["serve", "--name"],
        vec!["serve", "--other", "garden"],
        vec!["serve", "--name", "bad/name"],
        vec!["serve", "--name", ""],
        vec!["serve", "--name", "garden", "extra"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_radio"))
            .args(args)
            .env_remove("HOME")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert_eq!(output.stderr, USAGE.as_bytes());
    }
}

#[test]
fn non_utf8_arguments_print_usage_and_send_nothing() {
    let server = StandIn::start(r#"{"ok":true}"#);
    let invalid = OsStr::from_bytes(&[0xff]);
    for args in [
        vec![
            OsStr::new("post"),
            OsStr::new("garden"),
            OsStr::new("--as"),
            OsStr::new("helper:a"),
            OsStr::new("--body"),
            invalid,
        ],
        vec![invalid],
    ] {
        let output = server.home.command(&[]).args(args).output().unwrap();
        assert_usage(output);
        server.assert_no_connection();
    }
}

#[test]
fn stderr_write_errors_preserve_the_usage_exit_code() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let output = Command::new(env!("CARGO_BIN_EXE_radio"))
        .arg("unknown")
        .stderr(Stdio::from(writer))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
}

#[test]
fn missing_or_empty_home_has_a_fixed_error() {
    for args in [
        vec!["serve", "--name", "test-host"],
        vec![
            "install",
            "--app",
            "gardenapp",
            "--app-version",
            "2.1.0",
            "--handler",
            "/unused",
        ],
        vec!["uninstall", "--app", "gardenapp"],
        vec!["status"],
        vec!["hello"],
        vec!["id"],
        vec!["register", "--app", "lantern", "--app-version", "1.0.0"],
        vec!["room", "create", "garden", "--title", "Garden"],
        vec!["rooms"],
        vec![
            "post",
            "garden",
            "--as",
            "helper:juniper",
            "--body",
            "Hello garden",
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
        for empty in [false, true] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_radio"));
            command.args(&args);
            if empty {
                command.env("HOME", "");
            } else {
                command.env_remove("HOME");
            }
            let output = command.output().unwrap();
            assert_eq!(output.status.code(), Some(1));
            assert!(output.stdout.is_empty());
            assert_eq!(output.stderr, b"radio: HOME is not set\n");
        }
    }
}

#[test]
fn install_accepts_each_flag_order_before_checking_home() {
    let flags = [
        ["--app", "gardenapp"],
        ["--app-version", "2.1.0"],
        ["--handler", "/unused"],
        ["--rooms", "/old/rooms.db"],
    ];
    for a in 0..4 {
        for b in 0..4 {
            for c in 0..4 {
                for d in 0..4 {
                    let order = [a, b, c, d];
                    if (0..4).any(|i| order[i + 1..].contains(&order[i])) {
                        continue;
                    }
                    let mut command = Command::new(env!("CARGO_BIN_EXE_radio"));
                    command.arg("install").env_remove("HOME");
                    for index in order {
                        command.args(flags[index]);
                    }
                    let output = command.output().unwrap();
                    assert_eq!(output.status.code(), Some(1));
                    assert!(output.stdout.is_empty());
                    assert_eq!(output.stderr, b"radio: HOME is not set\n");
                }
            }
        }
    }
}

struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let home = Self(PathBuf::from(format!(
            "/tmp/rd-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
        fs::create_dir(&home.0).unwrap();
        home
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_radio"));
        command.args(args).env("HOME", &self.0);
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn input(&self, args: &[&str], input: &[u8]) -> Output {
        let mut child = self
            .command(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(input);
        child.wait_with_output().unwrap()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Daemon {
    home: Home,
    child: Child,
}

impl Daemon {
    fn start() -> Self {
        Self::start_on(Home::new())
    }

    /// Stops Radio and keeps its files, so another may start on them.
    fn stop(self) -> Home {
        let mut daemon = std::mem::ManuallyDrop::new(self);
        daemon.child.kill().unwrap();
        daemon.child.wait().unwrap();
        // SAFETY: `daemon` is never dropped or used again, so its home is moved out once.
        unsafe { std::ptr::read(&daemon.home) }
    }

    fn start_on(home: Home) -> Self {
        let child = home
            .command(&["serve", "--name", "test-host"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut daemon = Self { home, child };
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if daemon.home.run(&["hello"]).status.success() {
                return daemon;
            }
            assert!(
                daemon.child.try_wait().unwrap().is_none(),
                "daemon exited before hello"
            );
            assert!(
                Instant::now() < deadline,
                "radio hello did not succeed within 10 seconds"
            );
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct StandIn {
    home: Home,
    requests: mpsc::Receiver<Value>,
    stop: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<()>>,
}

impl StandIn {
    fn start(answer: &str) -> Self {
        let home = Home::new();
        let socket = radio_client::socket_path(&home.0);
        let folder = socket.parent().unwrap();
        fs::create_dir_all(folder).unwrap();
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).unwrap();
        let listener = UnixListener::bind(socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        let (sent, requests) = mpsc::channel();
        let (stop, stopped) = mpsc::channel();
        let answer = format!("{answer}\n");
        let worker = thread::spawn(move || {
            loop {
                if stopped.try_recv().is_ok() {
                    break;
                }
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_secs(5)))
                            .unwrap();
                        let mut line = String::new();
                        BufReader::new(&stream).read_line(&mut line).unwrap();
                        sent.send(serde_json::from_str(&line).unwrap()).unwrap();
                        stream.write_all(answer.as_bytes()).unwrap();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5))
                    }
                    Err(error) => panic!("accept failed: {error}"),
                }
            }
        });
        Self {
            home,
            requests,
            stop,
            worker: Some(worker),
        }
    }

    fn request(&self) -> Value {
        self.requests
            .recv_timeout(Duration::from_secs(2))
            .expect("CLI sent no request")
    }

    fn assert_no_connection(&self) {
        assert!(
            matches!(
                self.requests.recv_timeout(Duration::from_millis(30)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ),
            "unexpected connection"
        );
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        let result = self.worker.take().unwrap().join();
        if !thread::panicking() {
            result.unwrap();
        }
    }
}

#[test]
fn stand_in_waits_for_a_slow_request() {
    use std::os::unix::net::UnixStream;
    let server = StandIn::start(r#"{"ok":true}"#);
    let mut stream = UnixStream::connect(radio_client::socket_path(&server.home.0)).unwrap();
    thread::sleep(Duration::from_millis(100));
    stream.write_all(b"{\"v\":1,\"op\":\"hello\"}\n").unwrap();
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).unwrap();
    assert_eq!(answer, "{\"ok\":true}\n");
    assert_eq!(server.request(), serde_json::json!({"v": 1, "op": "hello"}));
}

#[test]
fn stand_in_drop_handles_a_worker_panic_during_unwind() {
    fn failed_worker() -> StandIn {
        let (_, requests) = mpsc::channel();
        let (stop, _) = mpsc::channel();
        StandIn {
            home: Home::new(),
            requests,
            stop,
            worker: Some(thread::spawn(|| panic!("worker failed"))),
        }
    }
    if std::env::var_os("RADIO_TEST_UNWIND").is_some() {
        assert!(
            std::panic::catch_unwind(|| {
                let _server = failed_worker();
                panic!("outer failure");
            })
            .is_err()
        );
        return;
    }
    assert!(std::panic::catch_unwind(|| drop(failed_worker())).is_err());
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "stand_in_drop_handles_a_worker_panic_during_unwind",
            "--test-threads=2",
        ])
        .env("RADIO_TEST_UNWIND", "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

fn fixture_commands() -> Vec<(usize, Vec<&'static str>)> {
    vec![
        (1, vec!["hello"]),
        (
            2,
            vec![
                "register",
                "--app",
                "lantern",
                "--app-version",
                "1.0.0",
                "--member",
                "helper:juniper",
            ],
        ),
        (3, vec!["room", "create", "garden", "--title", "Garden"]),
        (
            4,
            vec![
                "post",
                "garden",
                "--as",
                "helper:juniper",
                "--body",
                "Hello garden",
            ],
        ),
        (
            5,
            vec![
                "line",
                "set",
                "garden",
                "mood",
                "Ready",
                "--as",
                "helper:juniper",
            ],
        ),
        (
            6,
            vec!["line", "clear", "garden", "mood", "--as", "helper:juniper"],
        ),
        (
            7,
            vec![
                "line",
                "set",
                "garden",
                "plan",
                "Plant seeds",
                "--as",
                "human:sam",
                "--expires-at",
                "4102444800",
            ],
        ),
        (8, vec!["rooms"]),
        (9, vec!["read", "garden"]),
        (10, vec!["line", "list", "garden"]),
        (
            12,
            vec![
                "post",
                "garden",
                "--as",
                "scribe:wren",
                "--body",
                "Hello garden",
            ],
        ),
        (13, vec!["read", "garden", "--since", "2", "--limit", "1"]),
        (14, vec!["rooms", "--limit", "1"]),
        (15, vec!["rooms", "--after", "garden"]),
        (16, vec!["room", "create", "garden", "--title", "Changed"]),
        (17, vec!["id"]),
        (18, vec!["fleet", "init", "garden"]),
        (
            19,
            vec!["code", "create", "--name", "orchard", "--ttl", "10m"],
        ),
        (20, vec!["code", "list"]),
        (21, vec!["code", "revoke", "0000000000000000"]),
        (39, vec!["keep", "birch", "--app", "notes"]),
        (40, vec!["kept", "--app", "notes"]),
        (
            41,
            vec![
                "register",
                "--app",
                "orchard",
                "--app-version",
                "1.0.0",
                "--member",
                "helper:fern",
                "--member",
                "helper:moss",
            ],
        ),
        (
            54,
            vec![
                "deliberation",
                "convene",
                "vote",
                "--title",
                "Vote",
                "--as",
                "human:sam",
                "--kind",
                "text",
                "--seat",
                "helper:juniper",
                "--seat",
                "helper:fern",
                "--time-box",
                "1h",
            ],
        ),
        (55, vec!["deliberation", "state", "vote"]),
        (
            56,
            vec![
                "deliberation",
                "time-box",
                "vote",
                "--as",
                "human:moss",
                "--time-box",
                "15m",
            ],
        ),
        (
            57,
            vec![
                "deliberation",
                "convene",
                "council-later",
                "--title",
                "Council",
                "--as",
                "human:moss",
                "--kind",
                "text",
                "--seat",
                "helper:juniper",
                "--seat",
                "helper:fern",
            ],
        ),
        (
            58,
            vec![
                "deliberation",
                "time-box",
                "council-later",
                "--as",
                "human:moss",
                "--time-box",
                "15m",
            ],
        ),
        (
            59,
            vec![
                "deliberation",
                "step",
                "council-later",
                "--as",
                "helper:fern",
            ],
        ),
        (
            60,
            vec![
                "deliberation",
                "turn",
                "council-later",
                "--as",
                "helper:juniper",
                "--body",
                "```deliberation\nposition: propose\ndraft: \"Plant a seed\"\n```",
            ],
        ),
        (
            61,
            vec![
                "deliberation",
                "step",
                "council-later",
                "--as",
                "helper:fern",
            ],
        ),
    ]
}

fn fixture(number: usize) -> Value {
    let folder = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../contract/v1"));
    let prefix = format!("{number:02}-");
    let path = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(&prefix)
        })
        .unwrap();
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn assert_usage(output: Output) {
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert_eq!(output.stderr, USAGE.as_bytes());
}

#[test]
fn commands_send_the_exact_contract_requests() {
    let server = StandIn::start(r#"{"ok":true}"#);
    for (number, args) in fixture_commands() {
        let output = server.home.run(&args);
        assert_eq!(output.status.code(), Some(0), "{args:?}: {output:?}");
        assert_eq!(server.request(), fixture(number)["request"], "{args:?}");
    }
    let args = [
        "post",
        "garden",
        "--as",
        "helper:juniper",
        "--body-file",
        "-",
    ];
    assert!(server.home.input(&args, b"Hello garden").status.success());
    assert_eq!(server.request(), fixture(4)["request"]);
    let file = server.home.0.join("body");
    fs::write(&file, "Hello garden").unwrap();
    let args = [
        "post",
        "garden",
        "--as",
        "helper:juniper",
        "--body-file",
        file.to_str().unwrap(),
    ];
    assert!(server.home.run(&args).status.success());
    assert_eq!(server.request(), fixture(4)["request"]);
}

#[test]
fn commands_replay_the_contract_against_a_real_daemon() {
    let daemon = Daemon::start();
    for (number, args) in fixture_commands() {
        let recorded = fixture(number);
        let output = daemon.home.run(&args);
        let code = match number {
            12 => 3,
            16 | 39 | 40 | 56 | 59 => 1,
            _ => 0,
        };
        assert_eq!(output.status.code(), Some(code), "{args:?}: {output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        let actual: Value = serde_json::from_slice(&output.stdout).unwrap();
        if recorded["exact"] == true {
            assert!(
                contract_match::exact(&recorded["response"], &actual),
                "{args:?}: {} not in {actual}",
                recorded["response"]
            );
        } else {
            assert!(
                contract_match::contained(&recorded["response"], &actual, ""),
                "{args:?}: {} not in {actual}",
                recorded["response"]
            );
        }
    }
}

fn network_fixture_commands() -> Vec<(usize, Vec<&'static str>)> {
    vec![
        (62, vec!["network", "list"]),
        (63, vec!["network", "init", "garden"]),
        (
            75,
            vec!["network", "init", "orchard", "--scope", "internal"],
        ),
        (64, vec!["network", "scope", "unknown", "external"]),
        (65, vec!["network", "code", "create", "unknown"]),
        (66, vec!["network", "code", "list", "unknown"]),
        (67, vec!["network", "code", "revoke", "unknown", "unknown"]),
        (68, vec!["network", "join"]),
        (69, vec!["network", "leave", "<network>"]),
        (70, vec!["network", "computer", "list", "unknown"]),
        (
            71,
            vec!["network", "computer", "accept", "unknown", "birch"],
        ),
        (72, vec!["network", "computer", "block", "unknown", "birch"]),
        (73, vec!["network", "computer", "trust", "unknown", "birch"]),
        (
            74,
            vec!["network", "computer", "remove", "<network>", "birch"],
        ),
        (82, vec!["network", "leave", "<network>"]),
        (83, vec!["network", "forget", "<network>"]),
        (
            85,
            vec![
                "network",
                "relay",
                "weight",
                "unknown",
                "https://a.example",
                "2",
            ],
        ),
    ]
}

#[test]
fn network_commands_send_the_exact_contract_requests() {
    let server = StandIn::start(r#"{"ok":true}"#);
    for (number, args) in network_fixture_commands() {
        let output = if number == 68 {
            server.home.input(&args, b"rj1.nope\n")
        } else {
            server.home.run(&args)
        };
        assert_eq!(output.status.code(), Some(0), "{args:?}: {output:?}");
        assert_eq!(server.request(), fixture(number)["request"], "{args:?}");
    }
}

#[test]
fn network_commands_replay_the_contract_against_a_real_daemon() {
    let daemon = Daemon::start();
    let mut network = String::new();
    let removal_daemon = Daemon::start();
    let mut scoped_network = String::new();
    for (number, words) in network_fixture_commands() {
        let scoped_daemon = (number == 75).then(Daemon::start);
        let daemon = if number >= 82 {
            &removal_daemon
        } else {
            scoped_daemon.as_ref().unwrap_or(&daemon)
        };
        if number == 82 {
            let output = daemon
                .home
                .run(&["network", "init", "orchard", "--scope", "internal"]);
            assert!(output.status.success(), "{output:?}");
            let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
            scoped_network = answer["network"]["id"].as_str().unwrap().into();
        }
        if number == 75 {
            let output = daemon.home.run(&["network", "list"]);
            assert!(output.status.success(), "{output:?}");
            let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(answer["networks"], serde_json::json!([]));
        }
        let args: Vec<_> = words
            .iter()
            .map(|word| {
                if *word == "<network>" {
                    if number >= 82 {
                        scoped_network.as_str()
                    } else {
                        network.as_str()
                    }
                } else {
                    *word
                }
            })
            .collect();
        let recorded = fixture(number);
        let output = if number == 68 {
            daemon.home.input(&args, b"rj1.nope\n")
        } else {
            daemon.home.run(&args)
        };
        let code = if number <= 63 || number == 75 || number == 82 || number == 83 {
            0
        } else {
            1
        };
        assert_eq!(output.status.code(), Some(code), "{args:?}: {output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        let actual: Value = serde_json::from_slice(&output.stdout).unwrap();
        if recorded["exact"] == true {
            assert!(
                contract_match::exact(&recorded["response"], &actual),
                "{args:?}: {} not in {actual}",
                recorded["response"]
            );
        } else {
            assert!(
                contract_match::contained(&recorded["response"], &actual, ""),
                "{args:?}: {} not in {actual}",
                recorded["response"]
            );
        }
        if number == 63 {
            network = actual["network"]["id"].as_str().unwrap().into();
        }
    }
}

#[test]
fn id_prints_a_stable_public_id() {
    let daemon = Daemon::start();
    let mut previous = None;
    for _ in 0..2 {
        let output = daemon.home.run(&["id"]);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert!(output.stderr.is_empty());
        assert_eq!(
            output.stdout.iter().filter(|&&byte| byte == b'\n').count(),
            1
        );
        assert!(output.stdout.ends_with(b"\n"));
        let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(answer["ok"], true);
        let id = answer["id"].as_str().unwrap();
        assert_eq!(id.len(), 64);
        assert!(
            id.bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        );
        if let Some(previous) = &previous {
            assert_eq!(id, previous);
        }
        previous = Some(id.to_owned());
    }
    assert!(daemon.home.0.join(".config/radio/node.key").is_file());
}

#[test]
fn id_extra_sends_nothing() {
    let server = StandIn::start(r#"{"ok":true}"#);
    assert_usage(server.home.run(&["id", "extra"]));
    server.assert_no_connection();
}

#[test]
fn daemon_answer_bytes_and_exit_codes_are_preserved() {
    for (answer, code) in [
        (r#"{"ok":true,  "later":{"b":1,"a":2}}"#, 0),
        (r#"{"ok":true,"refused":true}"#, 0),
        (r#"{"ok":false,"error":"x","refused":true}"#, 3),
        (r#"{"ok":false,"error":"x"}"#, 1),
    ] {
        let server = StandIn::start(answer);
        for command in ["hello", "id"] {
            let output = server.home.run(&[command]);
            assert_eq!(output.status.code(), Some(code));
            assert_eq!(output.stdout, format!("{answer}\n").as_bytes());
            assert!(output.stderr.is_empty());
            server.request();
        }
    }
}

#[test]
fn version_flags_send_nothing() {
    let server = StandIn::start(r#"{"ok":true}"#);
    for (_, mut args) in fixture_commands() {
        args.extend(["--v", "2"]);
        assert_usage(server.home.run(&args));
    }
    server.assert_no_connection();
}

#[test]
fn malformed_members_send_nothing() {
    let server = StandIn::start(r#"{"ok":true}"#);
    for member in ["helper", "Helper:ada", ":ada", "helper:"] {
        for args in [
            vec![
                "register",
                "--app",
                "lantern",
                "--app-version",
                "1.0.0",
                "--member",
                member,
            ],
            vec!["post", "garden", "--as", member, "--body", "Hello garden"],
            vec!["line", "set", "garden", "mood", "Ready", "--as", member],
            vec!["line", "clear", "garden", "mood", "--as", member],
        ] {
            assert_usage(server.home.run(&args));
        }
    }
    server.assert_no_connection();
}

#[test]
fn commands_without_a_daemon_have_only_the_transport_error() {
    let home = Home::new();
    for (_, args) in fixture_commands() {
        let output = home.run(&args);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(output.stdout.is_empty());
        assert_eq!(
            output.stderr,
            format!("radio: {}\n", radio_client::NOT_RUNNING).as_bytes()
        );
    }
}

#[test]
fn daemon_checks_the_message_limit_for_each_body_source() {
    let daemon = Daemon::start();
    assert!(
        daemon
            .home
            .run(&[
                "register",
                "--app",
                "lantern",
                "--app-version",
                "1.0.0",
                "--member",
                "helper:juniper"
            ])
            .status
            .success()
    );
    assert!(
        daemon
            .home
            .run(&["room", "create", "garden", "--title", "Garden"])
            .status
            .success()
    );
    let body = "a".repeat(4096);
    assert!(
        daemon
            .home
            .run(&["post", "garden", "--as", "helper:juniper", "--body", &body])
            .status
            .success()
    );
    let body = "a".repeat(4097);
    let file = daemon.home.0.join("body");
    fs::write(&file, &body).unwrap();
    for output in [
        daemon
            .home
            .run(&["post", "garden", "--as", "helper:juniper", "--body", &body]),
        daemon.home.input(
            &[
                "post",
                "garden",
                "--as",
                "helper:juniper",
                "--body-file",
                "-",
            ],
            body.as_bytes(),
        ),
        daemon.home.run(&[
            "post",
            "garden",
            "--as",
            "helper:juniper",
            "--body-file",
            file.to_str().unwrap(),
        ]),
    ] {
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(
            output.stdout,
            b"{\"ok\":false,\"error\":\"the message is empty or too long\"}\n"
        );
        assert!(output.stderr.is_empty());
    }
}

#[test]
fn a_body_larger_than_a_request_sends_nothing() {
    let server = StandIn::start(r#"{"ok":true}"#);
    let body = vec![b'a'; radio_client::REQUEST_MAX_BYTES + 1];
    let output = server.home.input(
        &[
            "post",
            "garden",
            "--as",
            "helper:juniper",
            "--body-file",
            "-",
        ],
        &body,
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(output.stderr, b"radio: the message is empty or too long\n");
    server.assert_no_connection();
}

#[test]
fn an_unbounded_body_file_is_rejected_within_five_seconds() {
    let server = StandIn::start(r#"{"ok":true}"#);
    let mut child = server
        .home
        .command(&[
            "post",
            "garden",
            "--as",
            "helper:juniper",
            "--body-file",
            "/dev/zero",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("body-file read did not finish within 5 seconds");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(output.stderr, b"radio: the message is empty or too long\n");
    server.assert_no_connection();
}

#[test]
fn body_file_errors_send_nothing() {
    let server = StandIn::start(r#"{"ok":true}"#);
    let invalid = server.home.0.join("invalid-body");
    fs::write(&invalid, [0xff]).unwrap();
    for (path, stderr) in [
        (
            server.home.0.join("missing-body"),
            "radio: the body file could not be read\n",
        ),
        (invalid, "radio: the body is not UTF-8\n"),
    ] {
        let output = server.home.run(&[
            "post",
            "garden",
            "--as",
            "helper:juniper",
            "--body-file",
            path.to_str().unwrap(),
        ]);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert_eq!(output.stderr, stderr.as_bytes());
        server.assert_no_connection();
    }
}

#[test]
fn readme_python_example_runs() {
    let binary_folder = Path::new(env!("CARGO_BIN_EXE_radio")).parent().unwrap();
    let python_path = format!("{}:/usr/bin:/bin", binary_folder.display());
    let available = Command::new("python3")
        .arg("--version")
        .env("PATH", &python_path)
        .output();
    if matches!(&available, Err(error) if error.kind() == std::io::ErrorKind::NotFound) {
        assert_ne!(
            std::env::var("RADIO_STRICT").as_deref(),
            Ok("1"),
            "python3 is required in strict mode"
        );
        eprintln!("skipped: no python3");
        return;
    }
    assert!(
        available.unwrap().status.success(),
        "python3 --version failed"
    );
    let daemon = Daemon::start();
    let readme =
        fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../README.md")).unwrap();
    let section = readme
        .split_once("### Using Radio from the command line\n")
        .unwrap()
        .1;
    let python = section
        .split_once("```python\n")
        .unwrap()
        .1
        .split_once("```")
        .unwrap()
        .0;
    let script = daemon.home.0.join("example.py");
    fs::write(&script, python).unwrap();
    let output = Command::new("python3")
        .arg(script)
        .env("HOME", &daemon.home.0)
        .env("PATH", &python_path)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(output.stdout, b"1 ada The first draft is ready.\n");
    assert!(output.stderr.is_empty());
}

#[test]
fn link_address_commands_print_the_fixed_port() {
    let daemon = Daemon::start();
    for args in [
        vec!["link", "address", "add", "127.0.0.1"],
        vec!["link", "address", "list"],
    ] {
        let output = daemon.home.run(&args);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert!(output.stderr.is_empty());
        assert!(
            std::str::from_utf8(&output.stdout)
                .unwrap()
                .contains("\"port\":7341")
        );
        let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            answer,
            serde_json::json!({"ok":true,"port":7341,"addresses":["127.0.0.1"]})
        );
    }
}

#[test]
fn setting_a_deliberations_time_box_sends_the_request_and_requires_both_flags() {
    let server = StandIn::start(r#"{"ok":true}"#);
    let words = [
        "deliberation",
        "time-box",
        "council",
        "--as",
        "human:moss",
        "--time-box",
        "15m",
    ];
    let output = server.home.run(&words);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        server.request(),
        serde_json::json!({"v":1,"op":"deliberation_time_box","room":"council","author":{"kind":"human","name":"moss"},"time_box":"15m"})
    );
    for missing in [3..5, 5..7] {
        let mut incomplete = words.to_vec();
        incomplete.drain(missing);
        assert_usage(server.home.run(&incomplete));
    }
    server.assert_no_connection();
}

#[test]
fn stepping_a_deliberation_sends_the_request_and_requires_an_author() {
    let server = StandIn::start(r#"{"ok":true}"#);
    let words = ["deliberation", "step", "council", "--as", "human:moss"];
    let output = server.home.run(&words);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        server.request(),
        serde_json::json!({"v":1,"op":"deliberation_step","room":"council","author":{"kind":"human","name":"moss"}})
    );
    assert_usage(server.home.run(&words[..3]));
    server.assert_no_connection();
}

/// Radio's marks as `radio network list` and `radio network relay known` show them, read by a
/// Radio started on `home` for the reading alone.
fn stored_marks(home: Home) -> (Home, Value, Value) {
    let daemon = Daemon::start_on(home);
    let read = |args: &[&str]| -> Value {
        let output = daemon.home.run(args);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let networks = read(&["network", "list"])["networks"].clone();
    let relays = read(&["network", "relay", "known"])["known_relays"].clone();
    (daemon.stop(), networks, relays)
}

#[test]
fn a_mark_changes_at_the_command_line_only_while_radio_is_stopped() {
    let daemon = Daemon::start();
    let output = daemon
        .home
        .run(&["network", "init", "orchard", "--scope", "internal"]);
    assert!(output.status.success(), "{output:?}");
    let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
    let network = answer["network"]["id"].as_str().unwrap().to_owned();
    let founder = &answer["network"]["founder"].as_str().unwrap()[..16];
    let home = daemon.stop();
    let scope = ["network", "scope", &network, "external"];
    let relay = ["network", "relay", "known", "https://relay.example"];

    // Anything but yes changes nothing.
    for typed in ["no\n", ""] {
        let output = home.input(&scope, typed.as_bytes());
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty());
        let said = String::from_utf8(output.stderr).unwrap();
        assert!(
            said.contains(&format!(
                "Change a network's scope?\n\nNetwork: {network} (orchard)\nIts founder, by fingerprint: {founder}\nMark: scope\nNow: internal\nNew: external\n"
            )),
            "{said}"
        );
        assert!(said.ends_with("radio: nothing was changed\n"), "{said}");
    }

    // Radio's own lock held, as while it starts or stops: refused, with no question asked.
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .open(
            radio_client::socket_path(&home.0)
                .parent()
                .unwrap()
                .join("radio.sock.lock"),
        )
        .unwrap();
    lock.try_lock().unwrap();
    for args in [&scope, &relay] {
        let output = home.input(args, b"yes\n");
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert_eq!(output.stderr, b"radio: another Radio serves radio.sock\n");
    }
    drop(lock);
    let (home, networks, relays) = stored_marks(home);
    assert_eq!(networks[0]["scope"], "internal");
    assert_eq!(relays, serde_json::json!([]));

    let output = home.input(&scope, b"yes\n");
    assert!(output.status.success(), "{output:?}");
    let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(answer["network"]["scope"], "external");
    let output = home.input(&relay, b"yes\n");
    assert!(output.status.success(), "{output:?}");
    let (home, networks, relays) = stored_marks(home);
    assert_eq!(networks[0]["scope"], "external");
    assert_eq!(relays, serde_json::json!(["https://relay.example/"]));

    // Other ops still need Radio, and what Radio refuses is refused here with no question.
    for (args, error) in [
        (
            vec!["network", "list"],
            radio_client::NOT_RUNNING.to_owned(),
        ),
        (
            vec!["network", "work-together", &network, "on"],
            "an external network never works together".to_owned(),
        ),
    ] {
        let output = home.input(&args, b"yes\n");
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert_eq!(output.stderr, format!("radio: {error}\n").as_bytes());
    }
}

#[test]
fn a_mark_on_a_computer_radio_never_ran_on_makes_no_store() {
    let home = Home::new();
    let output = home.input(
        &["network", "relay", "known", "https://relay.example"],
        b"yes\n",
    );
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stderr, b"radio: Radio is not running\n");
    assert_eq!(fs::read_dir(&home.0).unwrap().count(), 0);
}

#[test]
fn what_is_left_of_a_network_is_listed_and_deleted_at_the_command_line() {
    let daemon = Daemon::start();
    let run = |daemon: &Daemon, args: &[&str]| -> Value {
        let output = daemon.home.run(args);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let founded = run(
        &daemon,
        &["network", "init", "orchard", "--scope", "external"],
    );
    let network = founded["network"]["id"].as_str().unwrap().to_owned();
    run(&daemon, &["network", "leave", &network]);
    run(&daemon, &["network", "forget", &network]);
    let left = serde_json::json!({
        "ok":true,"left_networks":[{"network":network,"rooms":0,"external":true}]
    });
    assert_eq!(run(&daemon, &["network", "left", "list"]), left);

    let home = daemon.stop();
    let delete = ["network", "left", "delete", &network];
    let output = home.input(&delete, b"no\n");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let said = String::from_utf8(output.stderr).unwrap();
    assert!(
        said.contains(&format!(
            "Delete what is left of a network?\n\nNetwork: {network}\nRooms to delete: 0\nMessages in them: 0\n"
        )),
        "{said}"
    );
    let output = home.input(&delete, b"yes\n");
    assert!(output.status.success(), "{output:?}");
    let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(answer, left);
    let output = home.input(&delete, b"yes\n");
    assert!(
        output.stderr.ends_with(b"radio: no such network\n"),
        "{output:?}"
    );
}
