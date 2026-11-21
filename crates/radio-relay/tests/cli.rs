use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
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
    assert!(out.stdout.is_empty());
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
    assert_eq!(out.stdout, format!("unreadable {name}\n").as_bytes());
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
    assert_eq!(out.status.code(), Some(3));
    assert!(out.stderr.is_empty());
}
