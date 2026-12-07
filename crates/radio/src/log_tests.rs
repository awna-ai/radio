use super::*;
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::PathBuf,
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let mut random = [0u8; 16];
        use std::io::Read;
        File::open("/dev/urandom")
            .unwrap()
            .read_exact(&mut random)
            .unwrap();
        let dir =
            std::env::temp_dir().join(format!("radio-log-{:032x}", u128::from_ne_bytes(random)));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        Self(dir)
    }
    fn file(&self) -> File {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(self.0.join("log"))
            .unwrap()
    }
    fn read(&self) -> String {
        fs::read_to_string(self.0.join("log")).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn utc_epoch() {
    assert_eq!(utc(0), "1970-01-01T00:00:00Z");
}
#[test]
fn utc_leap_day() {
    assert_eq!(utc(951782400), "2000-02-29T00:00:00Z");
}
#[test]
fn utc_current_century() {
    assert_eq!(utc(1794539296), "2026-11-13T03:08:16Z");
}
#[test]
fn utc_century_end() {
    assert_eq!(utc(4102444799), "2099-12-31T23:59:59Z");
}
#[test]
fn line_format() {
    assert_eq!(
        line(
            0,
            "serve",
            "failed",
            &[("op", Field::Text("read")), ("n", Field::Number(3))]
        ),
        "1970-01-01T00:00:00Z serve failed op=\"read\" n=3\n"
    );
}
#[test]
fn text_is_escaped_on_one_line() {
    let text = line(
        0,
        "serve",
        "failed",
        &[("error", Field::Text("\"\n\u{202e}"))],
    );
    assert_eq!(
        text,
        "1970-01-01T00:00:00Z serve failed error=\"\\\"\\n\\u{202e}\"\n"
    );
    assert_eq!(text.bytes().filter(|b| *b == b'\n').count(), 1);
    assert!(text.ends_with('\n'));
}
#[test]
fn regular_file_is_truncated_at_cap() {
    let fixture = Fixture::new();
    let log = Log::to_file(fixture.file(), 200);
    for _ in 0..7 {
        log.event("serve", "bound", &[]);
    }
    assert!(fixture.read().len() >= 200);
    log.event("serve", "bound", &[]);
    let text = fixture.read();
    assert!(text.len() < 200 + "1970-01-01T00:00:00Z serve bound\n".len());
    assert!(
        text.lines()
            .next()
            .unwrap()
            .ends_with("log truncated limit=200")
    );
    assert_eq!(text.lines().count(), 2);
}

#[test]
fn append_does_not_create_a_missing_file() {
    let f = Fixture::new();
    append(&f.0.join("log"), "install", "installed", &[]);
    assert!(!f.0.join("log").exists());
}

#[test]
fn append_does_not_follow_a_symlink() {
    let f = Fixture::new();
    fs::write(f.0.join("target"), "kept\n").unwrap();
    std::os::unix::fs::symlink(f.0.join("target"), f.0.join("log")).unwrap();
    append(&f.0.join("log"), "install", "installed", &[]);
    assert_eq!(fs::read_to_string(f.0.join("target")).unwrap(), "kept\n");
}

#[test]
fn append_skips_a_directory() {
    let f = Fixture::new();
    fs::create_dir(f.0.join("log")).unwrap();
    append(&f.0.join("log"), "install", "installed", &[]);
    assert!(f.0.join("log").is_dir());
    assert_eq!(fs::read_dir(f.0.join("log")).unwrap().count(), 0);
}

#[test]
fn append_writes_one_line_without_truncating() {
    let f = Fixture::new();
    fs::write(f.0.join("log"), "kept\n").unwrap();
    let before = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    append(
        &f.0.join("log"),
        "install",
        "installed",
        &[("version", Field::Text("1.0.0"))],
    );
    let after = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let text = f.read();
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], "kept");
    let (time, event) = lines[1].split_once(' ').unwrap();
    assert!((before..=after).any(|secs| utc(secs) == time));
    assert_eq!(event, "install installed version=\"1.0.0\"");
    assert!(text.ends_with('\n'));
}

#[test]
fn stderr_caps_the_log_inode() {
    let f = Fixture::new();
    let file = f.file();
    file.set_len(LOG_MAX_BYTES + 1).unwrap();
    let alias = f.0.join("alias");
    fs::hard_link(f.0.join("log"), &alias).unwrap();
    let log = Log::stderr_file(file, &alias);
    log.event("serve", "bound", &[]);
    let text = f.read();
    assert_eq!(text.lines().count(), 2);
    assert!(
        text.lines()
            .next()
            .unwrap()
            .ends_with("log truncated limit=1048576")
    );
    assert!(text.lines().last().unwrap().ends_with("serve bound"));
}

#[test]
fn stderr_preserves_another_file_past_the_log_cap() {
    let f = Fixture::new();
    let file = f.file();
    let before = LOG_MAX_BYTES + 1;
    file.set_len(before).unwrap();
    fs::write(f.0.join("radio.log"), "kept\n").unwrap();
    let log = Log::stderr_file(file, &f.0.join("radio.log"));
    log.event("serve", "bound", &[]);
    assert!(fs::metadata(f.0.join("log")).unwrap().len() >= before);
    assert_eq!(fs::read_to_string(f.0.join("radio.log")).unwrap(), "kept\n");
}

impl Fixture {
    fn fifo(&self) -> PathBuf {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let path = self.0.join("fifo");
        let name = CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: name is a live NUL-terminated path; mkfifo retains no pointer.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        path
    }
}

#[test]
fn append_writes_nothing_to_a_fifo_with_a_reader() {
    use std::io::Read;
    let f = Fixture::new();
    let path = f.fifo();
    let mut reader = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&path)
        .unwrap();
    append(&path, "install", "installed", &[]);
    let mut bytes = [0; 256];
    let read = reader.read(&mut bytes);
    assert!(
        matches!(read, Ok(0))
            || matches!(read, Err(ref error) if error.kind() == io::ErrorKind::WouldBlock),
        "append wrote to a FIFO: {read:?}"
    );
}

#[test]
fn append_returns_without_a_fifo_reader() {
    use std::{sync::mpsc, thread, time::Duration};
    let f = Fixture::new();
    let path = f.fifo();
    let target = path.clone();
    let (done, completion) = mpsc::channel();
    let worker = thread::spawn(move || {
        append(&target, "install", "installed", &[]);
        done.send(()).unwrap();
    });
    let result = completion.recv_timeout(Duration::from_secs(1));
    // Release a blocking open before asserting, so a failing mutation leaves no worker behind.
    let _reader = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .unwrap();
    worker.join().unwrap();
    assert!(result.is_ok(), "append blocked without a FIFO reader");
}

fn page_fixture(contents: &[u8]) -> (Fixture, PathBuf) {
    let fixture = Fixture::new();
    fixture.file().write_all(contents).unwrap();
    let path = fixture.0.join("log");
    (fixture, path)
}

fn own_uid() -> u32 {
    // SAFETY: geteuid takes no arguments and has no preconditions.
    unsafe { libc::geteuid() }
}

#[test]
fn a_page_with_no_cursor_is_the_last_whole_lines_newest_last() {
    let (_f, path) = page_fixture(b"one\ntwo\nthree\nfour\npartial");
    let page = read_page(Some(&path), own_uid(), None, Some(2)).unwrap();
    assert_eq!(page.lines, ["three", "four"]);
    assert_eq!(page.cursor, 19);
    assert!(!page.more);
    assert!(!page.reset);
}

#[test]
fn a_cursor_pages_forward_and_holds_back_an_unfinished_line() {
    let (_f, path) = page_fixture(b"one\ntwo\nthree\nfour\npartial");
    let first = read_page(Some(&path), own_uid(), Some(0), Some(3)).unwrap();
    assert_eq!(first.lines, ["one", "two", "three"]);
    assert_eq!(first.cursor, 14);
    assert!(first.more);
    let second = read_page(Some(&path), own_uid(), Some(first.cursor), Some(3)).unwrap();
    assert_eq!(second.lines, ["four"]);
    assert_eq!(second.cursor, 19);
    assert!(!second.more);
    let none = read_page(Some(&path), own_uid(), Some(second.cursor), None).unwrap();
    assert!(none.lines.is_empty());
    assert_eq!(none.cursor, 19);
    assert!(!none.reset);
}

#[test]
fn a_cursor_past_the_end_reads_an_emptied_log_from_its_start() {
    let (_f, path) = page_fixture(b"log truncated limit=1048576\nfresh\n");
    let page = read_page(Some(&path), own_uid(), Some(4000), None).unwrap();
    assert_eq!(page.lines, ["log truncated limit=1048576", "fresh"]);
    assert!(page.reset);
    assert_eq!(page.cursor, 34);
}

#[test]
fn a_cursor_inside_a_line_starts_at_the_next_whole_line() {
    let (_f, path) = page_fixture(b"one\ntwo\n");
    let page = read_page(Some(&path), own_uid(), Some(1), None).unwrap();
    assert_eq!(page.lines, ["two"]);
    assert_eq!(page.cursor, 8);
}

#[test]
fn a_long_line_is_cut_on_a_char_boundary() {
    let mut text = "a".repeat(1023).into_bytes();
    text.extend("é and more".as_bytes());
    text.push(b'\n');
    let (_f, path) = page_fixture(&text);
    let page = read_page(Some(&path), own_uid(), None, None).unwrap();
    assert_eq!(page.lines, [format!("{}…", "a".repeat(1023))]);
    let bad = page_fixture(b"\xff\xfe ok\n");
    assert_eq!(
        read_page(Some(&bad.1), own_uid(), None, None)
            .unwrap()
            .lines,
        ["\u{fffd}\u{fffd} ok"]
    );
}

#[test]
fn a_page_limit_outside_one_to_two_hundred_is_refused() {
    let (_f, path) = page_fixture(b"one\n");
    for limit in [0, 201] {
        assert_eq!(
            read_page(Some(&path), own_uid(), None, Some(limit)),
            Err(PAGE_LIMIT.to_string())
        );
    }
    assert_eq!(
        read_page(Some(&path), own_uid(), None, Some(200))
            .unwrap()
            .lines,
        ["one"]
    );
}

#[test]
fn a_linked_missing_or_foreign_log_is_not_read() {
    let (f, path) = page_fixture(b"one\n");
    let link = f.0.join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert_eq!(
        read_page(Some(&link), own_uid(), None, None),
        Err(UNREADABLE.to_string())
    );
    assert_eq!(
        read_page(Some(&f.0.join("missing")), own_uid(), None, None),
        Err(UNREADABLE.to_string())
    );
    assert_eq!(
        read_page(Some(&path), own_uid().wrapping_add(1), None, None),
        Err(UNREADABLE.to_string())
    );
    assert!(!f.0.join("missing").exists());
    assert_eq!(
        read_page(None, own_uid(), None, None),
        Err(UNREADABLE.to_string())
    );
    assert_eq!(
        read_page(None, own_uid(), None, Some(0)),
        Err(PAGE_LIMIT.to_string())
    );
}

/// Lines of `width` bytes, each its newline included, filled with `fill`.
fn lines_of(count: usize, width: usize, fill: u8) -> Vec<u8> {
    let mut line = vec![fill; width - 1];
    line.push(b'\n');
    line.repeat(count)
}

#[test]
fn a_page_with_no_limit_answers_at_most_one_hundred_lines() {
    let (_f, path) = page_fixture(&lines_of(150, 4, b'n'));
    let page = read_page(Some(&path), own_uid(), None, None).unwrap();
    assert_eq!(page.lines.len(), 100);
    assert_eq!(page.cursor, 600);
    let page = read_page(Some(&path), own_uid(), Some(0), None).unwrap();
    assert_eq!(page.lines.len(), 100);
    assert_eq!(page.cursor, 400);
    assert!(page.more);
}

#[test]
fn a_log_larger_than_the_window_says_more_and_pages_on() {
    // 120 lines of 10,000 bytes: the window holds 111 whole lines, under the limit.
    let (_f, path) = page_fixture(&lines_of(120, 10_000, b'w'));
    let first = read_page(Some(&path), own_uid(), Some(0), Some(200)).unwrap();
    assert_eq!(first.lines.len(), 111);
    assert_eq!(first.lines[0], format!("{}…", "w".repeat(1024)));
    assert_eq!(first.cursor, 1_110_000);
    assert!(first.more, "lines remain past the window");
    let second = read_page(Some(&path), own_uid(), Some(first.cursor), Some(200)).unwrap();
    assert_eq!(second.lines.len(), 9);
    assert_eq!(second.cursor, 1_200_000);
    assert!(!second.more);
}

#[test]
fn a_line_longer_than_the_window_after_a_boundary_is_passed_over() {
    let mut text = b"a\n".to_vec();
    text.extend(vec![b'x'; PAGE_WINDOW as usize + 10]);
    text.extend(b"\nb\n");
    let (_f, path) = page_fixture(&text);
    let mut after = 2;
    let mut seen = Vec::new();
    for _ in 0..3 {
        let page = read_page(Some(&path), own_uid(), Some(after), None).unwrap();
        assert!(page.cursor > after || !page.more, "the cursor must move");
        seen.extend(page.lines);
        after = page.cursor;
        if !page.more {
            break;
        }
    }
    assert_eq!(seen, ["b"]);
    assert_eq!(after, text.len() as u64);
}

#[test]
fn a_cursor_at_the_end_of_a_finished_log_reads_nothing_and_stays() {
    let (_f, path) = page_fixture(b"one\ntwo\n");
    let page = read_page(Some(&path), own_uid(), Some(8), None).unwrap();
    assert!(page.lines.is_empty());
    assert_eq!(page.cursor, 8);
    assert!(!page.more);
    assert!(!page.reset);
}

#[test]
fn a_tail_keeps_a_first_line_that_starts_on_the_window_edge() {
    // The window is the last PAGE_WINDOW bytes; its first line starts right after a newline.
    let window = PAGE_WINDOW as usize;
    let mut text = b"z\n".to_vec();
    text.extend(lines_of(1, window - 111 * 10_000, b'y'));
    text.extend(lines_of(111, 10_000, b'w'));
    let (_f, path) = page_fixture(&text);
    let page = read_page(Some(&path), own_uid(), None, Some(200)).unwrap();
    assert_eq!(page.lines.len(), 112);
    assert_eq!(page.lines[0], format!("{}…", "y".repeat(1024)));
}

#[test]
fn a_line_one_byte_over_the_cut_still_gets_its_mark() {
    let mut text = vec![b'a'; 1025];
    text.push(b'\n');
    text.extend(vec![0xff; 3000]);
    text.push(b'\n');
    let (_f, path) = page_fixture(&text);
    let page = read_page(Some(&path), own_uid(), None, None).unwrap();
    assert_eq!(page.lines[0], format!("{}…", "a".repeat(1024)));
    assert_eq!(page.lines[1], format!("{}…", "\u{fffd}".repeat(341)));
}

#[test]
fn a_cursor_inside_the_unfinished_last_line_stays_where_it_is() {
    let (_f, path) = page_fixture(b"one\npartial");
    let page = read_page(Some(&path), own_uid(), Some(7), None).unwrap();
    assert!(page.lines.is_empty());
    assert_eq!(page.cursor, 7);
    assert!(!page.more);
}
