use radio_client::{Request, request, socket_path};
use std::{
    cell::RefCell,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

const USAGE: &str = "usage: radio serve [--name <name>]\n       radio install --app <name> --app-version <version> --handler <path> [--rooms <path>]\n       radio uninstall --app <name>\n       radio status\n       radio restart\n       radio hello\n       radio id\n       radio network list\n       radio network scope <network> <internal|external>\n       radio network work-together <network> on|off\n       radio outbox list [--network <network>]\n       radio outbox approve <id> [--body <text>] [--leak-check passed|flagged] [--as <kind>:<name>]\n       radio outbox decline <id>\n       radio about\n       radio log [--after <n>] [--limit <n>]\n       radio network init <name> [--scope internal|external]\n       radio network code create <network> [--name <name>] [--ttl <seconds>|<n>m|<n>h] [--uses <count>]\n       radio network code list <network>\n       radio network code revoke <network> <id>\n       radio network admitter add <network> <computer>\n       radio network admitter remove <network> <computer>\n       radio network moderator add <network> <computer>\n       radio network moderator remove <network> <computer>\n       radio network moderate remove <network> <computer>\n       radio network moderate hide <network> <room> <seq>\n       radio network moderate mute <network> <room> <computer>\n       radio network moderate undo hide <network> <room> <seq>\n       radio network moderate undo mute <network> <room> <computer>\n       radio network participant block <network> <computer>\n       radio network participant unblock <network> <computer>\n       radio network participant blocked <network>\n       radio network participant list <network> [--after <computer>] [--limit <n>]\n       radio network participant vouch <network> <computer> <name>\n       radio network participant unvouch <network> <computer>\n       radio network name <network> <name>\n       radio network rate <network> [<posts a minute> <posts a day>]\n       radio network relay add <network> <url> [--weight <n>] (reads the token on standard input)\n       radio network relay weight <network> <url> <n>\n       radio network relay remove <network> <url>\n       radio network relay list <network>\n       radio network relay known [<url>] [--unmark]\n       radio network computer list <network>\n       radio network computer accept <network> <computer>\n       radio network computer block <network> <computer>\n       radio network computer trust <network> <computer>\n       radio network join [--shared [--port <port>]] [--name <name>] (reads the code on standard input)\n       radio network computer remove <network> <computer>\n       radio network leave <network>\n       radio network forget <network>\n       radio network left list [--after <network>] [--limit <n>]\n       radio network left delete <network>\n       radio network link list <network>\n       radio network link request <network> <other>\n       radio network link accept <network> <computer> <entry>\n       radio network link decline <network> <computer> <entry>\n       radio network link unlink <network> <entry>\n       radio network link mark <network> <entry> <internal|external>\n       radio message <computer> --app <app> (reads the body on standard input)\n       radio keep [<computer>]... --app <app>\n       radio kept --app <app>\n       radio send <computer> <file> --app <app> [--name <name>]\n       radio delivery folder set <folder> --app <app> [--personal-only on|off]\n       radio delivery folder clear --app <app>\n       radio deliveries --app <app> [--after <id>] [--limit <n>]\n       radio resign --app <app> [--section <text> | --section-file <path|->] [--roles <role>,...]\n       radio computer records --app <app> [--after <id>] [--limit <n>]\n       radio link address add <address>\n       radio link address list\n       radio link address remove <address>\n       radio register --app <app> --app-version <version> [--member <kind>:<name>]...\n       radio room create <room> --title <title>\n       radio rooms [--after <room>] [--limit <n>]\n       radio post <room> --as <kind>:<name> (--body <text> | --body-file <path|->)\n       radio read <room> [--as <kind>:<name>] [--since <seq>] [--limit <n>]\n       radio quote <from> <room> --as human:<name> [--messages <seq>,<seq> | --result on|off] [--note <text>] [--assistants-may-read on|off]\n       radio line list <room>\n       radio line set <room> <key> <line> --as <kind>:<name> [--expires-at <seconds>]\n       radio line clear <room> <key> --as <kind>:<name>\n       radio deliberation convene <room> --title <title> --as <kind>:<name> --kind list|text [--n <n>] --seat <kind>:<name>... [--time-box 15m|1h|deadlock]\n       radio deliberation turn <room> --as <kind>:<name> (--body <text> | --body-file <path|->)\n       radio deliberation state <room>\n       radio deliberation time-box <room> --as <kind>:<name> --time-box 15m|1h|deadlock\n       radio deliberation step <room> --as <kind>:<name>\n       radio deliberation result <room>\n";
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(target_os = "macos")]
const LAUNCHCTL: &str = r##"#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$HOME/service.log"
pidfile="$HOME/radio.pid"
live() {
    [ -f "$pidfile" ] && kill -0 "$(cat "$pidfile")" 2>/dev/null
}
stop() {
    if live; then
        kill "$(cat "$pidfile")"
        n=0
        while live && [ "$n" -lt 5 ]; do
            sleep 1
            n=$((n + 1))
        done
    fi
    rm -f "$pidfile"
}
start() {
    [ "${FAKE_BOOTSTRAP_FAILS:-0}" != 1 ] || exit 5
    bin=$(/usr/bin/plutil -extract ProgramArguments.0 raw -o - "$1")
    log=$(/usr/bin/plutil -extract StandardErrorPath raw -o - "$1")
    "$bin" serve --name test-host >> "$log" 2>&1 < /dev/null &
    printf '%s\n' "$!" > "$pidfile"
}
domain() {
    case "$1" in
        gui/*)
            number=${1#gui/}
            case "$number" in ''|*[!0-9]*) return 1 ;; esac
            ;;
        *) return 1 ;;
    esac
}
target() {
    case "$1" in
        gui/*/ai.awna.radio) domain "${1%/ai.awna.radio}" ;;
        *) return 1 ;;
    esac
}
[ "$#" -ge 1 ] || exit 64
case "$1" in
    print)
        [ "$#" -eq 2 ] || exit 64
        if domain "$2"; then exit 0; fi
        target "$2" || exit 64
        live || exit 1
        printf '\tstate = running\n\tpid = %s\n' "$(cat "$pidfile")"
        ;;
    print-disabled)
        [ "$#" -eq 2 ] && domain "$2" || exit 64
        if [ -f "$HOME/turned-off" ]; then
            printf '\t"ai.awna.radio" => disabled\n'
        fi
        ;;
    bootout)
        [ "$#" -eq 2 ] && target "$2" || exit 64
        stop
        ;;
    bootstrap)
        [ "$#" -eq 3 ] && domain "$2" || exit 64
        start "$3"
        ;;
    kickstart)
        [ "$#" -eq 3 ] && [ "$2" = -k ] && target "$3" || exit 64
        stop
        start "$HOME/Library/LaunchAgents/ai.awna.radio.plist"
        ;;
    *) exit 64 ;;
esac
"##;

#[cfg(target_os = "linux")]
const SYSTEMCTL: &str = r##"#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$HOME/service.log"
pidfile="$HOME/radio.pid"
live() {
    [ -f "$pidfile" ] && kill -0 "$(cat "$pidfile")" 2>/dev/null
}
stop() {
    if live; then
        kill "$(cat "$pidfile")"
        n=0
        while live && [ "$n" -lt 5 ]; do
            sleep 1
            n=$((n + 1))
        done
    fi
    rm -f "$pidfile"
}
start() {
    [ "${FAKE_BOOTSTRAP_FAILS:-0}" != 1 ] || exit 5
    unit="$HOME/.config/systemd/user/ai.awna.radio.service"
    bin=$(sed -n 's/^ExecStart=\([^ ]*\) .*/\1/p' "$unit")
    log=$(sed -n 's/^StandardError=append://p' "$unit")
    "$bin" serve --name test-host >> "$log" 2>&1 < /dev/null &
    printf '%s\n' "$!" > "$pidfile"
}
case "$*" in
    '--user show-environment'|'--user daemon-reload') exit 0 ;;
    '--user show ai.awna.radio.service --property=LoadState,ActiveState,MainPID,UnitFileState')
        if [ -f "$HOME/turned-off" ]; then
            printf 'LoadState=masked\nActiveState=inactive\nMainPID=0\nUnitFileState=masked\n'
        elif live; then
            printf 'LoadState=loaded\nActiveState=active\nMainPID=%s\nUnitFileState=enabled\n' "$(cat "$pidfile")"
        else
            printf 'LoadState=not-found\nActiveState=inactive\nMainPID=0\nUnitFileState=disabled\n'
        fi
        ;;
    '--user enable --now ai.awna.radio.service') start ;;
    '--user restart ai.awna.radio.service') stop; start ;;
    '--user disable --now ai.awna.radio.service') stop ;;
    *) exit 64 ;;
esac
"##;

#[cfg(target_os = "macos")]
const SERVICE_MANAGER: (&str, &str, &str, &str) = (
    "launchctl",
    "RADIO_LAUNCHCTL",
    "RADIO_SYSTEMCTL",
    "radio: HOME is not this account's own, so no real launch agent is loaded from it; set RADIO_LAUNCHCTL to a stand-in\n",
);
#[cfg(target_os = "linux")]
const SERVICE_MANAGER: (&str, &str, &str, &str) = (
    "systemctl",
    "RADIO_SYSTEMCTL",
    "RADIO_LAUNCHCTL",
    "radio: HOME is not this account's own, so no real user unit is started from it; set RADIO_SYSTEMCTL to a stand-in\n",
);

fn changes_service(line: &str) -> bool {
    #[cfg(target_os = "macos")]
    let verbs = ["bootout ", "bootstrap "];
    #[cfg(target_os = "linux")]
    let verbs = ["--user disable ", "--user enable "];
    verbs.iter().any(|verb| line.starts_with(verb))
}

struct Fixture {
    home: PathBuf,
    old: RefCell<Option<PathBuf>>,
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let home = PathBuf::from(format!(
            "/tmp/rd-inst-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&home).unwrap();
        let fixture = Self {
            home,
            old: RefCell::new(None),
        };
        #[cfg(target_os = "macos")]
        fixture.script(SERVICE_MANAGER.0, LAUNCHCTL);
        #[cfg(target_os = "linux")]
        fixture.script(SERVICE_MANAGER.0, SYSTEMCTL);
        fixture.script("handler", "#!/bin/sh\nexit 0\n");
        fixture
    }

    fn script(&self, name: &str, text: &str) {
        let path = self.home.join(name);
        fs::write(&path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_radio"));
        command
            .env("HOME", &self.home)
            .env(SERVICE_MANAGER.1, self.home.join(SERVICE_MANAGER.0))
            .env_remove(SERVICE_MANAGER.2)
            .env_remove("FAKE_BOOTSTRAP_FAILS");
        command
    }

    fn install_command(&self, app: &str) -> Command {
        let mut command = self.command();
        command
            .args([
                "install",
                "--app",
                app,
                "--app-version",
                "2.1.0",
                "--handler",
            ])
            .arg(self.home.join("handler"));
        command
    }

    fn install(&self, app: &str) -> Output {
        output(self.install_command(app))
    }

    fn run(&self, args: &[&str]) -> Output {
        let mut command = self.command();
        command.args(args);
        output(command)
    }

    fn state(&self) -> PathBuf {
        self.home.join(".local/state/radio")
    }

    fn agent(&self) -> PathBuf {
        #[cfg(target_os = "macos")]
        let path = "Library/LaunchAgents/ai.awna.radio.plist";
        #[cfg(target_os = "linux")]
        let path = ".config/systemd/user/ai.awna.radio.service";
        self.home.join(path)
    }

    fn service_log(&self) -> PathBuf {
        self.home.join("service.log")
    }

    fn hello(&self) {
        let answer = request(&socket_path(&self.home), &Request::Hello {}).unwrap();
        assert!(answer.ok);
        assert_eq!(answer.radio.as_deref(), Some(VERSION));
    }

    fn pid(&self) -> Option<i32> {
        fs::read_to_string(self.home.join("radio.pid"))
            .ok()?
            .trim()
            .parse::<i32>()
            .ok()
            .filter(|pid| *pid > 1)
    }

    fn old_store(&self) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "rd-old-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        *self.old.borrow_mut() = Some(dir.clone());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.join("rooms.db");
        sql(&path, "CREATE TABLE schema_version (version INTEGER); INSERT INTO schema_version VALUES (2);
            CREATE TABLE rooms (id TEXT, home TEXT, title TEXT, created REAL);
            INSERT INTO rooms VALUES ('porch','node-a','Porch',1);
            CREATE TABLE messages (room TEXT, seq INTEGER, author_host TEXT, author_kind TEXT, author TEXT, body TEXT, sent_at REAL, delivered_at REAL, kind TEXT);
            INSERT INTO messages VALUES ('porch',1,'node-a','human','Wren','hello',2,NULL,'post');
            INSERT INTO messages VALUES ('porch',2,'node-a','human','Wren','welcome',3,NULL,'post');
            CREATE TABLE room_status (room TEXT, key TEXT, line TEXT, set_by_kind TEXT, set_by TEXT, set_at REAL, expires_at REAL);");
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(pid) = self.pid() {
            // SAFETY: pid is a positive process id recorded by our stand-in.
            unsafe { libc::kill(pid, libc::SIGKILL) };
            let start = Instant::now();
            while live(pid) && start.elapsed() < Duration::from_secs(1) {
                thread::sleep(Duration::from_millis(10));
            }
        }
        let _ = fs::remove_dir_all(&self.home);
        if let Some(old) = self.old.get_mut().take() {
            let _ = fs::remove_dir_all(old);
        }
    }
}

fn live(pid: i32) -> bool {
    // SAFETY: signal zero only checks the positive process id's existence.
    unsafe { libc::kill(pid, 0) == 0 }
}

fn output(mut command: Command) -> Output {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() >= Duration::from_secs(18) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("radio command exceeded 18 seconds");
        }
        thread::sleep(Duration::from_millis(10));
    }
    child.wait_with_output().unwrap()
}

fn sql(path: &Path, text: &str) {
    rusqlite::Connection::open(path)
        .unwrap()
        .execute_batch(text)
        .unwrap();
}

fn assert_output(output: &Output, code: i32, stdout: &str, stderr: &str) {
    assert_eq!(
        output.status.code(),
        Some(code),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, stdout.as_bytes());
    assert_eq!(output.stderr, stderr.as_bytes());
}

#[test]
fn install_status_and_uninstall_by_two_apps() {
    let f = Fixture::new();
    assert_output(
        &f.install("gardenapp"),
        0,
        &format!("radio {VERSION} installed for gardenapp\n"),
        "",
    );
    #[cfg(target_os = "macos")]
    assert!(
        Command::new("/usr/bin/plutil")
            .arg("-lint")
            .arg(f.agent())
            .status()
            .unwrap()
            .success()
    );
    #[cfg(target_os = "linux")]
    assert!(!f.home.join(".config/awna/services.d").exists());
    #[cfg(target_os = "linux")]
    assert!(fs::read_to_string(f.agent()).unwrap().lines().any(|line| {
        line == format!(
            "ExecStart={} serve",
            f.home
                .join(format!(".local/libexec/radio/{VERSION}/radio"))
                .display()
        )
    }));
    assert_eq!(
        fs::read(f.home.join(format!(".local/libexec/radio/{VERSION}/radio"))).unwrap(),
        fs::read(env!("CARGO_BIN_EXE_radio")).unwrap()
    );
    let status = f.run(&["status"]);
    assert_eq!(status.status.code(), Some(0));
    assert!(status.stderr.is_empty());
    let status = String::from_utf8(status.stdout).unwrap();
    let lines: Vec<_> = status.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[0].starts_with(&format!("radio {VERSION}, installed by gardenapp at ")));
    assert_eq!(lines[1], "clients: gardenapp 2.1.0");
    assert_eq!(lines[2], format!("socket: answers, radio {VERSION}"));
    f.hello();
    let calls = fs::read_to_string(f.service_log()).unwrap();
    let restarts = |text: &str| text.lines().filter(|line| changes_service(line)).count();
    assert_output(
        &f.install("kiteapp"),
        0,
        &format!("radio {VERSION} is already installed; kiteapp is now a client\n"),
        "",
    );
    assert_eq!(
        restarts(&calls),
        restarts(&fs::read_to_string(f.service_log()).unwrap())
    );
    assert_output(
        &f.run(&["uninstall", "--app", "gardenapp"]),
        0,
        "gardenapp removed; radio stays for the other clients\n",
        "",
    );
    f.hello();
    let pid = f.pid().unwrap();
    assert_output(
        &f.run(&["uninstall", "--app", "kiteapp"]),
        0,
        "kiteapp removed; it was the last client, so radio was removed (rooms and other data are kept in ~/.local/state/radio)\n",
        "",
    );
    assert!(!live(pid));
    assert!(request(&socket_path(&f.home), &Request::Hello {}).is_err());
    assert!(!f.agent().exists());
    assert!(!f.home.join(".local/libexec/radio").exists());
    assert!(f.state().join("rooms.db").exists());
    assert!(f.state().join("radio.log").exists());
    for name in ["radio.sock", "radio.sock.lock", "install.lock"] {
        assert!(!f.state().join(name).exists(), "{name} remains");
    }
    let files = || {
        let mut files: Vec<_> = fs::read_dir(f.state())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        files.sort();
        files
    };
    let after_uninstall = files();
    assert_output(
        &f.run(&["status"]),
        1,
        "radio: not installed\nclients: none\nsocket: no answer\n",
        "",
    );
    assert_eq!(files(), after_uninstall);
    assert_output(
        &f.run(&["uninstall", "--app", "kiteapp"]),
        0,
        "kiteapp was not a client\n",
        "",
    );
    assert_eq!(files(), after_uninstall);
}

#[test]
fn restart_restarts_the_installed_radio() {
    let f = Fixture::new();
    assert_output(
        &f.run(&["restart"]),
        1,
        "",
        "radio: Radio is not installed\n",
    );
    assert!(!f.state().exists());
    f.install("gardenapp");
    f.hello();
    let pid = f.pid().unwrap();
    assert_output(
        &f.run(&["restart"]),
        0,
        &format!("Radio restarted (version {VERSION})\n"),
        "",
    );
    assert!(!live(pid));
    assert_ne!(f.pid(), Some(pid));
    f.hello();
    // SAFETY: geteuid has no arguments or memory preconditions.
    let uid = unsafe { libc::geteuid() };
    #[cfg(target_os = "macos")]
    let restart = format!("kickstart -k gui/{uid}/ai.awna.radio");
    #[cfg(target_os = "linux")]
    let restart = {
        let _ = uid;
        "--user restart ai.awna.radio.service".to_owned()
    };
    let calls = fs::read_to_string(f.service_log()).unwrap();
    assert_eq!(calls.lines().filter(|line| *line == restart).count(), 1);
    assert!(
        calls
            .lines()
            .last()
            .is_some_and(|line| !changes_service(line))
    );
}

#[test]
fn install_imports_an_older_rooms_store() {
    let f = Fixture::new();
    let source = f.old_store();
    let mut command = f.install_command("gardenapp");
    command.arg("--rooms").arg(&source);
    assert_output(
        &output(command),
        0,
        &format!(
            "radio {VERSION} installed for gardenapp\nrooms imported: 1 added, 0 merged, 2 messages, 0 status lines, 0 skipped\n"
        ),
        "",
    );
    let messages = request(
        &socket_path(&f.home),
        &Request::Read {
            networks: false,
            room: "porch".into(),
            since: None,
            limit: None,
            reader: None,
        },
    )
    .unwrap()
    .messages
    .unwrap();
    assert_eq!(
        messages
            .iter()
            .map(|message| message.body.as_str())
            .collect::<Vec<_>>(),
        ["hello", "welcome"]
    );
    let mut command = f.install_command("kiteapp");
    command.arg("--rooms").arg(&source);
    assert_output(
        &output(command),
        0,
        &format!(
            "radio {VERSION} is already installed; kiteapp is now a client\nrooms: that store was imported before\n"
        ),
        "",
    );
    let invalid = source.with_file_name("new.db");
    sql(
        &invalid,
        "CREATE TABLE schema_version (version INTEGER); INSERT INTO schema_version VALUES (3);",
    );
    let mut command = f.install_command("kiteapp");
    command.arg("--rooms").arg(invalid);
    assert_output(
        &output(command),
        4,
        &format!("radio {VERSION} is already installed; kiteapp is now a client\n"),
        "radio: installed, but the rooms were not imported: the store to import is not a version this build can import\n",
    );
    f.hello();
}

#[test]
fn install_refuses_an_older_store_under_the_tmp_home() {
    let f = Fixture::new();
    let source = f.old_store();
    let dir = f.home.join("old");
    fs::create_dir(&dir).unwrap();
    let unsafe_source = dir.join("rooms.db");
    fs::copy(source, &unsafe_source).unwrap();
    let mut command = f.install_command("gardenapp");
    command.arg("--rooms").arg(unsafe_source);
    assert_output(
        &output(command),
        4,
        &format!("radio {VERSION} installed for gardenapp\n"),
        "radio: installed, but the rooms were not imported: the store to import can be changed by another user\n",
    );
}

#[test]
fn a_failed_first_start_installs_nothing() {
    let f = Fixture::new();
    let mut command = f.install_command("gardenapp");
    command.env("FAKE_BOOTSTRAP_FAILS", "1");
    assert_output(
        &output(command),
        1,
        "",
        "radio: Radio did not start, so nothing is installed\n",
    );
    assert!(!f.agent().exists());
    assert!(!f.state().join("install.json").exists());
    assert!(
        !f.home
            .join(format!(".local/libexec/radio/{VERSION}"))
            .exists()
    );
    assert!(!f.state().join("clients/gardenapp.json").exists());
}

#[test]
fn usage_errors_print_only_usage() {
    let f = Fixture::new();
    let valid = vec![
        "install",
        "--app",
        "gardenapp",
        "--app-version",
        "2.1.0",
        "--handler",
        "/unused",
    ];
    let mut cases = vec![
        vec![],
        vec!["serve", "--name"],
        vec!["serve", "--other", "garden"],
        vec!["serve", "--name", "bad/name"],
        vec!["serve", "--name", ""],
        vec!["serve", "--name", "garden", "extra"],
        vec!["install"],
        vec!["install", "--app", "gardenapp", "--app-version", "2.1.0"],
        vec!["install", "--app", "--handler"],
        vec!["uninstall"],
        vec!["uninstall", "--app"],
        vec!["uninstall", "--app", "--other"],
        vec!["uninstall", "--app", "gardenapp", "--app", "kiteapp"],
        vec!["uninstall", "--app", "gardenapp", "extra"],
        vec!["uninstall", "--other", "gardenapp"],
        vec!["status", "extra"],
        vec!["restart", "extra"],
        vec!["restart", "--app", "gardenapp"],
    ];
    for flag in [
        "--app",
        "--app-version",
        "--handler",
        "--rooms",
        "--unknown",
    ] {
        let mut args = valid.clone();
        if flag == "--rooms" {
            args.extend([flag, "/old.db"]);
        }
        args.extend([flag, "value"]);
        cases.push(args);
        let mut args = valid.clone();
        args.push(flag);
        cases.push(args);
    }
    let mut stray = valid;
    stray.push("extra");
    cases.push(stray);
    for args in cases {
        assert_output(&f.run(&args), 2, "", USAGE);
    }
}

#[test]
#[cfg(target_os = "macos")]
fn services_manifest_follows_the_last_client() {
    let f = Fixture::new();
    let folder = f.home.join(".config/awna/services.d");
    let manifest = folder.join("radio.toml");
    let expected = "# Written by Radio's installer. The last app's uninstall removes it.\nproduct = \"Radio\"\n\n[[service]]\nid = \"radio\"\nname = \"Radio\"\nlabel = \"ai.awna.radio\"\nlogs = [\"~/.local/state/radio/radio.log\"]\n";
    assert_output(
        &f.install("gardenapp"),
        0,
        &format!("radio {VERSION} installed for gardenapp\n"),
        "",
    );
    assert!(manifest.is_file());
    assert_eq!(fs::read_to_string(&manifest).unwrap(), expected);
    assert_eq!(
        fs::metadata(&manifest).unwrap().permissions().mode() & 0o777,
        0o644
    );
    fs::remove_file(&manifest).unwrap();
    assert_output(
        &f.install("kiteapp"),
        0,
        &format!("radio {VERSION} is already installed; kiteapp is now a client\n"),
        "",
    );
    assert_eq!(fs::read_to_string(&manifest).unwrap(), expected);
    fs::write(folder.join("other.toml"), b"keep").unwrap();
    assert!(f.run(&["uninstall", "--app", "gardenapp"]).status.success());
    assert!(manifest.is_file());
    assert!(f.run(&["uninstall", "--app", "kiteapp"]).status.success());
    assert!(!manifest.exists());
    assert_eq!(fs::read(folder.join("other.toml")).unwrap(), b"keep");
    assert!(folder.is_dir());
}

#[test]
#[cfg(target_os = "macos")]
fn services_manifest_refuses_a_folder_file() {
    let f = Fixture::new();
    let folder = f.home.join(".config/awna/services.d");
    fs::create_dir_all(folder.parent().unwrap()).unwrap();
    fs::write(folder, b"keep").unwrap();
    assert_output(
        &f.install("gardenapp"),
        1,
        "",
        "radio: the install files could not be written\n",
    );
    assert!(
        !f.home
            .join("Library/LaunchAgents/ai.awna.radio.plist")
            .exists()
    );
    assert!(
        !f.home
            .join(".local/state/radio/clients/gardenapp.json")
            .exists()
    );
}

#[test]
fn argument_refusals_exit_2() {
    for (case, phrase) in [
        (0, "the handler is not an absolute path"),
        (1, "the handler can be changed by another user"),
        (2, "not an app name"),
        (3, "not an app name"),
    ] {
        let f = Fixture::new();
        let mut command = f.command();
        let app = match case {
            2 => ".x",
            3 => "Garden",
            _ => "gardenapp",
        };
        let handler = if case == 0 {
            PathBuf::from("handler")
        } else {
            f.home.join("handler")
        };
        if case == 1 {
            fs::set_permissions(&handler, fs::Permissions::from_mode(0o720)).unwrap();
        }
        command
            .args([
                "install",
                "--app",
                app,
                "--app-version",
                "2.1.0",
                "--handler",
            ])
            .arg(handler);
        assert_output(&output(command), 2, "", &format!("radio: {phrase}\n"));
        assert!(!f.home.join("Library").exists());
        assert!(!f.home.join(".local/libexec").exists());
        if f.state().exists() {
            assert!(fs::read_dir(f.state()).unwrap().next().is_none());
        }
    }
}

#[test]
fn a_temp_home_without_a_stand_in_never_reaches_launchctl() {
    let f = Fixture::new();
    let mut command = f.install_command("gardenapp");
    command.env_remove(SERVICE_MANAGER.1);
    assert_output(&output(command), 1, "", SERVICE_MANAGER.3);
    assert!(!f.state().exists());
    assert!(!f.service_log().exists());
}

#[test]
fn stand_in_paths_must_be_absolute_and_differ_from_the_system_manager() {
    let f = Fixture::new();
    #[cfg(target_os = "macos")]
    let system = "/bin/launchctl";
    #[cfg(target_os = "linux")]
    let system = "/usr/bin/systemctl";
    let alias = f.home.join("system-manager");
    let mut cases = vec![
        (
            Path::new("relative-manager"),
            "radio: The stand-in path must be absolute\n",
        ),
        (
            Path::new(system),
            "radio: The stand-in must differ from the system service manager\n",
        ),
    ];
    if Path::new(system).exists() {
        std::os::unix::fs::symlink(system, &alias).unwrap();
        cases.push((
            alias.as_path(),
            "radio: The stand-in must differ from the system service manager\n",
        ));
    } else {
        eprintln!("skipped symlink-to-system-manager case: {system} does not exist");
    }
    for (stand_in, answer) in cases {
        let mut command = f.install_command("gardenapp");
        command.env(SERVICE_MANAGER.1, stand_in);
        assert_output(&output(command), 1, "", answer);
        assert!(!f.state().exists());
        assert!(!f.service_log().exists());
    }
}

#[test]
fn status_never_resolves_or_runs_launchctl() {
    let f = Fixture::new();
    for fake in [false, true] {
        let mut command = f.command();
        command.arg("status");
        if fake {
            command.env(SERVICE_MANAGER.1, f.home.join("missing-service-manager"));
        } else {
            command.env_remove(SERVICE_MANAGER.1);
        }
        assert_output(
            &output(command),
            1,
            "radio: not installed\nclients: none\nsocket: no answer\n",
            "",
        );
    }
    assert!(!f.state().exists());
    assert!(!f.service_log().exists());
}

#[test]
fn a_turned_off_install_prints_the_usual_line_and_explanation() {
    let f = Fixture::new();
    fs::write(f.home.join("turned-off"), b"").unwrap();
    let off = "radio is turned off on this computer, so it was not started or upgraded\n";
    assert_output(
        &f.install("kiteapp"),
        0,
        &format!("radio {VERSION} installed for kiteapp\n{off}"),
        "",
    );
    assert_output(
        &f.install("gardenapp"),
        0,
        &format!("radio {VERSION} is already installed; gardenapp is now a client\n{off}"),
        "",
    );
    assert!(f.pid().is_none());
    assert!(!f.agent().exists());
    assert!(f.state().join("clients/gardenapp.json").is_file());
    assert!(
        !fs::read_to_string(f.service_log())
            .unwrap()
            .lines()
            .any(changes_service)
    );
}
