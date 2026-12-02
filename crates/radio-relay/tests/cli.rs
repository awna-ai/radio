use std::{
    fs,
    io::{self, BufRead, BufReader, Read},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};
struct Temp(std::path::PathBuf);
impl Temp {
    fn new(mode: u32) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "radio-relay-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(mode).create(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_radio-relay"))
        .args(args)
        .output()
        .unwrap()
}
#[test]
fn status_on_an_empty_private_folder() {
    let temp = Temp::new(0o700);
    let out = run(&["status", "--state", temp.0.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(out.stdout, b"tokens 0\n");
    assert!(out.stderr.is_empty());
}
#[test]
fn status_refuses_a_public_folder() {
    let temp = Temp::new(0o755);
    fs::set_permissions(&temp.0, fs::Permissions::from_mode(0o755)).unwrap();
    let out = run(&["status", "--state", temp.0.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stderr, b"radio-relay: the relay folder is not usable\n");
}
#[test]
fn an_unknown_command_prints_usage() {
    let out = run(&["unknown"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stderr.starts_with(b"usage: radio-relay"));
}
#[test]
fn incomplete_tls_flags_print_usage() {
    let out = run(&["serve", "--http", "127.0.0.1:0", "--tls-cert", "cert.pem"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stderr.starts_with(b"usage: radio-relay"));
}

#[test]
fn status_reports_unreadable_files_and_exits_three() {
    let temp = Temp::new(0o700);
    let name = format!("{}.json", "a".repeat(64));
    fs::write(temp.0.join(&name), b"not a network").unwrap();
    let out = run(&["status", "--state", temp.0.to_str().unwrap()]);
    assert_eq!(
        out.stdout,
        format!("unreadable {name}\ntokens 0\n").as_bytes()
    );
    assert_eq!(out.status.code(), Some(3));
    assert!(out.stderr.is_empty());
}
#[test]
fn status_on_a_missing_folder_creates_nothing() {
    let temp = Temp::new(0o700);
    let missing = temp.0.join("missing");
    let out = run(&["status", "--state", missing.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stderr, b"radio-relay: the relay folder is not usable\n");
    assert!(!missing.exists());
}
#[test]
fn quic_without_tls_flags_prints_usage() {
    let out = run(&["serve", "--http", "127.0.0.1:0", "--quic", "127.0.0.1:0"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stderr.starts_with(b"usage: radio-relay"));
}
#[test]
fn tls_without_quic_reaches_certificate_validation() {
    let temp = Temp::new(0o700);
    let out = run(&[
        "serve",
        "--http",
        "127.0.0.1:0",
        "--state",
        temp.0.to_str().unwrap(),
        "--tls-cert",
        "missing-cert.pem",
        "--tls-key",
        "missing-key.pem",
        "--https",
        "127.0.0.1:0",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        out.stderr,
        b"radio-relay: the relay certificate is not usable\n"
    );
}

#[test]
fn status_does_not_panic_when_stdout_is_closed() {
    use std::os::{fd::OwnedFd, unix::net::UnixStream};
    let temp = Temp::new(0o700);
    fs::write(temp.0.join(format!("{}.json", "a".repeat(64))), b"broken").unwrap();
    let (reader, writer) = UnixStream::pair().unwrap();
    drop(reader);
    let out = Command::new(env!("CARGO_BIN_EXE_radio-relay"))
        .args(["status", "--state", temp.0.to_str().unwrap()])
        .stdout(OwnedFd::from(writer))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        out.stderr,
        b"radio-relay: the status could not be written\n"
    );
    assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"));
}

struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn lines(reader: impl Read + Send + 'static) -> Receiver<io::Result<String>> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(reader).lines() {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    receive
}

fn wait_for_line(lines: &Receiver<io::Result<String>>, matches: impl Fn(&str) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let line = lines
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("the relay did not print the expected line in time")
            .expect("the relay output could not be read");
        if matches(&line) {
            return;
        }
    }
}

#[test]
fn serve_without_tls_warns_and_stops_on_terminate() {
    let temp = Temp::new(0o700);
    let mut child = Running(
        Command::new(env!("CARGO_BIN_EXE_radio-relay"))
            .args([
                "serve",
                "--http",
                "127.0.0.1:0",
                "--state",
                temp.0.to_str().unwrap(),
                "--per-ip",
                "2",
                "--url",
                "https://relay.example",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stderr = lines(child.0.stderr.take().unwrap());
    let stdout = lines(child.0.stdout.take().unwrap());
    wait_for_line(&stderr, |line| {
        line == "radio-relay: serving without TLS; member keys cross the network in the clear (use this behind a TLS proxy or for tests)"
    });
    wait_for_line(&stdout, |line| {
        line.starts_with("radio-relay: serving 0 networks on 127.0.0.1:")
            && line.ends_with(", url https://relay.example")
    });
    // SAFETY: this process owns the unreaped child, so its pid remains reserved;
    // SIGTERM requests that child's normal shutdown.
    assert_eq!(
        unsafe { libc::kill(child.0.id() as libc::pid_t, libc::SIGTERM) },
        0
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            assert_eq!(status.code(), Some(0));
            break;
        }
        assert!(Instant::now() < deadline, "the relay did not stop in time");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn admit_prints_one_token_and_status_counts_it() {
    let temp = Temp::new(0o700);
    let out = run(&["admit", "--state", temp.0.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
    let token = std::str::from_utf8(&out.stdout).unwrap();
    assert_eq!(token.len(), 69);
    assert!(token.starts_with("rt1."));
    assert!(token.ends_with('\n'));
    assert!(
        token[4..68]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    let out = run(&["status", "--state", temp.0.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(out.stdout, b"tokens 1\n");
    assert!(out.stderr.is_empty());
}

#[test]
fn admit_refuses_invalid_lifetimes_with_usage() {
    for ttl in ["59", "604801", "abc", "-1", "+60", "18446744073709551616"] {
        let out = run(&["admit", "--ttl", ttl]);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert!(out.stderr.starts_with(b"usage: radio-relay"));
    }
}

#[test]
fn serve_refuses_an_insecure_url_with_usage() {
    let out = run(&[
        "serve",
        "--http",
        "127.0.0.1:0",
        "--url",
        "http://x.example",
    ]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stderr.starts_with(b"usage: radio-relay"));
}

#[test]
fn status_reports_unreadable_tokens_and_exits_three() {
    let temp = Temp::new(0o700);
    fs::write(temp.0.join("tokens.json"), b"bad json").unwrap();
    fs::set_permissions(
        temp.0.join("tokens.json"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let out = run(&["status", "--state", temp.0.to_str().unwrap()]);
    assert_eq!(out.stdout, b"tokens unreadable\n");
    assert_eq!(out.status.code(), Some(3));
    assert!(out.stderr.is_empty());
}

#[test]
fn admit_caps_and_numeric_ranges() {
    for (flag, value) in [
        ("--members", "0"),
        ("--members", "250001"),
        ("--rate", "65535"),
        ("--rate", "1073741825"),
        ("--members", "1x"),
        ("--members", "+1"),
        ("--rate", "-65536"),
    ] {
        let out = run(&["admit", flag, value]);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stderr.starts_with(b"usage: radio-relay"));
    }
    let out = run(&["serve", "--http", "127.0.0.1:0", "--per-ip", "0"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stderr.starts_with(b"usage: radio-relay"));
    let temp = Temp::new(0o700);
    let out = run(&[
        "admit",
        "--state",
        temp.0.to_str().unwrap(),
        "--members",
        "5",
        "--rate",
        "65536",
    ]);
    assert_eq!(out.status.code(), Some(0));
    let saved = fs::read_to_string(temp.0.join("tokens.json")).unwrap();
    assert!(saved.contains("\"limits\":{\"members\":5,\"rate\":65536}"));
}

#[test]
fn status_prints_member_cap_and_network_rate() {
    let temp = Temp::new(0o700);
    let founder = radio_link::SecretKey::generate();
    let url = "https://relay.example";
    let (record, _) = radio_link::fleet::found_network(
        &founder,
        &radio_link::fleet::new_network_id().unwrap(),
        "garden",
    )
    .unwrap();
    let mut body = record.body;
    body.relays = vec![url.into()];
    let record = radio_link::fleet::sign(body, radio_link::fleet::Signer::Founder, &founder);
    let registry = radio_link::relay::Registry::open(&temp.0).unwrap();
    let limits = radio_link::relay::Limits {
        members: 5,
        rate: 65536,
    };
    let token = registry.mint_token(60, 100, limits).unwrap();
    let proof =
        radio_link::network_rule::registration_proof(&founder, url, &record.body.id, &token);
    registry
        .register(
            url,
            &token,
            &record,
            &radio_link::network_rule::RelayHistory {
                records: vec![record.clone()],
                history: vec![],
            },
            &proof,
            100,
        )
        .unwrap();
    let id = &record.body.id;
    let out = run(&["status", "--state", temp.0.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        out.stdout,
        format!("{id} 1 of 5 rate 65536\ntokens 0\n").as_bytes()
    );
}
