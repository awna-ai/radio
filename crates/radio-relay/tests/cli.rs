use std::{
    fs,
    os::unix::fs::DirBuilderExt,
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
