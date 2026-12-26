use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, OpenOptionsExt},
        net::UnixStream,
        process::CommandExt,
    },
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Home(PathBuf);
impl Home {
    fn new() -> Self {
        let mut random = [0u8; 16];
        File::open("/dev/urandom")
            .unwrap()
            .read_exact(&mut random)
            .unwrap();
        let dir =
            PathBuf::from("/tmp").join(format!("rd-log-{:032x}", u128::from_ne_bytes(random)));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        Self(dir)
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_radio"));
        command.args(args).env("HOME", &self.0);
        command
    }
    fn lines(&self) -> Vec<String> {
        without_time(&fs::read_to_string(self.0.join("events")).unwrap())
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn without_time(text: &str) -> Vec<String> {
    text.lines()
        .map(|line| line.split_once(' ').unwrap().1.to_owned())
        .collect()
}

#[test]
fn daemon_logs_start_bound_and_term() {
    let home = Home::new();
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(home.0.join("events"))
        .unwrap();
    let mut daemon = Daemon(
        home.command(&["serve", "--name", "test-host"])
            .stdout(Stdio::null())
            .stderr(file)
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if home.command(&["hello"]).output().unwrap().status.success() {
            break;
        }
        assert!(
            daemon.0.try_wait().unwrap().is_none(),
            "daemon exited before hello: {:?}",
            home.lines()
        );
        assert!(Instant::now() < deadline, "hello timed out");
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        home.lines(),
        vec![
            format!(
                "serve start version=\"{}\" protocol=\"1.{}\" name=\"test-host\"",
                env!("CARGO_PKG_VERSION"),
                radio_client::PROTOCOL_MINOR
            ),
            "serve bound socket=\"radio.sock\"".into(),
        ]
    );

    let second = home
        .command(&["serve", "--name", "test-host"])
        .output()
        .unwrap();
    assert_eq!(second.status.code(), Some(1));
    assert_eq!(
        without_time(std::str::from_utf8(&second.stderr).unwrap()),
        vec![
            format!(
                "serve start version=\"{}\" protocol=\"1.{}\" name=\"test-host\"",
                env!("CARGO_PKG_VERSION"),
                radio_client::PROTOCOL_MINOR
            ),
            "serve stopped error=\"another Radio serves radio.sock\"".into(),
        ]
    );

    // SAFETY: the live child pid is representable as pid_t; kill has no memory preconditions.
    assert_eq!(
        unsafe { libc::kill(daemon.0.id() as libc::pid_t, libc::SIGTERM) },
        0
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = daemon.0.try_wait().unwrap() {
            assert_eq!(status.code(), Some(0));
            break;
        }
        assert!(Instant::now() < deadline, "SIGTERM did not stop the daemon");
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(home.lines().last().unwrap(), "serve stop signal=\"TERM\"");
}

impl Home {
    fn start(&self) -> Daemon {
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(self.0.join("events"))
            .unwrap();
        let mut serve = self.command(&["serve", "--name", "test-host"]);
        serve.stdout(Stdio::null()).stderr(file);
        // A shell without job control starts a background child with SIGINT ignored, and every
        // process below it inherits that, so a daemon started from there never sees SIGINT.
        // SAFETY: signal is async-signal-safe and is all the closure calls between fork and exec.
        unsafe {
            serve.pre_exec(|| {
                if libc::signal(libc::SIGINT, libc::SIG_DFL) == libc::SIG_ERR {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut daemon = Daemon(serve.spawn().unwrap());
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.command(&["hello"]).output().unwrap().status.success() {
            assert!(
                daemon.0.try_wait().unwrap().is_none(),
                "daemon exited: {:?}",
                self.lines()
            );
            assert!(Instant::now() < deadline, "hello timed out");
            thread::sleep(Duration::from_millis(20));
        }
        daemon
    }

    fn connect(&self) -> UnixStream {
        UnixStream::connect(self.0.join(".local/state/radio/radio.sock")).unwrap()
    }
}

impl Daemon {
    fn signal(&self, signal: libc::c_int) {
        // SAFETY: the live child pid is representable as pid_t; kill has no memory preconditions.
        assert_eq!(unsafe { libc::kill(self.0.id() as libc::pid_t, signal) }, 0);
    }

    fn wait_for_stop(&mut self, started: Instant) {
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                assert_eq!(status.code(), Some(0));
                assert!(
                    started.elapsed() < Duration::from_secs(3),
                    "stop exceeded three seconds"
                );
                return;
            }
            assert!(
                started.elapsed() < Duration::from_secs(3),
                "signal did not stop the daemon within three seconds"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn term_checkpoints_the_rooms_store() {
    let home = Home::new();
    let mut daemon = home.start();
    let started = Instant::now();
    daemon.signal(libc::SIGTERM);
    daemon.wait_for_stop(started);
    // SQLite may remove the empty WAL when the last connection closes.
    match fs::metadata(home.0.join(".local/state/radio/rooms.db-wal")) {
        Ok(metadata) => assert_eq!(metadata.len(), 0, "WAL still contains data after stop"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("could not read WAL metadata after stop: {error}"),
    }
    let conn = rusqlite::Connection::open_with_flags(
        home.0.join(".local/state/radio/rooms.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let rooms: i64 = conn
        .query_row(
            "SELECT count(*) FROM rooms WHERE id = 'test-host'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(rooms, 1);
}

#[test]
fn term_does_not_wait_for_queued_stalled_clients() {
    let home = Home::new();
    let mut daemon = home.start();
    let _clients: Vec<_> = (0..6).map(|_| home.connect()).collect();
    thread::sleep(Duration::from_millis(200));
    let started = Instant::now();
    daemon.signal(libc::SIGTERM);
    daemon.wait_for_stop(started);
    assert_eq!(home.lines().last().unwrap(), "serve stop signal=\"TERM\"");
}

#[test]
fn term_allows_the_request_in_hand_to_finish() {
    let home = Home::new();
    let mut daemon = home.start();
    let mut client = home.connect();
    client
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    client.write_all(br#"{"v":1,"op":"hello"}"#).unwrap();
    thread::sleep(Duration::from_millis(200));
    let started = Instant::now();
    daemon.signal(libc::SIGTERM);
    thread::sleep(Duration::from_millis(200));
    assert!(
        daemon.0.try_wait().unwrap().is_none(),
        "request in hand was abandoned"
    );
    client.write_all(b"\n").unwrap();
    let mut answer = String::new();
    BufReader::new(client).read_line(&mut answer).unwrap();
    let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(answer["ok"], true);
    daemon.wait_for_stop(started);
    assert_eq!(home.lines().last().unwrap(), "serve stop signal=\"TERM\"");
}

#[test]
fn term_drops_queued_requests_without_answering() {
    let home = Home::new();
    let mut daemon = home.start();
    let mut active = home.connect();
    active
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    active.write_all(br#"{"v":1,"op":"hello"}"#).unwrap();
    thread::sleep(Duration::from_millis(200));
    let mut queued = home.connect();
    queued
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    queued.write_all(b"{\"v\":1,\"op\":\"hello\"}\n").unwrap();
    let started = Instant::now();
    daemon.signal(libc::SIGTERM);
    thread::sleep(Duration::from_millis(200));
    active.write_all(b"\n").unwrap();
    let mut answer = String::new();
    BufReader::new(active).read_line(&mut answer).unwrap();
    let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(answer["ok"], true);
    let mut unanswered = Vec::new();
    match queued.read_to_end(&mut unanswered) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => {}
        Err(error) => panic!("{error}"),
    }
    assert!(unanswered.is_empty(), "queued request was answered");
    daemon.wait_for_stop(started);
}

#[test]
fn int_logs_a_clean_stop() {
    let home = Home::new();
    let mut daemon = home.start();
    let started = Instant::now();
    daemon.signal(libc::SIGINT);
    daemon.wait_for_stop(started);
    assert_eq!(home.lines().last().unwrap(), "serve stop signal=\"INT\"");
}
