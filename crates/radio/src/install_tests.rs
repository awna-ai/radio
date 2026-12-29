use super::*;
use crate::log::utc;
use awna_launch::{
    Launchctl, Manager, ManagerError, ResolveError, State as ServiceState, Systemctl,
};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStringExt,
            fs::{MetadataExt, PermissionsExt, symlink},
            net::UnixListener,
        },
    },
    sync::{
        Arc, Barrier, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    thread,
    time::Instant,
};

type BootstrapCallback = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct State {
    loaded: Option<PathBuf>,
    service_state: Option<Result<ServiceState, ManagerError>>,
    disabled: Option<Result<bool, ManagerError>>,
    on_bootstrap: BTreeMap<String, BootstrapCallback>,
    calls: Vec<Vec<String>>,
    fail_bootstrap: BTreeSet<String>,
    never_answers: BTreeSet<String>,
    quiet_until_kickstart: bool,
    stale: bool,
    quiet_calls: usize,
    no_gui: bool,
    delay: bool,
    bootstrap_attempts: usize,
    fail_attempts: usize,
    stuck: bool,
    failed_kickstart: bool,
    pid_after_restart: Option<u32>,
    unknown_pid_after_restart: bool,
    unload_on_second_state: bool,
    state_reads: usize,
}

#[derive(Clone, Default)]
struct Fake {
    state: Arc<Mutex<State>>,
    in_flight: Arc<AtomicUsize>,
}

fn binary_version(binary: &Path) -> String {
    binary
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .into()
}

impl Fake {
    fn record(&self, call: &[&str]) {
        assert_eq!(
            self.in_flight.load(Ordering::SeqCst),
            0,
            "a manager call overlapped load"
        );
        self.state
            .lock()
            .unwrap()
            .calls
            .push(call.iter().map(|s| s.to_string()).collect());
    }
}

impl Manager for Fake {
    fn uid(&self) -> u32 {
        uid()
    }
    fn platform(&self) -> awna_launch::Platform {
        awna_launch::Platform::MacOs
    }
    fn session_ok(&self) -> Result<bool, ManagerError> {
        self.state
            .lock()
            .unwrap()
            .calls
            .push(vec!["session_ok".into()]);
        Ok(!self.state.lock().unwrap().no_gui)
    }
    fn state(&self, label: &str) -> Result<ServiceState, ManagerError> {
        self.record(&["state", label]);
        let mut state = self.state.lock().unwrap();
        state.state_reads += 1;
        if state.unload_on_second_state && state.state_reads == 2 {
            state.loaded = None;
        }
        if let Some(result) = &state.service_state {
            return result.clone();
        }
        Ok(if state.loaded.is_some() {
            ServiceState::Running { pid: None }
        } else {
            ServiceState::NotLoaded
        })
    }
    fn disabled(&self, label: &str) -> Result<bool, ManagerError> {
        self.record(&["disabled", label]);
        self.state
            .lock()
            .unwrap()
            .disabled
            .clone()
            .unwrap_or(Ok(false))
    }
    fn unload(&self, label: &str) -> Result<bool, ManagerError> {
        self.record(&["unload", label]);
        let mut state = self.state.lock().unwrap();
        if !state.stuck {
            state.loaded = None;
        }
        Ok(true)
    }
    fn restart(&self, label: &str) -> Result<bool, ManagerError> {
        self.record(&["restart", label]);
        let mut state = self.state.lock().unwrap();
        state.quiet_until_kickstart = false;
        if let Some(pid) = state.pid_after_restart {
            state.service_state = Some(Ok(ServiceState::Running { pid: Some(pid) }));
        }
        if state.unknown_pid_after_restart {
            state.service_state = Some(Ok(ServiceState::Running { pid: None }));
        }
        Ok(state.loaded.is_some() && !state.failed_kickstart)
    }
    fn load(&self, path: &Path) -> Result<bool, ManagerError> {
        self.record(&["load", path.to_str().unwrap()]);
        let mut state = self.state.lock().unwrap();
        let text = fs::read_to_string(path).unwrap();
        let text = if text.starts_with("[Unit]\n") {
            let binary = text
                .lines()
                .find_map(|line| line.strip_prefix("ExecStart="))
                .unwrap()
                .strip_suffix(" serve")
                .unwrap();
            let log = text
                .lines()
                .find_map(|line| line.strip_prefix("StandardOutput=append:"))
                .unwrap();
            agent_text(Path::new(binary), Path::new(log), Platform::Launchd).unwrap()
        } else {
            text
        };
        let escaped = text
            .split("<array>")
            .nth(1)
            .unwrap()
            .split("<string>")
            .nth(1)
            .unwrap()
            .split("</string>")
            .next()
            .unwrap();
        let binary = PathBuf::from(
            escaped
                .replace("&apos;", "'")
                .replace("&quot;", "\"")
                .replace("&gt;", ">")
                .replace("&lt;", "<")
                .replace("&amp;", "&"),
        );
        let log = text
            .split("<key>StandardOutPath</key>")
            .nth(1)
            .unwrap()
            .split("<string>")
            .nth(1)
            .unwrap()
            .split("</string>")
            .next()
            .unwrap()
            .replace("&apos;", "'")
            .replace("&quot;", "\"")
            .replace("&gt;", ">")
            .replace("&lt;", "<")
            .replace("&amp;", "&");
        assert_eq!(
            mode(Path::new(&log)),
            0o600,
            "the private log must exist before bootstrap"
        );
        state.bootstrap_attempts += 1;
        if state.fail_bootstrap.contains(&binary_version(&binary))
            || state.bootstrap_attempts <= state.fail_attempts
        {
            return Ok(false);
        }
        let callback = state.on_bootstrap.get(&binary_version(&binary)).cloned();
        let delay = state.delay;
        drop(state);
        assert_eq!(self.in_flight.fetch_add(1, Ordering::SeqCst), 0);
        if delay {
            thread::sleep(Duration::from_millis(50));
        }
        if let Some(callback) = callback {
            callback();
        }
        self.state.lock().unwrap().loaded = Some(binary);
        assert_eq!(self.in_flight.fetch_sub(1, Ordering::SeqCst), 1);
        Ok(true)
    }
}

impl Probe for Fake {
    fn hello(&self, _socket: &Path) -> Option<String> {
        let mut state = self.state.lock().unwrap();
        if state.quiet_calls > 0 {
            state.quiet_calls -= 1;
            return None;
        }
        if state.quiet_until_kickstart {
            return None;
        }
        let version = binary_version(state.loaded.as_ref()?);
        if state.stale {
            return Some("1.0.0".into());
        }
        (!state.never_answers.contains(&version)).then_some(version)
    }
}

struct Fixture {
    home: PathBuf,
    fake: Fake,
    hello_wait: Duration,
    hello_poll: Duration,
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let home = std::env::temp_dir().join(format!(
            "ri-{}-{}&",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&home).unwrap();
        let handler = home.join("handler");
        fs::write(&handler, b"handler").unwrap();
        fs::set_permissions(handler, fs::Permissions::from_mode(0o700)).unwrap();
        Self {
            home,
            fake: Fake::default(),
            hello_wait: Duration::from_millis(12),
            hello_poll: Duration::from_millis(1),
        }
    }

    fn with_hello_wait(mut self, wait: Duration, poll: Duration) -> Self {
        self.hello_wait = wait;
        self.hello_poll = poll;
        self
    }

    fn paths(&self) -> Paths {
        Paths::for_platform(&self.home, Platform::Launchd).unwrap()
    }

    fn installer(&self, version: &str) -> Installer<'_> {
        let source = self.home.join(format!("source-{version}"));
        fs::write(&source, format!("radio {version}")).unwrap();
        Installer {
            paths: self.paths(),
            manager: &self.fake,
            probe: &self.fake,
            timing: Timing {
                lock_wait: Duration::from_secs(2),
                lock_poll: Duration::from_millis(1),
                hello_wait: self.hello_wait,
                hello_poll: self.hello_poll,
                bootout_checks: 3,
                bootout_pause: Duration::from_millis(1),
                bootstrap_tries: 3,
                bootstrap_pause: Duration::from_millis(1),
            },
            version: version.into(),
            source,
            uid: uid(),
        }
    }

    fn args(&self, app: &str) -> InstallArgs {
        InstallArgs {
            app: app.into(),
            app_version: "1.0.0".into(),
            handler: self.home.join("handler"),
            rooms: None,
        }
    }

    fn install(&self, version: &str, app: &str) -> InstallOutcome {
        self.installer(version)
            .install(&self.args(app), 1794452827)
            .unwrap()
    }

    fn last_log_line(&self) -> String {
        fs::read_to_string(self.paths().log)
            .unwrap()
            .lines()
            .last()
            .unwrap_or("")
            .split_once(' ')
            .map_or("", |(_, event)| event)
            .to_owned()
    }

    fn record(&self) -> Value {
        serde_json::from_slice(&fs::read(self.paths().record).unwrap()).unwrap()
    }

    fn calls(&self) -> Vec<Vec<String>> {
        self.fake.state.lock().unwrap().calls.clone()
    }

    fn clear_calls(&self) {
        self.fake.state.lock().unwrap().calls.clear();
    }

    fn fail(&self, versions: &[&str]) {
        self.fake.state.lock().unwrap().fail_bootstrap =
            versions.iter().map(|s| s.to_string()).collect();
    }

    fn quiet(&self, versions: &[&str]) {
        self.fake.state.lock().unwrap().never_answers =
            versions.iter().map(|s| s.to_string()).collect();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.home);
    }
}

fn uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().mode() & 0o777
}

fn error(result: Result<InstallOutcome, Failure>, code: i32, phrase: &str) {
    assert_eq!(
        result.unwrap_err(),
        Failure {
            code,
            message: phrase.into()
        }
    );
}

fn assert_installed(f: &Fixture, version: &str) {
    assert_eq!(f.record()["version"], version);
    assert_eq!(
        f.fake.state.lock().unwrap().loaded,
        Some(f.paths().binary(version))
    );
}

#[test]
fn two_installs_at_once_queue() {
    let f = Fixture::new();
    f.fake.state.lock().unwrap().delay = true;
    let barrier = Barrier::new(2);
    thread::scope(|scope| {
        let a = scope.spawn(|| {
            let installer = f.installer("1.0.0");
            barrier.wait();
            installer.install(&f.args("gardenapp"), 1)
        });
        let b = scope.spawn(|| {
            let installer = f.installer("2.0.0");
            barrier.wait();
            installer.install(&f.args("kiteapp"), 2)
        });
        assert!(a.join().unwrap().is_ok());
        assert!(b.join().unwrap().is_ok());
    });
    assert_installed(&f, "2.0.0");
    let previous = f.record()["previous"]["version"]
        .as_str()
        .map(str::to_owned);
    let versions: BTreeSet<_> = fs::read_dir(f.paths().binaries)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    let expected: BTreeSet<_> = previous.into_iter().chain(["2.0.0".into()]).collect();
    assert_eq!(versions, expected);
    assert!(f.paths().clients.join("gardenapp.json").is_file());
    assert!(f.paths().clients.join("kiteapp.json").is_file());
}

#[test]
fn names_file_tracks_removed_and_replaced_paths() {
    let f = Fixture::new();
    let path = f.home.join("named-file");
    let file = fs::File::create(&path).unwrap();
    assert!(names_file(&path, &file).unwrap());
    fs::remove_file(&path).unwrap();
    assert!(!names_file(&path, &file).unwrap());
    let _replacement = fs::File::create(&path).unwrap();
    assert!(!names_file(&path, &file).unwrap());
}

#[test]
fn a_waiting_installer_never_locks_a_removed_file() {
    let f = Fixture::new();
    let p = f.paths();
    let mut timing = f.installer("1.0.0").timing;
    timing.lock_wait = Duration::from_secs(2);
    timing.lock_poll = Duration::from_millis(10);
    let first = lock(&p, timing).unwrap();
    let waiting_paths = p.clone();
    let waiting = thread::spawn(move || lock(&waiting_paths, timing));
    thread::sleep(Duration::from_millis(100));
    fs::remove_file(&p.lock).unwrap();
    let replacement = fs::File::create(&p.lock).unwrap();
    // SAFETY: replacement is live; flock has no pointer preconditions.
    assert_eq!(
        unsafe { libc::flock(replacement.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    thread::sleep(Duration::from_millis(100));
    drop(first);
    assert_eq!(
        waiting.join().unwrap().unwrap_err(),
        Failure::new(1, "another install did not finish in time")
    );
}

#[test]
fn a_finished_install_lets_go_of_its_lock_while_a_child_still_has_the_file() {
    let f = Fixture::new();
    let mut timing = f.installer("1.0.0").timing;
    timing.lock_wait = Duration::from_millis(10);
    let first = lock(&f.paths(), timing).unwrap();
    let mut child = first.child_with_a_copy();
    let busy = Failure::new(1, "another install did not finish in time");
    assert_eq!(lock(&f.paths(), timing).err().unwrap(), busy);
    drop(first);
    drop(lock(&f.paths(), timing).unwrap());
    assert!(child.try_wait().unwrap().is_none());
    drop(child.stdin.take());
    child.wait().unwrap();
}

#[test]
fn a_held_lock_times_out_after_only_the_gui_check() {
    let f = Fixture::new();
    radio_rooms::private_dir(&f.paths().state, true).unwrap();
    let lock = fs::File::create(f.paths().lock).unwrap();
    assert_eq!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    let mut i = f.installer("1.0.0");
    i.timing.lock_wait = Duration::from_millis(10);
    let start = Instant::now();
    error(
        i.install(&f.args("gardenapp"), 1),
        1,
        "another install did not finish in time",
    );
    assert!(start.elapsed() >= i.timing.lock_wait);
    assert_eq!(f.calls(), vec![vec!["session_ok".to_owned()]]);
}

#[test]
fn an_older_build_never_replaces_a_newer_one() {
    let f = Fixture::new();
    f.install("2.0.0", "kiteapp");
    let record = fs::read(f.paths().record).unwrap();
    let agent = fs::read(f.paths().agent).unwrap();
    f.clear_calls();
    assert_eq!(
        f.install("1.0.0", "gardenapp").installed,
        Installed::Kept {
            installed: "2.0.0".into()
        }
    );
    assert_eq!(fs::read(f.paths().record).unwrap(), record);
    assert_eq!(fs::read(f.paths().agent).unwrap(), agent);
    assert!(!f.paths().binary("1.0.0").exists());
    assert!(
        f.calls()
            .iter()
            .all(|c| matches!(c[0].as_str(), "session_ok" | "state"))
    );
    assert!(f.paths().clients.join("gardenapp.json").is_file());
    assert_eq!(
        f.last_log_line(),
        "install kept installed=\"2.0.0\" app=\"gardenapp\""
    );
}

fn rollback_case(bootstrap: bool, quiet: bool, rollback_fails: bool) {
    let f = Fixture::new();
    f.install("1.0.0", "gardenapp");
    let record = fs::read(f.paths().record).unwrap();
    if bootstrap {
        f.fail(if rollback_fails {
            &["1.0.0", "2.0.0"]
        } else {
            &["2.0.0"]
        });
    }
    if quiet {
        f.quiet(&["2.0.0"]);
    }
    error(
        f.installer("2.0.0").install(&f.args("kiteapp"), 2),
        1,
        if rollback_fails {
            "the upgrade failed, and the version before it did not start again"
        } else {
            "the upgrade failed; the version before it is running again"
        },
    );
    assert_eq!(fs::read(f.paths().record).unwrap(), record);
    assert!(!f.paths().binary("2.0.0").parent().unwrap().exists());
    assert_eq!(
        fs::read_to_string(f.paths().agent).unwrap(),
        agent_text(
            &f.paths().binary("1.0.0"),
            &f.paths().log,
            Platform::Launchd
        )
        .unwrap()
    );
    if !rollback_fails {
        assert_installed(&f, "1.0.0");
    }
    assert!(!f.paths().clients.join("kiteapp.json").exists());
}

#[test]
fn a_failed_bootstrap_rolls_back() {
    rollback_case(true, false, false);
}

#[test]
fn an_upgrade_that_never_answers_rolls_back() {
    rollback_case(false, true, false);
}

#[test]
fn a_rollback_that_fails_says_so() {
    rollback_case(true, false, true);
}

#[test]
fn a_fresh_install_places_writes_and_starts() {
    let f = Fixture::new();
    let out = f.install("1.0.0", "kiteapp");
    assert_eq!(
        out.installed,
        Installed::Fresh {
            version: "1.0.0".into()
        }
    );
    assert!(!out.record_unreadable && !out.binary_changed);
    assert!(out.rooms.is_none());
    let p = f.paths();
    assert_eq!(fs::read(p.binary("1.0.0")).unwrap(), b"radio 1.0.0");
    for path in [
        &p.state,
        &p.clients,
        &p.binaries,
        p.binary("1.0.0").parent().unwrap(),
        &p.binary("1.0.0"),
    ] {
        assert_eq!(mode(path), 0o700);
    }
    for path in [&p.log, &p.lock, &p.record, &p.clients.join("kiteapp.json")] {
        assert_eq!(mode(path), 0o600);
    }
    assert_eq!(mode(&p.agent), 0o644);
    assert_eq!(mode(p.binaries.parent().unwrap()), 0o755);
    let r = f.record();
    assert_eq!(r["installed_by"], "kiteapp");
    assert_eq!(r["at"], 1794452827u64);
    assert!(r["previous"].is_null());
    assert_eq!(r["path"], p.binary("1.0.0").to_str().unwrap());
    assert_eq!(
        r["sha256"],
        "68b85139446bbc77068b32b17fa23c52e1f8bdf45dde33cc6a1aa6564e07e0fa"
    );
    assert_eq!(
        fs::read_to_string(&p.agent).unwrap(),
        agent_text(&p.binary("1.0.0"), &p.log, Platform::Launchd).unwrap()
    );
    let client: Value =
        serde_json::from_slice(&fs::read(p.clients.join("kiteapp.json")).unwrap()).unwrap();
    assert_eq!(
        client,
        json!({"app":"kiteapp","app_version":"1.0.0","handler":fs::canonicalize(f.home.join("handler")).unwrap(),"majors":[1],"at":1794452827u64})
    );
    assert_installed(&f, "1.0.0");
    assert_eq!(
        f.last_log_line(),
        "install installed version=\"1.0.0\" app=\"kiteapp\""
    );
}

#[test]
fn a_fresh_install_that_does_not_start_leaves_nothing() {
    let f = Fixture::new();
    f.fail(&["1.0.0"]);
    error(
        f.installer("1.0.0").install(&f.args("kiteapp"), 1),
        1,
        "Radio did not start, so nothing is installed",
    );
    let p = f.paths();
    assert_eq!(
        f.last_log_line(),
        "install failed app=\"kiteapp\" error=\"Radio did not start, so nothing is installed\" code=1"
    );
    assert!(!p.record.exists());
    assert!(!p.agent.exists());
    assert!(!p.binary("1.0.0").parent().unwrap().exists());
    assert!(!p.clients.join("kiteapp.json").exists());
    assert!(f.fake.state.lock().unwrap().loaded.is_none());
}

#[test]
fn an_upgrade_keeps_one_previous_version() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    let p = f.paths();
    fs::create_dir(p.binaries.join("notes")).unwrap();
    symlink(f.home.join("handler"), p.binaries.join("9.0.0")).unwrap();
    f.install("2.0.0", "kiteapp");
    assert_eq!(
        f.last_log_line(),
        "install upgraded from=\"1.0.0\" to=\"2.0.0\" app=\"kiteapp\""
    );
    assert_eq!(
        f.install("3.0.0", "kiteapp").installed,
        Installed::Upgraded {
            from: "2.0.0".into(),
            to: "3.0.0".into()
        }
    );
    assert_eq!(f.record()["previous"]["version"], "2.0.0");
    assert!(!p.binary("1.0.0").parent().unwrap().exists());
    assert!(p.binary("2.0.0").exists());
    assert!(p.binary("3.0.0").exists());
    assert!(p.binaries.join("notes").is_dir());
    assert!(
        fs::symlink_metadata(p.binaries.join("9.0.0"))
            .unwrap()
            .is_symlink()
    );
}

#[test]
fn a_quiet_daemon_is_kickstarted_once() {
    let f = Fixture::new();
    f.install("2.0.0", "kiteapp");
    f.clear_calls();
    f.fake.state.lock().unwrap().quiet_until_kickstart = true;
    f.install("1.0.0", "gardenapp");
    assert_eq!(f.calls().iter().filter(|c| c[0] == "restart").count(), 1);
    assert!(
        f.calls()
            .iter()
            .all(|c| !matches!(c[0].as_str(), "unload" | "load"))
    );
}

#[test]
fn an_idle_loaded_daemon_is_restarted() {
    let f = Fixture::new();
    f.installer("1.2.3").install(&f.args("kiteapp"), 1).unwrap();
    f.clear_calls();
    {
        let mut state = f.fake.state.lock().unwrap();
        state.quiet_until_kickstart = true;
        state.service_state = Some(Ok(ServiceState::Idle));
    }
    f.installer("1.2.3").install(&f.args("kiteapp"), 2).unwrap();
    assert_eq!(
        f.calls(),
        vec![
            vec!["session_ok".to_owned()],
            vec!["disabled".to_owned(), LABEL.to_owned()],
            vec!["state".to_owned(), LABEL.to_owned()],
            vec!["restart".to_owned(), LABEL.to_owned()],
        ]
    );
}

#[test]
fn a_manager_state_error_keeps_the_fixed_quiet_answer() {
    let f = Fixture::new();
    f.installer("1.2.3").install(&f.args("kiteapp"), 1).unwrap();
    f.clear_calls();
    {
        let mut state = f.fake.state.lock().unwrap();
        state.quiet_until_kickstart = true;
        state.service_state = Some(Err(ManagerError::Failed {
            verb: "show",
            code: Some(1),
            stderr: "private manager output".into(),
        }));
    }
    error(
        f.installer("1.2.3").install(&f.args("kiteapp"), 2),
        1,
        QUIET,
    );
    assert_eq!(
        f.calls(),
        vec![
            vec!["session_ok".to_owned()],
            vec!["disabled".to_owned(), LABEL.to_owned()],
            vec!["state".to_owned(), LABEL.to_owned()],
        ]
    );
    let log = fs::read_to_string(f.paths().log).unwrap();
    assert!(!log.contains("private manager output"));
}

#[test]
fn an_unloaded_daemon_is_bootstrapped_again() {
    let f = Fixture::new();
    f.install("2.0.0", "kiteapp");
    f.fake.state.lock().unwrap().loaded = None;
    f.clear_calls();
    fs::remove_file(f.paths().agent).unwrap();
    f.install("1.0.0", "gardenapp");
    assert_installed(&f, "2.0.0");
    assert_eq!(f.calls().iter().filter(|c| c[0] == "load").count(), 1);
}

#[test]
fn a_daemon_that_stays_quiet_fails_without_a_client_record() {
    let f = Fixture::new();
    f.install("2.0.0", "kiteapp");
    f.quiet(&["2.0.0"]);
    error(
        f.installer("1.0.0").install(&f.args("gardenapp"), 2),
        1,
        "the installed Radio does not answer",
    );
    assert!(!f.paths().clients.join("gardenapp.json").exists());
}

#[test]
fn a_changed_or_missing_binary_or_bad_record_reinstalls() {
    for case in 0..8 {
        let f = Fixture::new();
        f.install("1.0.0", "kiteapp");
        let p = f.paths();
        match case {
            0 => fs::write(p.binary("1.0.0"), b"changed").unwrap(),
            1 => fs::remove_file(p.binary("1.0.0")).unwrap(),
            2 => fs::write(&p.record, b"not json").unwrap(),
            3..=5 => {
                let mut r = f.record();
                if case == 3 {
                    r["unknown"] = json!(true);
                } else if case == 4 {
                    r["path"] = json!("/elsewhere/radio");
                } else {
                    r["sha256"] = json!("F".repeat(64));
                }
                fs::write(&p.record, serde_json::to_vec(&r).unwrap()).unwrap();
            }
            6 => {
                fs::remove_file(&p.record).unwrap();
                symlink(f.home.join("handler"), &p.record).unwrap();
            }
            _ => {
                fs::remove_file(p.binary("1.0.0")).unwrap();
                symlink(f.home.join("handler"), p.binary("1.0.0")).unwrap();
            }
        }
        let out = f.install("2.0.0", "gardenapp");
        assert_eq!(
            out.installed,
            Installed::Fresh {
                version: "2.0.0".into()
            }
        );
        assert_eq!(out.binary_changed, matches!(case, 0 | 1 | 7));
        assert_eq!(out.record_unreadable, matches!(case, 2..=6));
        assert_installed(&f, "2.0.0");
        let versions: Vec<_> = fs::read_dir(&p.binaries)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(versions, [OsString::from("2.0.0")]);
    }
}

#[test]
fn a_handler_refusal_does_not_create_a_log() {
    let f = Fixture::new();
    let p = f.paths();
    fs::create_dir_all(&p.state).unwrap();
    assert!(!p.log.exists());
    let args = f.args("kiteapp");
    fs::set_permissions(&args.handler, fs::Permissions::from_mode(0o600)).unwrap();
    error(
        f.installer("1.0.0").install(&args, 1),
        2,
        "the handler is not an executable file",
    );
    assert!(!p.log.exists());
}

#[test]
fn argument_refusals_write_nothing() {
    for name in ["", ".hidden", "a/b", "Garden", &"a".repeat(65)] {
        let f = Fixture::new();
        error(
            f.installer("1.0.0").install(&f.args(name), 1),
            2,
            "not an app name",
        );
        assert!(!f.paths().state.exists());
        assert!(f.calls().is_empty());
    }
    for version in ["", "a/b", "é", &"a".repeat(65)] {
        let f = Fixture::new();
        let mut args = f.args("kiteapp");
        args.app_version = version.into();
        error(f.installer("1.0.0").install(&args, 1), 2, "not a version");
        assert!(!f.paths().state.exists());
    }
    for (case, phrase) in [
        (0, "the handler is not an absolute path"),
        (1, "the handler is not an executable file"),
        (2, "the handler is not an executable file"),
        (3, "the handler can be changed by another user"),
        (4, "the store to import is not an absolute path"),
        (5, "the store to import is Radio's own"),
    ] {
        let f = Fixture::new();
        let mut args = f.args("kiteapp");
        match case {
            0 => args.handler = "handler".into(),
            1 => args.handler = f.home.join("missing"),
            2 => fs::set_permissions(&args.handler, fs::Permissions::from_mode(0o600)).unwrap(),
            3 => fs::set_permissions(&args.handler, fs::Permissions::from_mode(0o720)).unwrap(),
            4 => args.rooms = Some("rooms.db".into()),
            _ => args.rooms = Some(f.paths().rooms),
        }
        error(f.installer("1.0.0").install(&args, 1), 2, phrase);
        assert!(!f.paths().state.exists());
        assert!(f.calls().is_empty());
    }
}

#[test]
fn no_gui_session_writes_nothing() {
    let f = Fixture::new();
    f.fake.state.lock().unwrap().no_gui = true;
    error(
        f.installer("1.0.0").install(&f.args("kiteapp"), 1),
        3,
        "no GUI session for this user",
    );
    assert!(!f.paths().state.exists());
}

#[test]
fn an_invalid_build_version_writes_nothing() {
    let f = Fixture::new();
    error(
        f.installer("1.0.0-preview").install(&f.args("kiteapp"), 1),
        1,
        "this build has no valid version",
    );
    assert!(!f.paths().state.exists());
}

#[test]
fn rooms_import_once_and_failure_keeps_the_install() {
    let f = Fixture::new();
    let source = f.home.join("old.db");
    let sql = "CREATE TABLE schema_version (version INTEGER); INSERT INTO schema_version VALUES (2);
        CREATE TABLE rooms (id TEXT, home TEXT, title TEXT, created REAL); INSERT INTO rooms VALUES ('porch','node-a','Porch',1);
        CREATE TABLE messages (room TEXT, seq INTEGER, author_host TEXT, author_kind TEXT, author TEXT, body TEXT, sent_at REAL, delivered_at REAL, kind TEXT);
        INSERT INTO messages VALUES ('porch',1,'node-a','human','Wren','hello',2,NULL,'post');
        CREATE TABLE room_status (room TEXT, key TEXT, line TEXT, set_by_kind TEXT, set_by TEXT, set_at REAL, expires_at REAL);";
    rusqlite::Connection::open(&source)
        .unwrap()
        .execute_batch(sql)
        .unwrap();
    let mut args = f.args("kiteapp");
    args.rooms = Some(source.clone());
    let i = f.installer("1.0.0");
    assert_eq!(
        i.install(&args, 3).unwrap().rooms,
        Some(RoomsOutcome::Imported(radio_rooms::ImportReport {
            rooms_added: 1,
            rooms_merged: 0,
            messages: 1,
            statuses: 0,
            skipped: 0
        }))
    );
    assert_eq!(
        i.install(&args, 4).unwrap().rooms,
        Some(RoomsOutcome::AlreadyImported)
    );
    let invalid = f.home.join("new.db");
    rusqlite::Connection::open(&invalid)
        .unwrap()
        .execute_batch(
            "CREATE TABLE schema_version (version INTEGER); INSERT INTO schema_version VALUES (3);",
        )
        .unwrap();
    args.rooms = Some(invalid);
    assert_eq!(
        i.install(&args, 5).unwrap().rooms,
        Some(RoomsOutcome::Failed(
            "the store to import is not a version this build can import".into()
        ))
    );
    args.rooms = Some(f.home.join("missing.db"));
    assert!(matches!(
        i.install(&args, 6).unwrap().rooms,
        Some(RoomsOutcome::Failed(_))
    ));
    assert_installed(&f, "1.0.0");
}

#[test]
fn uninstall_keeps_data_and_waits_for_the_last_client() {
    let f = Fixture::new();
    f.install("1.0.0", "gardenapp");
    f.install("2.0.0", "kiteapp");
    let p = f.paths();
    fs::write(&p.rooms, b"rooms kept").unwrap();
    fs::write(p.state.join("rooms.db-wal"), b"wal kept").unwrap();
    fs::write(p.state.join("rooms.db-shm"), b"shm kept").unwrap();
    fs::create_dir(p.binaries.join("notes")).unwrap();
    symlink(f.home.join("handler"), p.binaries.join("4.0.0")).unwrap();
    f.clear_calls();
    let i = f.installer("2.0.0");
    assert_eq!(
        i.uninstall("gardenapp").unwrap(),
        Uninstalled::Removed { last: false }
    );
    assert_eq!(
        f.last_log_line(),
        "uninstall client-removed app=\"gardenapp\""
    );
    assert_installed(&f, "2.0.0");
    assert!(p.binary("1.0.0").exists());
    assert_eq!(
        i.uninstall("kiteapp").unwrap(),
        Uninstalled::Removed { last: true }
    );
    assert!(f.fake.state.lock().unwrap().loaded.is_none());
    assert!(!p.agent.exists() && !p.record.exists());
    assert!(
        !p.binary("1.0.0").parent().unwrap().exists()
            && !p.binary("2.0.0").parent().unwrap().exists()
    );
    assert!(p.clients.is_dir() && p.log.is_file());
    assert!(!p.lock.exists());
    assert!(!p.socket.exists());
    assert!(!p.state.join("radio.sock.lock").exists());
    assert_eq!(f.last_log_line(), "uninstall removed app=\"kiteapp\"");
    assert_eq!(fs::read(p.rooms).unwrap(), b"rooms kept");
    assert_eq!(fs::read(p.state.join("rooms.db-wal")).unwrap(), b"wal kept");
    assert_eq!(fs::read(p.state.join("rooms.db-shm")).unwrap(), b"shm kept");
    assert!(p.binaries.join("notes").exists());
    assert!(
        fs::symlink_metadata(p.binaries.join("4.0.0"))
            .unwrap()
            .is_symlink()
    );
}

#[test]
fn uninstall_keeps_a_socket_while_the_daemon_holds_its_lock() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    let p = f.paths();
    let _listener = UnixListener::bind(&p.socket).unwrap();
    let socket_lock = p.state.join("radio.sock.lock");
    let held = fs::File::create(&socket_lock).unwrap();
    // SAFETY: held is live; flock has no pointer preconditions.
    assert_eq!(
        unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    assert_eq!(
        f.installer("1.0.0").uninstall("kiteapp").unwrap(),
        Uninstalled::Removed { last: true }
    );
    assert!(p.socket.exists());
    assert!(socket_lock.exists());
    assert!(!p.lock.exists());
}

#[test]
fn uninstall_keeps_a_regular_file_at_the_socket_path() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    let p = f.paths();
    fs::write(&p.socket, b"keep").unwrap();
    let socket_lock = p.state.join("radio.sock.lock");
    fs::write(&socket_lock, b"").unwrap();
    assert_eq!(
        f.installer("1.0.0").uninstall("kiteapp").unwrap(),
        Uninstalled::Removed { last: true }
    );
    assert_eq!(fs::read(&p.socket).unwrap(), b"keep");
    assert!(!socket_lock.exists());
    assert!(!p.lock.exists());
}

#[test]
fn uninstalling_an_unknown_app_creates_no_state() {
    let f = Fixture::new();
    let p = f.paths();
    assert!(!p.state.exists());
    assert_eq!(
        f.installer("1.0.0").uninstall("kiteapp").unwrap(),
        Uninstalled::NotAClient
    );
    assert!(!p.state.exists());
}

#[test]
fn uninstall_unknown_and_unreadable_clients_are_conservative() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    let i = f.installer("1.0.0");
    f.clear_calls();
    let log_before = fs::read(f.paths().log).unwrap();
    assert_eq!(i.uninstall("gardenapp").unwrap(), Uninstalled::NotAClient);
    assert_eq!(fs::read(f.paths().log).unwrap(), log_before);
    assert!(f.calls().is_empty());
    fs::write(f.paths().clients.join("x.json"), b"not json").unwrap();
    assert_eq!(
        i.uninstall("kiteapp").unwrap(),
        Uninstalled::Removed { last: false }
    );
    assert_installed(&f, "1.0.0");
    assert_eq!(
        i.uninstall("../x").unwrap_err(),
        Failure {
            code: 2,
            message: "not an app name".into()
        }
    );
}

#[test]
fn uninstall_removes_an_empty_binaries_directory() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    assert_eq!(
        f.installer("1.0.0").uninstall("kiteapp").unwrap(),
        Uninstalled::Removed { last: true }
    );
    assert!(!f.paths().binaries.exists());
}

#[test]
fn status_renders_only_validated_records() {
    let f = Fixture::new();
    let i = f.installer("1.0.0");
    assert_eq!(
        render(&i.status()),
        "radio: not installed\nclients: none\nsocket: no answer\n"
    );
    assert!(!i.status().ok);
    assert!(!f.paths().state.exists());
    f.install("1.0.0", "kiteapp");
    let mut args = f.args("gardenapp");
    args.app_version = "2.1.0".into();
    i.install(&args, 1794452827).unwrap();
    assert_eq!(
        render(&i.status()),
        "radio 1.0.0, installed by kiteapp at 2026-11-12T03:07:07Z\nclients: gardenapp 2.1.0, kiteapp 1.0.0\nsocket: answers, radio 1.0.0\n"
    );
    assert!(i.status().ok);
    fs::write(f.paths().clients.join("hello.json"), b"not json").unwrap();
    f.quiet(&["1.0.0"]);
    assert_eq!(
        render(&i.status()),
        "radio 1.0.0, installed by kiteapp at 2026-11-12T03:07:07Z\nclients: gardenapp 2.1.0, (an unreadable record), kiteapp 1.0.0\nsocket: no answer\n"
    );
    assert!(!i.status().ok);
    let mut r = f.record();
    r["installed_by"] = json!("bad\ntext");
    fs::write(f.paths().record, serde_json::to_vec(&r).unwrap()).unwrap();
    assert!(render(&i.status()).starts_with("radio: not installed\n"));
}

#[test]
fn utc_dates_include_the_epoch_and_a_leap_day() {
    assert_eq!(utc(0), "1970-01-01T00:00:00Z");
    assert_eq!(utc(951782400), "2000-02-29T00:00:00Z");
    assert_eq!(utc(1794452827), "2026-11-12T03:07:07Z");
}

#[test]
fn versions_are_exact_ascii_triples() {
    assert_eq!(parse_version("1.2.3"), Some((1, 2, 3)));
    assert_eq!(parse_version("0.0.0"), Some((0, 0, 0)));
    assert_eq!(
        parse_version("18446744073709551615.0.0"),
        Some((u64::MAX, 0, 0))
    );
    for v in [
        "",
        "0.0.01",
        "1.02.3",
        "0001.02.0",
        "1.2",
        "1.2.3.4",
        "+1.2.3",
        "1.2.3-a",
        "1.2.3+b",
        "١.2.3",
        "1.2.3\n",
        "18446744073709551616.0.0",
        "000000000000000000000.0.0",
    ] {
        assert_eq!(parse_version(v), None);
    }
}

#[test]
fn launchctl_resolve_refuses_another_home_and_takes_a_fake() {
    let f = Fixture::new();
    let own_home = account_home().unwrap();
    for stand_in in [None, Some(std::ffi::OsStr::new(""))] {
        assert_eq!(
            Launchctl::resolve(stand_in, &f.home, &own_home, uid()).unwrap_err(),
            ResolveError::ForeignHome
        );
    }
    let program = f.home.join("fake-launchctl");
    fs::write(
        &program,
        b"#!/bin/sh\n[ \"$1\" = print ] && [ \"$2\" = gui/123 ]\n",
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    let fake = Launchctl::resolve(Some(program.as_os_str()), &f.home, &own_home, 123).unwrap();
    assert!(fake.session_ok().unwrap());
    assert!(!fake.restart(LABEL).unwrap());
    let missing_path = f.home.join("missing");
    let missing =
        Launchctl::resolve(Some(missing_path.as_os_str()), &f.home, &own_home, uid()).unwrap();
    assert!(matches!(missing.session_ok(), Err(ManagerError::Spawn(_))));
}

#[test]
fn paths_require_an_absolute_plain_home() {
    assert_eq!(
        Paths::new(Path::new("relative")).unwrap_err(),
        "HOME is not a plain path"
    );
    assert_eq!(
        Paths::new(&PathBuf::from(OsString::from_vec(b"/tmp/\xff".to_vec()))).unwrap_err(),
        "HOME is not a plain path"
    );
    assert_eq!(
        Paths::new(Path::new("/tmp/garden")).unwrap().rooms,
        Path::new("/tmp/garden/.local/state/radio/rooms.db")
    );
}

#[test]
fn binary_replacement_changes_the_inode_and_preserves_open_bytes() {
    let f = Fixture::new();
    let i = f.installer("1.0.0");
    i.place_binary(&i.source, "1.0.0").unwrap();
    let binary = f.paths().binary("1.0.0");
    let mut old = fs::File::open(&binary).unwrap();
    let inode = old.metadata().unwrap().ino();
    fs::write(&i.source, b"new bytes").unwrap();
    i.place_binary(&i.source, "1.0.0").unwrap();
    assert_ne!(inode, fs::metadata(&binary).unwrap().ino());
    let mut bytes = Vec::new();
    old.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"radio 1.0.0");
    assert_eq!(fs::read(binary).unwrap(), b"new bytes");
}

#[test]
fn plist_escapes_xml_and_lints() {
    let f = Fixture::new();
    let binary = f.home.join("a&<>'\"/radio");
    let log = f.home.join("a&log");
    let text = agent_text(&binary, &log, Platform::Launchd).unwrap();
    assert!(text.contains("a&amp;&lt;&gt;&apos;&quot;/radio"));
    assert!(text.contains("a&amp;log"));
    assert!(text.contains("\t<integer>63</integer>"));
    let file = f.home.join("agent.plist");
    fs::write(&file, text).unwrap();
    if Path::new("/usr/bin/plutil").exists() {
        assert!(
            std::process::Command::new("/usr/bin/plutil")
                .arg("-lint")
                .arg(file)
                .status()
                .unwrap()
                .success()
        );
    }
}

#[test]
fn a_kickstart_exit_does_not_override_an_answering_daemon() {
    let f = Fixture::new();
    f.install("2.0.0", "kiteapp");
    {
        let mut state = f.fake.state.lock().unwrap();
        state.quiet_until_kickstart = true;
        state.failed_kickstart = true;
    }
    assert!(
        f.installer("1.0.0")
            .install(&f.args("gardenapp"), 2)
            .is_ok()
    );
    assert_installed(&f, "2.0.0");
}

#[test]
fn handler_links_and_aliased_store_parents_follow_the_argument_rules() {
    let f = Fixture::new();
    let alias = f.home.join("handler-alias");
    symlink(f.home.join("handler"), &alias).unwrap();
    let mut args = f.args("kiteapp");
    args.handler = alias;
    f.installer("1.0.0").install(&args, 1).unwrap();
    let client: Value =
        serde_json::from_slice(&fs::read(f.paths().clients.join("kiteapp.json")).unwrap()).unwrap();
    assert_eq!(
        client["handler"],
        fs::canonicalize(f.home.join("handler"))
            .unwrap()
            .to_str()
            .unwrap()
    );
    let alias = f.home.join("state-alias");
    symlink(f.paths().state, &alias).unwrap();
    args.handler = f.home.join("handler");
    args.rooms = Some(alias.join("rooms.db"));
    error(
        f.installer("1.0.0").install(&args, 3),
        2,
        "the store to import is Radio's own",
    );
    if uid() != 0 {
        let mut installer = f.installer("1.0.0");
        installer.uid = uid() + 1;
        args.rooms = None;
        error(
            installer.install(&args, 4),
            2,
            "the handler can be changed by another user",
        );
    }
}

#[test]
fn lock_and_log_links_are_refused_without_changing_their_targets() {
    for name in ["install.lock", "radio.log"] {
        let f = Fixture::new();
        radio_rooms::private_dir(&f.paths().state, true).unwrap();
        symlink(f.home.join("handler"), f.paths().state.join(name)).unwrap();
        assert!(f.installer("1.0.0").install(&f.args("kiteapp"), 1).is_err());
        assert_eq!(fs::read(f.home.join("handler")).unwrap(), b"handler");
        assert_eq!(mode(&f.home.join("handler")), 0o700);
        assert!(!f.paths().record.exists());
        assert!(f.calls().iter().all(|call| call[0] != "load"));
    }
}

#[test]
fn stale_temp_files_are_never_overwritten_or_unlinked() {
    let f = Fixture::new();
    let i = f.installer("1.0.0");
    let dir = f.paths().binary("1.0.0").parent().unwrap().to_owned();
    fs::create_dir_all(&dir).unwrap();
    let temp = dir.join(format!("radio.{}.tmp", std::process::id()));
    fs::write(&temp, b"keep").unwrap();
    assert!(i.place_binary(&i.source, "1.0.0").is_err());
    assert_eq!(fs::read(&temp).unwrap(), b"keep");
    assert!(!f.paths().binary("1.0.0").exists());
}

#[test]
fn an_existing_libexec_directory_keeps_its_mode() {
    let f = Fixture::new();
    let dir = f.paths().binaries.parent().unwrap().to_owned();
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o750)).unwrap();
    f.install("1.0.0", "kiteapp");
    assert_eq!(mode(&dir), 0o750);
}

#[test]
fn bootstrap_retries_and_bootout_waits_are_bounded() {
    let f = Fixture::new();
    f.fake.state.lock().unwrap().fail_attempts = 2;
    f.install("1.0.0", "kiteapp");
    assert_eq!(f.fake.state.lock().unwrap().bootstrap_attempts, 3);
    f.clear_calls();
    f.fake.state.lock().unwrap().stuck = true;
    error(
        f.installer("2.0.0").install(&f.args("gardenapp"), 2),
        1,
        "the upgrade failed, and the version before it did not start again",
    );
    assert!(f.calls().iter().all(|call| call[0] != "load"));
    assert_eq!(
        f.calls()
            .iter()
            .filter(|call| call[0] == "state" && call[1].ends_with(LABEL))
            .count(),
        6
    );
    assert!(!f.paths().clients.join("gardenapp.json").exists());
}

#[test]
fn status_refuses_unknown_fields_and_invalid_client_values() {
    for (field, value) in [
        ("unknown", json!(true)),
        ("app", json!("kiteapp\nforged")),
        ("app_version", json!("1\nforged")),
        ("majors", json!([2])),
        ("handler", json!("relative")),
    ] {
        let f = Fixture::new();
        f.install("1.0.0", "kiteapp");
        let path = f.paths().clients.join("kiteapp.json");
        let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        record[field] = value;
        fs::write(path, serde_json::to_vec(&record).unwrap()).unwrap();
        assert_eq!(
            f.installer("1.0.0").status().clients,
            ["(an unreadable record)"]
        );
    }
}

#[test]
fn a_failed_stop_keeps_the_last_client_for_a_retry() {
    let f = Fixture::new();
    f.install("1.0.0", "gardenapp");
    let p = f.paths();
    let client = p.clients.join("gardenapp.json");
    let before = fs::read(&client).unwrap();
    f.fake.state.lock().unwrap().stuck = true;
    assert_eq!(
        f.installer("1.0.0").uninstall("gardenapp").unwrap_err(),
        Failure {
            code: 1,
            message: "Radio could not be stopped".into()
        }
    );
    assert!(
        client.is_file(),
        "a failed stop must preserve the last client"
    );
    assert_eq!(fs::read(&client).unwrap(), before);
    assert_eq!(
        f.last_log_line(),
        "uninstall failed app=\"gardenapp\" error=\"Radio could not be stopped\" code=1"
    );
    assert_installed(&f, "1.0.0");
    f.fake.state.lock().unwrap().stuck = false;
    assert_eq!(
        f.installer("1.0.0").uninstall("gardenapp").unwrap(),
        Uninstalled::Removed { last: true }
    );
    assert!(!client.exists());
    assert!(!p.record.exists());
    assert!(!p.agent.exists());
    assert!(!p.binaries.exists());
    assert!(f.fake.state.lock().unwrap().loaded.is_none());
}

#[test]
fn uppercase_uninstall_is_refused() {
    let f = Fixture::new();
    assert_eq!(
        f.installer("1.0.0").uninstall("Garden").unwrap_err(),
        Failure::new(2, "not an app name")
    );
    assert!(!f.paths().state.exists());
}

fn write_upgrade_message(path: &Path) {
    let mut store = radio_rooms::RoomStore::open(path).unwrap();
    store.ensure_room("porch", "node-a", "Porch", 1.0).unwrap();
    store
        .post(
            "porch",
            "node-a",
            &radio_rooms::Author::human("Wren"),
            "newer daemon's write",
            2.0,
        )
        .unwrap();
}

#[test]
fn a_failed_upgrade_restores_the_rooms_store() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    let path = f.paths().rooms;
    {
        let mut store = radio_rooms::RoomStore::open(&path).unwrap();
        store
            .create_room("porch", "node-a", "Porch", 1.0, "local")
            .unwrap();
        store
            .post(
                "porch",
                "node-a",
                &radio_rooms::Author::human("Wren"),
                "before",
                1.0,
            )
            .unwrap();
    }
    f.fake.state.lock().unwrap().on_bootstrap.insert(
        "2.0.0".into(),
        Arc::new(move || write_upgrade_message(&path)),
    );
    f.quiet(&["2.0.0"]);
    error(
        f.installer("2.0.0").install(&f.args("gardenapp"), 2),
        1,
        "the upgrade failed; the version before it is running again",
    );
    let store = radio_rooms::RoomStore::open(&f.paths().rooms).unwrap();
    let messages = store.tail("porch", 10).unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].body, "before");
    assert!(!f.paths().state.join("rooms.db.before-upgrade").exists());
    assert_installed(&f, "1.0.0");
}

#[test]
fn a_failed_upgrade_removes_a_store_that_did_not_exist_before() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    let path = f.paths().rooms;
    f.fake.state.lock().unwrap().on_bootstrap.insert(
        "2.0.0".into(),
        Arc::new(move || write_upgrade_message(&path)),
    );
    f.quiet(&["2.0.0"]);
    error(
        f.installer("2.0.0").install(&f.args("gardenapp"), 2),
        1,
        "the upgrade failed; the version before it is running again",
    );
    for name in [
        "rooms.db",
        "rooms.db-wal",
        "rooms.db-shm",
        "rooms.db.before-upgrade",
    ] {
        assert!(
            !f.paths().state.join(name).exists(),
            "{name} was left behind"
        );
    }
    assert_installed(&f, "1.0.0");
}

#[test]
fn a_failed_upgrade_restores_fleet_db() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    let path = f.paths().state.join("fleet.db");
    drop(radio_link::fleet_db::FleetDb::open(&path).unwrap());
    f.fake.state.lock().unwrap().on_bootstrap.insert(
        "2.0.0".into(),
        Arc::new(move || {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.pragma_update(
                None,
                "user_version",
                radio_link::fleet_db::SCHEMA_VERSION + 1,
            )
            .unwrap();
        }),
    );
    f.quiet(&["2.0.0"]);
    error(
        f.installer("2.0.0").install(&f.args("gardenapp"), 2),
        1,
        "the upgrade failed; the version before it is running again",
    );
    let path = f.paths().state.join("fleet.db");
    let version: i64 = rusqlite::Connection::open(&path)
        .unwrap()
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, radio_link::fleet_db::SCHEMA_VERSION);
    assert!(radio_link::fleet_db::FleetDb::open(&path).is_ok());
    assert!(!f.paths().state.join("fleet.db.before-upgrade").exists());
    assert_installed(&f, "1.0.0");
}

#[test]
fn a_failed_upgrade_keeps_fleet_db_when_its_schema_did_not_move() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    let path = f.paths().state.join("fleet.db");
    drop(radio_link::fleet_db::FleetDb::open(&path).unwrap());
    f.fake.state.lock().unwrap().on_bootstrap.insert(
        "2.0.0".into(),
        Arc::new(move || {
            rusqlite::Connection::open(&path)
                .unwrap()
                .execute_batch("CREATE TABLE window_write (x);")
                .unwrap();
        }),
    );
    f.quiet(&["2.0.0"]);
    error(
        f.installer("2.0.0").install(&f.args("gardenapp"), 2),
        1,
        "the upgrade failed; the version before it is running again",
    );
    let kept: i64 = rusqlite::Connection::open(f.paths().state.join("fleet.db"))
        .unwrap()
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name = 'window_write'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(kept, 1, "a rollback undid the newer daemon's fleet writes");
    assert!(!f.paths().state.join("fleet.db.before-upgrade").exists());
    assert_installed(&f, "1.0.0");
}

#[test]
fn a_failed_upgrade_restores_a_fleet_db_it_cannot_read() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    let path = f.paths().state.join("fleet.db");
    drop(radio_link::fleet_db::FleetDb::open(&path).unwrap());
    f.fake.state.lock().unwrap().on_bootstrap.insert(
        "2.0.0".into(),
        Arc::new(move || {
            for suffix in ["-wal", "-shm"] {
                let _ = fs::remove_file(format!("{}{suffix}", path.display()));
            }
            fs::write(&path, b"not a store").unwrap();
        }),
    );
    f.quiet(&["2.0.0"]);
    error(
        f.installer("2.0.0").install(&f.args("gardenapp"), 2),
        1,
        "the upgrade failed; the version before it is running again",
    );
    assert!(radio_link::fleet_db::FleetDb::open(&f.paths().state.join("fleet.db")).is_ok());
    assert!(!f.paths().state.join("fleet.db.before-upgrade").exists());
    assert_installed(&f, "1.0.0");
}

#[test]
fn a_successful_upgrade_leaves_no_snapshots() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    drop(radio_rooms::RoomStore::open(&f.paths().rooms).unwrap());
    drop(radio_link::fleet_db::FleetDb::open(&f.paths().state.join("fleet.db")).unwrap());
    f.install("2.0.0", "gardenapp");
    for name in ["rooms.db.before-upgrade", "fleet.db.before-upgrade"] {
        assert!(
            !f.paths().state.join(name).exists(),
            "{name} was left behind"
        );
    }
    assert!(f.paths().state.join("fleet.db").exists());
    assert_installed(&f, "2.0.0");
}

#[test]
fn a_failed_upgrade_removes_a_fleet_db_that_did_not_exist_before() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    let path = f.paths().state.join("fleet.db");
    f.fake.state.lock().unwrap().on_bootstrap.insert(
        "2.0.0".into(),
        Arc::new(move || drop(radio_link::fleet_db::FleetDb::open(&path).unwrap())),
    );
    f.quiet(&["2.0.0"]);
    error(
        f.installer("2.0.0").install(&f.args("gardenapp"), 2),
        1,
        "the upgrade failed; the version before it is running again",
    );
    for name in [
        "fleet.db",
        "fleet.db-wal",
        "fleet.db-shm",
        "fleet.db.before-upgrade",
    ] {
        assert!(
            !f.paths().state.join(name).exists(),
            "{name} was left behind"
        );
    }
    assert_installed(&f, "1.0.0");
}

#[test]
fn an_upgrade_answered_only_by_the_old_version_rolls_back() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    f.fake.state.lock().unwrap().stale = true;
    error(
        f.installer("2.0.0").install(&f.args("gardenapp"), 2),
        1,
        "the upgrade failed; the version before it is running again",
    );
    assert_installed(&f, "1.0.0");
    assert!(!f.paths().clients.join("gardenapp.json").exists());
}

#[test]
fn handlers_in_folders_other_users_can_write_are_refused() {
    for mode in [0o777, 0o775] {
        let f = Fixture::new();
        let dir = f.home.join("writable");
        fs::create_dir(&dir).unwrap();
        let handler = dir.join("handler");
        fs::copy(f.home.join("handler"), &handler).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).unwrap();
        let mut args = f.args("kiteapp");
        args.handler = handler;
        error(
            f.installer("1.0.0").install(&args, 1),
            2,
            "the handler can be changed by another user",
        );
        assert!(!f.paths().state.exists());
    }
}

#[test]
fn handler_folder_permissions() {
    for (owner, group, mode, allowed) in [
        (501, 20, 0o755, true),
        (0, 80, 0o775, cfg!(target_vendor = "apple")),
        (0, 20, 0o775, false),
        (502, 20, 0o755, false),
        (0, 0, 0o1777, true),
        (0, 0, 0o777, false),
    ] {
        assert_eq!(handler_folder_safe(owner, group, mode, 501), allowed);
    }
}

#[test]
fn handler_folder_privileged_groups_are_platform_specific() {
    assert_eq!(
        handler_folder_safe(501, 80, 0o775, 501),
        cfg!(target_vendor = "apple")
    );
    assert!(handler_folder_safe(501, 0, 0o775, 501));
}

#[test]
fn a_newer_record_with_a_missing_or_changed_binary_refuses_older_installs() {
    for missing in [true, false] {
        let f = Fixture::new();
        f.install("2.0.0", "kiteapp");
        let p = f.paths();
        if missing {
            fs::remove_file(p.binary("2.0.0")).unwrap();
        } else {
            fs::write(p.binary("2.0.0"), b"changed").unwrap();
        }
        let record = fs::read(&p.record).unwrap();
        let agent = fs::read(&p.agent).unwrap();
        f.clear_calls();
        error(
            f.installer("1.0.0").install(&f.args("gardenapp"), 2),
            1,
            "the installed Radio is newer than this copy and its binary is missing or changed",
        );
        assert_eq!(fs::read(&p.record).unwrap(), record);
        assert_eq!(fs::read(&p.agent).unwrap(), agent);
        assert!(!p.binary("1.0.0").exists());
        assert!(!p.clients.join("gardenapp.json").exists());
        assert!(
            f.calls()
                .iter()
                .all(|c| matches!(c[0].as_str(), "session_ok" | "state"))
        );
    }
}

#[test]
fn a_missing_or_damaged_record_with_a_newer_version_refuses_older_installs() {
    for damage in 0..3 {
        let f = Fixture::new();
        f.install("2.0.0", "kiteapp");
        let p = f.paths();
        match damage {
            0 => fs::remove_file(&p.record).unwrap(),
            1 => fs::write(&p.record, b"unreadable").unwrap(),
            _ => {
                let mut record = f.record();
                record["future"] = json!(true);
                fs::write(&p.record, serde_json::to_vec(&record).unwrap()).unwrap();
            }
        }
        let agent = fs::read(&p.agent).unwrap();
        error(
            f.installer("1.0.0").install(&f.args("gardenapp"), 2),
            1,
            "a newer Radio is installed here and its record is missing or damaged",
        );
        assert!(p.binary("2.0.0").exists());
        assert_eq!(fs::read(&p.agent).unwrap(), agent);
        assert!(!p.binary("1.0.0").parent().unwrap().exists());
    }
}

#[test]
fn a_fresh_repair_removes_older_leftover_directories() {
    let f = Fixture::new();
    let p = f.paths();
    fs::create_dir_all(p.binary("0.1.0").parent().unwrap()).unwrap();
    f.install("1.0.0", "gardenapp");
    assert_installed(&f, "1.0.0");
    assert!(!p.binary("0.1.0").parent().unwrap().exists());
}

#[test]
fn a_store_newer_than_this_build_refuses_a_fresh_install() {
    let f = Fixture::new();
    let p = f.paths();
    drop(radio_rooms::RoomStore::open(&p.rooms).unwrap());
    let conn = rusqlite::Connection::open(&p.rooms).unwrap();
    conn.execute("UPDATE schema_version SET version = version + 1", [])
        .unwrap();
    drop(conn);
    let before = fs::read(&p.rooms).unwrap();
    error(
        f.installer("1.0.0").install(&f.args("gardenapp"), 2),
        1,
        "the room store is newer than this build",
    );
    assert_eq!(fs::read(&p.rooms).unwrap(), before);
    assert!(!p.binary("1.0.0").parent().unwrap().exists());
    assert!(!p.agent.exists());
    assert!(!p.record.exists());
}

#[test]
fn a_failed_fresh_start_that_cannot_stop_removes_nothing() {
    let f = Fixture::new();
    f.quiet(&["1.0.0"]);
    let path = f.paths().binary("1.0.0");
    let state = Arc::downgrade(&f.fake.state);
    f.fake.state.lock().unwrap().on_bootstrap.insert(
        "1.0.0".into(),
        Arc::new(move || {
            state.upgrade().unwrap().lock().unwrap().stuck = true;
        }),
    );
    error(
        f.installer("1.0.0").install(&f.args("kiteapp"), 1),
        1,
        "Radio did not start and could not be stopped; nothing was removed",
    );
    assert!(path.exists());
    assert!(f.paths().agent.exists());
}

#[test]
fn a_failed_fresh_start_keeps_a_preexisting_version_directory() {
    let f = Fixture::new();
    let dir = f.paths().binary("1.0.0").parent().unwrap().to_owned();
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("keep"), b"keep").unwrap();
    f.quiet(&["1.0.0"]);
    error(
        f.installer("1.0.0").install(&f.args("kiteapp"), 1),
        1,
        FRESH_FAILED,
    );
    assert_eq!(fs::read(dir.join("keep")).unwrap(), b"keep");
}

#[test]
fn a_busy_daemon_is_given_the_whole_wait_before_kickstart() {
    let f = Fixture::new().with_hello_wait(Duration::from_secs(2), Duration::from_millis(10));
    f.install("2.0.0", "kiteapp");
    f.clear_calls();
    f.fake.state.lock().unwrap().quiet_calls = 2;
    f.install("1.0.0", "gardenapp");
    assert!(
        f.calls()
            .iter()
            .all(|c| matches!(c[0].as_str(), "session_ok" | "state")),
        "a busy daemon was restarted"
    );
    assert_installed(&f, "2.0.0");
}

#[test]
fn linked_binary_parents_are_refused_without_touching_the_target() {
    for parent in [false, true] {
        let f = Fixture::new();
        f.install("1.0.0", "kiteapp");
        let p = f.paths();
        let original = if parent {
            p.binaries.parent().unwrap().to_owned()
        } else {
            p.binaries.clone()
        };
        let target = f.home.join("saved-binaries");
        fs::rename(&original, &target).unwrap();
        symlink(&target, &original).unwrap();
        let saved_binary = if parent {
            target.join("radio/1.0.0/radio")
        } else {
            target.join("1.0.0/radio")
        };
        let before = fs::read(&saved_binary).unwrap();
        error(
            f.installer("2.0.0").install(&f.args("gardenapp"), 2),
            1,
            FILES,
        );
        assert_eq!(
            f.installer("1.0.0").uninstall("kiteapp").unwrap_err(),
            Failure::new(1, FILES)
        );
        assert_eq!(fs::read(&saved_binary).unwrap(), before);
        assert!(p.clients.join("kiteapp.json").exists());
    }
}

#[test]
fn leftover_owned_temps_are_removed_but_other_files_and_links_stay() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    let p = f.paths();
    let temps = [
        p.state.join(".install.json.123.tmp"),
        p.clients.join(".kiteapp.json.123.tmp"),
        p.agent
            .parent()
            .unwrap()
            .join(".ai.awna.radio.plist.123.tmp"),
        p.binary("1.0.0").parent().unwrap().join("radio.123.tmp"),
    ];
    for path in &temps {
        fs::write(path, b"stale").unwrap();
    }
    let other = p.state.join(".install.json.abc.tmp");
    fs::write(&other, b"keep").unwrap();
    let linked = p.state.join(".install.json.124.tmp");
    symlink(&other, &linked).unwrap();
    f.install("1.0.0", "gardenapp");
    for path in &temps {
        assert!(!path.exists(), "leftover temp remains: {}", path.display());
    }
    assert_eq!(fs::read(&other).unwrap(), b"keep");
    assert!(fs::symlink_metadata(&linked).unwrap().is_symlink());
    // Uninstall performs the same cleanup after taking the lock.
    fs::write(&temps[0], b"stale").unwrap();
    f.installer("1.0.0").uninstall("gardenapp").unwrap();
    assert!(!temps[0].exists());
}

#[test]
fn a_hard_link_to_the_own_store_is_refused() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    let p = f.paths();
    drop(radio_rooms::RoomStore::open(&p.rooms).unwrap());
    let alias = f.home.join("rooms-alias.db");
    fs::hard_link(&p.rooms, &alias).unwrap();
    let mut args = f.args("gardenapp");
    args.rooms = Some(alias);
    error(
        f.installer("1.0.0").install(&args, 2),
        2,
        "the store to import is Radio's own",
    );
    assert!(!p.clients.join("gardenapp.json").exists());
}

#[test]
fn a_failed_snapshot_never_bootstraps_the_new_version() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    fs::write(f.paths().rooms, b"not a store").unwrap();
    f.fake.state.lock().unwrap().on_bootstrap.insert(
        "2.0.0".into(),
        Arc::new(|| panic!("started without a snapshot")),
    );
    error(
        f.installer("2.0.0").install(&f.args("gardenapp"), 2),
        1,
        "the upgrade failed; the version before it is running again",
    );
    assert_eq!(fs::read(f.paths().rooms).unwrap(), b"not a store");
    assert!(!f.paths().binary("2.0.0").exists());
    assert!(!f.paths().state.join("rooms.db.before-upgrade").exists());
    assert_installed(&f, "1.0.0");
}

#[test]
fn a_successful_upgrade_replaces_a_stale_snapshot_and_removes_it() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    drop(radio_rooms::RoomStore::open(&f.paths().rooms).unwrap());
    let snapshot = f.paths().state.join("rooms.db.before-upgrade");
    fs::write(&snapshot, b"stale").unwrap();
    let saved = snapshot.clone();
    f.fake.state.lock().unwrap().on_bootstrap.insert(
        "2.0.0".into(),
        Arc::new(move || {
            assert!(fs::read(&saved).unwrap().starts_with(b"SQLite format 3"));
        }),
    );
    f.install("2.0.0", "gardenapp");
    assert!(!snapshot.exists());
    assert_installed(&f, "2.0.0");
}

#[test]
fn rollback_refuses_a_binary_parent_linked_during_bootstrap() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    let binaries = f.paths().binaries;
    let target = f.home.join("moved-binaries");
    let saved = target.clone();
    f.fake.state.lock().unwrap().on_bootstrap.insert(
        "2.0.0".into(),
        Arc::new(move || {
            fs::rename(&binaries, &target).unwrap();
            symlink(&target, &binaries).unwrap();
        }),
    );
    f.quiet(&["2.0.0"]);
    error(
        f.installer("2.0.0").install(&f.args("gardenapp"), 2),
        1,
        FILES,
    );
    assert!(saved.join("2.0.0/radio").exists());
    assert!(saved.join("1.0.0/radio").exists());
}

#[test]
fn rollback_keeps_the_new_binary_when_it_cannot_stop_the_daemon() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    let state = Arc::downgrade(&f.fake.state);
    f.fake.state.lock().unwrap().on_bootstrap.insert(
        "2.0.0".into(),
        Arc::new(move || {
            state.upgrade().unwrap().lock().unwrap().stuck = true;
        }),
    );
    f.quiet(&["2.0.0"]);
    error(
        f.installer("2.0.0").install(&f.args("gardenapp"), 2),
        1,
        "the upgrade failed, and the version before it did not start again",
    );
    assert!(f.paths().binary("2.0.0").exists());
    assert_eq!(
        f.fake.state.lock().unwrap().loaded,
        Some(f.paths().binary("2.0.0"))
    );
}

#[test]
fn an_equal_build_logs_kept() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    f.install("1.0.0", "gardenapp");
    assert_eq!(
        f.last_log_line(),
        "install kept installed=\"1.0.0\" app=\"gardenapp\""
    );
}

#[test]
fn an_invalid_uninstall_app_is_unknown_in_the_log() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    assert_eq!(
        f.installer("1.0.0").uninstall("Kite App").unwrap_err(),
        Failure::new(2, "not an app name")
    );
    assert_eq!(
        f.last_log_line(),
        "uninstall failed app=\"unknown\" error=\"not an app name\" code=2"
    );
}

#[test]
fn an_invalid_install_app_is_unknown_in_the_log() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    error(
        f.installer("1.0.0").install(&f.args("Kite App"), 1),
        2,
        "not an app name",
    );
    assert_eq!(
        f.last_log_line(),
        "install failed app=\"unknown\" error=\"not an app name\" code=2"
    );
}

#[test]
fn a_failed_install_logs_the_valid_app() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    let mut args = f.args("gardenapp");
    args.app_version = "".into();
    error(f.installer("1.0.0").install(&args, 1), 2, "not a version");
    assert_eq!(
        f.last_log_line(),
        "install failed app=\"gardenapp\" error=\"not a version\" code=2"
    );
}

#[test]
fn the_agent_text_is_the_kits_rendering_of_radios_unit() {
    let binary = Path::new("/home/wren/radio");
    let log = Path::new("/home/wren/radio.log");
    let expected = awna_launch::Unit {
        label: LABEL.into(),
        argv: vec![binary.to_str().unwrap().into(), "serve".into()],
        run: awna_launch::Run::KeepAlive,
        logs: awna_launch::Logs::both(log),
        env: BTreeMap::new(),
        workdir: None,
        nice: None,
        low_io: false,
        kind: Some(awna_launch::Kind::Background),
        umask: Some(0o077),
        exit_timeout: None,
    };
    for (platform, kit_platform) in [
        (Platform::Launchd, awna_launch::Platform::MacOs),
        (Platform::Systemd, awna_launch::Platform::Linux),
    ] {
        assert_eq!(
            agent_text(binary, log, platform).unwrap(),
            awna_launch::render(&expected, kit_platform).unwrap(),
            "{platform:?}",
        );
    }
}

#[test]
fn agent_text_renders_the_systemd_unit() {
    assert_eq!(
        agent_text(
            Path::new("/home/wren/.local/libexec/radio/1.2.3/radio"),
            Path::new("/home/wren/.local/state/radio/radio.log"),
            Platform::Systemd,
        )
        .unwrap(),
        "[Unit]\nDescription=ai.awna.radio\nStartLimitIntervalSec=0\n\n[Service]\nType=simple\nExecStart=/home/wren/.local/libexec/radio/1.2.3/radio serve\nRestart=always\nRestartSec=1\nStandardOutput=append:/home/wren/.local/state/radio/radio.log\nStandardError=append:/home/wren/.local/state/radio/radio.log\nUMask=0077\n\n[Install]\nWantedBy=default.target\n"
    );
}

#[test]
fn agent_text_refuses_paths_a_systemd_unit_cannot_hold() {
    let plain = Path::new("/home/wren/radio");
    let non_utf8 = PathBuf::from(OsString::from_vec(b"/home/wren/\xff".to_vec()));
    let refusal = "the install path cannot be written into a systemd unit";
    for byte in 0..=255u8 {
        let path = PathBuf::from(OsString::from_vec(
            [b"/home/wren/a".as_slice(), &[byte], b"b"].concat(),
        ));
        let allowed = byte.is_ascii_alphanumeric() || b"/._-+".contains(&byte);
        for (binary, log) in [(path.as_path(), plain), (plain, path.as_path())] {
            let result = agent_text(binary, log, Platform::Systemd);
            assert_eq!(result.is_ok(), allowed, "byte {byte}");
            assert_eq!(result.err().as_deref(), (!allowed).then_some(refusal));
        }
    }
    for (binary, log) in [(non_utf8.as_path(), plain), (plain, non_utf8.as_path())] {
        assert_eq!(
            agent_text(binary, log, Platform::Systemd).unwrap_err(),
            refusal
        );
    }
    assert!(agent_text(Path::new("/A-Z_a.z+0/1"), plain, Platform::Systemd).is_ok());
}

#[test]
fn agent_text_refuses_paths_a_launch_agent_cannot_hold() {
    let plain = Path::new("/home/wren/radio");
    let refusal = "the install path cannot be written into a launch agent";
    for path in [
        PathBuf::from("/home/wren/a\nb"),
        PathBuf::from("/home/wren/a\u{7f}b"),
        PathBuf::from(OsString::from_vec(b"/home/wren/\xff".to_vec())),
    ] {
        for (binary, log) in [(path.as_path(), plain), (plain, path.as_path())] {
            assert_eq!(
                agent_text(binary, log, Platform::Launchd).unwrap_err(),
                refusal
            );
        }
    }
    let escaped = Path::new("/home/wren/a&<>'\" b");
    for (binary, log) in [(escaped, plain), (plain, escaped)] {
        assert!(agent_text(binary, log, Platform::Launchd).is_ok());
    }
}

#[test]
fn services_manifest_paths_are_launchd_only() {
    let home = Path::new("/home/wren");
    assert_eq!(
        Paths::for_platform(home, Platform::Systemd)
            .unwrap()
            .manifest,
        None
    );
    assert_eq!(
        Paths::for_platform(home, Platform::Launchd)
            .unwrap()
            .manifest,
        Some(home.join(".config/awna/services.d/radio.toml"))
    );
}

#[test]
fn launchd_log_path_matches_the_services_manifest() {
    let home = Path::new("/home/wren");
    assert_eq!(
        Paths::for_platform(home, Platform::Launchd).unwrap().log,
        home.join(".local/state/radio/radio.log")
    );
}

#[test]
fn services_manifest_is_written_for_every_install() {
    let f = Fixture::new();
    let manifest = f.home.join(".config/awna/services.d/radio.toml");
    let expected = "# Written by Radio's installer. The last app's uninstall removes it.\nproduct = \"Radio\"\n\n[[service]]\nid = \"radio\"\nname = \"Radio\"\nlabel = \"ai.awna.radio\"\nlogs = [\"~/.local/state/radio/radio.log\"]\n";
    for (version, app, off) in [
        ("1.0.0", "gardenapp", false),
        ("1.0.0", "kiteapp", false),
        ("2.0.0", "kiteapp", false),
        ("3.0.0", "kiteapp", true),
    ] {
        f.fake.state.lock().unwrap().disabled = Some(Ok(off));
        f.install(version, app);
        assert!(manifest.is_file());
        assert_eq!(fs::read_to_string(&manifest).unwrap(), expected);
        assert_eq!(mode(&manifest), 0o644);
        fs::remove_file(&manifest).unwrap();
    }
    f.install("2.0.0", "kiteapp");
    let sibling = manifest.with_file_name("other.toml");
    fs::write(&sibling, b"keep").unwrap();
    f.installer("2.0.0").uninstall("gardenapp").unwrap();
    assert!(manifest.is_file());
    f.installer("2.0.0").uninstall("kiteapp").unwrap();
    assert!(!manifest.exists());
    assert_eq!(fs::read(sibling).unwrap(), b"keep");
    assert!(manifest.parent().unwrap().is_dir());
}

#[test]
fn services_manifest_folder_file_does_not_block_uninstall() {
    let f = Fixture::new();
    f.install("1.0.0", "gardenapp");
    let folder = f.home.join(".config/awna/services.d");
    fs::remove_dir_all(&folder).unwrap();
    fs::write(folder, b"keep").unwrap();

    assert_eq!(
        f.installer("1.0.0").uninstall("gardenapp"),
        Ok(Uninstalled::Removed { last: true })
    );
    assert!(!f.paths().agent.exists());
}

#[test]
fn services_manifest_refuses_a_folder_file() {
    let f = Fixture::new();
    let folder = f.home.join(".config/awna/services.d");
    fs::create_dir_all(folder.parent().unwrap()).unwrap();
    fs::write(folder, b"keep").unwrap();
    let failure = f.installer("1.0.0").install(&f.args("gardenapp"), 1);
    assert!(failure.is_err());
    let failure = failure.unwrap_err();
    assert_eq!(failure.code, 1);
    assert_eq!(failure.message, "the install files could not be written");
    assert!(!f.paths().agent.exists());
    assert!(!f.paths().clients.join("gardenapp.json").exists());
}

#[test]
fn systemd_paths_put_the_unit_in_the_user_unit_folder() {
    let home = Path::new("/home/wren");
    let launchd = Paths::for_platform(home, Platform::Launchd).unwrap();
    let systemd = Paths::for_platform(home, Platform::Systemd).unwrap();
    assert_eq!(systemd.platform, Platform::Systemd);
    assert_eq!(launchd.platform, Platform::Launchd);
    assert_eq!(
        systemd.agent,
        home.join(".config/systemd/user/ai.awna.radio.service")
    );
    assert_eq!(
        launchd.agent,
        home.join("Library/LaunchAgents/ai.awna.radio.plist")
    );
    assert_eq!(systemd.home, launchd.home);
    assert_eq!(systemd.state, launchd.state);
    assert_eq!(systemd.lock, launchd.lock);
    assert_eq!(systemd.record, launchd.record);
    assert_eq!(systemd.clients, launchd.clients);
    assert_eq!(systemd.log, launchd.log);
    assert_eq!(systemd.rooms, launchd.rooms);
    assert_eq!(systemd.fleet, launchd.fleet);
    assert_eq!(systemd.socket, launchd.socket);
    assert_eq!(systemd.binaries, launchd.binaries);
    assert_eq!(Paths::new(home).unwrap().platform, HOST);
}

fn systemctl_program(home: &Path) -> Systemctl {
    let program = home.join("fake-systemctl");
    fs::write(
        &program,
        r#"#!/bin/sh
dir=$(dirname "$0")
printf '%s\n' "$*" >> "$dir/calls"
cat "$dir/output"
exit "$(cat "$dir/exit")"
"#,
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(home.join("exit"), b"0").unwrap();
    fs::write(home.join("calls"), b"").unwrap();
    fs::write(
        home.join("output"),
        "LoadState=loaded\nActiveState=active\nMainPID=42\nUnitFileState=enabled\n",
    )
    .unwrap();
    Systemctl::new(program, uid())
}

#[test]
fn systemctl_sends_each_manager_verb() {
    let f = Fixture::new();
    let manager = systemctl_program(&f.home);
    let path = f.home.join(UNIT);
    assert_eq!(manager.session_ok(), Ok(true));
    assert_eq!(
        manager.state(LABEL),
        Ok(ServiceState::Running { pid: Some(42) })
    );
    assert_eq!(manager.restart(LABEL), Ok(true));
    assert_eq!(manager.unload(LABEL), Ok(true));
    assert_eq!(manager.load(&path), Ok(true));
    assert_eq!(
        fs::read_to_string(f.home.join("calls")).unwrap(),
        concat!(
            "--user show-environment\n",
            "--user show ai.awna.radio.service --property=LoadState,ActiveState,MainPID,UnitFileState\n",
            "--user restart ai.awna.radio.service\n",
            "--user disable --now ai.awna.radio.service\n",
            "--user daemon-reload\n--user enable --now ai.awna.radio.service\n",
        )
    );
    fs::write(f.home.join("exit"), b"1").unwrap();
    fs::write(f.home.join("calls"), b"").unwrap();
    assert_eq!(manager.load(&path), Ok(false));
    assert_eq!(
        fs::read_to_string(f.home.join("calls")).unwrap(),
        "--user daemon-reload\n"
    );
    assert_eq!(manager.session_ok(), Ok(false));
    let missing = Systemctl::new(f.home.join("missing"), uid());
    assert!(matches!(missing.session_ok(), Err(ManagerError::Spawn(_))));
}

#[test]
fn systemctl_refuses_invalid_labels_and_paths_without_running() {
    let f = Fixture::new();
    let manager = systemctl_program(&f.home);
    for label in ["", "gui/123", "bad label"] {
        assert_eq!(manager.state(label), Err(ManagerError::BadLabel));
        assert_eq!(manager.unload(label), Err(ManagerError::BadLabel));
        assert_eq!(manager.restart(label), Err(ManagerError::BadLabel));
    }
    assert_eq!(
        manager.load(Path::new("relative.service")),
        Err(ManagerError::BadPath)
    );
    assert_eq!(fs::read_to_string(f.home.join("calls")).unwrap(), "");
}

#[test]
fn systemctl_resolve_refuses_another_home_and_takes_a_fake() {
    let f = Fixture::new();
    let own_home = account_home().unwrap();
    for stand_in in [None, Some(std::ffi::OsStr::new(""))] {
        assert_eq!(
            Systemctl::resolve(stand_in, &f.home, &own_home, uid()).unwrap_err(),
            ResolveError::ForeignHome
        );
    }
    let stand_in = systemctl_program(&f.home);
    let resolved = Systemctl::resolve(
        Some(stand_in.program().as_os_str()),
        &f.home,
        &own_home,
        uid(),
    )
    .unwrap();
    assert_eq!(resolved.program(), stand_in.program());
    assert_eq!(resolved.session_ok(), Ok(true));
    assert_eq!(
        Systemctl::resolve(None, &own_home, &own_home, uid())
            .unwrap()
            .program(),
        Path::new("/usr/bin/systemctl")
    );
}

fn systemd_fixture() -> Fixture {
    let mut f = Fixture::new();
    let home = f.home.with_file_name(
        f.home
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .trim_end_matches('&'),
    );
    fs::rename(&f.home, &home).unwrap();
    f.home = home;
    f
}

#[test]
fn systemd_fresh_install_writes_the_unit() {
    let f = systemd_fixture();
    let mut installer = f.installer("1.2.3");
    installer.paths = Paths::for_platform(&f.home, Platform::Systemd).unwrap();
    let p = &installer.paths;
    fs::create_dir_all(p.agent.parent().unwrap()).unwrap();
    let stale = p.agent.with_file_name(".ai.awna.radio.service.123.tmp");
    fs::write(&stale, b"stale").unwrap();
    assert!(matches!(
        installer.install(&f.args("kiteapp"), 1).unwrap().installed,
        Installed::Fresh { .. }
    ));
    assert_eq!(
        fs::read_to_string(&p.agent).unwrap(),
        agent_text(&p.binary("1.2.3"), &p.log, Platform::Systemd).unwrap()
    );
    assert_eq!(mode(&p.agent), 0o644);
    assert!(!stale.exists());
    fs::write(&stale, b"stale").unwrap();
    assert_eq!(
        installer.uninstall("kiteapp").unwrap(),
        Uninstalled::Removed { last: true }
    );
    assert!(!stale.exists());
    assert!(!p.agent.exists());
}

#[test]
fn systemd_install_makes_a_missing_config_folder_private() {
    for existing in [false, true] {
        let f = systemd_fixture();
        let config = f.home.join(".config");
        if existing {
            fs::create_dir(&config).unwrap();
            fs::set_permissions(&config, fs::Permissions::from_mode(0o755)).unwrap();
        } else {
            assert!(!config.exists());
        }
        let mut installer = f.installer("1.2.3");
        installer.paths = Paths::for_platform(&f.home, Platform::Systemd).unwrap();
        assert!(matches!(
            installer.install(&f.args("kiteapp"), 1).unwrap().installed,
            Installed::Fresh { .. }
        ));
        assert_eq!(mode(&config), if existing { 0o755 } else { 0o700 });
        assert_eq!(mode(&config.join("systemd")), 0o755);
        assert_eq!(mode(&config.join("systemd/user")), 0o755);
    }
}

#[test]
fn systemd_install_refuses_a_config_file() {
    let f = systemd_fixture();
    fs::write(f.home.join(".config"), b"file").unwrap();
    let mut installer = f.installer("1.2.3");
    installer.paths = Paths::for_platform(&f.home, Platform::Systemd).unwrap();
    error(installer.install(&f.args("kiteapp"), 1), 1, FILES);
    assert!(!installer.paths.agent.exists());
}

fn systemd_install_with_folder_link(name: &str, target_mode: Option<u32>, allowed: bool) {
    let f = systemd_fixture();
    let target = f.home.join("target");
    match target_mode {
        Some(0) => fs::write(&target, b"file").unwrap(),
        Some(mode) => {
            fs::create_dir(&target).unwrap();
            fs::set_permissions(&target, fs::Permissions::from_mode(mode)).unwrap();
        }
        None => {}
    }
    let link = f.home.join(name);
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    symlink(&target, &link).unwrap();
    let mut installer = f.installer("1.2.3");
    installer.paths = Paths::for_platform(&f.home, Platform::Systemd).unwrap();
    let result = installer.install(&f.args("kiteapp"), 1);
    if allowed {
        assert!(matches!(result.unwrap().installed, Installed::Fresh { .. }));
        let suffix = if name == ".config" {
            "systemd/user"
        } else {
            "user"
        };
        assert_eq!(
            fs::read_to_string(target.join(suffix).join(UNIT)).unwrap(),
            agent_text(
                &installer.paths.binary("1.2.3"),
                &installer.paths.log,
                Platform::Systemd
            )
            .unwrap()
        );
    } else {
        error(result, 1, FILES);
        assert!(!installer.paths.agent.exists());
    }
}

#[test]
fn systemd_install_follows_a_private_config_link() {
    systemd_install_with_folder_link(".config", Some(0o700), true);
}

#[test]
fn systemd_install_refuses_a_writable_config_link() {
    systemd_install_with_folder_link(".config", Some(0o777), false);
}

#[test]
fn systemd_install_refuses_a_config_link_to_a_file() {
    systemd_install_with_folder_link(".config", Some(0), false);
}

#[test]
fn systemd_install_refuses_a_dangling_config_link() {
    systemd_install_with_folder_link(".config", None, false);
}

#[test]
fn systemd_install_refuses_a_writable_systemd_link() {
    systemd_install_with_folder_link(".config/systemd", Some(0o775), false);
}

#[test]
fn systemd_install_follows_a_private_systemd_link() {
    systemd_install_with_folder_link(".config/systemd", Some(0o700), true);
}

#[test]
fn systemd_install_without_a_session_names_the_service_manager() {
    let f = systemd_fixture();
    f.fake.state.lock().unwrap().no_gui = true;
    let mut installer = f.installer("1.2.3");
    installer.paths = Paths::for_platform(&f.home, Platform::Systemd).unwrap();
    error(
        installer.install(&f.args("kiteapp"), 1),
        3,
        "no user service manager for this user",
    );
    assert!(!installer.paths.state.exists());
}

#[test]
fn systemd_install_when_the_service_manager_cannot_run() {
    let f = systemd_fixture();
    let missing = Systemctl::new(f.home.join("missing"), uid());
    let mut installer = f.installer("1.2.3");
    installer.paths = Paths::for_platform(&f.home, Platform::Systemd).unwrap();
    installer.manager = &missing;
    error(
        installer.install(&f.args("kiteapp"), 1),
        1,
        "systemctl could not be run",
    );
}

#[test]
fn systemd_install_refuses_a_space_before_copying() {
    let mut f = systemd_fixture();
    let home = f.home.with_extension("wren home");
    fs::rename(&f.home, &home).unwrap();
    f.home = home;
    let mut installer = f.installer("1.2.3");
    installer.paths = Paths::for_platform(&f.home, Platform::Systemd).unwrap();
    error(
        installer.install(&f.args("kiteapp"), 1),
        2,
        "the install path cannot be written into a systemd unit",
    );
    assert!(!installer.paths.binaries.exists());
}

#[test]
fn a_launchd_install_with_an_unwritable_path_touches_nothing() {
    let mut f = Fixture::new();
    let home = f.home.with_extension("wren\nhome");
    fs::rename(&f.home, &home).unwrap();
    f.home = home;
    let mut installer = f.installer("1.2.3");
    installer.paths = Paths::for_platform(&f.home, Platform::Launchd).unwrap();
    error(
        installer.install(&f.args("kiteapp"), 1),
        2,
        "the install path cannot be written into a launch agent",
    );
    assert!(!installer.paths.binaries.exists());
    assert!(!installer.paths.record.exists());
    assert!(!installer.paths.agent.exists());
    assert!(!installer.paths.lock.exists());
}

#[test]
fn a_turned_off_first_install_keeps_a_mask_link() {
    let f = systemd_fixture();
    let mut installer = f.installer("1.0.0");
    installer.paths = Paths::for_platform(&f.home, Platform::Systemd).unwrap();
    let p = &installer.paths;
    fs::create_dir_all(p.agent.parent().unwrap()).unwrap();
    symlink("/dev/null", &p.agent).unwrap();
    f.fake.state.lock().unwrap().disabled = Some(Ok(true));
    let out = installer.install(&f.args("kiteapp"), 1).unwrap();
    assert_eq!(fs::read_link(&p.agent).unwrap(), Path::new("/dev/null"));
    assert!(
        f.calls()
            .iter()
            .all(|call| !matches!(call[0].as_str(), "load" | "unload"))
    );
    assert!(out.off);
    assert!(p.binary("1.0.0").is_file());
    assert!(p.record.is_file());
}

#[test]
fn a_failed_turned_off_first_install_keeps_the_mask_and_stops_nothing() {
    let f = systemd_fixture();
    let mut installer = f.installer("1.0.0");
    installer.paths = Paths::for_platform(&f.home, Platform::Systemd).unwrap();
    let p = &installer.paths;
    fs::create_dir_all(p.agent.parent().unwrap()).unwrap();
    symlink("/dev/null", &p.agent).unwrap();
    fs::create_dir_all(&p.record).unwrap();
    f.fake.state.lock().unwrap().disabled = Some(Ok(true));
    error(installer.install(&f.args("kiteapp"), 1), 1, FRESH_FAILED);
    assert_eq!(fs::read_link(&p.agent).unwrap(), Path::new("/dev/null"));
    assert!(f.calls().iter().all(|call| call[0] != "unload"));
    assert!(!p.binary("1.0.0").parent().unwrap().exists());
}

#[test]
fn a_turned_off_first_install_keeps_older_version_folders() {
    let f = Fixture::new();
    let p = f.paths();
    let older = p.binary("0.9.0");
    fs::create_dir_all(older.parent().unwrap()).unwrap();
    fs::write(&older, b"older daemon").unwrap();
    fs::create_dir_all(&p.state).unwrap();
    fs::write(&p.record, b"damaged record").unwrap();
    f.fake.state.lock().unwrap().disabled = Some(Ok(true));
    let out = f.install("1.0.0", "kiteapp");
    assert_eq!(fs::read(&older).unwrap(), b"older daemon");
    assert!(out.record_unreadable);
    assert!(matches!(out.installed, Installed::Fresh { .. }));
}

#[test]
fn a_turned_off_first_install_beside_a_loaded_daemon_can_be_turned_on_later() {
    let f = Fixture::new();
    f.install("0.9.0", "kiteapp");
    let p = f.paths();
    fs::write(&p.record, b"damaged record").unwrap();
    {
        let mut state = f.fake.state.lock().unwrap();
        state.disabled = Some(Ok(true));
        state.calls.clear();
    }
    assert_eq!(f.fake.hello(&p.socket).as_deref(), Some("0.9.0"));
    let out = f.install("1.0.0", "kiteapp");
    assert_eq!(
        out.installed,
        Installed::Fresh {
            version: "1.0.0".into()
        }
    );
    assert!(out.off);
    assert!(!p.record.exists());
    assert!(
        f.calls()
            .iter()
            .all(|call| !matches!(call[0].as_str(), "load" | "unload"))
    );
    f.fake.state.lock().unwrap().disabled = Some(Ok(false));
    let out = f.install("1.0.0", "kiteapp");
    assert_eq!(
        out.installed,
        Installed::Fresh {
            version: "1.0.0".into()
        }
    );
    assert!(!out.off);
    assert_eq!(f.fake.state.lock().unwrap().loaded, Some(p.binary("1.0.0")));
    assert_eq!(f.fake.hello(&p.socket).as_deref(), Some("1.0.0"));
}

#[test]
fn a_turned_off_first_install_places_files_without_starting() {
    let f = Fixture::new();
    f.fake.state.lock().unwrap().disabled = Some(Ok(true));
    let out = f.install("1.0.0", "kiteapp");
    assert!(f.calls().iter().all(|call| call[0] != "load"));
    assert!(out.off);
    assert_eq!(
        out.installed,
        Installed::Fresh {
            version: "1.0.0".into()
        }
    );
    let p = f.paths();
    assert_eq!(fs::read(p.binary("1.0.0")).unwrap(), b"radio 1.0.0");
    assert!(!p.agent.exists());
    assert_eq!(mode(&p.log), 0o600);
    assert_eq!(f.record()["version"], "1.0.0");
    assert!(p.clients.join("kiteapp.json").is_file());
    assert_eq!(
        f.calls()
            .iter()
            .filter(|call| call[0] == "disabled")
            .count(),
        1
    );
    assert_eq!(
        f.last_log_line(),
        "install installed version=\"1.0.0\" app=\"kiteapp\" off=true"
    );
}

#[test]
fn a_turned_off_first_install_does_not_import_rooms() {
    for had_store in [false, true] {
        let f = Fixture::new();
        let p = f.paths();
        let source = f.home.join("old.db");
        rusqlite::Connection::open(&source)
            .unwrap()
            .execute_batch(
                "CREATE TABLE schema_version (version INTEGER); INSERT INTO schema_version VALUES (2);
                CREATE TABLE rooms (id TEXT, home TEXT, title TEXT, created REAL); INSERT INTO rooms VALUES ('porch','node-a','Porch',1);
                CREATE TABLE messages (room TEXT, seq INTEGER, author_host TEXT, author_kind TEXT, author TEXT, body TEXT, sent_at REAL, delivered_at REAL, kind TEXT);
                CREATE TABLE room_status (room TEXT, key TEXT, line TEXT, set_by_kind TEXT, set_by TEXT, set_at REAL, expires_at REAL);",
            )
            .unwrap();
        if had_store {
            fs::create_dir_all(&p.state).unwrap();
            fs::copy(&source, &p.rooms).unwrap();
        }
        let before = fs::read(&p.rooms).ok();
        f.fake.state.lock().unwrap().disabled = Some(Ok(true));
        let mut args = f.args("kiteapp");
        args.rooms = Some(source);
        let out = f.installer("1.0.0").install(&args, 1).unwrap();
        assert_eq!(
            out.rooms,
            Some(RoomsOutcome::Failed(
                "radio is turned off; install again after it is turned on".into()
            ))
        );
        assert_eq!(fs::read(&p.rooms).ok(), before);
        assert!(out.off);
        assert!(matches!(out.installed, Installed::Fresh { .. }));
    }
}

#[test]
fn a_held_upgrade_does_not_import_rooms() {
    for had_store in [false, true] {
        let f = Fixture::new();
        f.install("1.0.0", "kiteapp");
        let p = f.paths();
        let source = f.home.join("old.db");
        rusqlite::Connection::open(&source)
            .unwrap()
            .execute_batch(
                "CREATE TABLE schema_version (version INTEGER); INSERT INTO schema_version VALUES (2);
                CREATE TABLE rooms (id TEXT, home TEXT, title TEXT, created REAL); INSERT INTO rooms VALUES ('porch','node-a','Porch',1);
                CREATE TABLE messages (room TEXT, seq INTEGER, author_host TEXT, author_kind TEXT, author TEXT, body TEXT, sent_at REAL, delivered_at REAL, kind TEXT);
                CREATE TABLE room_status (room TEXT, key TEXT, line TEXT, set_by_kind TEXT, set_by TEXT, set_at REAL, expires_at REAL);",
            )
            .unwrap();
        if had_store {
            fs::copy(&source, &p.rooms).unwrap();
        }
        let before = fs::read(&p.rooms).ok();
        f.fake.state.lock().unwrap().disabled = Some(Ok(true));
        let mut args = f.args("gardenapp");
        args.rooms = Some(source);
        let out = f.installer("2.0.0").install(&args, 2).unwrap();
        assert_eq!(fs::read(&p.rooms).ok(), before);
        assert_eq!(
            out.rooms,
            Some(RoomsOutcome::Failed(
                "radio is turned off; install again after it is turned on".into()
            ))
        );
        assert!(out.off);
        assert_eq!(
            out.installed,
            Installed::Kept {
                installed: "1.0.0".into()
            }
        );
        assert!(p.clients.join("gardenapp.json").is_file());
    }
}

#[test]
fn a_turned_off_upgrade_replaces_nothing() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    let p = f.paths();
    let record = fs::read(&p.record).unwrap();
    let unit = fs::read(&p.agent).unwrap();
    let old_binary = fs::read(p.binary("1.0.0")).unwrap();
    let snapshot = p.state.join("rooms.db.before-upgrade");
    fs::write(&snapshot, b"untouched snapshot").unwrap();
    let older = p.binaries.join("0.9.0");
    fs::create_dir(&older).unwrap();
    f.clear_calls();
    f.fake.state.lock().unwrap().disabled = Some(Ok(true));
    let out = f.install("2.0.0", "gardenapp");
    assert!(
        f.calls()
            .iter()
            .all(|call| !matches!(call[0].as_str(), "unload" | "load"))
    );
    assert_eq!(
        out.installed,
        Installed::Kept {
            installed: "1.0.0".into()
        }
    );
    assert!(out.off);
    assert!(!p.binaries.join("2.0.0").exists());
    assert_eq!(fs::read(&p.record).unwrap(), record);
    assert_eq!(fs::read(&p.agent).unwrap(), unit);
    assert_eq!(fs::read(p.binary("1.0.0")).unwrap(), old_binary);
    assert_eq!(fs::read(snapshot).unwrap(), b"untouched snapshot");
    assert!(older.is_dir());
    assert!(p.clients.join("gardenapp.json").is_file());
    assert_eq!(
        f.calls(),
        vec![
            vec!["session_ok".to_owned()],
            vec!["disabled".to_owned(), LABEL.to_owned()]
        ]
    );
    assert_eq!(
        f.last_log_line(),
        "install kept installed=\"1.0.0\" app=\"gardenapp\" off=true"
    );
}

#[test]
fn a_turned_off_quiet_daemon_is_not_restarted() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    f.clear_calls();
    f.quiet(&["1.0.0"]);
    f.fake.state.lock().unwrap().disabled = Some(Ok(true));
    let out = f.install("1.0.0", "gardenapp");
    assert!(
        f.calls()
            .iter()
            .all(|call| !matches!(call[0].as_str(), "restart" | "load"))
    );
    assert_eq!(
        out.installed,
        Installed::Kept {
            installed: "1.0.0".into()
        }
    );
    assert!(out.off);
    assert_eq!(
        f.calls(),
        vec![
            vec!["session_ok".to_owned()],
            vec!["disabled".to_owned(), LABEL.to_owned()]
        ]
    );
    assert!(f.paths().clients.join("gardenapp.json").is_file());
    assert_eq!(
        f.last_log_line(),
        "install kept installed=\"1.0.0\" app=\"gardenapp\" off=true"
    );
}

#[test]
fn an_answering_daemon_is_kept_without_asking_disabled() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    f.clear_calls();
    f.fake.state.lock().unwrap().disabled = Some(Ok(true));
    let out = f.install("1.0.0", "gardenapp");
    assert_eq!(
        out.installed,
        Installed::Kept {
            installed: "1.0.0".into()
        }
    );
    assert!(!out.off);
    assert_eq!(f.calls(), vec![vec!["session_ok".to_owned()]]);
}

#[test]
fn a_failed_disabled_query_starts_a_first_install() {
    // Two quiet answers use up the default 12 ms wait when a loaded machine oversleeps a 1 ms poll.
    let f = Fixture::new().with_hello_wait(Duration::from_secs(2), Duration::from_millis(10));
    {
        let mut state = f.fake.state.lock().unwrap();
        state.disabled = Some(Err(ManagerError::Failed {
            verb: "print-disabled",
            code: Some(1),
            stderr: "private manager output".into(),
        }));
        state.quiet_calls = 2;
    }
    let out = f.install("1.0.0", "kiteapp");
    assert!(!out.off);
    assert!(matches!(out.installed, Installed::Fresh { .. }));
    assert_installed(&f, "1.0.0");
    assert!(f.calls().iter().any(|call| call[0] == "load"));
    assert_eq!(f.fake.state.lock().unwrap().quiet_calls, 0);
}

#[test]
fn a_failed_disabled_query_restarts_a_quiet_kept_daemon() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    f.clear_calls();
    {
        let mut state = f.fake.state.lock().unwrap();
        state.disabled = Some(Err(ManagerError::Failed {
            verb: "print-disabled",
            code: Some(1),
            stderr: "private manager output".into(),
        }));
        state.quiet_until_kickstart = true;
    }
    let out = f.install("1.0.0", "gardenapp");
    assert!(!out.off);
    assert_eq!(
        out.installed,
        Installed::Kept {
            installed: "1.0.0".into()
        }
    );
    assert_installed(&f, "1.0.0");
    assert!(f.calls().iter().any(|call| call[0] == "restart"));
    assert!(!f.fake.state.lock().unwrap().quiet_until_kickstart);
}

#[test]
fn a_failed_disabled_query_installs_as_before() {
    let f = Fixture::new();
    f.install("1.0.0", "kiteapp");
    f.clear_calls();
    f.fake.state.lock().unwrap().disabled = Some(Err(ManagerError::Failed {
        verb: "print-disabled",
        code: Some(1),
        stderr: "private manager output".into(),
    }));
    let out = f.install("2.0.0", "gardenapp");
    assert_eq!(
        out.installed,
        Installed::Upgraded {
            from: "1.0.0".into(),
            to: "2.0.0".into()
        }
    );
    assert!(!out.off);
    assert_installed(&f, "2.0.0");
    assert_eq!(
        f.calls()
            .iter()
            .filter(|call| call[0] == "disabled")
            .count(),
        1
    );
    assert_eq!(
        f.last_log_line(),
        "install upgraded from=\"1.0.0\" to=\"2.0.0\" app=\"gardenapp\""
    );
    assert!(
        !fs::read_to_string(f.paths().log)
            .unwrap()
            .contains("private manager output")
    );
}

#[test]
fn about_reads_the_installer_and_the_apps_and_skips_unsafe_files() {
    let dir = std::env::temp_dir().join(format!(
        "radio-about-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let clients = dir.join("clients");
    fs::create_dir_all(&clients).unwrap();
    let record = dir.join("install.json");
    assert_eq!(
        recorded_installation(Some(&record), Some(&clients), uid()),
        (None, vec![])
    );
    fs::write(
        &record,
        r#"{"version":"0.4.0","sha256":"00","path":"/x","installed_by":"wren-notes","at":1,"previous":null}"#,
    )
    .unwrap();
    let client = |app: &str, version: &str| {
        format!(r#"{{"app":"{app}","app_version":"{version}","majors":[1],"handler":"/h","at":1}}"#)
    };
    fs::write(clients.join("zinnia.json"), client("zinnia", "2.0")).unwrap();
    fs::write(clients.join("aster.json"), client("aster", "1.1")).unwrap();
    fs::write(clients.join("damaged.json"), "{").unwrap();
    fs::write(clients.join("other.json"), client("aster", "1.1")).unwrap();
    fs::write(dir.join("linked.json"), client("linked", "1.0")).unwrap();
    std::os::unix::fs::symlink(dir.join("linked.json"), clients.join("linked.json")).unwrap();
    let (installed, apps) = recorded_installation(Some(&record), Some(&clients), uid());
    assert_eq!(installed, Some(("wren-notes".into(), "0.4.0".into())));
    let names: Vec<_> = apps
        .iter()
        .map(|a| format!("{} {}", a.app, a.app_version))
        .collect();
    assert_eq!(names, ["aster 1.1", "zinnia 2.0"]);
    assert_eq!(
        recorded_installation(Some(&record), Some(&clients), uid().wrapping_add(1)),
        (None, vec![])
    );
    assert_eq!(recorded_installation(None, None, uid()), (None, vec![]));
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn about_caps_the_records_and_the_apps_it_reads() {
    let dir = std::env::temp_dir().join(format!(
        "radio-about-caps-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let clients = dir.join("clients");
    fs::create_dir_all(&clients).unwrap();
    let record = dir.join("install.json");
    let install = |version: &str, size: usize| {
        let text = format!(
            r#"{{"version":"{version}","sha256":"00","path":"/x","installed_by":"wren-notes","at":1,"previous":null}}"#
        );
        format!("{text}{}", " ".repeat(size - text.len()))
    };
    fs::write(&record, install("0.4.0", 64 << 10)).unwrap();
    assert_eq!(
        recorded_installation(Some(&record), None, uid()).0,
        Some(("wren-notes".into(), "0.4.0".into()))
    );
    fs::write(&record, install("0.4.0", (64 << 10) + 1)).unwrap();
    assert_eq!(recorded_installation(Some(&record), None, uid()).0, None);
    for version in ["", "../0.4.0", "0.4.0\n", "0.4.0 beta", &"1".repeat(65)] {
        fs::write(&record, install(version, 512)).unwrap();
        assert_eq!(
            recorded_installation(Some(&record), None, uid()).0,
            None,
            "{version:?}"
        );
    }
    let client = |app: &str, size: usize| {
        let text =
            format!(r#"{{"app":"{app}","app_version":"1.0","majors":[1],"handler":"/h","at":1}}"#);
        format!("{text}{}", " ".repeat(size - text.len()))
    };
    fs::write(clients.join("at-cap.json"), client("at-cap", 16 << 10)).unwrap();
    fs::write(
        clients.join("over-cap.json"),
        client("over-cap", (16 << 10) + 1),
    )
    .unwrap();
    let (_, apps) = recorded_installation(None, Some(&clients), uid());
    let names: Vec<_> = apps.iter().map(|a| a.app.as_str()).collect();
    assert_eq!(names, ["at-cap"]);
    fs::remove_file(clients.join("at-cap.json")).unwrap();
    fs::remove_file(clients.join("over-cap.json")).unwrap();
    for n in 0..70 {
        let app = format!("app-{n:02}");
        fs::write(clients.join(format!("{app}.json")), client(&app, 128)).unwrap();
    }
    let (_, apps) = recorded_installation(None, Some(&clients), uid());
    let names: Vec<_> = apps.iter().map(|a| a.app.clone()).collect();
    let expected: Vec<_> = (0..ABOUT_APPS).map(|n| format!("app-{n:02}")).collect();
    assert_eq!(names, expected);
    // The folder walk stops after ABOUT_SCAN entries, whatever they hold.
    let walk = |junk: usize| {
        let entries = (0..junk)
            .map(|n| clients.join(format!("junk-{n:03}.txt")))
            .chain([clients.join("app-00.json")]);
        listed_apps(entries, uid())
    };
    assert_eq!(walk(ABOUT_SCAN - 1).len(), 1);
    assert!(walk(ABOUT_SCAN).is_empty());
    fs::remove_dir_all(&dir).unwrap();
}

fn restart_calls(calls: &[&str]) -> Vec<Vec<String>> {
    calls
        .iter()
        .map(|call| match *call {
            "session_ok" => vec![call.to_string()],
            _ => vec![call.to_string(), LABEL.to_owned()],
        })
        .collect()
}

#[test]
fn a_restart_restarts_the_loaded_daemon_and_waits_for_its_answer() {
    let f = Fixture::new();
    f.install("1.2.3", "kiteapp");
    f.clear_calls();
    f.fake.state.lock().unwrap().quiet_until_kickstart = true;
    assert_eq!(f.installer("9.9.9").restart_service().unwrap(), "1.2.3");
    assert_eq!(
        f.calls(),
        restart_calls(&["session_ok", "state", "state", "restart"])
    );
}

#[test]
fn a_restart_waits_for_a_new_process() {
    let f = Fixture::new();
    f.install("1.2.3", "kiteapp");
    f.clear_calls();
    {
        let mut state = f.fake.state.lock().unwrap();
        state.service_state = Some(Ok(ServiceState::Running { pid: Some(7) }));
        state.pid_after_restart = Some(8);
    }
    assert_eq!(f.installer("1.2.3").restart_service().unwrap(), "1.2.3");
    assert_eq!(
        f.calls(),
        restart_calls(&["session_ok", "state", "state", "restart", "state", "state"])
    );
    f.clear_calls();
    f.fake.state.lock().unwrap().pid_after_restart = Some(8);
    let start = Instant::now();
    let failure = f.installer("1.2.3").restart_service().unwrap_err();
    assert_eq!(
        (failure.code, failure.message.as_str()),
        (1, "Radio could not be restarted")
    );
    assert!(start.elapsed() >= f.hello_wait);
    f.fake.state.lock().unwrap().service_state = Some(Ok(ServiceState::Running { pid: Some(7) }));
    f.fake.state.lock().unwrap().pid_after_restart = None;
    f.fake.state.lock().unwrap().unknown_pid_after_restart = true;
    let failure = f.installer("1.2.3").restart_service().unwrap_err();
    assert_eq!(failure.message, "Radio could not be restarted");
}

#[test]
fn a_restart_rereads_the_service_under_the_lock() {
    let f = Fixture::new();
    f.install("1.2.3", "kiteapp");
    f.clear_calls();
    {
        let mut state = f.fake.state.lock().unwrap();
        state.unload_on_second_state = true;
        state.state_reads = 0;
    }
    let failure = f.installer("1.2.3").restart_service().unwrap_err();
    assert_eq!(
        (failure.code, failure.message.as_str()),
        (1, "Radio is not installed")
    );
    assert_eq!(f.calls(), restart_calls(&["session_ok", "state", "state"]));
}

#[test]
fn a_restart_refuses_when_radio_is_not_loaded() {
    let f = Fixture::new();
    let failure = f.installer("1.2.3").restart_service().unwrap_err();
    assert_eq!(
        (failure.code, failure.message.as_str()),
        (1, "Radio is not installed")
    );
    assert_eq!(f.calls(), restart_calls(&["session_ok", "state"]));
    assert!(!f.paths().state.exists());
}

#[test]
fn a_restart_without_a_session_exits_3_before_any_service_call() {
    let f = Fixture::new();
    f.install("1.2.3", "kiteapp");
    f.clear_calls();
    f.fake.state.lock().unwrap().no_gui = true;
    let failure = f.installer("1.2.3").restart_service().unwrap_err();
    assert_eq!(
        (failure.code, failure.message.as_str()),
        (3, "no GUI session for this user")
    );
    assert_eq!(f.calls(), restart_calls(&["session_ok"]));
}

#[test]
fn a_restart_whose_state_cannot_be_read_says_the_manager_failed() {
    let f = Fixture::new();
    f.install("1.2.3", "kiteapp");
    f.clear_calls();
    f.fake.state.lock().unwrap().service_state = Some(Err(ManagerError::Failed {
        verb: "print",
        code: Some(1),
        stderr: "private manager output".into(),
    }));
    let failure = f.installer("1.2.3").restart_service().unwrap_err();
    assert_eq!(
        (failure.code, failure.message.as_str()),
        (1, "launchctl could not be run")
    );
    assert_eq!(f.calls(), restart_calls(&["session_ok", "state"]));
}

#[test]
fn a_failed_or_silent_restart_says_so() {
    for silent in [false, true] {
        let f = Fixture::new();
        f.install("1.2.3", "kiteapp");
        f.clear_calls();
        if silent {
            f.quiet(&["1.2.3"]);
        } else {
            f.fake.state.lock().unwrap().failed_kickstart = true;
        }
        let failure = f.installer("1.2.3").restart_service().unwrap_err();
        assert_eq!(
            (failure.code, failure.message.as_str()),
            (1, "Radio could not be restarted")
        );
        assert_eq!(
            f.calls(),
            restart_calls(&["session_ok", "state", "state", "restart"])
        );
    }
}

#[test]
fn a_restart_waits_for_a_running_install() {
    let f = Fixture::new();
    f.install("1.2.3", "kiteapp");
    f.clear_calls();
    let lock = fs::File::open(f.paths().lock).unwrap();
    assert_eq!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    let mut i = f.installer("1.2.3");
    i.timing.lock_wait = Duration::from_millis(10);
    let failure = i.restart_service().unwrap_err();
    assert_eq!(
        (failure.code, failure.message.as_str()),
        (1, "another install did not finish in time")
    );
    assert_eq!(f.calls(), restart_calls(&["session_ok", "state"]));
}
