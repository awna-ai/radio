use super::*;
use crate::confirm::{Answer, OWN_WRITES_WAITING_MAX, WAITING_MAX};
use radio_client::{Member, REQUEST_MAX_BYTES, Request, Response, request, socket_path};
use radio_rooms::{Author, RoomStore};
use std::net::SocketAddr;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use std::{
    os::unix::fs::symlink,
    sync::atomic::{AtomicU64, Ordering},
    thread::{self, JoinHandle},
    time::Instant,
};

#[test]
fn build_hash_is_read_once_and_matches_the_binary() {
    let first = build_hash().unwrap();
    let second = build_hash().unwrap();
    assert!(std::ptr::eq(first, second));
    assert_eq!(
        first,
        crate::install::hash(&fs::read(std::env::current_exe().unwrap()).unwrap())
    );
}

#[path = "server/human_post_tests.rs"]
mod human_post_tests;
#[path = "server/human_write_tests.rs"]
mod human_write_tests;
#[path = "server/invite_tests.rs"]
mod invite_tests;
#[path = "server/left_personal_tests.rs"]
mod left_personal_tests;
#[path = "server/link_ops_tests.rs"]
mod link_ops_tests;
#[path = "server/marks_tests.rs"]
mod marks_tests;
#[path = "server/moderation_tests.rs"]
mod moderation_tests;
#[path = "server/name_ops_tests.rs"]
mod name_ops_tests;
#[path = "server/own_name_tests.rs"]
mod own_name_tests;
#[path = "server/person_kind_tests.rs"]
mod person_kind_tests;
#[path = "server/rate_tests.rs"]
mod rate_tests;
#[path = "server/shared_personal_tests.rs"]
pub(super) mod shared_personal_tests;
#[path = "server/shared_room_tests.rs"]
mod shared_room_tests;
#[path = "server/standing_tests.rs"]
mod standing_tests;
#[path = "server/write_network_tests.rs"]
mod write_network_tests;

pub(super) struct Fixture(PathBuf);

impl Fixture {
    pub(super) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(PathBuf::from(format!(
            "/tmp/rd-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )))
    }

    fn socket(&self) -> PathBuf {
        self.0.join("radio/radio.sock")
    }

    fn db(&self) -> PathBuf {
        self.0.join("rooms/rooms.db")
    }

    fn bind(&self) -> Server {
        Server::bind(&self.socket(), &self.db(), "test-host".into()).unwrap()
    }

    fn reader(&self) -> RoomStore {
        RoomStore::open(&self.db()).unwrap()
    }

    fn create(&self) {
        assert!(request(&self.socket(), &create()).unwrap().ok);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Finite accept loops keep test threads and store handles from outliving their fixtures.
fn start(mut server: Server, connections: usize) -> JoinHandle<()> {
    thread::spawn(move || {
        for _ in 0..connections {
            let (stream, _) = server.listener.as_ref().unwrap().accept().unwrap();
            server.serve_one(stream);
        }
    })
}

fn create() -> Request {
    Request::CreateRoom {
        shared_with: None,
        network: None,
        room: "garden".into(),
        title: "Garden".into(),
        author: None,
        drafted_from: None,
        leak_check: None,
    }
}

fn post(body: &str) -> Request {
    Request::Post {
        network: None,
        networks: false,
        room: "garden".into(),
        author: Member {
            kind: "human".into(),
            name: "sam".into(),
        },
        body: body.into(),
        drafted_from: None,
        leak_check: None,
    }
}

// macOS refuses socket options once the server has answered and closed (EINVAL); the answer is still buffered.
pub(super) fn read_timeout(stream: &UnixStream, timeout: Duration) {
    if let Err(error) = stream.set_read_timeout(Some(timeout)) {
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput, "{error}");
    }
}

// The server may answer and close before the request is half-closed.
pub(super) fn half_close(stream: &UnixStream) {
    if let Err(error) = stream.shutdown(std::net::Shutdown::Write) {
        assert_eq!(error.kind(), std::io::ErrorKind::NotConnected, "{error}");
    }
}

#[test]
fn test_clients_read_an_answer_sent_before_the_close() {
    let (stream, mut peer) = UnixStream::pair().unwrap();
    peer.write_all(b"{\"ok\":true}\n").unwrap();
    drop(peer);

    read_timeout(&stream, Duration::from_secs(1));
    half_close(&stream);
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    assert_eq!(line, "{\"ok\":true}\n");
}

fn raw_value(socket: &Path, line: &[u8]) -> serde_json::Value {
    let mut stream = UnixStream::connect(socket).unwrap();
    read_timeout(&stream, Duration::from_secs(5));
    stream.write_all(line).unwrap();
    half_close(&stream);
    let mut response = String::new();
    BufReader::new(stream).read_line(&mut response).unwrap();
    serde_json::from_str(&response).unwrap()
}

fn raw(socket: &Path, line: &[u8]) -> Response {
    serde_json::from_value(raw_value(socket, line)).unwrap()
}

#[test]
fn path_and_permissions_are_private() {
    let fixture = Fixture::new();
    assert_eq!(
        socket_path(&fixture.0),
        fixture.0.join(".local/state/radio/radio.sock")
    );
    let server = fixture.bind();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&fixture.socket()), 0o600);
    assert_eq!(mode(fixture.socket().parent().unwrap()), 0o700);
    let worker = start(server, 1);
    fixture.create();
    worker.join().unwrap();
}

#[test]
fn stale_socket_is_replaced() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.socket().parent().unwrap()).unwrap();
    drop(UnixListener::bind(fixture.socket()).unwrap());
    let worker = start(fixture.bind(), 1);
    fixture.create();
    worker.join().unwrap();
}

#[test]
fn bound_server_keeps_its_socket_until_dropped() {
    let fixture = Fixture::new();
    let server = fixture.bind();
    assert_eq!(
        Server::bind(&fixture.socket(), &fixture.db(), "other-host".into(),)
            .err()
            .unwrap(),
        "another Radio serves radio.sock"
    );
    assert!(
        fs::symlink_metadata(fixture.socket())
            .unwrap()
            .file_type()
            .is_socket()
    );
    drop(server);
    let worker = start(fixture.bind(), 1);
    fixture.create();
    worker.join().unwrap();
}

#[test]
fn racing_binds_leave_one_reachable_server() {
    let fixture = Fixture::new();
    let barrier = std::sync::Barrier::new(2);
    let results = thread::scope(|scope| {
        let workers: Vec<_> = (0..2)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    Server::bind(&fixture.socket(), &fixture.db(), "test-host".into())
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .find_map(|result| result.as_ref().err())
            .unwrap(),
        "another Radio serves radio.sock"
    );
    let server = results.into_iter().find_map(Result::ok).unwrap();
    let worker = start(server, 1);
    fixture.create();
    worker.join().unwrap();
}

#[test]
fn bind_recreates_a_lock_removed_by_its_previous_owner() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.socket().parent().unwrap()).unwrap();
    let path = fixture.socket().with_extension("sock.lock");
    let file = fs::File::create(&path).unwrap();
    // SAFETY: file is live; flock has no pointer preconditions.
    assert_eq!(unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) }, 0);
    fs::remove_file(&path).unwrap();
    drop(file);
    let _server = fixture.bind();
    assert!(path.exists());
    assert_eq!(
        fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn a_dropped_server_lets_go_of_its_lock_while_a_child_still_has_the_file() {
    let fixture = Fixture::new();
    let first = fixture.bind();
    let mut child = first._lock.child_with_a_copy();
    let refused = || Server::bind(&fixture.socket(), &fixture.db(), "test-host".into()).err();
    // No one accepts on `first`, so only its lock can refuse once its socket is gone.
    fs::remove_file(fixture.socket()).unwrap();
    assert_eq!(refused().unwrap(), "another Radio serves radio.sock");
    drop(first);
    let _second = fixture.bind();
    fs::remove_file(fixture.socket()).unwrap();
    assert_eq!(refused().unwrap(), "another Radio serves radio.sock");
    assert!(child.try_wait().unwrap().is_none());
    drop(child.stdin.take());
    child.wait().unwrap();
    assert_eq!(refused().unwrap(), "another Radio serves radio.sock");
}

#[test]
fn live_socket_is_refused_and_the_original_server_keeps_answering() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 1);
    assert_eq!(
        Server::bind(&fixture.socket(), &fixture.db(), "other-host".into(),)
            .err()
            .unwrap(),
        "another Radio serves radio.sock"
    );
    fixture.create();
    worker.join().unwrap();
}

#[test]
fn files_and_symlinks_are_refused_and_preserved() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.socket().parent().unwrap()).unwrap();
    fs::write(fixture.socket(), "keep").unwrap();
    assert_eq!(
        Server::bind(&fixture.socket(), &fixture.db(), "test-host".into(),)
            .err()
            .unwrap(),
        "radio.sock is not a socket"
    );
    assert_eq!(fs::read(fixture.socket()).unwrap(), b"keep");
    fs::remove_file(fixture.socket()).unwrap();
    let target = fixture.0.join("target");
    fs::write(&target, "keep").unwrap();
    symlink(&target, fixture.socket()).unwrap();
    assert_eq!(
        Server::bind(&fixture.socket(), &fixture.db(), "test-host".into(),)
            .err()
            .unwrap(),
        "radio.sock is not a socket"
    );
    assert!(
        fs::symlink_metadata(fixture.socket())
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
fn posts_get_sequences_and_server_owned_host_and_time() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 3);
    let before = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    fixture.create();
    for (body, seq) in [("first", 1), ("second", 2)] {
        let response = request(&fixture.socket(), &post(body)).unwrap();
        assert!(response.ok);
        assert_eq!(response.seq, Some(seq));
        assert!(response.error.is_none());
    }
    worker.join().unwrap();
    let reader = fixture.reader();
    let messages = reader.tail("garden", 10).unwrap();
    assert_eq!(messages.len(), 2);
    for (message, body) in messages.iter().zip(["first", "second"]) {
        assert_eq!(message.author_host, "test-host");
        assert_eq!(message.author, Author::human("sam"));
        assert_eq!(message.body, body);
        assert!(message.sent_at >= before);
    }
    let room = reader.room("garden").unwrap().unwrap();
    assert_eq!(room.home, "test-host");
}

#[test]
fn status_set_and_clear_report_the_removed_key() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 4);
    fixture.create();
    assert!(
        request(
            &fixture.socket(),
            &Request::StatusSet {
                network: None,
                networks: false,
                room: "garden".into(),
                key: "work".into(),
                line: "Ready".into(),
                author: Member {
                    kind: "human".into(),
                    name: "sam".into()
                },
                expires_at: None,
                drafted_from: None,
                leak_check: None,
            }
        )
        .unwrap()
        .ok
    );
    assert_eq!(
        fixture.reader().status("garden", 0.0).unwrap()[0].line,
        "Ready"
    );
    let clear = Request::StatusClear {
        network: None,
        networks: false,
        room: "garden".into(),
        key: "work".into(),
        author: Member {
            kind: "human".into(),
            name: "sam".into(),
        },
    };
    let response = request(&fixture.socket(), &clear).unwrap();
    assert!(response.ok);
    assert_eq!(response.removed, Some(true));
    assert_eq!(
        request(&fixture.socket(), &clear).unwrap().removed,
        Some(false)
    );
    assert!(fixture.reader().status("garden", 0.0).unwrap().is_empty());
    worker.join().unwrap();
}

#[test]
fn invalid_requests_return_fixed_errors_and_server_keeps_accepting() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 7);
    let mut oversized = vec![b'x'; REQUEST_MAX_BYTES + 1];
    oversized.push(b'\n');
    for (line, error) in [
        (oversized.as_slice(), "the request is too long"),
        (b"private text\n".as_slice(), "not a request"),
        (b"{\"v\":1,\"op\":\"unknown\"}\n".as_slice(), "not a request"),
        (b"{\"v\":1,\"op\":\"create_room\",\"room\":\"garden\",\"title\":\"Garden\",\"host\":\"forged\"}\n".as_slice(), "not a request"),
        (b"{\"v\":1,\"op\":\"post\",\"room\":\"garden\",\"author\":{\"kind\":\"human\",\"name\":\"sam\"},\"body\":\"hi\",\"now\":0}\n".as_slice(), "not a request"),
    ] {
        let response = raw(&fixture.socket(), line);
        assert!(!response.ok);
        assert_eq!(response.error.as_deref(), Some(error));
        assert!(response.seq.is_none());
    }
    let response = request(&fixture.socket(), &post("private text")).unwrap();
    assert!(!response.ok);
    assert_eq!(response.error.as_deref(), Some("no such room"));
    fixture.create();
    worker.join().unwrap();
}

#[test]
fn request_size_limit_includes_the_newline() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 2);
    let mut request = Request::CreateRoom {
        shared_with: None,
        network: None,
        room: "garden".into(),
        title: String::new(),
        author: None,
        drafted_from: None,
        leak_check: None,
    };
    let overhead = wire(&request).len() + 1;
    let Request::CreateRoom { title, .. } = &mut request else {
        unreachable!()
    };
    *title = "x".repeat(REQUEST_MAX_BYTES - overhead);
    let mut exact = wire(&request);
    exact.push(b'\n');
    assert_eq!(exact.len(), REQUEST_MAX_BYTES);
    assert!(raw(&fixture.socket(), &exact).ok);

    exact.insert(exact.len() - 3, b'x');
    assert_eq!(exact.len(), REQUEST_MAX_BYTES + 1);
    let response = raw(&fixture.socket(), &exact);
    assert!(!response.ok);
    assert_eq!(response.error.as_deref(), Some("the request is too long"));
    worker.join().unwrap();
}

#[test]
fn slow_request_hits_the_deadline_and_server_keeps_accepting() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind().with_deadline(Duration::from_millis(800)), 2);
    let connected = Instant::now();
    let stream = UnixStream::connect(fixture.socket()).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_millis(1500)))
        .unwrap();
    let mut writer = stream.try_clone().unwrap();
    let trickle = thread::spawn(move || {
        for _ in 0..10 {
            let _ = writer.write_all(b"x");
            thread::sleep(Duration::from_millis(200));
        }
    });
    let mut response = String::new();
    BufReader::new(stream).read_line(&mut response).unwrap();
    assert!(connected.elapsed() < Duration::from_millis(1500));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&response).unwrap(),
        serde_json::json!({"ok": false, "error": "the request took too long"})
    );
    fixture.create();
    worker.join().unwrap();
    trickle.join().unwrap();
}

#[test]
fn wrong_uid_is_refused_without_reading_or_writing_a_post() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 1);
    fixture.create();
    worker.join().unwrap();
    // SAFETY: geteuid has no arguments or memory preconditions.
    let own_uid = unsafe { libc::geteuid() };
    let worker = start(fixture.bind().with_uid(own_uid + 1), 2);
    let response = request(&fixture.socket(), &post("private text")).unwrap();
    assert!(!response.ok);
    assert_eq!(response.error.as_deref(), Some("refused: another user"));
    // No request bytes: the peer check must answer before attempting to read.
    let mut response = String::new();
    let stream = UnixStream::connect(fixture.socket()).unwrap();
    read_timeout(&stream, Duration::from_secs(1));
    BufReader::new(stream).read_line(&mut response).unwrap();
    assert_eq!(
        serde_json::from_str::<Response>(&response)
            .unwrap()
            .error
            .as_deref(),
        Some("refused: another user")
    );
    worker.join().unwrap();
    assert!(fixture.reader().tail("garden", 10).unwrap().is_empty());
}

#[test]
fn missing_server_is_reported() {
    let fixture = Fixture::new();
    assert_eq!(
        request(&fixture.socket(), &post("hi")).err().unwrap(),
        "Radio is not running"
    );
}

#[test]
fn post_is_served_while_an_unrelated_thread_is_busy() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 2);
    fixture.create();
    let (started, busy) = std::sync::mpsc::channel();
    let busy_thread = thread::spawn(move || {
        started.send(()).unwrap();
        thread::sleep(Duration::from_secs(2));
    });
    busy.recv().unwrap();
    let start = Instant::now();
    assert!(request(&fixture.socket(), &post("hi")).unwrap().ok);
    assert!(start.elapsed() < Duration::from_secs(1));
    worker.join().unwrap();
    busy_thread.join().unwrap();
}

fn wire(request: &Request) -> Vec<u8> {
    let mut value = serde_json::to_value(request).unwrap();
    value["v"] = serde_json::json!(1);
    serde_json::to_vec(&value).unwrap()
}

fn call(socket: &Path, value: serde_json::Value) -> serde_json::Value {
    let mut line = serde_json::to_vec(&value).unwrap();
    line.push(b'\n');
    raw_value(socket, &line)
}

#[test]
fn versions_are_required_and_checked_before_the_op() {
    let fixture = Fixture::new();
    let cases = [
        serde_json::json!({"op":"hello"}),
        serde_json::json!({"v":"1","op":"hello"}),
        serde_json::json!({"v":-1,"op":"hello"}),
        serde_json::json!({"v":1.5,"op":"hello"}),
        serde_json::json!({"v":4294967296u64,"op":"hello"}),
        serde_json::json!([]),
        serde_json::json!("hello"),
    ];
    let worker = start(fixture.bind(), cases.len() + 3);
    for value in cases {
        assert_eq!(
            call(&fixture.socket(), value),
            serde_json::json!({"ok":false,"error":"not a request"})
        );
    }
    for value in [
        serde_json::json!({"v":99,"op":"hello"}),
        serde_json::json!({"v":2,"op":"hello"}),
        serde_json::json!({"v":2,"op":"nonsense"}),
    ] {
        assert_eq!(
            call(&fixture.socket(), value),
            serde_json::json!({"ok":false,"error":"unsupported_version","supported":[1]})
        );
    }
    worker.join().unwrap();
}

#[test]
fn hello_names_the_version_and_all_ops() {
    for op in [
        "id",
        "link_address_add",
        "link_address_list",
        "link_address_remove",
    ] {
        assert!(radio_client::OPS.contains(&op));
    }
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 1);
    assert_eq!(
        call(&fixture.socket(), serde_json::json!({"v":1,"op":"hello"})),
        serde_json::json!({
            "ok":true,"radio":env!("CARGO_PKG_VERSION"),"protocol":{"major":1,"minor":84},"majors":[1],"ops":radio_client::OPS
        })
    );
    worker.join().unwrap();
}

fn op_samples() -> Vec<serde_json::Value> {
    let author = serde_json::json!({"kind":"human","name":"sam"});
    vec![
        serde_json::json!({"op":"hello"}),
        serde_json::json!({"op":"register","app":"lantern","app_version":"1.0.0","members":[]}),
        serde_json::json!({"op":"create_room","room":"garden","title":"Garden"}),
        serde_json::json!({"op":"post","room":"garden","author":author,"body":"hi"}),
        serde_json::json!({"op":"status_set","room":"garden","author":author,"key":"mood","line":"Ready"}),
        serde_json::json!({"op":"status_clear","room":"garden","author":author,"key":"mood"}),
        serde_json::json!({"op":"list_rooms"}),
        serde_json::json!({"op":"read","room":"garden"}),
        serde_json::json!({"op":"status","room":"garden"}),
        serde_json::json!({"op":"deliberation_convene","room":"council","title":"Council","author":author,"kind":"text","seats":[author]}),
        serde_json::json!({"op":"deliberation_turn","room":"council","author":author,"body":"hi"}),
        serde_json::json!({"op":"deliberation_state","room":"council"}),
        serde_json::json!({"op":"deliberation_result","room":"council"}),
    ]
}

#[test]
fn unknown_fields_are_refused_on_every_op_and_member() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 15);
    for mut value in op_samples() {
        assert!(serde_json::from_value::<Request>(value.clone()).is_ok());
        value["x"] = serde_json::json!(1);
        assert!(
            serde_json::from_value::<Request>(value.clone()).is_err(),
            "{value}"
        );
        value["v"] = serde_json::json!(1);
        assert_eq!(
            call(&fixture.socket(), value),
            serde_json::json!({"ok":false,"error":"not a request"})
        );
    }
    let mut value = serde_json::json!({"v":1,"op":"post","room":"garden","author":{"kind":"human","name":"sam","x":1},"body":"hi"});
    assert_eq!(
        call(&fixture.socket(), value.take()),
        serde_json::json!({"ok":false,"error":"not a request"})
    );
    let mut value = serde_json::json!({"v":1,"op":"deliberation_convene","room":"council","title":"Council","author":{"kind":"human","name":"sam"},"kind":"text","seats":[{"kind":"human","name":"sam","x":1}]});
    assert_eq!(
        call(&fixture.socket(), value.take()),
        serde_json::json!({"ok":false,"error":"not a request"})
    );
    worker.join().unwrap();
}

#[test]
fn a_refused_turn_leaves_no_post_and_the_last_seat_steps_the_round() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 8);
    let socket = fixture.socket();
    let sam = serde_json::json!({"kind":"human","name":"sam"});
    let ada = serde_json::json!({"kind":"human","name":"ada"});
    let agree = "```deliberation\nposition: agree\nitems: [\"oak\"]\n```";
    let turn = |author: &serde_json::Value, body: &str| {
        call(
            &socket,
            serde_json::json!({"v":1,"op":"deliberation_turn","room":"council","author":author,"body":body}),
        )
    };
    let posts = || {
        call(
            &socket,
            serde_json::json!({"v":1,"op":"read","room":"council"}),
        )["messages"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(
        call(
            &socket,
            serde_json::json!({"v":1,"op":"deliberation_convene","room":"council","title":"Council","author":sam,"kind":"list","n":1,"seats":[sam, ada]}),
        ),
        serde_json::json!({"ok":true})
    );
    assert_eq!(turn(&sam, agree)["seq"], 1);
    assert_eq!(
        turn(&ada, "```deliberation\nposition: agree\nsecret words\n```"),
        serde_json::json!({"ok":false,"error":"the turn holds no valid deliberation block"})
    );
    assert_eq!(
        turn(&serde_json::json!({"kind":"human","name":"kit"}), agree),
        serde_json::json!({"ok":false,"error":"not a seat","refused":true})
    );
    assert_eq!(posts(), 1);
    let stepped = turn(&ada, agree);
    assert_eq!(stepped["seq"], 2);
    assert_eq!(stepped["deliberation"]["round"], 1);
    assert_eq!(stepped["deliberation"]["outcome"], "agreed");
    assert_eq!(posts(), 2);
    assert_eq!(
        call(
            &socket,
            serde_json::json!({"v":1,"op":"deliberation_result","room":"council"}),
        )["result"]["answer"],
        serde_json::json!(["oak"])
    );
    worker.join().unwrap();
}

#[test]
fn bind_makes_the_home_room_once() {
    let fixture = Fixture::new();
    drop(fixture.bind());
    drop(fixture.bind());
    let rooms = fixture.reader().rooms(None, 500).unwrap();
    assert_eq!(rooms.len(), 1);
    assert_eq!(
        (
            &*rooms[0].id,
            &*rooms[0].home,
            &*rooms[0].title,
            rooms[0].last_seq
        ),
        ("test-host", "test-host", "Room on test-host", 0)
    );
}

fn register(members: Vec<Member>) -> Request {
    Request::Register {
        app: "lantern".into(),
        app_version: "1.0.0".into(),
        members: members.into_iter().map(Into::into).collect(),
    }
}
fn helper() -> Member {
    Member {
        kind: "helper".into(),
        name: "juniper".into(),
    }
}

#[test]
fn membership_is_checked_afresh_for_every_write() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 10);
    fixture.create();
    let socket = fixture.socket();
    let member_post = Request::Post {
        network: None,
        networks: false,
        room: "garden".into(),
        author: helper(),
        body: "hi".into(),
        drafted_from: None,
        leak_check: None,
    };
    let set = Request::StatusSet {
        network: None,
        networks: false,
        room: "garden".into(),
        key: "mood".into(),
        line: "Ready".into(),
        author: helper(),
        expires_at: None,
        drafted_from: None,
        leak_check: None,
    };
    let clear = Request::StatusClear {
        network: None,
        networks: false,
        room: "garden".into(),
        key: "mood".into(),
        author: helper(),
    };
    let refused = request(&socket, &member_post).unwrap();
    assert_eq!(
        (refused.error.as_deref(), refused.refused),
        (Some("not a member"), Some(true))
    );
    assert!(request(&socket, &register(vec![helper()])).unwrap().ok);
    assert_eq!(request(&socket, &member_post).unwrap().seq, Some(1));
    assert_eq!(request(&socket, &set).unwrap().seq, Some(2));
    assert!(request(&socket, &register(vec![])).unwrap().ok);
    for op in [&member_post, &set, &clear] {
        let refused = request(&socket, op).unwrap();
        assert_eq!(
            (refused.error.as_deref(), refused.refused),
            (Some("not a member"), Some(true))
        );
    }
    assert_eq!(request(&socket, &post("hello")).unwrap().seq, Some(3));
    worker.join().unwrap();
    assert_eq!(fixture.reader().tail("garden", 10).unwrap().len(), 3);
}

#[test]
fn ownership_refusals_and_clear_sequences() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 6);
    fixture.create();
    assert!(
        request(&fixture.socket(), &register(vec![helper()]))
            .unwrap()
            .ok
    );
    let mut set = Request::StatusSet {
        network: None,
        networks: false,
        room: "garden".into(),
        key: "mood".into(),
        line: "Ready".into(),
        author: Member {
            kind: "human".into(),
            name: "sam".into(),
        },
        expires_at: Some(f64::MAX),
        drafted_from: None,
        leak_check: None,
    };
    assert_eq!(request(&fixture.socket(), &set).unwrap().seq, Some(1));
    if let Request::StatusSet { author, .. } = &mut set {
        *author = helper();
    }
    let refused = request(&fixture.socket(), &set).unwrap();
    assert_eq!(
        (refused.error.as_deref(), refused.refused),
        (Some(radio_rooms::OWNED), Some(true))
    );
    let refused = request(
        &fixture.socket(),
        &Request::StatusClear {
            network: None,
            networks: false,
            room: "garden".into(),
            key: "mood".into(),
            author: helper(),
        },
    )
    .unwrap();
    assert_eq!(
        (refused.error.as_deref(), refused.refused),
        (Some(radio_rooms::OWNED), Some(true))
    );
    let cleared = request(
        &fixture.socket(),
        &Request::StatusClear {
            network: None,
            networks: false,
            room: "garden".into(),
            key: "mood".into(),
            author: Member {
                kind: "human".into(),
                name: "ada".into(),
            },
        },
    )
    .unwrap();
    assert_eq!((cleared.removed, cleared.seq), (Some(true), Some(2)));
    worker.join().unwrap();
}

#[test]
fn reads_have_defaults_limits_room_checks_and_live_status() {
    let fixture = Fixture::new();
    let mut server = fixture.bind();
    server
        .store
        .create_room("garden", "test-host", "Garden", now().unwrap(), "local")
        .unwrap();
    for _ in 0..501 {
        server
            .store
            .post(
                "garden",
                "test-host",
                &Author::human("sam"),
                "hi",
                now().unwrap(),
            )
            .unwrap();
    }
    server
        .store
        .set_status(
            "garden",
            "plan",
            "Ready",
            "test-host",
            &Author::human("sam"),
            None,
            now().unwrap(),
        )
        .unwrap();
    server
        .store
        .set_status(
            "garden",
            "old",
            "Expired",
            "test-host",
            &Author::human("sam"),
            Some(2.0),
            1.0,
        )
        .unwrap();
    let worker = start(server, 10);
    let socket = fixture.socket();
    let rooms = request(
        &socket,
        &Request::ListRooms {
            networks: false,
            after: None,
            limit: None,
        },
    )
    .unwrap()
    .rooms
    .unwrap();
    assert_eq!(rooms.len(), 2);
    assert_eq!((&*rooms[0].id, rooms[0].last_seq), ("garden", 503));
    assert_eq!(
        (
            &*rooms[1].id,
            &*rooms[1].home,
            &*rooms[1].title,
            rooms[1].last_seq
        ),
        ("test-host", "test-host", "Room on test-host", 0)
    );
    let read = |since, limit| Request::Read {
        networks: false,
        room: "garden".into(),
        since,
        limit,
        reader: None,
    };
    let tail = request(&socket, &read(None, None))
        .unwrap()
        .messages
        .unwrap();
    assert_eq!((tail.len(), tail[0].seq, tail[49].seq), (50, 454, 503));
    let since = request(&socket, &read(Some(0), None))
        .unwrap()
        .messages
        .unwrap();
    assert_eq!((since.len(), since[0].seq, since[499].seq), (500, 1, 500));
    let last = request(&socket, &read(Some(501), Some(1)))
        .unwrap()
        .messages
        .unwrap();
    assert_eq!((last.len(), last[0].seq), (1, 502));
    let tail = request(&socket, &read(None, Some(2)))
        .unwrap()
        .messages
        .unwrap();
    assert_eq!((tail.len(), tail[0].seq, tail[1].seq), (2, 502, 503));
    for limit in [0, 501] {
        assert_eq!(
            request(&socket, &read(None, Some(limit)))
                .unwrap()
                .error
                .as_deref(),
            Some("not a limit")
        );
    }
    let status = request(
        &socket,
        &Request::Status {
            networks: false,
            room: "garden".into(),
        },
    )
    .unwrap()
    .status
    .unwrap();
    assert_eq!(status.len(), 1);
    assert_eq!(status[0].key, "plan");
    for op in [
        Request::Read {
            networks: false,
            room: "missing".into(),
            since: None,
            limit: None,
            reader: None,
        },
        Request::Status {
            networks: false,
            room: "missing".into(),
        },
    ] {
        assert_eq!(
            request(&socket, &op).unwrap().error.as_deref(),
            Some("no such room")
        );
    }
    worker.join().unwrap();
}

#[test]
fn largest_escaped_read_fits_the_client_cap_and_parses() {
    let fixture = Fixture::new();
    let mut server = fixture.bind().with_answer_deadline(Duration::from_secs(30));
    let body = "\"\\".repeat(2048);
    assert_eq!(body.len(), 4096);
    for _ in 0..500 {
        server
            .store
            .post(
                "test-host",
                "test-host",
                &Author::human("sam"),
                &body,
                now().unwrap(),
            )
            .unwrap();
    }
    let worker = start(server, 1);
    // Debug encoding under load can exceed the client's 5 s wait, so read with a 30 s hang
    // detector and check the client's cap here; radio-client's socket tests cover the cap itself.
    let mut stream = UnixStream::connect(fixture.socket()).unwrap();
    read_timeout(&stream, Duration::from_secs(30));
    stream
        .write_all(b"{\"v\":1,\"op\":\"read\",\"room\":\"test-host\",\"since\":0,\"limit\":500}\n")
        .unwrap();
    half_close(&stream);
    let mut line = Vec::new();
    BufReader::new((&stream).take((radio_client::RESPONSE_MAX_BYTES + 1) as u64))
        .read_until(b'\n', &mut line)
        .unwrap();
    assert!(line.ends_with(b"\n"));
    line.pop();
    assert!(
        line.len() < radio_client::RESPONSE_MAX_BYTES,
        "the answer exceeds the client's response cap"
    );
    let response: Response = serde_json::from_slice(&line).unwrap();
    assert!(response.ok);
    let messages = response.messages.unwrap();
    assert_eq!(messages.len(), 500);
    for (index, message) in messages.iter().enumerate() {
        assert_eq!(message.body, body);
        assert_eq!(message.seq, index as u64 + 1);
    }
    worker.join().unwrap();
}

#[test]
fn wrong_uid_refuses_hello_before_reading() {
    let fixture = Fixture::new();
    // SAFETY: geteuid has no arguments or memory preconditions.
    let uid = unsafe { libc::geteuid() };
    let worker = start(fixture.bind().with_uid(uid.wrapping_add(1)), 2);
    let response = request(&fixture.socket(), &Request::Hello {}).unwrap();
    assert_eq!(
        (response.error.as_deref(), response.refused),
        (Some("refused: another user"), Some(true))
    );
    let stream = UnixStream::connect(fixture.socket()).unwrap();
    read_timeout(&stream, Duration::from_secs(1));
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&line).unwrap(),
        serde_json::json!({"ok":false,"error":"refused: another user","refused":true})
    );
    worker.join().unwrap();
}

#[test]
fn request_framing_requires_newline_and_ignores_second_line() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 2);
    assert_eq!(
        raw(&fixture.socket(), b"{\"v\":1,\"op\":\"hello\"}")
            .error
            .as_deref(),
        Some("not a request")
    );
    assert!(raw(&fixture.socket(), b"{\"v\":1,\"op\":\"hello\"}\nnot json\n").ok);
    worker.join().unwrap();
}

#[test]
fn lock_symlink_is_not_followed() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.socket().parent().unwrap()).unwrap();
    let target = fixture.0.join("target");
    fs::write(&target, "keep").unwrap();
    symlink(&target, fixture.socket().with_extension("sock.lock")).unwrap();
    assert_eq!(
        Server::bind(&fixture.socket(), &fixture.db(), "test-host".into())
            .err()
            .as_deref(),
        Some("radio.sock could not be set up")
    );
    assert_eq!(fs::read(&target).unwrap(), b"keep");
}

#[test]
fn live_socket_without_our_lock_is_preserved() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.socket().parent().unwrap()).unwrap();
    let listener = UnixListener::bind(fixture.socket()).unwrap();
    assert_eq!(
        Server::bind(&fixture.socket(), &fixture.db(), "test-host".into())
            .err()
            .as_deref(),
        Some("another Radio serves radio.sock")
    );
    assert!(
        fs::symlink_metadata(fixture.socket())
            .unwrap()
            .file_type()
            .is_socket()
    );
    drop(listener);
}

#[test]
fn a_four_kib_body_can_double_when_escaped() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 3);
    fixture.create();
    let body = "\"".repeat(4096);
    assert!(wire(&post(&body)).len() > 8192);
    assert_eq!(
        request(&fixture.socket(), &post(&body)).unwrap().seq,
        Some(1)
    );
    assert_eq!(
        request(&fixture.socket(), &post(&"\"".repeat(4097)))
            .unwrap()
            .error
            .as_deref(),
        Some("the message is empty or too long")
    );
    worker.join().unwrap();
}

#[test]
fn unread_answer_hits_the_deadline_and_server_keeps_accepting() {
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_answer_deadline(Duration::from_millis(300));
    server
        .store
        .create_room("garden", "test-host", "Garden", 0.0, "local")
        .unwrap();
    let body = "x".repeat(4096);
    for _ in 0..500 {
        server
            .store
            .post("garden", "test-host", &Author::human("sam"), &body, 0.0)
            .unwrap();
    }
    let (finished, completion) = std::sync::mpsc::channel();
    let worker = thread::spawn(move || {
        let (stream, _) = server.listener.as_ref().unwrap().accept().unwrap();
        server.serve_one(stream);
        finished.send(Instant::now()).unwrap();
        let (stream, _) = server.listener.as_ref().unwrap().accept().unwrap();
        server.serve_one(stream);
    });
    let mut client = UnixStream::connect(fixture.socket()).unwrap();
    client
        .write_all(b"{\"v\":1,\"op\":\"read\",\"room\":\"garden\",\"limit\":500}\n")
        .unwrap();
    // Time from the first byte: the store read and encoding precede the deadline's clock.
    read_timeout(&client, Duration::from_secs(30));
    client.read_exact(&mut [0u8; 1]).unwrap();
    let writing = Instant::now();
    let finished = completion.recv_timeout(Duration::from_secs(30));
    // Release the blocked writer even when the deadline assertion will fail.
    drop(client);
    let hello = request(&fixture.socket(), &Request::Hello {}).unwrap();
    worker.join().unwrap();
    assert!(
        finished.is_ok(),
        "serve_one did not return within 30 seconds"
    );
    assert!(
        finished.unwrap().saturating_duration_since(writing) < Duration::from_secs(3),
        "the write ran 3 seconds or more past the first byte; its answer deadline is 300 ms"
    );
    assert!(hello.ok);
    assert!(hello.protocol.is_some());
}

#[test]
fn room_lists_are_paged_and_validate_limits() {
    let fixture = Fixture::new();
    let mut server = fixture.bind();
    for i in 0..500 {
        server
            .store
            .create_room(&format!("r{i:03}"), "node-a", "Room", 1.0, "local")
            .unwrap();
    }
    let worker = start(server, 7);
    let socket = fixture.socket();
    let first = raw(&socket, b"{\"v\":1,\"op\":\"list_rooms\"}\n");
    let after = &first.rooms.as_ref().unwrap().last().unwrap().id;
    let second = raw(
        &socket,
        format!("{{\"v\":1,\"op\":\"list_rooms\",\"after\":\"{after}\"}}\n").as_bytes(),
    );
    let limited = raw(
        &socket,
        b"{\"v\":1,\"op\":\"list_rooms\",\"after\":\"r000x\",\"limit\":1}\n",
    );
    let empty = raw(
        &socket,
        b"{\"v\":1,\"op\":\"list_rooms\",\"after\":\"z\"}\n",
    );
    let mut invalid = Vec::new();
    for limit in [0, 501, u32::MAX] {
        invalid.push(raw(
            &socket,
            format!("{{\"v\":1,\"op\":\"list_rooms\",\"limit\":{limit}}}\n").as_bytes(),
        ));
    }
    worker.join().unwrap();
    let first = first.rooms.unwrap();
    assert_eq!(first.len(), 500);
    assert_eq!(first.last().unwrap().id, "r499");
    let second = second.rooms.unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].id, "test-host");
    assert_eq!(limited.rooms.unwrap()[0].id, "r001");
    assert!(empty.rooms.unwrap().is_empty());
    for response in invalid {
        assert_eq!(response.error.as_deref(), Some("not a limit"));
    }
}

#[test]
fn largest_room_page_fits_and_round_trips_through_the_client() {
    let fixture = Fixture::new();
    let mut server = fixture.bind();
    let home = "😀".repeat(62) + "\"\\";
    let title = "😀".repeat(118) + "\"\\";
    for i in 0..500 {
        let id = format!("r{i:063}");
        server
            .store
            .create_room(&id, &home, &title, 1.0, "local")
            .unwrap();
    }
    let worker = start(server, 1);
    let response = request(
        &fixture.socket(),
        &Request::ListRooms {
            networks: false,
            after: None,
            limit: None,
        },
    )
    .unwrap();
    worker.join().unwrap();
    let rooms = response.rooms.as_ref().unwrap();
    assert_eq!(rooms.len(), 500);
    assert!(serde_json::to_vec(&response).unwrap().len() + 1 < radio_client::RESPONSE_MAX_BYTES);
    for (i, room) in rooms.iter().enumerate() {
        assert_eq!(room.id, format!("r{i:063}"));
        assert_eq!(room.home, home);
        assert_eq!(room.title, title);
    }
}

#[test]
fn creating_an_existing_room_over_the_socket_names_the_conflict() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 2);
    fixture.create();
    let response = request(&fixture.socket(), &create()).unwrap();
    worker.join().unwrap();
    assert_eq!(
        serde_json::to_value(response).unwrap(),
        serde_json::json!({"ok":false,"error":"the room already exists"})
    );
}

#[test]
fn id_creates_one_private_key_and_returns_only_its_public_id() {
    let fixture = Fixture::new();
    let link = fixture.0.join(".config/radio");
    let worker = start(fixture.bind().with_link_dir(link.clone()), 2);
    let first = raw_value(&fixture.socket(), b"{\"v\":1,\"op\":\"id\"}\n");
    let second = raw_value(&fixture.socket(), b"{\"v\":1,\"op\":\"id\"}\n");
    worker.join().unwrap();
    assert_eq!(first, second);
    assert_eq!(first["ok"], true);
    let id = first["id"].as_str().unwrap();
    assert_eq!(id.len(), 64);
    assert!(
        id.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    assert_eq!(
        fs::metadata(&link).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let path = link.join("node.key");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let bytes = fs::read(path).unwrap();
    assert_eq!(bytes.len(), 32);
    let secret_hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let line = serde_json::to_string(&first).unwrap();
    assert!(!line.contains(&secret_hex));
    let hex_runs: Vec<_> = line
        .split(|c: char| !c.is_ascii_hexdigit())
        .filter(|part| part.len() == 64)
        .collect();
    assert_eq!(hex_runs, [id]);
    assert_eq!(first.as_object().unwrap().len(), 2);
}

#[test]
fn id_refuses_a_loose_key_without_stopping_rooms_or_repairing_it() {
    let fixture = Fixture::new();
    let link = fixture.0.join(".config/radio");
    fs::create_dir_all(&link).unwrap();
    let key = link.join("node.key");
    let bytes = [7; 32];
    fs::write(&key, bytes).unwrap();
    fs::set_permissions(&key, fs::Permissions::from_mode(0o644)).unwrap();
    let worker = start(fixture.bind().with_link_dir(link), 4);
    fixture.create();
    let answer = raw_value(&fixture.socket(), b"{\"v\":1,\"op\":\"id\"}\n");
    let posted = request(&fixture.socket(), &post("hello")).unwrap();
    let read = request(
        &fixture.socket(),
        &Request::Read {
            networks: false,
            room: "garden".into(),
            since: None,
            limit: None,
            reader: None,
        },
    )
    .unwrap();
    worker.join().unwrap();
    assert_eq!(
        answer,
        serde_json::json!({"ok":false,"error":"the link key is open to others"})
    );
    assert!(fs::read(&key).unwrap() == bytes);
    assert_eq!(
        fs::metadata(key).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert!(posted.ok);
    assert!(read.ok);
    assert_eq!(read.messages.unwrap()[0].body, "hello");
}

#[test]
fn id_without_a_link_folder_reports_not_set_up() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 1);
    let answer = raw_value(&fixture.socket(), b"{\"v\":1,\"op\":\"id\"}\n");
    worker.join().unwrap();
    assert_eq!(
        answer,
        serde_json::json!({"ok":false,"error":"the link is not set up"})
    );
}

fn logged_request(line: &[u8], wrong_uid: bool) -> String {
    let fixture = Fixture::new();
    let mut server = fixture.bind();
    let path = fixture.0.join("events");
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    server = server.with_log(crate::log::Log::to_file(file, crate::log::LOG_MAX_BYTES));
    if wrong_uid {
        let uid = server.own_uid.wrapping_add(1);
        server = server.with_uid(uid);
    }
    let worker = start(server, 1);
    let response = raw(&fixture.socket(), line);
    assert!(!response.ok);
    worker.join().unwrap();
    let text = fs::read_to_string(path).unwrap();
    text.lines()
        .map(|line| line.split_once(' ').unwrap().1)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn log_refused_post_omits_client_text() {
    let text = logged_request(br#"{"v":1,"op":"post","room":"test-host","author":{"kind":"kiteapp-agent","name":"wren"},"body":"quiet garden words"}
"#, false);
    assert_eq!(text, "serve refused op=\"post\" error=\"not a member\"");
    assert!(!text.contains("quiet garden words"));
    assert!(!text.contains("wren"));
}
#[test]
fn log_missing_room() {
    assert_eq!(
        logged_request(b"{\"v\":1,\"op\":\"read\",\"room\":\"missing\"}\n", false),
        "serve failed op=\"read\" error=\"no such room\""
    );
}
#[test]
fn log_invalid_json() {
    assert_eq!(
        logged_request(b"not json\n", false),
        "serve failed op=\"unknown\" error=\"not a request\""
    );
}
#[test]
fn log_unknown_op() {
    assert_eq!(
        logged_request(b"{\"v\":1,\"op\":\"quiet garden words\\nwren\"}\n", false),
        "serve failed op=\"unknown\" error=\"not a request\""
    );
}
#[test]
fn log_missing_op() {
    assert_eq!(
        logged_request(b"{\"v\":1}\n", false),
        "serve failed op=\"unknown\" error=\"not a request\""
    );
}
#[test]
fn log_wrong_uid() {
    // SAFETY: geteuid has no arguments or memory preconditions.
    let uid = unsafe { libc::geteuid() };
    assert_eq!(
        logged_request(b"", true),
        format!("serve refused op=\"unknown\" error=\"refused: another user\" uid={uid}")
    );
}
#[test]
fn log_unsupported_version() {
    assert_eq!(
        logged_request(b"{\"v\":2,\"op\":\"hello\"}\n", false),
        "serve failed op=\"hello\" error=\"unsupported_version\""
    );
}
#[test]
fn log_successful_hello_and_post_are_quiet() {
    let fixture = Fixture::new();
    let server = fixture.bind();
    let path = fixture.0.join("events");
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    let worker = start(server.with_log(crate::log::Log::to_file(file, 1024)), 2);
    assert!(request(&fixture.socket(), &Request::Hello {}).unwrap().ok);
    let mut message = post("quiet garden words");
    if let Request::Post { room, .. } = &mut message {
        *room = "test-host".into();
    }
    assert!(request(&fixture.socket(), &message).unwrap().ok);
    worker.join().unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "");
}

#[test]
fn log_unanswered_hello_is_the_only_event() {
    let fixture = Fixture::new();
    let server = fixture.bind().with_answer_deadline(Duration::ZERO);
    let path = fixture.0.join("events");
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    let worker = start(
        server.with_log(Log::to_file(file, crate::log::LOG_MAX_BYTES)),
        1,
    );
    let mut client = UnixStream::connect(fixture.socket()).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    client.write_all(b"{\"v\":1,\"op\":\"hello\"}\n").unwrap();
    let mut answer = String::new();
    BufReader::new(client).read_to_string(&mut answer).unwrap();
    worker.join().unwrap();
    assert!(answer.is_empty());
    let text = fs::read_to_string(path).unwrap();
    let events: Vec<_> = text
        .lines()
        .map(|line| line.split_once(' ').unwrap().1)
        .collect();
    assert_eq!(events, ["serve unanswered op=\"hello\""]);
}

#[test]
fn fleet_and_join_codes_cross_the_socket_without_logging_secrets() {
    let fixture = Fixture::new();
    let link = fixture.0.join(".config/radio");
    let log_path = fixture.0.join("radio.log");
    let server = fixture.bind();
    let log = Log::to_file(fs::File::create(&log_path).unwrap(), u64::MAX);
    let worker = start(
        server
            .with_link_dir(link)
            .with_fleet_db(fixture.0.join("fleet.db"))
            .with_log(log),
        11,
    );
    let send = |value: serde_json::Value| {
        let mut line = serde_json::to_vec(&value).unwrap();
        line.push(b'\n');
        raw_value(&fixture.socket(), &line)
    };
    assert_eq!(
        send(serde_json::json!({"v":1,"op":"code_create"})),
        serde_json::json!({"ok":false,"error":"not in a fleet"})
    );
    let id = send(serde_json::json!({"v":1,"op":"id"}))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let found = send(serde_json::json!({"v":1,"op":"fleet_init","name":"garden"}));
    assert_eq!(found["ok"], true);
    assert_eq!(found["fleet"]["founder"], id);
    assert_eq!(found["fleet"]["name"], "garden");
    assert_eq!(found["fleet"]["version"], 1);
    let recovery = PathBuf::from(found["recovery_file"].as_str().unwrap());
    assert!(recovery.is_absolute());
    assert_eq!(
        fs::metadata(&recovery).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let recovery = fs::read(&recovery).unwrap();
    assert_eq!(recovery.len(), 65);
    assert_eq!(recovery[64], b'\n');
    assert!(
        recovery[..64]
            .iter()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
    );
    let recovery_secret = std::str::from_utf8(&recovery[..64]).unwrap();
    assert!(!found.to_string().contains(recovery_secret));
    assert_eq!(
        send(serde_json::json!({"v":1,"op":"fleet_init","name":"orchard"})),
        serde_json::json!({"ok":false,"error":"already in a fleet"})
    );
    let before = now().unwrap();
    let created = send(serde_json::json!({"v":1,"op":"code_create","name":"orchard"}));
    let after = now().unwrap();
    assert_eq!(created["ok"], true);
    let text = created["code"].as_str().unwrap();
    let code = radio_link::code::JoinCode::parse(text).unwrap();
    assert_eq!(code.fleet, found["fleet"]["id"].as_str().unwrap());
    assert_eq!(code.inviter.to_string(), id);
    assert!(code.hints.direct.is_empty());
    let expires = created["expires_at"].as_f64().unwrap();
    assert!((before + 1800.0..=after + 1800.0).contains(&expires));
    let listed = send(serde_json::json!({"v":1,"op":"code_list"}));
    let rows = listed["codes"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], created["code_id"]);
    assert_eq!(rows[0]["name"], "orchard");
    assert_eq!(rows[0]["uses"], 1);
    let mut fields: Vec<_> = rows[0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort();
    assert_eq!(fields, ["created", "expires_at", "id", "name", "uses"]);
    let secret = text.split('.').nth(3).unwrap();
    assert!(!listed.to_string().contains(text));
    assert!(!listed.to_string().contains(secret));
    for removed in [true, false] {
        assert_eq!(
            send(serde_json::json!({"v":1,"op":"code_revoke","id":created["code_id"]})),
            serde_json::json!({"ok":true,"removed":removed})
        );
    }
    assert_eq!(
        send(serde_json::json!({"v":1,"op":"code_list"})),
        serde_json::json!({"ok":true,"codes":[]})
    );
    assert_eq!(
        send(serde_json::json!({"v":1,"op":"code_create","ttl":59})),
        serde_json::json!({"ok":false,"error":"not a code lifetime"})
    );
    // A hostile failure must not carry its supplied secret into the log either.
    assert_eq!(
        send(serde_json::json!({"v":1,"op":"code_revoke","id":text})),
        serde_json::json!({"ok":false,"error":"not a code id"})
    );
    worker.join().unwrap();
    let log = fs::read_to_string(log_path).unwrap();
    assert!(log.contains("not a code lifetime"));
    assert!(!log.contains(recovery_secret));
    assert!(!log.contains(secret));
    assert!(!log.contains(text));
}

#[test]
fn fleet_ops_need_both_link_and_fleet_paths() {
    for configured in [false, true] {
        let fixture = Fixture::new();
        let server = fixture.bind();
        let server = if configured {
            server.with_link_dir(fixture.0.join("link"))
        } else {
            server.with_fleet_db(fixture.0.join("fleet.db"))
        };
        let worker = start(server, 10);
        for value in [
            serde_json::json!({"v":1,"op":"fleet_init","name":"garden"}),
            serde_json::json!({"v":1,"op":"code_create"}),
            serde_json::json!({"v":1,"op":"code_list"}),
            serde_json::json!({"v":1,"op":"code_revoke","id":"0000000000000000"}),
            serde_json::json!({"v":1,"op":"computer_list"}),
            serde_json::json!({"v":1,"op":"computer_accept","computer":"meadow"}),
            serde_json::json!({"v":1,"op":"computer_block","computer":"meadow"}),
            serde_json::json!({"v":1,"op":"computer_trust","computer":"meadow"}),
            serde_json::json!({"v":1,"op":"resign","app":"lantern"}),
            serde_json::json!({"v":1,"op":"computer_records","app":"lantern"}),
        ] {
            let mut line = serde_json::to_vec(&value).unwrap();
            line.push(b'\n');
            assert_eq!(
                raw_value(&fixture.socket(), &line),
                serde_json::json!({"ok":false,"error":"the link is not set up"})
            );
        }
        worker.join().unwrap();
    }
}

#[test]
fn recovery_folder_is_absolute_even_with_a_relative_home() {
    let absolute = absolute_link_dir(Path::new(".")).unwrap();
    assert!(absolute.is_absolute());
    assert_eq!(
        absolute,
        std::env::current_dir().unwrap().canonicalize().unwrap()
    );
    let fixture = Fixture::new();
    assert_eq!(
        absolute_link_dir(&fixture.0),
        Err("the link folder is not usable")
    );
}

#[test]
fn computers_cross_the_socket() {
    use radio_link::{
        SecretKey,
        fleet_db::FleetDb,
        membership::{self, RecordBody},
    };

    let fixture = Fixture::new();
    let link = fixture.0.join(".config/radio");
    let fleet_path = fixture.0.join("fleet.db");
    let log_path = fixture.0.join("radio.log");
    let server = fixture
        .bind()
        .with_link_dir(link.clone())
        .with_fleet_db(fleet_path.clone())
        .with_log(Log::to_file(fs::File::create(&log_path).unwrap(), u64::MAX));
    let worker = start(server, 10);
    let send = |request: &Request| {
        let mut value = serde_json::to_value(request).unwrap();
        value["v"] = 1.into();
        let mut line = serde_json::to_vec(&value).unwrap();
        line.push(b'\n');
        raw_value(&fixture.socket(), &line)
    };
    assert_eq!(
        send(&Request::ComputerList {}),
        serde_json::json!({"ok":false,"error":"not in a fleet"})
    );
    let found = send(&Request::FleetInit {
        name: "garden".into(),
    });
    assert_eq!(found["ok"], true);
    let created = send(&Request::CodeCreate {
        name: None,
        ttl: None,
    });
    assert_eq!(created["ok"], true);
    let code = radio_link::code::JoinCode::parse(created["code"].as_str().unwrap()).unwrap();
    let node = radio_link::key::load_or_create(&link).unwrap();
    let meadow = SecretKey::from_bytes(&[21; 32]);
    let lantern = SecretKey::from_bytes(&[22; 32]);
    let mut db = FleetDb::open(&fleet_path).unwrap();
    db.admit(
        &node,
        "test-host",
        &[],
        &code,
        &meadow.public(),
        "meadow",
        &["127.0.0.1:7000".parse().unwrap()],
        &membership::consent(
            &meadow,
            &code.fleet,
            &node.public().to_string(),
            "meadow",
            &["127.0.0.1:7000".parse().unwrap()],
        ),
        now().unwrap(),
    )
    .unwrap();
    let introduction = membership::sign(
        RecordBody::Introduction {
            fleet: found["fleet"]["id"].as_str().unwrap().into(),
            inviter: meadow.public().to_string(),
            counter: 1,
            newcomer: lantern.public().to_string(),
            name: "lantern".into(),
            addrs: vec!["127.0.0.1:7001".parse().unwrap()],
            consent: membership::consent(
                &lantern,
                &code.fleet,
                &meadow.public().to_string(),
                "lantern",
                &["127.0.0.1:7001".parse().unwrap()],
            ),
        },
        &meadow,
    );
    db.apply(&node.public(), "test-host", &introduction, now().unwrap())
        .unwrap();
    let mut lantern_row = serde_json::json!({
        "id":lantern.public().to_string(), "name":"lantern", "state":"pending",
        "invited_by":meadow.public().to_string(), "trusted":false, "last_seen":null
    });
    let mut meadow_row = serde_json::json!({
        "id":meadow.public().to_string(), "name":"meadow", "state":"accepted",
        "invited_by":node.public().to_string(), "trusted":false, "last_seen":null
    });
    assert_eq!(
        send(&Request::ComputerList {}),
        serde_json::json!({"ok":true,"computers":[lantern_row,meadow_row]})
    );
    assert_eq!(
        send(&Request::ComputerTrust {
            computer: "lantern".into()
        }),
        serde_json::json!({"ok":false,"error":"only an accepted computer can be trusted"})
    );
    lantern_row["state"] = "accepted".into();
    assert_eq!(
        send(&Request::ComputerAccept {
            computer: "lantern".into()
        }),
        serde_json::json!({"ok":true,"computer":lantern_row})
    );
    lantern_row["state"] = "blocked".into();
    assert_eq!(
        send(&Request::ComputerBlock {
            computer: "lantern".into()
        }),
        serde_json::json!({"ok":true,"computer":lantern_row})
    );
    lantern_row["state"] = "accepted".into();
    assert_eq!(
        send(&Request::ComputerAccept {
            computer: lantern.public().to_string()
        }),
        serde_json::json!({"ok":true,"computer":lantern_row})
    );
    meadow_row["trusted"] = true.into();
    assert_eq!(
        send(&Request::ComputerTrust {
            computer: "meadow".into()
        }),
        serde_json::json!({"ok":true,"computer":meadow_row})
    );
    // Invalid input must not leak its supplied name into a failure log either.
    assert_eq!(
        send(&Request::ComputerBlock {
            computer: "Meadow".into()
        }),
        serde_json::json!({"ok":false,"error":"not a computer"})
    );
    worker.join().unwrap();
    let log = fs::read_to_string(log_path).unwrap();
    assert!(log.contains("only an accepted computer can be trusted"));
    assert!(log.contains("not a computer"));
    assert!(!log.to_ascii_lowercase().contains("meadow"));
    assert!(!log.contains("lantern"));
}

#[test]
fn records_cross_the_socket() {
    use radio_link::{
        SecretKey,
        computer_record::{self, ComputerBody},
        fleet_db::FleetDb,
        membership,
    };

    let fixture = Fixture::new();
    let link = fixture.0.join(".config/radio");
    let fleet_path = fixture.0.join("fleet.db");
    let log_path = fixture.0.join("radio.log");
    let server = fixture
        .bind()
        .with_link_dir(link.clone())
        .with_fleet_db(fleet_path.clone())
        .with_log(Log::to_file(fs::File::create(&log_path).unwrap(), u64::MAX));
    let worker = start(server, 18);
    let send = |request: &Request| {
        let mut value = serde_json::to_value(request).unwrap();
        value["v"] = 1.into();
        let mut line = serde_json::to_vec(&value).unwrap();
        line.push(b'\n');
        raw_value(&fixture.socket(), &line)
    };
    let resign = |section: Option<&str>, roles: Option<Vec<String>>| Request::Resign {
        app: "lantern".into(),
        section: section.map(String::from),
        roles,
    };
    let records = |app: &str| Request::ComputerRecords {
        app: app.into(),
        after: None,
        limit: None,
    };
    assert_eq!(
        send(&Request::Register {
            app: "lantern".into(),
            app_version: "1.0".into(),
            members: vec![],
        }),
        serde_json::json!({"ok":true})
    );
    for request in [resign(Some("a"), None), records("lantern")] {
        assert_eq!(
            send(&request),
            serde_json::json!({"ok":false,"error":"not in a fleet"})
        );
    }
    let found = send(&Request::FleetInit {
        name: "garden".into(),
    });
    assert_eq!(found["ok"], true);
    assert_eq!(
        send(&Request::Resign {
            app: "meadow".into(),
            section: Some("a".into()),
            roles: Some(vec!["lander".into()]),
        }),
        serde_json::json!({"ok":false,"error":"the app is not registered"})
    );
    let first_request = resign(Some("a"), Some(vec!["lander".into(), "hub".into()]));
    let first = send(&first_request);
    let node = radio_link::key::load_or_create(&link).unwrap();
    assert_eq!(first["ok"], true);
    assert_eq!(first["record"]["id"], node.public().to_string());
    assert_eq!(first["record"]["name"], "test-host");
    assert_eq!(
        first["record"]["roles"],
        serde_json::json!(["hub", "lander"])
    );
    assert_eq!(first["record"]["section"], "a");
    let version = first["record"]["version"].as_u64().unwrap();
    assert_eq!(send(&first_request), first);
    let second = send(&resign(Some("b"), None));
    assert_eq!(second["ok"], true);
    assert!(second["record"]["version"].as_u64().unwrap() > version);
    assert_eq!(second["record"]["roles"], first["record"]["roles"]);
    assert_eq!(second["record"]["section"], "b");
    let roles_only = send(&resign(None, Some(vec!["hub".into()])));
    assert_eq!(roles_only["ok"], true);
    assert_eq!(roles_only["record"]["section"], "b");
    assert_eq!(roles_only["record"]["roles"], serde_json::json!(["hub"]));
    let cleared = send(&resign(Some(""), None));
    assert_eq!(cleared["ok"], true);
    assert!(cleared["record"].get("section").is_none());
    assert_eq!(
        send(&records("lantern")),
        serde_json::json!({"ok":true,"records":[cleared["record"]]})
    );
    assert_eq!(
        send(&records("Meadow")),
        serde_json::json!({"ok":false,"error":"not an app name"})
    );
    let created = send(&Request::CodeCreate {
        name: None,
        ttl: None,
    });
    assert_eq!(created["ok"], true);
    let code = radio_link::code::JoinCode::parse(created["code"].as_str().unwrap()).unwrap();
    let meadow = SecretKey::from_bytes(&[21; 32]);
    let addrs = ["127.0.0.1:7000".parse().unwrap()];
    let mut db = FleetDb::open(&fleet_path).unwrap();
    db.admit(
        &node,
        "test-host",
        &[],
        &code,
        &meadow.public(),
        "meadow",
        &addrs,
        &membership::consent(
            &meadow,
            &code.fleet,
            &node.public().to_string(),
            "meadow",
            &addrs,
        ),
        now().unwrap(),
    )
    .unwrap();
    let section = "meadow section";
    let record = computer_record::sign(
        ComputerBody {
            fleet: code.fleet.clone(),
            key: meadow.public().to_string(),
            name: "meadow".into(),
            version: 1,
            roles: vec![],
            addrs: addrs.to_vec(),
            apps: [("lantern".into(), section.into())].into(),
        },
        &meadow,
    );
    db.apply_computer(&node.public(), &record).unwrap();
    let pending = SecretKey::from_bytes(&[22; 32]);
    let introduction = membership::sign(
        membership::RecordBody::Introduction {
            fleet: code.fleet.clone(),
            inviter: meadow.public().to_string(),
            counter: 1,
            newcomer: pending.public().to_string(),
            name: "cedar".into(),
            addrs: addrs.to_vec(),
            consent: membership::consent(
                &pending,
                &code.fleet,
                &meadow.public().to_string(),
                "cedar",
                &addrs,
            ),
        },
        &meadow,
    );
    db.apply(&node.public(), "test-host", &introduction, now().unwrap())
        .unwrap();
    let mut pending_body = record.body.clone();
    pending_body.key = pending.public().to_string();
    pending_body.name = "cedar".into();
    db.apply_computer(
        &node.public(),
        &computer_record::sign(pending_body, &pending),
    )
    .unwrap();
    let mut expected = vec![
        cleared["record"].clone(),
        serde_json::json!({
            "id":meadow.public().to_string(),"name":"meadow","version":1,"roles":[],"section":section
        }),
    ];
    expected.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    assert_eq!(
        send(&records("lantern")),
        serde_json::json!({"ok":true,"records":expected})
    );
    let accepted = send(&Request::ComputerAccept {
        computer: "cedar".into(),
    });
    assert_eq!(accepted["ok"], true);
    expected.push(serde_json::json!({
        "id":pending.public().to_string(),"name":"cedar","version":1,"roles":[],"section":section
    }));
    expected.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    assert_eq!(
        send(&records("lantern")),
        serde_json::json!({"ok":true,"records":expected})
    );
    for record in &mut expected {
        record.as_object_mut().unwrap().remove("section");
    }
    assert_eq!(
        send(&records("garden")),
        serde_json::json!({"ok":true,"records":expected})
    );
    assert_eq!(
        send(&resign(Some("private section"), Some(vec!["Hub".into()]))),
        serde_json::json!({"ok":false,"error":"not a role"})
    );
    worker.join().unwrap();
    let log = fs::read_to_string(log_path).unwrap();
    for secret in [
        "private section",
        section,
        "Hub",
        "hub",
        "lander",
        "Meadow",
        "meadow",
        "lantern",
        "test-host",
        "section=",
    ] {
        assert!(!log.contains(secret), "{secret}");
    }
    // Single-letter sections occur in fixed phrases; compare the complete logged fields.
    let fields: Vec<_> = log
        .lines()
        .map(|line| line.split_once(" serve failed ").unwrap().1)
        .collect();
    assert_eq!(
        fields,
        [
            "op=\"resign\" error=\"not in a fleet\"",
            "op=\"computer_records\" error=\"not in a fleet\"",
            "op=\"resign\" error=\"the app is not registered\"",
            "op=\"computer_records\" error=\"not an app name\"",
            "op=\"resign\" error=\"not a role\"",
        ]
    );
}

#[test]
fn listed_records_in_process_follow_local_acceptance() {
    use radio_link::{
        SecretKey,
        computer_record::{self, ComputerBody},
        fleet_db::FleetDb,
        membership,
    };
    let fixture = Fixture::new();
    let node = SecretKey::generate();
    let inviter = SecretKey::generate();
    let peer = SecretKey::generate();
    let mut db = FleetDb::open(&fixture.0.join("fleet.db")).unwrap();
    let (fleet, _) = db.found(&node, "garden", &fixture.0.join("link")).unwrap();
    let own = db
        .resign(
            &node,
            "garden",
            &[],
            "lantern",
            Some("own section"),
            None,
            10.0,
        )
        .unwrap();
    // An untrusted inviter's introduction leaves the newcomer pending.
    let (code, _) = db
        .create_code(&node, None, None, Default::default(), 10.0)
        .unwrap();
    let addrs = ["127.0.0.1:7000".parse().unwrap()];
    db.admit(
        &node,
        "garden",
        &[],
        &code,
        &inviter.public(),
        "birch",
        &addrs,
        &membership::consent(
            &inviter,
            &fleet.body.id,
            &node.public().to_string(),
            "birch",
            &addrs,
        ),
        10.0,
    )
    .unwrap();
    let introduction = membership::sign(
        membership::RecordBody::Introduction {
            fleet: fleet.body.id.clone(),
            inviter: inviter.public().to_string(),
            counter: 1,
            newcomer: peer.public().to_string(),
            name: "cedar".into(),
            addrs: addrs.to_vec(),
            consent: membership::consent(
                &peer,
                &fleet.body.id,
                &inviter.public().to_string(),
                "cedar",
                &addrs,
            ),
        },
        &inviter,
    );
    db.apply(&node.public(), "garden", &introduction, 11.0)
        .unwrap();
    let record = computer_record::sign(
        ComputerBody {
            fleet: fleet.body.id,
            key: peer.public().to_string(),
            version: 1,
            name: "cedar".into(),
            roles: vec![],
            addrs: addrs.to_vec(),
            apps: [("lantern".into(), "peer section".into())].into(),
        },
        &peer,
    );
    db.apply_computer(&node.public(), &record).unwrap();
    let own = computer_record(own, "lantern");
    let peer_record = computer_record(record.clone(), "lantern");
    let list = |db: &FleetDb| {
        listed_computer_records(db, &node.public().to_string(), "lantern", None, None).unwrap()
    };
    assert_eq!(list(&db), vec![own.clone()]);
    db.accept("cedar").unwrap();
    let mut expected = vec![own.clone(), peer_record];
    expected.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(list(&db), expected);
    db.block("cedar").unwrap();
    assert_eq!(list(&db), vec![own]);
    assert_eq!(db.computer_record(&peer.public()).unwrap(), Some(record));
    db.accept("cedar").unwrap();
    assert_eq!(list(&db), expected);
}

/// A server whose personal network holds `count` other computers, each with a signed record;
/// `state` and `body` choose each one's local state and what its record says.
fn records_server(
    fixture: &Fixture,
    count: usize,
    state: impl Fn(usize) -> &'static str,
    body: impl Fn(usize, &mut radio_link::computer_record::ComputerBody),
) -> Server {
    let fleet_path = fixture.0.join("fleet.db");
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fleet_path.clone())
        .with_answer_deadline(Duration::from_secs(180));
    for value in [
        serde_json::json!({"v":1,"op":"register","app":"lantern","app_version":"1","members":[]}),
        serde_json::json!({"v":1,"op":"fleet_init","name":"garden"}),
        serde_json::json!({"v":1,"op":"resign","app":"lantern","section":"own section"}),
    ] {
        assert!(server.dispatch(value).unwrap().ok);
    }
    let fleet = server.fleet_db().unwrap().fleet().unwrap().unwrap().body.id;
    let mut conn = rusqlite::Connection::open(fleet_path).unwrap();
    let tx = conn.transaction().unwrap();
    for n in 0..count {
        let secret = radio_link::SecretKey::generate();
        let mut signed = radio_link::computer_record::ComputerBody {
            fleet: fleet.clone(),
            key: secret.public().to_string(),
            version: 1,
            name: format!("computer-{n}"),
            roles: vec![],
            addrs: vec!["127.0.0.1:7000".parse().unwrap()],
            apps: Default::default(),
        };
        body(n, &mut signed);
        tx.execute(
            "INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added)
             VALUES (?1, ?2, ?3, NULL, 0, '[]', 10.0)",
            [&signed.key, &signed.name, state(n)],
        )
        .unwrap();
        let record = radio_link::computer_record::sign(signed, &secret);
        tx.execute(
            "INSERT INTO computer_records (key, version, record) VALUES (?1, ?2, ?3)",
            rusqlite::params![
                record.body.key,
                record.body.version as i64,
                serde_json::to_string(&record).unwrap()
            ],
        )
        .unwrap();
    }
    tx.commit().unwrap();
    server
}

/// Sends one request as a client does and holds the answer to the client's cap. Debug signature
/// checks of a whole page can exceed the client's 5 s wait, so this waits longer.
fn capped_value(socket: &Path, value: &serde_json::Value) -> serde_json::Value {
    let mut stream = UnixStream::connect(socket).unwrap();
    read_timeout(&stream, Duration::from_secs(180));
    serde_json::to_writer(&mut stream, value).unwrap();
    stream.write_all(b"\n").unwrap();
    half_close(&stream);
    let mut line = Vec::new();
    BufReader::new((&stream).take((radio_client::RESPONSE_MAX_BYTES + 1) as u64))
        .read_until(b'\n', &mut line)
        .unwrap();
    assert!(
        line.len() <= radio_client::RESPONSE_MAX_BYTES && line.ends_with(b"\n"),
        "{value}: the answer is past the client's cap"
    );
    serde_json::from_slice(&line).unwrap()
}

#[test]
fn a_fleet_past_one_answer_reads_every_record_in_pages() {
    let fixture = Fixture::new();
    let mut server = records_server(
        &fixture,
        3000,
        |_| "accepted",
        |n, body| {
            body.apps.insert(
                "lantern".into(),
                format!("{n} ").repeat(4096)[..4096].into(),
            );
        },
    );
    let mut expected: Vec<_> = server
        .fleet_db()
        .unwrap()
        .computers()
        .unwrap()
        .into_iter()
        .map(|computer| computer.key)
        .collect();
    let own = radio_link::key::load_or_create(&fixture.0.join("link")).unwrap();
    expected.push(own.public().to_string());
    assert_eq!(expected.len(), 3001);
    expected.sort();
    // One request in one answer, one with no limit, then 12 pages: 11 full ones of 256 and the
    // last of 185.
    let worker = start(server, 14);
    assert_eq!(
        capped_value(
            &fixture.socket(),
            &serde_json::json!({"v":1,"op":"computer_records","app":"lantern"})
        ),
        serde_json::json!({
            "ok":false,"error":"too many records for one answer; ask for them in pages"
        })
    );
    let after_first = capped_value(
        &fixture.socket(),
        &serde_json::json!({
            "v":1,"op":"computer_records","app":"lantern","after":expected[0]
        }),
    );
    assert_eq!(after_first["records"].as_array().unwrap().len(), 256);
    assert_eq!(after_first["records"][0]["id"], expected[1]);
    let mut seen: Vec<String> = Vec::new();
    loop {
        let mut ask = serde_json::json!({
            "v":1,"op":"computer_records","app":"lantern","limit":256
        });
        if let Some(last) = seen.last() {
            ask["after"] = last.as_str().into();
        }
        let answer = capped_value(&fixture.socket(), &ask);
        assert_eq!(answer["ok"], true, "{}", answer["error"]);
        let page = answer["records"].as_array().unwrap();
        for record in page {
            assert!(!record["section"].as_str().unwrap().is_empty());
            seen.push(record["id"].as_str().unwrap().into());
        }
        if page.len() < 256 {
            break;
        }
    }
    worker.join().unwrap();
    assert_eq!(seen, expected);
}

#[test]
fn the_largest_page_of_records_fits_the_client_cap() {
    let fixture = Fixture::new();
    let server = records_server(
        &fixture,
        256,
        |_| "accepted",
        |n, body| {
            body.name = format!("c{n:0>31}");
            body.version = i64::MAX as u64;
            body.roles = (0..8).map(|role| format!("r{role:0>31}")).collect();
            // A control character takes six bytes in JSON, the most any byte can take.
            body.apps.insert("lantern".into(), "\u{1}".repeat(4096));
        },
    );
    let worker = start(server, 2);
    let ask = |limit: Option<u32>| {
        let mut ask = serde_json::json!({"v":1,"op":"computer_records","app":"lantern"});
        if let Some(limit) = limit {
            ask["limit"] = limit.into();
        }
        capped_value(&fixture.socket(), &ask)
    };
    let page = ask(Some(256));
    assert_eq!(page["records"].as_array().unwrap().len(), 256);
    // A request with no page still reads a network that fits in one answer.
    let whole = ask(None);
    assert_eq!(whole["records"].as_array().unwrap().len(), 257);
    worker.join().unwrap();
}

#[test]
fn record_pages_hold_only_listed_computers_in_id_order() {
    let fixture = Fixture::new();
    // Hidden computers must not shorten a page, or a client stops early.
    let mut server = records_server(
        &fixture,
        12,
        |n| ["accepted", "pending", "blocked"][n % 3],
        |_, _| {},
    );
    let mut page = |fields: serde_json::Value| {
        let mut ask = serde_json::json!({"v":1,"op":"computer_records","app":"lantern"});
        for (name, value) in fields.as_object().unwrap() {
            ask[name] = value.clone();
        }
        server.dispatch(ask).map(|answer| {
            answer
                .records
                .unwrap()
                .into_iter()
                .map(|record| record.id)
                .collect::<Vec<_>>()
        })
    };
    let all = page(serde_json::json!({})).unwrap();
    assert_eq!(all.len(), 5);
    assert!(all.is_sorted());
    assert_eq!(page(serde_json::json!({"limit":2})).unwrap(), all[..2]);
    assert_eq!(
        page(serde_json::json!({"after":all[1],"limit":2})).unwrap(),
        all[2..4]
    );
    assert_eq!(
        page(serde_json::json!({"after":all[3],"limit":2})).unwrap(),
        all[4..]
    );
    assert_eq!(page(serde_json::json!({"after":all[0]})).unwrap(), all[1..]);
    assert!(
        page(serde_json::json!({"after":all[4]}))
            .unwrap()
            .is_empty()
    );
    assert_eq!(page(serde_json::json!({"limit":256})).unwrap(), all);
    for limit in [0, 257] {
        assert_eq!(
            page(serde_json::json!({"limit":limit})).unwrap_err(),
            "not a limit"
        );
    }
}

#[test]
fn link_addresses_work_without_a_fleet_and_codes_carry_them() {
    let fixture = Fixture::new();
    let server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"));
    let worker = start(server, 16);
    let send = |op| request(&fixture.socket(), &op).unwrap();
    let list = send(Request::LinkAddressList {});
    assert!(list.ok);
    assert_eq!(list.port, Some(7341));
    assert_eq!(list.addresses, Some(vec![]));
    assert!(
        send(Request::FleetInit {
            name: "garden".into()
        })
        .ok
    );
    let code = send(Request::CodeCreate {
        name: None,
        ttl: None,
    });
    assert!(code.ok);
    assert!(
        radio_link::code::JoinCode::parse(code.code.as_deref().unwrap())
            .unwrap()
            .hints
            .direct
            .is_empty()
    );
    let added = send(Request::LinkAddressAdd {
        address: "127.0.0.1".into(),
    });
    assert!(added.ok);
    assert_eq!(added.port, Some(7341));
    assert_eq!(added.addresses, Some(vec!["127.0.0.1".into()]));
    let code = send(Request::CodeCreate {
        name: None,
        ttl: None,
    });
    assert!(code.ok);
    assert_eq!(
        radio_link::code::JoinCode::parse(code.code.as_deref().unwrap())
            .unwrap()
            .hints
            .direct,
        vec!["127.0.0.1:7341".parse::<std::net::SocketAddr>().unwrap()]
    );
    for address in ["10.0.0.2:7341", "garden.local", "fe80::1"] {
        assert_eq!(
            send(Request::LinkAddressAdd {
                address: address.into()
            })
            .error
            .as_deref(),
            Some("not a link address")
        );
    }
    assert_eq!(
        send(Request::LinkAddressAdd {
            address: "10.0.0.2".into()
        })
        .error
        .as_deref(),
        Some(radio_link::fleet_db::FAMILY_TAKEN)
    );
    for removed in [true, false] {
        let response = send(Request::LinkAddressRemove {
            address: "127.0.0.1".into(),
        });
        assert!(response.ok);
        assert_eq!(response.port, Some(7341));
        assert_eq!(response.removed, Some(removed));
        assert_eq!(response.addresses, Some(vec![]));
    }
    for address in ["10.0.0.2:7341", "garden.local"] {
        assert_eq!(
            send(Request::LinkAddressRemove {
                address: address.into()
            })
            .error
            .as_deref(),
            Some("not a link address")
        );
    }
    assert!(
        send(Request::LinkAddressAdd {
            address: "fd00::2".into(),
        })
        .ok
    );
    assert_eq!(
        send(Request::LinkAddressAdd {
            address: "fd00::3".into(),
        })
        .error
        .as_deref(),
        Some(radio_link::fleet_db::FAMILY_TAKEN)
    );
    let response = send(Request::LinkAddressRemove {
        address: "0.0.0.0".into(),
    });
    assert!(response.ok);
    assert_eq!(response.removed, Some(false));
    worker.join().unwrap();
}

#[test]
fn link_all_address_ops_work_before_founding_and_after_forgetting() {
    for forgotten in [false, true] {
        let fixture = Fixture::new();
        let mut server = fixture
            .bind()
            .with_link_dir(fixture.0.join("link"))
            .with_fleet_db(fixture.0.join("fleet.db"));
        if forgotten {
            let dir = fixture.0.join("link");
            server
                .fleet_db()
                .unwrap()
                .found(&radio_link::SecretKey::generate(), "garden", &dir)
                .unwrap();
            server.fleet_db().unwrap().forget().unwrap();
        }
        let worker = start(server, 3);
        for op in [
            Request::LinkAddressAdd {
                address: "127.0.0.1".into(),
            },
            Request::LinkAddressList {},
            Request::LinkAddressRemove {
                address: "127.0.0.1".into(),
            },
        ] {
            let response = request(&fixture.socket(), &op).unwrap();
            assert!(response.ok);
            assert_eq!(response.port, Some(7341));
            assert_eq!(
                response.addresses,
                Some(if response.removed.is_some() {
                    vec![]
                } else {
                    vec!["127.0.0.1".into()]
                })
            );
        }
        worker.join().unwrap();
    }
}

#[test]
fn link_address_ops_require_link_setup_first() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 3);
    for op in [
        Request::LinkAddressAdd {
            address: "garden.local".into(),
        },
        Request::LinkAddressList {},
        Request::LinkAddressRemove {
            address: "garden.local".into(),
        },
    ] {
        assert_eq!(
            request(&fixture.socket(), &op).unwrap().error.as_deref(),
            Some("the link is not set up")
        );
    }
    worker.join().unwrap();
}

fn joining_code(hints: bool) -> String {
    radio_link::code::JoinCode::new(
        "a".repeat(64),
        radio_link::SecretKey::generate().public(),
        radio_link::code::Hints {
            direct: if hints {
                vec!["127.0.0.1:9".parse().unwrap()]
            } else {
                vec![]
            },
        },
    )
    .unwrap()
    .encode()
}

#[test]
fn join_and_delivery_ops_refuse_missing_addresses() {
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"));
    for (op, phrase) in [
        (
            Request::Join {
                code: "rj1.nope".into(),
            },
            "not a join code",
        ),
        (
            Request::Join {
                code: joining_code(false),
            },
            "the join code has no address to dial",
        ),
        (
            Request::Join {
                code: joining_code(true),
            },
            "this computer has no link address",
        ),
        (Request::Leave {}, "this computer has no link address"),
        (
            Request::ComputerRemove {
                computer: "birch".into(),
            },
            "this computer has no link address",
        ),
    ] {
        assert_eq!(server.apply(op).unwrap_err(), phrase);
    }
}

#[test]
fn an_unusable_link_name_does_not_stop_rooms() {
    let fixture = Fixture::new();
    let mut server = Server::bind(&fixture.socket(), &fixture.db(), "Garden_Shed".into())
        .unwrap()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"));
    server
        .apply(Request::LinkAddressAdd {
            address: "127.0.0.1".into(),
        })
        .unwrap();
    assert_eq!(
        server
            .apply(Request::Join {
                code: joining_code(true)
            })
            .unwrap_err(),
        NOT_LINK_NAME
    );
    assert!(
        server
            .apply(Request::Post {
                network: None,
                networks: false,
                room: "Garden_Shed".into(),
                author: Member {
                    kind: "human".into(),
                    name: "birch".into()
                },
                body: "ready".into(),
                drafted_from: None,
                leak_check: None,
            })
            .unwrap()
            .ok
    );
}

#[test]
fn link_join_dials_the_code() {
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"))
        .with_link_port(0);
    server
        .apply(Request::LinkAddressAdd {
            address: "127.0.0.1".into(),
        })
        .unwrap();
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    drop(socket);
    let mut code = radio_link::code::JoinCode::parse(&joining_code(true)).unwrap();
    code.hints.direct = vec![address];
    assert_eq!(
        server
            .apply(Request::Join {
                code: code.encode()
            })
            .unwrap_err(),
        "the computer could not be reached"
    );
}

#[test]
fn link_address_add_starts_the_link() {
    let fixture = Fixture::new();
    let log_path = fixture.0.join("radio.log");
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"))
        .with_link_port(0)
        .with_log(Log::to_file(fs::File::create(&log_path).unwrap(), u64::MAX));
    assert!(
        !fs::read_to_string(&log_path)
            .unwrap()
            .contains("link start")
    );
    server
        .apply(Request::LinkAddressAdd {
            address: "127.0.0.1".into(),
        })
        .unwrap();
    assert!(
        fs::read_to_string(&log_path)
            .unwrap()
            .contains("link start")
    );
}

#[test]
fn link_resign_answers_without_waiting() {
    use radio_link::{SecretKey, code::Hints, membership};
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"))
        .with_link_port(0);
    server
        .apply(Request::LinkAddressAdd {
            address: "127.0.0.1".into(),
        })
        .unwrap();
    server
        .apply(Request::FleetInit {
            name: "harbor".into(),
        })
        .unwrap();
    server
        .apply(Request::Register {
            app: "lantern".into(),
            app_version: "1".into(),
            members: vec![],
        })
        .unwrap();
    let key = radio_link::key::load_or_create(&fixture.0.join("link")).unwrap();
    let other = SecretKey::generate();
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let addrs = [socket.local_addr().unwrap()];
    drop(socket);
    let mut db = server.fleet_db().unwrap();
    let code = db
        .create_code(&key, None, None, Hints::default(), now().unwrap())
        .unwrap()
        .0;
    db.admit(
        &key,
        "test-host",
        &[],
        &code,
        &other.public(),
        "birch",
        &addrs,
        &membership::consent(
            &other,
            &code.fleet,
            &key.public().to_string(),
            "birch",
            &addrs,
        ),
        now().unwrap(),
    )
    .unwrap();
    drop(db);
    let start = Instant::now();
    let answer = server
        .apply(Request::Resign {
            app: "lantern".into(),
            section: Some("ready".into()),
            roles: None,
        })
        .unwrap();
    assert!(answer.ok);
    assert!(start.elapsed() < Duration::from_secs(1));
    let records = server.fleet_db().unwrap().computer_records().unwrap();
    let record = records
        .iter()
        .find(|r| r.body.key == key.public().to_string())
        .unwrap();
    assert_eq!(record.body.addrs, vec!["127.0.0.1:7341".parse().unwrap()]);
}

#[test]
fn starting_without_a_fleet_store_does_not_create_one() {
    let fixture = Fixture::new();
    let path = fixture.0.join("fleet.db");
    let _server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(path.clone())
        .start_link_now();
    assert!(!path.exists());
}

#[test]
fn bad_link_address_is_refused_before_reading_the_store() {
    let fixture = Fixture::new();
    let path = fixture.0.join("fleet.db");
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(path.clone());
    drop(server.fleet_db().unwrap());
    rusqlite::Connection::open(path)
        .unwrap()
        .execute("DROP TABLE link_addresses", [])
        .unwrap();
    assert_eq!(
        server.fleet_db().unwrap().link_addresses().unwrap_err(),
        "fleet.db could not be read"
    );
    assert_eq!(
        server
            .apply(Request::LinkAddressAdd {
                address: "nope".into()
            })
            .unwrap_err(),
        "not a link address"
    );
}

#[test]
fn link_address_remove_stops_the_link() {
    let fixture = Fixture::new();
    let log_path = fixture.0.join("radio.log");
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"))
        .with_link_port(0)
        .with_log(Log::to_file(fs::File::create(&log_path).unwrap(), u64::MAX));
    server
        .apply(Request::LinkAddressAdd {
            address: "127.0.0.1".into(),
        })
        .unwrap();
    server
        .apply(Request::LinkAddressRemove {
            address: "127.0.0.1".into(),
        })
        .unwrap();
    let log = fs::read_to_string(log_path).unwrap();
    let start = log.find("link start").unwrap();
    let off = log
        .rfind("link off error=\"this computer has no link address\"")
        .unwrap();
    assert!(off > start);
    assert!(server.link.is_none());
}

#[test]
fn link_start_link_now_uses_a_stored_address() {
    let fixture = Fixture::new();
    let log_path = fixture.0.join("radio.log");
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"))
        .with_link_port(0)
        .with_log(Log::to_file(fs::File::create(&log_path).unwrap(), u64::MAX));
    server
        .fleet_db()
        .unwrap()
        .add_link_address("127.0.0.1".parse().unwrap())
        .unwrap();
    let server = server.start_link_now();
    assert!(fs::read_to_string(log_path).unwrap().contains("link start"));
    assert!(server.link.as_ref().unwrap().running());
}

#[test]
fn a_failed_join_does_not_log_the_code_or_its_secret() {
    let fixture = Fixture::new();
    let log_path = fixture.0.join("radio.log");
    let server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"))
        .with_log(Log::to_file(fs::File::create(&log_path).unwrap(), u64::MAX));
    let code = joining_code(true);
    let secret = code.split('.').nth(3).unwrap().to_owned();
    let worker = start(server, 1);
    let answer = request(&fixture.socket(), &Request::Join { code: code.clone() }).unwrap();
    assert_eq!(
        answer.error.as_deref(),
        Some("this computer has no link address")
    );
    worker.join().unwrap();
    let log = fs::read_to_string(log_path).unwrap();
    assert!(log.contains("link off"));
    assert!(log.contains("join"));
    assert!(!log.contains(&code));
    assert!(!log.contains(&secret));
}

#[test]
fn operations_retry_a_failed_link_start_without_holding_the_store() {
    let fixture = Fixture::new();
    let log_path = fixture.0.join("radio.log");
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"))
        .with_log(Log::to_file(fs::File::create(&log_path).unwrap(), u64::MAX));
    server.host = "Garden_Shed".into();
    server
        .fleet_db()
        .unwrap()
        .add_link_address("127.0.0.1".parse().unwrap())
        .unwrap();
    for (index, op) in [
        Request::CodeCreate {
            name: None,
            ttl: None,
        },
        Request::Resign {
            app: "lantern".into(),
            section: None,
            roles: None,
        },
        Request::LinkAddressAdd {
            address: "nope".into(),
        },
        Request::LinkAddressList {},
    ]
    .into_iter()
    .enumerate()
    {
        let _ = server.apply(op);
        let log = fs::read_to_string(&log_path).unwrap();
        assert_eq!(log.matches("link off").count(), index + 1);
    }
    let _ = server.apply(Request::LinkAddressRemove {
        address: "127.0.0.1".into(),
    });
    let log = fs::read_to_string(&log_path).unwrap();
    let off_lines: Vec<_> = log
        .lines()
        .filter(|line| line.contains("link off"))
        .collect();
    // Removing the last address retries before the op, then restarts once more.
    assert_eq!(off_lines.len(), 6);
    assert!(off_lines[5].contains(NOT_LINK_NAME));
}

#[test]
fn operations_without_a_link_address_do_not_log_link_off() {
    let fixture = Fixture::new();
    let log_path = fixture.0.join("radio.log");
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"))
        .with_log(Log::to_file(fs::File::create(&log_path).unwrap(), u64::MAX));
    server
        .apply(Request::Register {
            app: "lantern".into(),
            app_version: "1".into(),
            members: vec![],
        })
        .unwrap();
    server
        .apply(Request::FleetInit {
            name: "garden".into(),
        })
        .unwrap();
    let mut server = server.start_link_now();
    let before = fs::read_to_string(&log_path)
        .unwrap()
        .matches("link off")
        .count();
    for section in ["ready", "waiting"] {
        assert!(
            server
                .apply(Request::Resign {
                    app: "lantern".into(),
                    section: Some(section.into()),
                    roles: None,
                })
                .unwrap()
                .ok
        );
    }
    assert!(
        server
            .apply(Request::CodeCreate {
                name: None,
                ttl: None,
            })
            .unwrap()
            .ok
    );
    assert!(server.apply(Request::LinkAddressList {}).unwrap().ok);
    assert_eq!(
        server
            .apply(Request::LinkAddressRemove {
                address: "127.0.0.1".into(),
            })
            .unwrap()
            .removed,
        Some(false)
    );
    assert_eq!(
        server
            .apply(Request::LinkAddressAdd {
                address: "nope".into(),
            })
            .unwrap_err(),
        "not a link address"
    );
    let log = fs::read_to_string(log_path).unwrap();
    assert_eq!(log.matches("link off").count(), before);
}

fn file_requests() -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({"v":1,"op":"send","app":"notes","computer":"birch","name":"letter","file":"/letter"}),
        serde_json::json!({"v":1,"op":"delivery_folder_set","app":"notes","folder":"/inbox"}),
        serde_json::json!({"v":1,"op":"delivery_folder_clear","app":"notes"}),
        serde_json::json!({"v":1,"op":"deliveries","app":"notes"}),
    ]
}

fn register_notes(server: &mut Server) {
    server
        .apply(Request::Register {
            app: "notes".into(),
            app_version: "1".into(),
            members: vec![],
        })
        .unwrap();
}

#[test]
fn file_ops_require_registration_and_link_setup() {
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"));
    for request in file_requests() {
        assert_eq!(
            server.dispatch(request).unwrap_err(),
            "the app is not registered"
        );
    }
    for configured in [false, true] {
        let fixture = Fixture::new();
        let mut server = fixture.bind();
        server = if configured {
            server.with_link_dir(fixture.0.join("link"))
        } else {
            server.with_fleet_db(fixture.0.join("fleet.db"))
        };
        register_notes(&mut server);
        for request in file_requests() {
            assert_eq!(
                server.dispatch(request).unwrap_err(),
                "the link is not set up"
            );
        }
    }
}

#[test]
fn send_refuses_invalid_sources_and_unknown_computers() {
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"))
        .with_link_port(0);
    register_notes(&mut server);
    server
        .apply(Request::LinkAddressAdd {
            address: "127.0.0.1".into(),
        })
        .unwrap();
    server
        .apply(Request::FleetInit {
            name: "harbor".into(),
        })
        .unwrap();
    let source = fixture.0.join("letter");
    fs::write(&source, b"hello").unwrap();
    let link = fixture.0.join("source-link");
    symlink(&source, &link).unwrap();
    let large = fixture.0.join("large");
    fs::File::create(&large)
        .unwrap()
        .set_len(radio_link::wire::FILE_CAP + 1)
        .unwrap();
    let missing = fixture.0.join("missing");
    for (path, name, phrase) in [
        (
            Path::new("relative"),
            "letter",
            "the file must be an absolute path",
        ),
        (source.as_path(), "../letter", "not a file name"),
        (missing.as_path(), "letter", "the file could not be opened"),
        (fixture.0.as_path(), "letter", "not a regular file"),
        (link.as_path(), "letter", "the file could not be opened"),
        (large.as_path(), "letter", "the file is larger than 64 MiB"),
        (source.as_path(), "letter", "no such computer"),
    ] {
        let value = serde_json::json!({"v":1,"op":"send","app":"notes","computer":"birch","name":name,"file":path});
        assert_eq!(server.dispatch(value).unwrap_err(), phrase, "{path:?}");
    }
}

#[test]
fn delivery_folders_require_install_make_private_and_repeat() {
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"));
    register_notes(&mut server);
    let folder = fixture.0.join("inbox");
    let set = serde_json::json!({"v":1,"op":"delivery_folder_set","app":"notes","folder":folder});
    assert_eq!(
        server.dispatch(set.clone()).unwrap_err(),
        "the app is not installed"
    );
    let clients = fixture.0.join("clients");
    fs::create_dir(&clients).unwrap();
    fs::write(clients.join("notes.json"), b"{}").unwrap();
    server = server.with_clients_dir(clients);
    assert!(server.dispatch(set.clone()).unwrap().ok);
    assert_eq!(
        fs::metadata(&folder).unwrap().permissions().mode() & 0o7777,
        0o700
    );
    assert!(server.dispatch(set.clone()).unwrap().ok);
    let personal_only = |server: &mut Server| {
        server
            .fleet_db()
            .unwrap()
            .delivery_folder("notes")
            .unwrap()
            .unwrap()
            .personal_only
    };
    assert!(!personal_only(&mut server));
    let mut closed = set.clone();
    closed["personal_only"] = true.into();
    assert!(server.dispatch(closed.clone()).unwrap().ok);
    assert!(personal_only(&mut server));
    assert!(server.dispatch(set).unwrap().ok);
    assert!(personal_only(&mut server), "left out, the choice stays");
    closed["personal_only"] = false.into();
    assert!(server.dispatch(closed).unwrap().ok);
    assert!(!personal_only(&mut server));
    let existing = fixture.0.join("existing");
    fs::create_dir(&existing).unwrap();
    assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"delivery_folder_set","app":"notes","folder":existing})).unwrap_err(), "the folder already exists; name a new one");
    assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"delivery_folder_set","app":"notes","folder":"relative"})).unwrap_err(), "the folder must be an absolute path");
    for removed in [true, false] {
        assert_eq!(
            server
                .dispatch(serde_json::json!({"v":1,"op":"delivery_folder_clear","app":"notes"}))
                .unwrap()
                .removed,
            Some(removed)
        );
    }
    assert!(folder.is_dir());
}

#[test]
fn deliveries_check_limits_and_page_only_the_registered_apps_arrivals() {
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"));
    register_notes(&mut server);
    let network = server
        .fleet_db()
        .unwrap()
        .found(
            &radio_link::SecretKey::generate(),
            "garden",
            &fixture.0.join("link"),
        )
        .unwrap()
        .0
        .body
        .id;
    for limit in [0, 501, u32::MAX] {
        assert_eq!(
            server
                .dispatch(serde_json::json!({"v":1,"op":"deliveries","app":"notes","limit":limit}))
                .unwrap_err(),
            "not a limit"
        );
    }
    for after in [serde_json::json!(-1), serde_json::json!(1.5)] {
        assert_eq!(
            server
                .dispatch(serde_json::json!({"v":1,"op":"deliveries","app":"notes","after":after}))
                .unwrap_err(),
            NOT_REQUEST
        );
    }
    for (app, name, at) in [
        ("notes", "first", 2.0),
        ("other", "private", 1.0),
        ("notes", "second", 0.0),
    ] {
        server
            .fleet_db()
            .unwrap()
            .add_arrival(
                app,
                name,
                5,
                "birch",
                &"b".repeat(64),
                at,
                &network,
                "personal",
            )
            .unwrap();
    }
    let rows = |server: &mut Server, fields: serde_json::Value| {
        let mut value = serde_json::json!({"v":1,"op":"deliveries","app":"notes"});
        value
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        serde_json::to_value(server.dispatch(value).unwrap()).unwrap()["deliveries"].clone()
    };
    assert_eq!(
        rows(&mut server, serde_json::json!({})),
        serde_json::json!([
            {"id":1,"computer":"birch","key":"b".repeat(64),"name":"first","size":5,"at":2.0,"network":network,"scope":"personal"},
            {"id":3,"computer":"birch","key":"b".repeat(64),"name":"second","size":5,"at":0.0,"network":network,"scope":"personal"},
        ])
    );
    assert_eq!(
        rows(&mut server, serde_json::json!({"limit":1}))
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        rows(&mut server, serde_json::json!({"after":1,"limit":500}))[0]["id"],
        3
    );
    assert_eq!(
        rows(&mut server, serde_json::json!({"after":u64::MAX})),
        serde_json::json!([])
    );
    for _ in 0..100 {
        server
            .fleet_db()
            .unwrap()
            .add_arrival(
                "notes",
                "later",
                1,
                "birch",
                &"b".repeat(64),
                3.0,
                &network,
                "personal",
            )
            .unwrap();
    }
    assert_eq!(
        rows(&mut server, serde_json::json!({}))
            .as_array()
            .unwrap()
            .len(),
        100
    );
}

#[test]
fn a_failed_send_logs_neither_file_name_nor_path() {
    let fixture = Fixture::new();
    let log_path = fixture.0.join("radio.log");
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"));
    register_notes(&mut server);
    let server = server.with_log(Log::to_file(fs::File::create(&log_path).unwrap(), u64::MAX));
    let worker = start(server, 1);
    let value = serde_json::json!({"v":1,"op":"send","app":"notes","computer":"birch","name":"private-letter.txt","file":"/private-folder/private-source.txt"});
    let mut line = serde_json::to_vec(&value).unwrap();
    line.push(b'\n');
    assert_eq!(
        raw(&fixture.socket(), &line).error.as_deref(),
        Some("this computer has no link address")
    );
    worker.join().unwrap();
    let log = fs::read_to_string(log_path).unwrap();
    assert!(log.contains("op=\"send\" error=\"this computer has no link address\""));
    for private in [
        "private-letter.txt",
        "/private-folder/private-source.txt",
        "notes",
        "birch",
    ] {
        assert!(!log.contains(private), "{private}");
    }
}

fn unreachable_send_server(fixture: &Fixture) -> (Server, Request) {
    use radio_link::{SecretKey, code::Hints, membership};
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"))
        .with_link_port(0);
    register_notes(&mut server);
    server
        .apply(Request::LinkAddressAdd {
            address: "127.0.0.1".into(),
        })
        .unwrap();
    server
        .apply(Request::FleetInit {
            name: "harbor".into(),
        })
        .unwrap();
    let key = radio_link::key::load_or_create(&fixture.0.join("link")).unwrap();
    let other = SecretKey::generate();
    // Reserve then close a local UDP port so the dial has no answering endpoint.
    let port = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = port.local_addr().unwrap();
    drop(port);
    let mut db = server.fleet_db().unwrap();
    let code = db
        .create_code(&key, None, None, Hints { direct: vec![] }, now().unwrap())
        .unwrap()
        .0;
    db.admit(
        &key,
        "test-host",
        &[],
        &code,
        &other.public(),
        "birch",
        &[address],
        &membership::consent(
            &other,
            &code.fleet,
            &key.public().to_string(),
            "birch",
            &[address],
        ),
        now().unwrap(),
    )
    .unwrap();
    drop(db);
    let path = fixture.0.join("private-source.txt");
    fs::write(&path, b"hello").unwrap();
    (
        server,
        Request::Send {
            network: None,
            app: "notes".into(),
            computer: "birch".into(),
            name: "private-letter.txt".into(),
            file: path.to_string_lossy().into_owned(),
        },
    )
}

#[test]
fn a_failed_response_drops_a_pending_send_and_its_slot() {
    let fixture = Fixture::new();
    let (mut server, send) = unreachable_send_server(&fixture);
    assert!(server.apply(send).unwrap().ok);
    assert_eq!(server.waiting_sends.load(Ordering::Acquire), 1);
    assert!(server.pending_send.is_some());
    let (mut client, stream) = UnixStream::pair().unwrap();
    client.write_all(b"{\"v\":999,\"op\":\"hello\"}\n").unwrap();
    server.serve_one(stream);
    let mut line = String::new();
    BufReader::new(client).read_line(&mut line).unwrap();
    let response: Response = serde_json::from_str(&line).unwrap();
    assert!(!response.ok);
    assert!(server.pending_send.is_none());
    assert_eq!(server.waiting_sends.load(Ordering::Acquire), 0);
}

#[test]
fn a_waiting_send_serves_hello_and_logs_its_later_failure() {
    waiting_send(false);
}

#[test]
fn a_second_waiting_send_is_refused_at_the_send_cap() {
    waiting_send(true);
}

fn waiting_send(check_cap: bool) {
    let fixture = Fixture::new();
    let (server, send) = unreachable_send_server(&fixture);
    let log_path = fixture.0.join("radio.log");
    let server = server.with_log(Log::to_file(fs::File::create(&log_path).unwrap(), u64::MAX));
    let server = if check_cap {
        server.with_send_cap(1)
    } else {
        server
    };
    let worker = start(server, if check_cap { 4 } else { 3 });
    let second = send.clone();
    let mut pending = UnixStream::connect(fixture.socket()).unwrap();
    let mut value = serde_json::to_value(send).unwrap();
    value["v"] = 1.into();
    writeln!(pending, "{value}").unwrap();
    if check_cap {
        let response = request(&fixture.socket(), &second).unwrap();
        assert_eq!(
            response.error.as_deref(),
            Some("too many sends at once; try again")
        );
    }
    // A later hello keeps the node alive until the send's answer has been read.
    let started = Instant::now();
    let hello = request(&fixture.socket(), &Request::Hello {}).unwrap();
    assert!(hello.ok);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "hello waited {:?}",
        started.elapsed()
    );
    read_timeout(&pending, Duration::from_secs(7));
    let mut line = String::new();
    BufReader::new(pending).read_line(&mut line).unwrap();
    let response: Response = serde_json::from_str(&line).unwrap();
    assert_eq!(
        response.error.as_deref(),
        Some("the computer could not be reached")
    );
    assert!(request(&fixture.socket(), &Request::Hello {}).unwrap().ok);
    worker.join().unwrap();
    let log = fs::read_to_string(log_path).unwrap();
    assert!(
        log.contains("serve failed op=\"send\" error=\"the computer could not be reached\""),
        "{log}"
    );
    for secret in [
        "private-letter.txt",
        "private-source.txt",
        fixture.0.to_str().unwrap(),
    ] {
        assert!(!log.contains(secret), "{log}");
    }
}

#[test]
fn daemon_start_sweeps_uninstalled_folders_and_partial_files() {
    let fixture = Fixture::new();
    let clients = fixture.0.join("clients");
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"))
        .with_clients_dir(clients.clone());
    fs::create_dir(&clients).unwrap();
    fs::write(clients.join("notes.json"), b"{}").unwrap();
    let inbox = fixture.0.join("inbox");
    {
        let mut db = server.fleet_db().unwrap();
        db.set_delivery_folder("notes", &inbox, None).unwrap();
        db.set_delivery_folder("lantern", &fixture.0.join("unused"), None)
            .unwrap();
    }
    let partial = inbox.join(format!(".radio-partial-{}", "a".repeat(32)));
    fs::write(&partial, b"unfinished").unwrap();
    fs::write(inbox.join("letter"), b"hello").unwrap();
    let mut server = server.start_link_now();
    let db = server.fleet_db().unwrap();
    assert!(db.delivery_folder("lantern").unwrap().is_none());
    assert!(db.delivery_folder("notes").unwrap().is_some());
    assert!(!partial.exists());
    assert_eq!(fs::read(inbox.join("letter")).unwrap(), b"hello");
}

fn message_value(body: &str) -> serde_json::Value {
    serde_json::json!({"v":1,"op":"message","app":"notes","computer":"birch","body":body})
}

#[test]
fn message_requires_registration_and_link_setup() {
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"));
    assert_eq!(
        server.dispatch(message_value("hello")).unwrap_err(),
        "the app is not registered"
    );
    for configured in [false, true] {
        let fixture = Fixture::new();
        let mut server = fixture.bind();
        server = if configured {
            server.with_link_dir(fixture.0.join("link"))
        } else {
            server.with_fleet_db(fixture.0.join("fleet.db"))
        };
        register_notes(&mut server);
        assert_eq!(
            server.dispatch(message_value("hello")).unwrap_err(),
            "the link is not set up"
        );
    }
}

#[test]
fn message_checks_decoded_body_bytes_and_has_its_own_cap() {
    let fixture = Fixture::new();
    let (mut server, _) = unreachable_send_server(&fixture);
    for (body, error) in [
        (String::new(), "the message is empty"),
        ("a".repeat(8193), "the message is larger than 8 KiB"),
        ("é".repeat(4097), "the message is larger than 8 KiB"),
    ] {
        assert_eq!(server.dispatch(message_value(&body)).unwrap_err(), error);
    }
    server.waiting_messages.store(4, Ordering::Release);
    assert_eq!(
        server.dispatch(message_value("hello")).unwrap_err(),
        "too many messages at once; try again"
    );
    server.waiting_messages.store(0, Ordering::Release);
    server.waiting_sends.store(4, Ordering::Release);
    assert!(
        server
            .dispatch(message_value(&"a".repeat(8192)))
            .unwrap()
            .ok
    );
    assert_eq!(server.waiting_messages.load(Ordering::Acquire), 1);
    server.waiting_sends.store(0, Ordering::Release);
}

#[test]
fn a_failed_message_logs_neither_body_nor_reply() {
    let fixture = Fixture::new();
    let log_path = fixture.0.join("radio.log");
    let server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"))
        .with_log(Log::to_file(fs::File::create(&log_path).unwrap(), u64::MAX));
    let worker = start(server, 1);
    let mut stream = UnixStream::connect(fixture.socket()).unwrap();
    writeln!(stream, "{}", message_value("private-message-marker")).unwrap();
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).unwrap();
    assert_eq!(
        serde_json::from_str::<Response>(&answer)
            .unwrap()
            .error
            .as_deref(),
        Some("the app is not registered")
    );
    worker.join().unwrap();
    let log = fs::read_to_string(log_path).unwrap();
    assert!(
        log.contains("op=\"message\" error=\"the app is not registered\""),
        "{log}"
    );
    assert!(!log.contains("private-message-marker"), "{log}");
}

#[test]
fn four_waiting_messages_serve_hello_and_refuse_a_fifth() {
    let fixture = Fixture::new();
    let (server, _) = unreachable_send_server(&fixture);
    let worker = start(server, 7);
    let mut pending = Vec::new();
    for _ in 0..4 {
        let mut stream = UnixStream::connect(fixture.socket()).unwrap();
        writeln!(stream, "{}", message_value("hello")).unwrap();
        pending.push(stream);
    }
    let message: Request = serde_json::from_value({
        let mut value = message_value("hello");
        value.as_object_mut().unwrap().remove("v");
        value
    })
    .unwrap();
    assert_eq!(
        request(&fixture.socket(), &message)
            .unwrap()
            .error
            .as_deref(),
        Some("too many messages at once; try again")
    );
    let started = Instant::now();
    let hello = request(&fixture.socket(), &Request::Hello {}).unwrap();
    assert!(hello.ops.unwrap().iter().any(|op| op == "message"));
    assert!(started.elapsed() < Duration::from_secs(1));
    for stream in pending {
        read_timeout(&stream, Duration::from_secs(15));
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        assert_eq!(
            serde_json::from_str::<Response>(&line)
                .unwrap()
                .error
                .as_deref(),
            Some("the computer could not be reached")
        );
    }
    assert!(request(&fixture.socket(), &Request::Hello {}).unwrap().ok);
    worker.join().unwrap();
}

#[test]
fn a_failed_response_drops_a_pending_message_and_its_slot() {
    let fixture = Fixture::new();
    let (mut server, _) = unreachable_send_server(&fixture);
    assert!(server.dispatch(message_value("hello")).unwrap().ok);
    assert_eq!(server.waiting_messages.load(Ordering::Acquire), 1);
    assert!(server.pending_message.is_some());
    let (mut client, stream) = UnixStream::pair().unwrap();
    client.write_all(b"{\"v\":999,\"op\":\"hello\"}\n").unwrap();
    server.serve_one(stream);
    let mut line = String::new();
    BufReader::new(client).read_line(&mut line).unwrap();
    assert!(!serde_json::from_str::<Response>(&line).unwrap().ok);
    assert!(server.pending_message.is_none());
    assert_eq!(server.waiting_messages.load(Ordering::Acquire), 0);
}

#[test]
fn message_socket_returns_the_remote_handlers_reply_and_exit() {
    use radio_link::handler::{Envelope, Handlers, Ran};

    struct Replies(crate::handler::Handler, Arc<Mutex<Option<String>>>);
    impl Handlers for Replies {
        fn has_handler(&self, app: &str) -> bool {
            app == "notes"
        }
        fn run(&self, envelope: &Envelope<'_>) -> Ran {
            assert_eq!(envelope.app, "notes");
            assert_eq!(envelope.body, "hello");
            assert_eq!(envelope.scope, "personal");
            assert_eq!(Some(envelope.network), self.1.lock().unwrap().as_deref());
            let Ran::Reply { reply, exit: 0 } = self.0.run(envelope) else {
                panic!("the child did not return its network environment");
            };
            assert_eq!(reply, format!("{}:personal", envelope.network));
            Ran::Reply {
                reply: "seen".into(),
                exit: 3,
            }
        }
        fn refused(
            &self,
            _from: &radio_link::EndpointId,
            _name: Option<&str>,
            _app: &str,
            _reason: &str,
        ) {
        }
    }

    let target = Fixture::new();
    let personal = Arc::new(Mutex::new(None));
    fs::create_dir_all(&target.0).unwrap();
    fs::set_permissions(&target.0, fs::Permissions::from_mode(0o700)).unwrap();
    let dir = target.0.canonicalize().unwrap();
    let path = dir.join("handler");
    fs::write(
        &path,
        "#!/bin/sh\nprintf '%s:%s' \"$RADIO_NETWORK\" \"$RADIO_SCOPE\"\n",
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(
        dir.join("notes.json"),
        serde_json::to_vec(&serde_json::json!({
            "app":"notes","app_version":"1.0.0","majors":[1],"handler":path,"at":0
        }))
        .unwrap(),
    )
    .unwrap();
    let child = crate::handler::Handler::new(
        Some(dir.clone()),
        dir.clone(),
        Log::open(&dir.join("audit.log")).unwrap(),
        Duration::from_secs(3),
    );
    let mut receiver = Server::bind(&target.socket(), &target.db(), "birch".into())
        .unwrap()
        .with_link_dir(target.0.join("link"))
        .with_fleet_db(target.0.join("fleet.db"))
        .with_link_port(0)
        .with_handlers(Arc::new(Replies(child, personal.clone())));
    receiver
        .apply(Request::LinkAddressAdd {
            address: "127.0.0.1".into(),
        })
        .unwrap();
    receiver
        .apply(Request::FleetInit {
            name: "garden".into(),
        })
        .unwrap();
    let networks = receiver
        .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
        .unwrap()
        .networks
        .unwrap();
    *personal.lock().unwrap() = Some(
        networks
            .into_iter()
            .find(|row| row.scope == "personal")
            .unwrap()
            .id,
    );
    let key = radio_link::key::load_or_create(&target.0.join("link")).unwrap();
    let hints = radio_link::code::Hints {
        direct: receiver.link.as_ref().unwrap().addrs(),
    };
    let code = receiver
        .fleet_db()
        .unwrap()
        .create_code(&key, None, None, hints, now().unwrap())
        .unwrap()
        .0;

    let sender = Fixture::new();
    let mut server = sender
        .bind()
        .with_link_dir(sender.0.join("link"))
        .with_fleet_db(sender.0.join("fleet.db"))
        .with_link_port(0);
    register_notes(&mut server);
    server
        .apply(Request::LinkAddressAdd {
            address: "127.0.0.1".into(),
        })
        .unwrap();
    server
        .apply(Request::Join {
            code: code.encode(),
        })
        .unwrap();
    let worker = start(server, 2);
    assert_eq!(
        call(&sender.socket(), message_value("hello")),
        serde_json::json!({"ok":true,"reply":"seen","exit":3})
    );
    // Keep the sender's link alive until its asynchronous answer has been read.
    assert!(request(&sender.socket(), &Request::Hello {}).unwrap().ok);
    worker.join().unwrap();
}

#[test]
fn keep_and_kept_through_the_socket() {
    use radio_link::{SecretKey, code::Hints, membership};

    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"))
        .with_link_port(0);
    register_notes(&mut server);
    assert_eq!(
        serde_json::to_value(
            server
                .dispatch(serde_json::json!({
                    "v":1,"op":"kept","app":"notes"
                }))
                .unwrap()
        )
        .unwrap(),
        serde_json::json!({"ok":true,"kept":[]})
    );
    server
        .apply(Request::LinkAddressAdd {
            address: "127.0.0.1".into(),
        })
        .unwrap();
    server
        .apply(Request::FleetInit {
            name: "garden".into(),
        })
        .unwrap();
    let key = radio_link::key::load_or_create(&fixture.0.join("link")).unwrap();
    let other = SecretKey::generate();
    let mut db = server.fleet_db().unwrap();
    let code = db
        .create_code(&key, None, None, Hints { direct: vec![] }, now().unwrap())
        .unwrap()
        .0;
    db.admit(
        &key,
        "test-host",
        &[],
        &code,
        &other.public(),
        "birch",
        &["127.0.0.1:7000".parse().unwrap()],
        &membership::consent(
            &other,
            &code.fleet,
            &key.public().to_string(),
            "birch",
            &["127.0.0.1:7000".parse().unwrap()],
        ),
        now().unwrap(),
    )
    .unwrap();
    drop(db);
    let worker = start(server, 10);
    for op in ["keep", "kept"] {
        let mut value = serde_json::json!({"v":1,"op":op,"app":"garden"});
        if op == "keep" {
            value["computers"] = serde_json::json!([]);
        }
        assert_eq!(
            call(&fixture.socket(), value),
            serde_json::json!({
                "ok":false,"error":"the app is not registered"
            })
        );
    }
    for (computers, phrase) in [
        (vec!["birch"; 65], "too many computers to keep; at most 64"),
        (vec!["cedar"], "no such computer"),
    ] {
        assert_eq!(
            call(
                &fixture.socket(),
                serde_json::json!({
                    "v":1,"op":"keep","app":"notes","computers":computers
                })
            ),
            serde_json::json!({"ok":false,"error":phrase})
        );
    }
    let kept = call(
        &fixture.socket(),
        serde_json::json!({
            "v":1,"op":"keep","app":"notes","computers":["birch",other.public().to_string()]
        }),
    );
    assert_eq!(kept["ok"], true);
    assert_eq!(kept["kept"].as_array().unwrap().len(), 1);
    assert_eq!(kept["kept"][0]["id"], other.public().to_string());
    assert_eq!(kept["kept"][0]["name"], "birch");
    assert!(
        ["connected", "dialing", "failed"].contains(&kept["kept"][0]["state"].as_str().unwrap())
    );
    for index in 0..2 {
        let listed = call(
            &fixture.socket(),
            serde_json::json!({"v":1,"op":"kept","app":"notes"}),
        );
        assert_eq!(listed["kept"].as_array().unwrap().len(), 1);
        assert_eq!(listed["kept"][0]["id"], other.public().to_string());
        if index == 0 {
            assert_eq!(
                call(
                    &fixture.socket(),
                    serde_json::json!({
                        "v":1,"op":"keep","app":"notes","computers":["birch","cedar"]
                    })
                ),
                serde_json::json!({"ok":false,"error":"no such computer"})
            );
        }
    }
    assert_eq!(
        call(
            &fixture.socket(),
            serde_json::json!({
                "v":1,"op":"keep","app":"notes","computers":[]
            })
        ),
        serde_json::json!({"ok":true,"kept":[]})
    );
    assert_eq!(
        call(
            &fixture.socket(),
            serde_json::json!({"v":1,"op":"kept","app":"notes"})
        ),
        serde_json::json!({"ok":true,"kept":[]})
    );
    worker.join().unwrap();
}

#[test]
fn a_seat_is_its_member_however_the_name_is_spelled() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 6);
    let socket = fixture.socket();
    let sam = serde_json::json!({"kind":"human","name":"sam"});
    let hidden = serde_json::json!({"kind":"human","name":"sam\u{200b}"});
    let ada = serde_json::json!({"kind":"human","name":"ada"});
    let convene = |seats: serde_json::Value| {
        call(
            &socket,
            serde_json::json!({"v":1,"op":"deliberation_convene","room":"council","title":"Council","author":sam,"kind":"text","seats":seats}),
        )
    };
    assert_eq!(
        convene(serde_json::json!([sam, hidden])),
        serde_json::json!({"ok":false,"error":"a deliberation needs 2 to 24 seats with different names"})
    );
    assert_eq!(
        convene(serde_json::json!([hidden, ada])),
        serde_json::json!({"ok":true})
    );
    let turn = call(
        &socket,
        serde_json::json!({"v":1,"op":"deliberation_turn","room":"council","author":sam,"body":"```deliberation\nposition: propose\ndraft: \"plant oaks\"\n```"}),
    );
    assert_eq!(turn["deliberation"]["posted"], serde_json::json!([sam]));
    assert_eq!(
        call(
            &socket,
            serde_json::json!({"v":1,"op":"deliberation_convene","room":"other","title":"Other","author":{"kind":"scribe","name":"wren"},"kind":"text","seats":[sam, ada]}),
        ),
        serde_json::json!({"ok":false,"error":"not a member","refused":true})
    );
    // Text the room strips never reaches the record, the result or its markdown.
    let hidden_text = "\u{E0049}\u{E0047}\u{00AD}\u{061C}\u{FE0F}\u{206A}";
    let ada_turn = call(
        &socket,
        serde_json::json!({"v":1,"op":"deliberation_turn","room":"council","author":ada,"body":format!("```deliberation\nposition: propose\ndraft: \"plant{hidden_text} elms\"\nobjections: \"no{hidden_text}\"\n```")}),
    );
    assert_eq!(ada_turn["deliberation"]["round"], 1);
    let result = call(
        &socket,
        serde_json::json!({"v":1,"op":"deliberation_result","room":"council"}),
    )
    .to_string();
    assert!(result.contains("elms"), "{result}");
    for c in hidden_text.chars() {
        assert!(!result.contains(c), "{c:?} in {result}");
        assert!(
            !result.contains(&format!("\\u{:04x}", c as u32)),
            "{result}"
        );
    }
    worker.join().unwrap();
}

#[test]
fn an_escaped_hidden_character_never_reaches_the_result() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 4);
    let socket = fixture.socket();
    let sam = serde_json::json!({"kind":"human","name":"sam"});
    let ada = serde_json::json!({"kind":"human","name":"ada"});
    let convene = call(
        &socket,
        serde_json::json!({"v":1,"op":"deliberation_convene","room":"council","title":"Council","author":sam,"kind":"text","seats":[sam, ada]}),
    );
    assert_eq!(convene["ok"], true);
    let turn = call(
        &socket,
        serde_json::json!({"v":1,"op":"deliberation_turn","room":"council","author":sam,"body":"```deliberation\nposition: propose\ndraft: \"plant oaks\"\n```"}),
    );
    assert_eq!(turn["deliberation"]["posted"], serde_json::json!([sam]));
    let escapes = r"\u00ad\u061c\ufe0f\u206a\u3164\udb40\udc49";
    let body = format!(
        "```deliberation\nposition: propose\ndraft: \"plant{escapes} elms\"\nobjections: \"no{escapes}\"\n```"
    );
    assert!(body.is_ascii());
    let ada_turn = call(
        &socket,
        serde_json::json!({"v":1,"op":"deliberation_turn","room":"council","author":ada,"body":body}),
    );
    assert_eq!(ada_turn["deliberation"]["round"], 1);
    let result = call(
        &socket,
        serde_json::json!({"v":1,"op":"deliberation_result","room":"council"}),
    )
    .to_string();
    assert!(result.contains("elms"), "{result}");
    for c in "\u{00ad}\u{061c}\u{fe0f}\u{206a}\u{3164}\u{e0049}".chars() {
        assert!(!result.contains(c), "{c:?} in {result}");
        assert!(
            !result.contains(&format!("\\u{:04x}", c as u32)),
            "{result}"
        );
    }
    assert!(!result.contains(r"\udb40"));
    assert!(!result.contains(r"\udc49"));
    worker.join().unwrap();
}

#[test]
fn a_time_box_that_runs_out_ends_the_deliberation_open_with_its_result() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 8);
    let socket = fixture.socket();
    let sam = serde_json::json!({"kind":"human","name":"sam"});
    let ada = serde_json::json!({"kind":"human","name":"ada"});
    let convene = |time_box: &str| {
        call(
            &socket,
            serde_json::json!({"v":1,"op":"deliberation_convene","room":"council","title":"Council","author":sam,"kind":"list","n":1,"seats":[sam, ada],"time_box":time_box}),
        )
    };
    let turn = |author: &serde_json::Value| {
        call(
            &socket,
            serde_json::json!({"v":1,"op":"deliberation_turn","room":"council","author":author,"body":"```deliberation\nposition: propose\nitems: [\"oak\"]\n```"}),
        )
    };
    let state = || {
        call(
            &socket,
            serde_json::json!({"v":1,"op":"deliberation_state","room":"council"}),
        )["deliberation"]
            .clone()
    };
    assert_eq!(
        convene("5m"),
        serde_json::json!({"ok":false,"error":"a time box is 15m, 1h or deadlock"})
    );
    assert_eq!(convene("15m"), serde_json::json!({"ok":true}));
    assert_eq!(turn(&sam)["seq"], 1);
    let open = state();
    assert_eq!(
        (&open["round"], &open["time_box"], open.get("expired")),
        (&serde_json::json!(0), &serde_json::json!("15m"), None)
    );
    // Move the convening fifteen minutes back, as if the box had run out.
    let mut store = fixture.reader();
    let mut record: serde_json::Value =
        serde_json::from_str(&store.deliberation("council").unwrap().unwrap()).unwrap();
    let convened_at = record["time_box"]["convened_at"].as_f64().unwrap();
    record["time_box"]["convened_at"] = serde_json::json!(convened_at - 900.0);
    store
        .replace_deliberation("council", &record.to_string())
        .unwrap();
    let ended = state();
    assert_eq!(
        (&ended["round"], &ended["outcome"], &ended["expired"]),
        (
            &serde_json::json!(1),
            &serde_json::json!("open"),
            &serde_json::json!(true)
        )
    );
    assert_eq!(
        turn(&ada),
        serde_json::json!({"ok":false,"error":"the deliberation is closed"})
    );
    assert_eq!(
        call(
            &socket,
            serde_json::json!({"v":1,"op":"read","room":"council"}),
        )["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let result = call(
        &socket,
        serde_json::json!({"v":1,"op":"deliberation_result","room":"council"}),
    );
    assert_eq!(
        (
            &result["result"]["outcome"],
            &result["result"]["trajectory"]["rounds"]
        ),
        (&serde_json::json!("open"), &serde_json::json!(1))
    );
    worker.join().unwrap();
}

#[test]
fn a_turn_a_step_or_a_result_first_after_the_box_runs_out_ends_it_and_keeps_that() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 10);
    let socket = fixture.socket();
    let sam = serde_json::json!({"kind":"human","name":"sam"});
    let ada = serde_json::json!({"kind":"human","name":"ada"});
    let mut store = fixture.reader();
    // Each room is convened, sam posts, and its convening moves fifteen minutes back.
    for room in ["turned", "stepped", "resulted"] {
        assert_eq!(
            call(
                &socket,
                serde_json::json!({"v":1,"op":"deliberation_convene","room":room,"title":room,"author":sam,"kind":"list","n":1,"seats":[sam, ada],"time_box":"15m"}),
            ),
            serde_json::json!({"ok":true})
        );
        assert_eq!(
            call(
                &socket,
                serde_json::json!({"v":1,"op":"deliberation_turn","room":room,"author":sam,"body":"```deliberation\nposition: propose\nitems: [\"oak\"]\n```"}),
            )["seq"],
            1
        );
        let mut record: serde_json::Value =
            serde_json::from_str(&store.deliberation(room).unwrap().unwrap()).unwrap();
        let convened_at = record["time_box"]["convened_at"].as_f64().unwrap();
        record["time_box"]["convened_at"] = serde_json::json!(convened_at - 900.0);
        store
            .replace_deliberation(room, &record.to_string())
            .unwrap();
    }
    let expired = |store: &RoomStore, room: &str| {
        serde_json::from_str::<serde_json::Value>(&store.deliberation(room).unwrap().unwrap())
            .unwrap()["expired"]
            .clone()
    };
    // A late turn is the first op: it is refused, and the end is kept.
    assert_eq!(
        call(
            &socket,
            serde_json::json!({"v":1,"op":"deliberation_turn","room":"turned","author":ada,"body":"```deliberation\nposition: propose\nitems: [\"elm\"]\n```"}),
        ),
        serde_json::json!({"ok":false,"error":"the deliberation is closed"})
    );
    assert_eq!(expired(&store, "turned"), serde_json::json!(true));
    // A step is the first op: it is refused, and the end is kept after stepping once.
    assert_eq!(
        call(
            &socket,
            serde_json::json!({"v":1,"op":"deliberation_step","room":"stepped","author":ada}),
        ),
        serde_json::json!({"ok":false,"error":"the deliberation is closed"})
    );
    assert_eq!(expired(&store, "stepped"), serde_json::json!(true));
    let result = call(
        &socket,
        serde_json::json!({"v":1,"op":"deliberation_result","room":"stepped"}),
    );
    assert_eq!(
        (
            &result["result"]["outcome"],
            &result["result"]["trajectory"]["rounds"]
        ),
        (&serde_json::json!("open"), &serde_json::json!(1))
    );
    // A result is the first op: the round steps with sam's post, and the end is kept.
    let result = call(
        &socket,
        serde_json::json!({"v":1,"op":"deliberation_result","room":"resulted"}),
    );
    assert_eq!(
        (
            &result["result"]["outcome"],
            &result["result"]["trajectory"]["rounds"]
        ),
        (&serde_json::json!("open"), &serde_json::json!(1))
    );
    assert_eq!(expired(&store, "resulted"), serde_json::json!(true));
    worker.join().unwrap();
}

#[test]
fn a_member_can_set_an_unboxed_deliberations_time_box_once() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 13);
    let socket = fixture.socket();
    let member = serde_json::json!({"kind":"human","name":"moss"});
    let set = |room: &str, author: serde_json::Value, word: &str| {
        call(
            &socket,
            serde_json::json!({"v":1,"op":"deliberation_time_box","room":room,"author":author,"time_box":word}),
        )
    };
    assert_eq!(
        set(
            "missing",
            serde_json::json!({"kind":"scribe","name":"wren"}),
            "5m"
        ),
        serde_json::json!({"ok":false,"error":"not a member","refused":true})
    );
    assert_eq!(
        set("missing", member.clone(), "5m"),
        serde_json::json!({"ok":false,"error":"a time box is 15m, 1h or deadlock"})
    );
    assert_eq!(
        set("missing", member.clone(), "15m"),
        serde_json::json!({"ok":false,"error":"no such room"})
    );
    fixture.create();
    assert_eq!(
        set("garden", member.clone(), "15m"),
        serde_json::json!({"ok":false,"error":"not a deliberation"})
    );
    assert_eq!(
        call(
            &socket,
            serde_json::json!({"v":1,"op":"deliberation_convene","room":"council","title":"Council","author":member,"kind":"text","seats":[{"kind":"human","name":"juniper"},{"kind":"human","name":"fern"}]})
        ),
        serde_json::json!({"ok":true})
    );
    let before = fixture.reader().deliberation("council").unwrap().unwrap();
    assert_eq!(
        set("council", member.clone(), "5m"),
        serde_json::json!({"ok":false,"error":"a time box is 15m, 1h or deadlock"})
    );
    assert_eq!(
        fixture.reader().deliberation("council").unwrap().unwrap(),
        before
    );
    let before_set = now().unwrap();
    let answer = set("council", member.clone(), "15m");
    let after_set = now().unwrap();
    let mut without_deadline = answer.clone();
    let deadline = without_deadline["deliberation"]
        .as_object_mut()
        .unwrap()
        .remove("time_box_ends")
        .unwrap()
        .as_f64()
        .unwrap();
    assert!((before_set + 900.0..=after_set + 900.0).contains(&deadline));
    assert_eq!(
        without_deadline,
        serde_json::json!({"ok":true,"deliberation":{"kind":"text","seats":[{"kind":"human","name":"juniper"},{"kind":"human","name":"fern"}],"round":0,"posted":[],"outcome":"open","time_box":"15m"}})
    );
    assert_eq!(
        call(
            &socket,
            serde_json::json!({"v":1,"op":"deliberation_state","room":"council"})
        ),
        answer
    );
    let stored = fixture.reader().deliberation("council").unwrap().unwrap();
    assert_eq!(
        set("council", member.clone(), "1h"),
        serde_json::json!({"ok":false,"error":"the deliberation already has a time box"})
    );
    assert_eq!(
        fixture.reader().deliberation("council").unwrap().unwrap(),
        stored
    );
    // Reading through the op applies expiry before checking whether a box is already present.
    let mut value: serde_json::Value = serde_json::from_str(&stored).unwrap();
    value["time_box"]["convened_at"] = serde_json::json!(0.0);
    fixture
        .reader()
        .replace_deliberation("council", &value.to_string())
        .unwrap();
    assert_eq!(
        set("council", member, "1h"),
        serde_json::json!({"ok":false,"error":"the deliberation is closed"})
    );
    let expired = call(
        &socket,
        serde_json::json!({"v":1,"op":"deliberation_state","room":"council"}),
    );
    assert_eq!(expired["deliberation"]["expired"], true);
    assert_eq!(
        call(
            &socket,
            serde_json::json!({"v":1,"op":"read","room":"council"})
        )["messages"],
        serde_json::json!([])
    );
    worker.join().unwrap();
}

#[test]
fn a_seat_can_step_a_partial_round_with_membership_checked_first() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 13);
    let socket = fixture.socket();
    let member = serde_json::json!({"kind":"human","name":"moss"});
    let a = serde_json::json!({"kind":"human","name":"juniper"});
    let b = serde_json::json!({"kind":"human","name":"fern"});
    let step = |room: &str, author: serde_json::Value| {
        call(
            &socket,
            serde_json::json!({"v":1,"op":"deliberation_step","room":room,"author":author}),
        )
    };
    assert_eq!(
        step(
            "missing",
            serde_json::json!({"kind":"scribe","name":"wren"})
        ),
        serde_json::json!({"ok":false,"error":"not a member","refused":true})
    );
    assert_eq!(
        step("missing", member.clone()),
        serde_json::json!({"ok":false,"error":"no such room"})
    );
    fixture.create();
    assert_eq!(
        step("garden", member.clone()),
        serde_json::json!({"ok":false,"error":"not a deliberation"})
    );
    assert_eq!(
        call(
            &socket,
            serde_json::json!({"v":1,"op":"deliberation_convene","room":"council","title":"Council","author":member,"kind":"list","n":1,"seats":[a,b]})
        ),
        serde_json::json!({"ok":true})
    );
    let before = fixture.reader().deliberation("council").unwrap().unwrap();
    assert_eq!(
        step("council", member),
        serde_json::json!({"ok":false,"error":"not a seat","refused":true})
    );
    assert_eq!(
        step("council", b.clone()),
        serde_json::json!({"ok":false,"error":"no seat has posted in this round"})
    );
    assert_eq!(
        fixture.reader().deliberation("council").unwrap().unwrap(),
        before
    );
    assert_eq!(
        call(
            &socket,
            serde_json::json!({"v":1,"op":"deliberation_turn","room":"council","author":a,"body":"```deliberation\nposition: propose\nitems: [\"seed\"]\n```"})
        )["ok"],
        true
    );
    let answer = step("council", b.clone());
    assert_eq!(
        answer,
        serde_json::json!({"ok":true,"deliberation":{"kind":"list","n":1,"seats":[a,{"kind":"human","name":"fern"}],"round":1,"posted":[],"outcome":"open","turns":[{"round":1,"seqs":[1]}]}})
    );
    assert_eq!(
        call(
            &socket,
            serde_json::json!({"v":1,"op":"deliberation_state","room":"council"})
        ),
        answer
    );
    assert_eq!(
        call(
            &socket,
            serde_json::json!({"v":1,"op":"read","room":"council"})
        )["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let turn = call(
        &socket,
        serde_json::json!({"v":1,"op":"deliberation_turn","room":"council","author":b,"body":"```deliberation\nposition: propose\nitems: [\"leaf\"]\n```"}),
    );
    assert_eq!(turn["ok"], true);
    let seq = turn["seq"].as_u64().unwrap();
    let state = call(
        &socket,
        serde_json::json!({"v":1,"op":"deliberation_state","room":"council"}),
    );
    assert_eq!(
        state["deliberation"]["turns"],
        serde_json::json!([{"round":1,"seqs":[1]},{"round":2,"seqs":[seq]}])
    );
    worker.join().unwrap();
}

#[test]
fn network_list_init_and_scope_keep_the_personal_network_fixed() {
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"));
    assert_eq!(
        serde_json::to_value(
            server
                .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
                .unwrap()
        )
        .unwrap(),
        serde_json::json!({"ok":true,"networks":[],"shared":false})
    );
    assert_eq!(
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"Garden"}))
            .unwrap_err(),
        "not a network name"
    );
    let found = serde_json::to_value(
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"garden"}))
            .unwrap(),
    )
    .unwrap();
    let network = &found["network"];
    assert_eq!(network["name"], "garden");
    assert_eq!(network["scope"], "personal");
    assert_eq!(network["state"], "member");
    assert_eq!(network["work_together"], false);
    assert_eq!(network["version"], 1);
    assert!(network["founder"].is_string());
    assert!(found["fleet"].is_null());
    assert!(found["recovery_file"].is_string());
    let id = network["id"].clone();
    let mut listed = network.clone();
    listed.as_object_mut().unwrap().remove("version");
    listed.as_object_mut().unwrap().remove("founder");
    assert_eq!(
        serde_json::to_value(
            server
                .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
                .unwrap()
        )
        .unwrap(),
        serde_json::json!({"ok":true,"networks":[listed],"shared":false})
    );
    for (scope, phrase) in [
        ("internal", "the personal network's scope is fixed"),
        ("external", "the personal network's scope is fixed"),
        ("personal", "a network's scope is internal or external"),
        ("other", "not a scope"),
    ] {
        assert_eq!(
            marked(
                &mut server,
                serde_json::json!({"v":1,"op":"network_scope_set","network":id,"scope":scope})
            )
            .unwrap_err(),
            phrase
        );
    }
    assert_eq!(
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"orchard"}))
            .unwrap_err(),
        "already in a personal network"
    );
    assert_eq!(
        server
            .dispatch(serde_json::json!({"v":1,"op":"fleet_init","name":"orchard"}))
            .unwrap_err(),
        "already in a fleet"
    );
}

#[test]
fn network_twins_refuse_unknown_ids_before_acting() {
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"));
    for initialized in [false, true] {
        if initialized {
            server
                .apply(Request::FleetInit {
                    name: "garden".into(),
                })
                .unwrap();
        }
        if initialized {
            server
                .fleet_db()
                .unwrap()
                .add_network(
                    &"b".repeat(64),
                    "birch",
                    radio_link::fleet_db::Scope::Internal,
                )
                .unwrap();
        }
        let networks = server.fleet_db().unwrap().networks().unwrap();
        if initialized {
            assert!(
                !server
                    .fleet_db()
                    .unwrap()
                    .personal_network()
                    .unwrap()
                    .unwrap()
                    .work_together
            );
        }
        for id in ["birch".to_owned(), "b".repeat(64)] {
            for (op, extra) in [
                ("network_scope_set", serde_json::json!({"scope":"external"})),
                ("network_scope_set", serde_json::json!({"scope":"personal"})),
                ("network_scope_set", serde_json::json!({"scope":"unknown"})),
                ("network_code_create", serde_json::json!({})),
                ("network_code_list", serde_json::json!({})),
                ("network_code_revoke", serde_json::json!({"id":"bad"})),
                ("network_computer_list", serde_json::json!({})),
                (
                    "network_computer_accept",
                    serde_json::json!({"computer":"birch"}),
                ),
                (
                    "network_computer_block",
                    serde_json::json!({"computer":"birch"}),
                ),
                (
                    "network_computer_trust",
                    serde_json::json!({"computer":"birch"}),
                ),
                (
                    "network_computer_remove",
                    serde_json::json!({"computer":"birch"}),
                ),
            ] {
                if initialized && id == "b".repeat(64) && op == "network_scope_set" {
                    let result = marked(
                        &mut server,
                        serde_json::json!({"v":1,"op":op,"network":id,"scope":extra["scope"]}),
                    );
                    match extra["scope"].as_str().unwrap() {
                        "external" => {
                            assert_eq!(result.unwrap().network.unwrap().scope, "external");
                            let answer = marked(&mut server, serde_json::json!({"v":1,"op":"network_scope_set","network":id,"scope":"internal"}))
                                .unwrap();
                            assert_eq!(answer.network.unwrap().scope, "internal");
                        }
                        "personal" => assert_eq!(
                            result.unwrap_err(),
                            "a network's scope is internal or external"
                        ),
                        _ => assert_eq!(result.unwrap_err(), "not a scope"),
                    }
                    continue;
                }
                // This row has no `networks/` folder, so accept and the code ops answer the folder's phrase,
                // not `no such network`; `scoped_network_code_ops_refuse_missing_store_or_key`
                // pins that the key is loaded first and no store is made.
                if initialized
                    && id == "b".repeat(64)
                    && (op.starts_with("network_code_") || op == "network_computer_accept")
                {
                    continue;
                }
                let mut request = serde_json::json!({"v":1,"op":op,"network":id});
                request
                    .as_object_mut()
                    .unwrap()
                    .extend(extra.as_object().unwrap().clone());
                assert_eq!(
                    server.dispatch(request).unwrap_err(),
                    "no such network",
                    "{op}"
                );
            }
        }
        assert_eq!(server.fleet_db().unwrap().networks().unwrap(), networks);
        if initialized {
            assert!(
                server
                    .apply(Request::CodeList {})
                    .unwrap()
                    .codes
                    .unwrap()
                    .is_empty()
            );
        }
    }
}

#[test]
fn network_join_and_delivery_keep_the_old_no_address_errors() {
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"));
    for (code, phrase) in [
        ("rj1.nope".to_owned(), "not a join code"),
        (joining_code(false), "the join code has no address to dial"),
        (joining_code(true), "this computer has no link address"),
    ] {
        assert_eq!(
            server
                .dispatch(serde_json::json!({"v":1,"op":"network_join","code":code}))
                .unwrap_err(),
            phrase
        );
    }
    let found = server
        .apply(Request::FleetInit {
            name: "garden".into(),
        })
        .unwrap();
    let id = found.fleet.unwrap().id;
    for op in ["network_leave", "network_computer_remove"] {
        let mut value = serde_json::json!({"v":1,"op":op,"network":id});
        if op == "network_computer_remove" {
            value["computer"] = "birch".into();
        }
        assert_eq!(
            server.dispatch(value).unwrap_err(),
            "this computer has no link address"
        );
    }
}

#[test]
fn network_code_and_computer_twins_share_the_legacy_actions() {
    use radio_link::{SecretKey, membership};
    let fixture = Fixture::new();
    let link = fixture.0.join("link");
    let mut server = fixture
        .bind()
        .with_link_dir(link.clone())
        .with_fleet_db(fixture.0.join("fleet.db"));
    let found = server
        .apply(Request::FleetInit {
            name: "garden".into(),
        })
        .unwrap();
    let id = found.fleet.unwrap().id;
    let created = serde_json::to_value(server.dispatch(serde_json::json!({"v":1,"op":"network_code_create","network":id,"name":"birch","ttl":1800})).unwrap()).unwrap();
    assert_eq!(
        created["network"],
        serde_json::json!({"id":id,"name":"garden","scope":"personal","state":"member","work_together":false})
    );
    assert!(created["code_id"].is_string());
    assert!(created["expires_at"].is_number());
    let code = radio_link::code::JoinCode::parse(created["code"].as_str().unwrap()).unwrap();
    assert_eq!(code.fleet, id);
    let legacy = server.apply(Request::CodeList {}).unwrap();
    let twin = server
        .dispatch(serde_json::json!({"v":1,"op":"network_code_list","network":id}))
        .unwrap();
    assert_eq!(
        serde_json::to_value(legacy.codes).unwrap(),
        serde_json::to_value(twin.codes).unwrap()
    );
    let node = radio_link::key::load_or_create(&link).unwrap();
    let birch = SecretKey::from_bytes(&[91; 32]);
    server
        .fleet_db()
        .unwrap()
        .admit(
            &node,
            "test-host",
            &[],
            &code,
            &birch.public(),
            "birch",
            &["127.0.0.1:7000".parse().unwrap()],
            &membership::consent(
                &birch,
                &id,
                &node.public().to_string(),
                "birch",
                &["127.0.0.1:7000".parse().unwrap()],
            ),
            now().unwrap(),
        )
        .unwrap();
    for (legacy, op) in [
        (
            Request::ComputerAccept {
                computer: "birch".into(),
            },
            "network_computer_accept",
        ),
        (
            Request::ComputerTrust {
                computer: "birch".into(),
            },
            "network_computer_trust",
        ),
        (
            Request::ComputerBlock {
                computer: "birch".into(),
            },
            "network_computer_block",
        ),
        (
            Request::ComputerAccept {
                computer: "birch".into(),
            },
            "network_computer_accept",
        ),
    ] {
        let old = serde_json::to_value(server.apply(legacy).unwrap()).unwrap();
        let new = serde_json::to_value(
            server
                .dispatch(serde_json::json!({"v":1,"op":op,"network":id,"computer":"birch"}))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(old["computer"], new["computer"]);
        assert_eq!(new["network"], created["network"]);
    }
    let old = serde_json::to_value(server.apply(Request::ComputerList {}).unwrap()).unwrap();
    let new = serde_json::to_value(
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_computer_list","network":id}))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(old["computers"], new["computers"]);
    assert_eq!(new["network"], created["network"]);
    for op in ["network_code_revoke", "code_revoke"] {
        let code = server
            .apply(Request::CodeCreate {
                name: None,
                ttl: None,
            })
            .unwrap();
        let mut request = serde_json::json!({"v":1,"op":op,"id":code.code_id.unwrap()});
        if op == "network_code_revoke" {
            request["network"] = id.clone().into();
        }
        let revoked = serde_json::to_value(server.dispatch(request.clone()).unwrap()).unwrap();
        assert_eq!(revoked["removed"], true);
        assert_eq!(
            serde_json::to_value(server.dispatch(request).unwrap()).unwrap()["removed"],
            false
        );
        if op == "network_code_revoke" {
            assert_eq!(revoked["network"], created["network"]);
        }
    }
}

#[test]
fn network_leave_answers_with_the_row_it_removes() {
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"))
        .with_link_port(0);
    let found = serde_json::to_value(
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"garden"}))
            .unwrap(),
    )
    .unwrap();
    let id = found["network"]["id"].clone();
    server
        .fleet_db()
        .unwrap()
        .add_link_address("127.0.0.1".parse().unwrap())
        .unwrap();
    let left = serde_json::to_value(
        server
            .stepped(serde_json::json!({"v":1,"op":"network_leave","network":id}))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        left,
        serde_json::json!({"ok":true,"network":{"id":id,"name":"garden","scope":"personal","state":"member","work_together":false},"delivered":0})
    );
    assert_eq!(
        serde_json::to_value(
            server
                .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
                .unwrap()
        )
        .unwrap(),
        serde_json::json!({"ok":true,"networks":[],"shared":false})
    );
}

#[test]
fn network_phrases_change_only_the_twin_words() {
    for (old, new) in [
        ("already in a fleet", "already in a personal network"),
        ("not in a fleet", "no such network"),
        ("not a fleet name", "not a network name"),
        ("the fleet store is busy", "the network store is busy"),
        (
            "the fleet folder is not usable",
            "the network folder is not usable",
        ),
        (
            radio_link::node::STILL_TELLING,
            "still telling the other computers; check network_computer_list later",
        ),
        ("not a member", "not a member"),
        (
            "this computer has no link address",
            "this computer has no link address",
        ),
        ("fleet.db could not be read", "fleet.db could not be read"),
    ] {
        assert_eq!(network_phrase(old), new);
        assert_eq!(
            failure(old.into()).refused,
            failure(network_phrase(old).into()).refused
        );
    }
}

fn twin_network() -> radio_client::NetworkInfo {
    radio_client::NetworkInfo {
        id: "a".repeat(64),
        name: "garden".into(),
        scope: "personal".into(),
        state: "member".into(),
        work_together: false,
        direct_port: None,
        version: None,
        founder: None,
        admitters: None,
        moderators: None,
        relays: None,
        relay_weights: None,
        rooms_full: None,
        rate: None,
    }
}

#[test]
fn network_twin_answer_keeps_the_network_on_a_slow_leave() {
    let before = twin_network();
    let answer = twin_answer(
        Err(radio_link::node::STILL_TELLING.into()),
        true,
        Some(before.clone()),
        None,
    )
    .unwrap();
    assert!(!answer.ok);
    assert_eq!(
        answer.error.as_deref(),
        Some("still telling the other computers; check network_computer_list later")
    );
    assert_eq!(answer.network, Some(before));
}

#[test]
fn network_twin_answer_returns_other_errors_unchanged() {
    for leaving in [false, true] {
        assert_eq!(
            twin_answer(Err("not in a fleet".into()), leaving, None, None).unwrap_err(),
            "not in a fleet"
        );
    }
    assert_eq!(
        twin_answer(
            Err(radio_link::node::STILL_TELLING.into()),
            false,
            None,
            None
        )
        .unwrap_err(),
        radio_link::node::STILL_TELLING
    );
}

#[test]
fn network_twin_answer_keeps_a_done_code_when_the_row_vanishes() {
    let before = twin_network();
    let response = Response {
        code: Some("only-copy".into()),
        ..success()
    };
    let answer = twin_answer(Ok(response.clone()), false, Some(before.clone()), None);
    assert_eq!(
        answer.unwrap(),
        Response {
            network: Some(before),
            ..response
        }
    );
}

#[test]
fn network_twin_answer_uses_the_new_row_and_moves_the_fleet_record() {
    let before = twin_network();
    let mut after = before.clone();
    after.id = "b".repeat(64);
    after.name = "birch".into();
    let response = Response {
        fleet: Some(radio_client::Fleet {
            id: after.id.clone(),
            name: after.name.clone(),
            version: 7,
            founder: "c".repeat(64),
        }),
        ..success()
    };
    let answer = twin_answer(Ok(response), false, Some(before), Some(after.clone())).unwrap();
    after.version = Some(7);
    after.founder = Some("c".repeat(64));
    assert_eq!(answer.network, Some(after));
    assert!(answer.fleet.is_none());
    assert!(answer.ok);
}

#[test]
fn network_twin_answer_refuses_when_both_rows_are_missing() {
    let response = Response {
        fleet: Some(radio_client::Fleet {
            id: "a".repeat(64),
            name: "garden".into(),
            version: 7,
            founder: "c".repeat(64),
        }),
        ..success()
    };
    assert_eq!(
        twin_answer(Ok(response), true, None, None).unwrap_err(),
        "no such network"
    );
    assert_eq!(
        twin_answer(Ok(success()), false, None, None).unwrap_err(),
        "no such network"
    );
}

#[test]
fn network_twin_answer_builds_from_the_fleet_when_both_rows_vanish() {
    let response = Response {
        fleet: Some(radio_client::Fleet {
            id: "b".repeat(64),
            name: "birch".into(),
            version: 7,
            founder: "c".repeat(64),
        }),
        recovery_file: Some("recovery.key".into()),
        ..success()
    };
    let answer = twin_answer(Ok(response.clone()), false, None, None).unwrap();
    assert_eq!(
        answer,
        Response {
            fleet: None,
            network: Some(radio_client::NetworkInfo {
                id: "b".repeat(64),
                name: "birch".into(),
                scope: "personal".into(),
                state: "member".into(),
                work_together: false,
                direct_port: None,
                version: Some(7),
                founder: Some("c".repeat(64)),
                admitters: None,
                moderators: None,
                relays: None,
                relay_weights: None,
                rooms_full: None,
                rate: None,
            }),
            ..response
        }
    );
}

#[test]
fn scoped_network_init_has_own_files_and_preserves_personal_bytes() {
    use std::os::unix::fs::PermissionsExt;
    for personal in [false, true] {
        for scope in ["internal", "external"] {
            let fixture = Fixture::new();
            let link = fixture.0.join("link");
            let db_path = fixture.0.join("fleet.db");
            let mut server = fixture
                .bind()
                .with_link_dir(link.clone())
                .with_fleet_db(db_path.clone());
            if personal {
                server
                    .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"garden"}))
                    .unwrap();
            }
            let node_before = fs::read(link.join("node.key")).ok();
            let recovery_before = fs::read(link.join("recovery.key")).ok();
            let personal_before = server.fleet_db().unwrap().fleet().unwrap();
            let record_before = personal_before
                .as_ref()
                .map(|record| serde_json::to_vec(record).unwrap());
            let answer = server
                .dispatch(
                    serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":scope}),
                )
                .unwrap();
            assert!(answer.ok);
            let network = answer.network.unwrap();
            assert_eq!(network.name, "orchard");
            assert_eq!(network.scope, scope);
            assert_eq!(network.state, "member");
            assert!(!network.work_together);
            assert_eq!(network.version, Some(1));
            assert_ne!(
                personal_before.as_ref().map(|record| &record.body.id),
                Some(&network.id)
            );
            let key_path = link.join("networks").join(format!("{}.key", network.id));
            assert_eq!(
                fs::metadata(&key_path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            let key_bytes: [u8; 32] = fs::read(&key_path).unwrap().try_into().unwrap();
            let key = radio_link::SecretKey::from_bytes(&key_bytes);
            assert_eq!(network.founder, Some(key.public().to_string()));
            let store_path = fixture
                .0
                .join("networks")
                .join(format!("{}.db", network.id));
            assert!(store_path.is_file());
            assert_eq!(
                fs::metadata(&store_path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                fs::metadata(store_path.parent().unwrap())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            let db = radio_link::fleet_db::FleetDb::open(&store_path).unwrap();
            let record = db.fleet().unwrap().unwrap();
            assert_eq!(record.body.id, network.id);
            assert_eq!(record.body.founder, key.public().to_string());
            record.verify().unwrap();
            assert!(db.networks().unwrap().is_empty());
            let recovery_path = link
                .canonicalize()
                .unwrap()
                .join("networks")
                .join(format!("{}.recovery.key", network.id));
            assert_eq!(
                Path::new(answer.recovery_file.as_ref().unwrap()),
                recovery_path
            );
            assert_eq!(
                fs::metadata(&recovery_path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            let recovery_text = fs::read_to_string(recovery_path).unwrap();
            assert_eq!(recovery_text.len(), 65);
            assert!(recovery_text.ends_with('\n'));
            let recovery: radio_link::SecretKey = recovery_text.trim().parse().unwrap();
            assert_eq!(recovery.public().to_string(), record.body.recovery);
            assert_eq!(fs::read(link.join("node.key")).ok(), node_before);
            assert_eq!(fs::read(link.join("recovery.key")).ok(), recovery_before);
            assert_eq!(
                server
                    .fleet_db()
                    .unwrap()
                    .fleet()
                    .unwrap()
                    .map(|record| serde_json::to_vec(&record).unwrap()),
                record_before
            );
            assert!(server.link.is_none());
        }
    }
}

#[test]
fn scoped_network_init_refuses_unknown_scope_without_files() {
    let fixture = Fixture::new();
    let link = fixture.0.join("link");
    let db_path = fixture.0.join("fleet.db");
    let mut server = fixture
        .bind()
        .with_link_dir(link.clone())
        .with_fleet_db(db_path.clone());
    assert_eq!(
        server
            .dispatch(
                serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"unknown"})
            )
            .unwrap_err(),
        "not a scope"
    );
    assert!(!link.exists());
    assert!(!db_path.exists());
}

#[test]
fn scoped_network_init_refuses_ninth_network_without_files() {
    let fixture = Fixture::new();
    let link = fixture.0.join("link");
    let mut server = fixture
        .bind()
        .with_link_dir(link.clone())
        .with_fleet_db(fixture.0.join("fleet.db"));
    for index in 0..8 {
        server
            .fleet_db()
            .unwrap()
            .add_network(
                &format!("{index:064x}"),
                "orchard",
                radio_link::fleet_db::Scope::Internal,
            )
            .unwrap();
    }
    assert_eq!(
        server
            .dispatch(
                serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"})
            )
            .unwrap_err(),
        "too many networks; at most 8 besides the personal one"
    );
    assert!(!link.exists());
    assert!(!fixture.0.join("networks").exists());
    assert_eq!(server.fleet_db().unwrap().networks().unwrap().len(), 8);
}

#[test]
fn scoped_network_init_store_failure_removes_the_new_key() {
    let fixture = Fixture::new();
    let link = fixture.0.join("link");
    let mut server = fixture
        .bind()
        .with_link_dir(link.clone())
        .with_fleet_db(fixture.0.join("fleet.db"));
    drop(server.fleet_db().unwrap());
    // Keys are under the link folder; stores are under the state folder.
    let obstacle = fixture.0.join("networks");
    fs::write(&obstacle, b"keep").unwrap();
    assert_eq!(
        server
            .dispatch(
                serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"})
            )
            .unwrap_err(),
        "the network folder is not usable"
    );
    assert_eq!(fs::read_dir(link.join("networks")).unwrap().count(), 0);
    assert_eq!(fs::read(obstacle).unwrap(), b"keep");
    assert!(server.fleet_db().unwrap().networks().unwrap().is_empty());
    assert!(!link.join("node.key").exists());
    assert!(!link.join("recovery.key").exists());
}

#[test]
fn scoped_network_init_index_failure_removes_all_new_files() {
    let fixture = Fixture::new();
    let link = fixture.0.join("link");
    let db_path = fixture.0.join("fleet.db");
    let mut server = fixture
        .bind()
        .with_link_dir(link.clone())
        .with_fleet_db(db_path.clone());
    drop(server.fleet_db().unwrap());
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch("CREATE TRIGGER refuse_network BEFORE INSERT ON networks BEGIN SELECT RAISE(ABORT, 'refused'); END;").unwrap();
    assert_eq!(
        server
            .dispatch(
                serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"})
            )
            .unwrap_err(),
        "fleet.db could not be written"
    );
    assert_eq!(fs::read_dir(link.join("networks")).unwrap().count(), 0);
    assert_eq!(fs::read_dir(fixture.0.join("networks")).unwrap().count(), 0);
    assert!(server.fleet_db().unwrap().networks().unwrap().is_empty());
}

#[test]
fn network_init_personal_scope_keeps_the_personal_paths() {
    let fixture = Fixture::new();
    let link = fixture.0.join("link");
    let mut server = fixture
        .bind()
        .with_link_dir(link.clone())
        .with_fleet_db(fixture.0.join("fleet.db"));
    let answer = server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"garden","scope":"personal"}))
        .unwrap();
    assert_eq!(answer.network.unwrap().scope, "personal");
    assert_eq!(
        Path::new(answer.recovery_file.as_ref().unwrap()),
        link.canonicalize().unwrap().join("recovery.key")
    );
    assert!(link.join("node.key").is_file());
    assert!(!link.join("networks").exists());
    assert!(!fixture.0.join("networks").exists());
}

#[test]
fn scoped_network_can_be_remarked_and_unknown_id_is_refused() {
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"));
    let initial = server
        .dispatch(
            serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"}),
        )
        .unwrap();
    let id = initial.network.unwrap().id;
    for scope in ["external", "internal"] {
        let response = marked(
            &mut server,
            serde_json::json!({"v":1,"op":"network_scope_set","network":id,"scope":scope}),
        )
        .unwrap();
        assert_eq!(response.network.unwrap().scope, scope);
        let rows = server.fleet_db().unwrap().networks().unwrap();
        assert_eq!(rows[0].scope.as_str(), scope);
    }
    assert_eq!(marked(&mut server, serde_json::json!({"v":1,"op":"network_scope_set","network":"a".repeat(64),"scope":"external"})).unwrap_err(), "no such network");
}

#[test]
fn scoped_network_init_removes_only_unindexed_files() {
    let fixture = Fixture::new();
    let link = fixture.0.join("link");
    let mut server = fixture
        .bind()
        .with_link_dir(link.clone())
        .with_fleet_db(fixture.0.join("fleet.db"));
    let kept = "ab".repeat(32);
    let orphan = "cd".repeat(32);
    server
        .fleet_db()
        .unwrap()
        .add_network(&kept, "birch", radio_link::fleet_db::Scope::Internal)
        .unwrap();
    let keys = link.join("networks");
    let stores = fixture.0.join("networks");
    fs::create_dir_all(&keys).unwrap();
    fs::create_dir_all(&stores).unwrap();
    let mut removed = vec![];
    let mut preserved = vec![];
    for (dir, endings) in [
        (&keys, vec![".key", ".recovery.key"]),
        (&stores, vec![".db", ".db-wal", ".db-shm"]),
    ] {
        for suffix in endings {
            let path = dir.join(format!("{orphan}{suffix}"));
            fs::write(&path, b"orphan").unwrap();
            removed.push(path);
            let path = dir.join(format!("{kept}{suffix}"));
            fs::write(&path, b"keep").unwrap();
            // SQLite manages an opened store's WAL and SHM files on close.
            if suffix != ".db-wal" && suffix != ".db-shm" {
                preserved.push(path);
            }
        }
        for name in [
            format!("{}.key", "A".repeat(64)),
            format!("{orphan}.other"),
            "keep".into(),
        ] {
            let path = dir.join(name);
            fs::write(&path, b"keep").unwrap();
            preserved.push(path);
        }
    }
    let answer = server
        .dispatch(
            serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"}),
        )
        .unwrap();
    assert!(answer.ok);
    for path in removed {
        assert!(!path.exists(), "{}", path.display());
    }
    for path in preserved {
        assert_eq!(fs::read(path).unwrap(), b"keep");
    }
    assert!(
        server
            .fleet_db()
            .unwrap()
            .networks()
            .unwrap()
            .iter()
            .any(|row| row.id == kept)
    );
}

#[test]
fn scoped_network_init_refuses_symlinked_store_folder_without_a_key() {
    let fixture = Fixture::new();
    let link = fixture.0.join("link");
    let mut server = fixture
        .bind()
        .with_link_dir(link.clone())
        .with_fleet_db(fixture.0.join("fleet.db"));
    drop(server.fleet_db().unwrap());
    let target = fixture.0.join("elsewhere");
    fs::create_dir(&target).unwrap();
    fs::write(target.join(format!("{}.db", "ab".repeat(32))), b"keep").unwrap();
    symlink(&target, fixture.0.join("networks")).unwrap();
    assert_eq!(
        server
            .dispatch(
                serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"})
            )
            .unwrap_err(),
        "the network folder is not usable"
    );
    assert_eq!(fs::read_dir(link.join("networks")).unwrap().count(), 0);
    assert_eq!(
        fs::read(target.join(format!("{}.db", "ab".repeat(32)))).unwrap(),
        b"keep"
    );
    assert_eq!(fs::read_dir(&target).unwrap().count(), 1);
    assert!(server.fleet_db().unwrap().networks().unwrap().is_empty());
}

#[test]
fn orphan_cleanup_removes_only_unindexed_network_files() {
    let fixture = Fixture::new();
    let link = fixture.0.join("link");
    let fleet_path = fixture.0.join("fleet.db");
    let mut db = radio_link::fleet_db::FleetDb::open(&fleet_path).unwrap();
    let kept = "ab".repeat(32);
    let orphan = "cd".repeat(32);
    db.add_network(&kept, "birch", radio_link::fleet_db::Scope::Internal)
        .unwrap();
    let mut removed = vec![];
    let mut preserved = vec![];
    for (folder, suffixes) in [
        (link.join("networks"), &[".key", ".recovery.key"][..]),
        (
            fixture.0.join("networks"),
            &[".db", ".db-wal", ".db-shm"][..],
        ),
    ] {
        fs::create_dir_all(&folder).unwrap();
        for suffix in suffixes {
            let path = folder.join(format!("{orphan}{suffix}"));
            fs::write(&path, b"orphan").unwrap();
            removed.push(path);
            let path = folder.join(format!("{kept}{suffix}"));
            fs::write(&path, b"keep").unwrap();
            preserved.push(path);
        }
        for name in [
            format!("{}.key", "A".repeat(64)),
            format!("{orphan}.other"),
            "keep".into(),
        ] {
            let path = folder.join(name);
            fs::write(&path, b"keep").unwrap();
            preserved.push(path);
        }
    }
    remove_orphan_network_files(
        &link,
        &fleet_path,
        &db.networks().unwrap(),
        &db.later_personals().unwrap(),
    )
    .unwrap();
    for path in removed {
        assert!(!path.exists(), "{}", path.display());
    }
    for path in preserved {
        assert_eq!(fs::read(path).unwrap(), b"keep");
    }
    assert_eq!(db.networks().unwrap().len(), 1);
}

/// A store that closes deletes its own `-wal` and `-shm` files, so a leftover can go between the
/// listing and its turn. Two cleanups at once take each other's files the same way.
#[test]
fn orphan_cleanup_passes_over_files_that_are_already_gone() {
    let fixture = Fixture::new();
    let link = fixture.0.join("link");
    let index = fixture.0.join("fleet.db");
    let folder = fixture.0.join("networks");
    fs::create_dir_all(link.join("networks")).unwrap();
    fs::create_dir_all(&folder).unwrap();
    for number in 0..200 {
        for suffix in [".db", ".db-wal", ".db-shm"] {
            fs::write(folder.join(format!("{number:064x}{suffix}")), b"orphan").unwrap();
        }
    }
    let start = std::sync::Barrier::new(2);
    let clean = || {
        start.wait();
        remove_orphan_network_files(&link, &index, &[], &[])
    };
    let answers = std::thread::scope(|scope| {
        let other = scope.spawn(clean);
        [clean(), other.join().unwrap()]
    });
    assert_eq!(answers, [Ok(()), Ok(())]);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
}

#[test]
fn orphan_cleanup_never_traverses_symlinked_folders() {
    for parent_link in [false, true] {
        let fixture = Fixture::new();
        let link = fixture.0.join("link");
        let target = fixture.0.join("target");
        fs::create_dir_all(target.join("networks")).unwrap();
        let sentinel = if parent_link {
            symlink(&target, &link).unwrap();
            target
                .join("networks")
                .join(format!("{}.key", "ab".repeat(32)))
        } else {
            fs::create_dir_all(link.join("networks")).unwrap();
            symlink(&target, fixture.0.join("networks")).unwrap();
            target.join(format!("{}.db", "ab".repeat(32)))
        };
        fs::write(&sentinel, b"keep").unwrap();
        remove_orphan_network_files(&link, &fixture.0.join("fleet.db"), &[], &[]).unwrap();
        assert_eq!(fs::read(sentinel).unwrap(), b"keep");
    }
}

#[test]
fn scoped_network_codes_and_admitters_use_their_own_store() {
    let fixture = Fixture::new();
    let link = fixture.0.join("link");
    let db_path = fixture.0.join("fleet.db");
    let mut server = fixture
        .bind()
        .with_link_dir(link.clone())
        .with_fleet_db(db_path.clone());
    let personal = server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"garden"}))
        .unwrap()
        .network
        .unwrap()
        .id;
    let node_before = fs::read(link.join("node.key")).unwrap();
    let recovery_before = fs::read(link.join("recovery.key")).unwrap();
    let personal_before = serde_json::to_vec(&server.fleet_db().unwrap().fleet().unwrap()).unwrap();
    let network = server
        .dispatch(
            serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"}),
        )
        .unwrap()
        .network
        .unwrap()
        .id;
    let created = server
        .dispatch(serde_json::json!({"v":1,"op":"network_code_create","network":network,"uses":3}))
        .unwrap();
    assert_eq!(created.network.as_ref().unwrap().id, network);
    let code = radio_link::code::NetworkCode::parse(created.code.as_deref().unwrap()).unwrap();
    assert_eq!(code.network, network);
    let listed = server
        .dispatch(serde_json::json!({"v":1,"op":"network_code_list","network":network}))
        .unwrap();
    assert_eq!(listed.network.as_ref().unwrap().id, network);
    let codes = listed.codes.unwrap();
    assert_eq!(codes.len(), 1);
    assert_eq!(codes[0].uses, 3);
    assert_eq!(Some(&codes[0].id), created.code_id.as_ref());
    assert_eq!(Some(codes[0].expires_at), created.expires_at);
    let revoked = server.dispatch(serde_json::json!({"v":1,"op":"network_code_revoke","network":network,"id":codes[0].id})).unwrap();
    assert_eq!(revoked.removed, Some(true));
    assert_eq!(revoked.network.unwrap().id, network);
    assert!(
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_code_list","network":network}))
            .unwrap()
            .codes
            .unwrap()
            .is_empty()
    );
    let computer = radio_link::SecretKey::from_bytes(&[82; 32])
        .public()
        .to_string();
    for (op, version, list, computers) in [
        ("network_admitter_add", 2, "admitters", vec![&computer]),
        ("network_moderator_add", 3, "moderators", vec![&computer]),
        ("network_admitter_remove", 4, "admitters", vec![]),
        ("network_moderator_remove", 5, "moderators", vec![]),
    ] {
        let answer = serde_json::to_value(
            server
                .dispatch(serde_json::json!({"v":1,"op":op,"network":network,"computer":computer}))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(answer["network"]["id"], network);
        assert_eq!(answer["network"]["version"], version);
        for other in ["admitters", "moderators"] {
            let expected = if other == list {
                serde_json::json!(computers)
            } else {
                serde_json::Value::Null
            };
            assert_eq!(answer["network"][other], expected, "{op} {other}");
        }
    }
    assert!(server.link.is_none());
    for uses in [None, Some(1)] {
        let mut request = serde_json::json!({"v":1,"op":"network_code_create","network":personal});
        if let Some(uses) = uses {
            request["uses"] = uses.into();
        }
        let code = server.dispatch(request).unwrap().code.unwrap();
        assert!(radio_link::code::JoinCode::parse(&code).is_ok());
    }
    assert_eq!(
        server
            .dispatch(
                serde_json::json!({"v":1,"op":"network_code_create","network":personal,"uses":2})
            )
            .unwrap_err(),
        "a personal network's codes have one use"
    );
    for (op, expected) in [
        (
            "network_admitter_add",
            "the personal network has no admitters yet",
        ),
        (
            "network_admitter_remove",
            "the personal network has no admitters yet",
        ),
        (
            "network_moderator_add",
            "the personal network has no moderators",
        ),
        (
            "network_moderator_remove",
            "the personal network has no moderators",
        ),
    ] {
        assert_eq!(
            server
                .dispatch(serde_json::json!({"v":1,"op":op,"network":personal,"computer":computer}))
                .unwrap_err(),
            expected
        );
    }
    assert_eq!(fs::read(link.join("node.key")).unwrap(), node_before);
    assert_eq!(
        fs::read(link.join("recovery.key")).unwrap(),
        recovery_before
    );
    assert_eq!(
        serde_json::to_vec(&server.fleet_db().unwrap().fleet().unwrap()).unwrap(),
        personal_before
    );
    assert_eq!(
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_code_list","network":personal}))
            .unwrap()
            .codes
            .unwrap()
            .len(),
        2
    );
}

/// The ops that name or un-name a computer in the network's record.
fn names_a_computer(op: &str) -> bool {
    op.starts_with("network_admitter_") || op.starts_with("network_moderator_")
}

#[test]
fn network_codes_and_roles_refuse_unknown_networks() {
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"));
    for op in [
        "network_code_create",
        "network_code_list",
        "network_code_revoke",
        "network_admitter_add",
        "network_admitter_remove",
        "network_moderator_add",
        "network_moderator_remove",
    ] {
        let mut request = serde_json::json!({"v":1,"op":op,"network":"unknown"});
        if op == "network_code_create" {
            request["uses"] = 3.into();
        }
        if op == "network_code_revoke" {
            request["id"] = "missing".into();
        }
        if names_a_computer(op) {
            request["computer"] = "a".repeat(64).into();
        }
        assert_eq!(
            server.dispatch(request).unwrap_err(),
            "no such network",
            "{op}"
        );
    }
}

#[test]
fn scoped_network_code_ops_refuse_missing_store_or_key() {
    for missing_store in [true, false] {
        let fixture = Fixture::new();
        let link = fixture.0.join("link");
        let db_path = fixture.0.join("fleet.db");
        let mut server = fixture
            .bind()
            .with_link_dir(link.clone())
            .with_fleet_db(db_path.clone());
        let network = server
            .dispatch(
                serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"}),
            )
            .unwrap()
            .network
            .unwrap()
            .id;
        let store = radio_link::fleet_db::network_store_path(&db_path, &network).unwrap();
        let key = link.join("networks").join(format!("{network}.key"));
        fs::remove_file(if missing_store { &store } else { &key }).unwrap();
        for op in [
            "network_code_create",
            "network_code_list",
            "network_code_revoke",
            "network_admitter_add",
            "network_admitter_remove",
            "network_moderator_add",
            "network_moderator_remove",
        ] {
            let mut request = serde_json::json!({"v":1,"op":op,"network":network});
            if op == "network_code_revoke" {
                request["id"] = "bad".into();
            }
            if names_a_computer(op) {
                request["computer"] = radio_link::SecretKey::generate()
                    .public()
                    .to_string()
                    .into();
            }
            assert_eq!(
                server.dispatch(request).unwrap_err(),
                if missing_store {
                    "no such network"
                } else {
                    "the link key could not be read"
                },
                "{op}"
            );
            if missing_store {
                assert!(!store.exists(), "{op} recreated the store");
            } else {
                assert!(!key.exists(), "{op} recreated the key");
            }
        }
    }
}

pub(super) fn room_network_server(fixture: &Fixture) -> Server {
    // These tests exercise dispatch directly; no listener is bound or served.
    use std::os::fd::FromRawFd;
    // SAFETY: socket has no pointer arguments; a successful fd is owned below exactly once.
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    assert!(fd >= 0);
    // SAFETY: fd is a new, owned Unix socket, used only as an unbound listener handle.
    let listener = unsafe { UnixListener::from_raw_fd(fd) };
    let mut store = fixture.reader();
    store
        .ensure_room(
            "test-host",
            "test-host",
            "Room on test-host",
            now().unwrap(),
        )
        .unwrap();
    Server {
        listener: Some(listener),
        _lock: FileLock(fs::File::create(fixture.0.join("dispatch.lock")).unwrap()),
        store,
        rooms_db_path: fixture.db(),
        host: "test-host".into(),
        link_dir: Some(fixture.0.join("link")),
        clients_dir: None,
        log_path: None,
        install_record: None,
        started_at: 0.0,
        pending_send: None,
        waiting_sends: Arc::new(AtomicUsize::new(0)),
        pending_message: None,
        pending_relay: None,
        relay_changes: Arc::new(Mutex::new(relay_ops::RelayChanges::default())),
        relay_transport: Arc::new(radio_link::relay_client::HttpsTransport),
        network_ask: Arc::new(radio_link::node::ask_network),
        relay_push_wake: Arc::new((Mutex::new(false), Condvar::new())),
        relay_push_tick: Duration::from_secs(30),
        relay_push_backoff: radio_link::fleet_db::RelayBackoff::default(),
        waiting_messages: Arc::new(AtomicUsize::new(0)),
        handlers: Arc::new(radio_link::handler::NoHandlers),
        send_cap: 4,
        fleet_db_path: Some(fixture.0.join("fleet.db")),
        fleet_db: None,
        link: None,
        room_push: None,
        room_checks: None,
        room_push_wake: None,
        rooms_tidied: None,
        networks_linked: None,
        network_links: Arc::new(Mutex::new(network_links::NetworkLinks::default())),
        shared: Arc::default(),
        link_port: radio_link::endpoint::PORT,
        // SAFETY: geteuid has no arguments or memory preconditions.
        own_uid: unsafe { libc::geteuid() },
        request_deadline: TIMEOUT,
        answer_deadline: TIMEOUT,
        log: Log::none(),
        busy: Arc::new(Mutex::new(())),
        stopping: Arc::new(AtomicBool::new(false)),
        confirm: None,
        confirmations: Arc::default(),
        alert_pause: Duration::ZERO,
    }
}

fn room_network_open(op: &str, room: &str, network: &str) -> serde_json::Value {
    let mut value =
        serde_json::json!({"v":1,"op":op,"room":room,"title":"Orchard","network":network});
    if op == "deliberation_convene" {
        value["author"] = serde_json::json!({"kind":"human","name":"wren"});
        value["kind"] = serde_json::json!("text");
        value["seats"] =
            serde_json::json!([{"kind":"human","name":"wren"},{"kind":"human","name":"finch"}]);
    }
    value
}

#[test]
fn room_network_never_becomes_the_computer_room() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = "ab".repeat(32);
    server
        .fleet_db()
        .unwrap()
        .add_network(&network, "orchard", radio_link::fleet_db::Scope::Internal)
        .unwrap();
    assert!(
        written(
            &mut server,
            room_network_open("create_room", "cedar", &network)
        )
        .unwrap()
        .ok
    );
    drop(server);

    let result = Server::bind(&fixture.socket(), &fixture.db(), "cedar".into());
    assert_eq!(
        result.err().as_deref(),
        Some("the computer's room is held by a network room")
    );
}

#[test]
fn room_network_opening_requires_membership() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = "ab".repeat(32);
    for op in ["create_room", "deliberation_convene"] {
        for bad in [
            "",
            "LOCAL",
            &"A".repeat(64),
            &"a".repeat(63),
            &"g".repeat(64),
        ] {
            assert_eq!(
                written(&mut server, room_network_open(op, "bad", bad)).unwrap_err(),
                "not a network",
                "{op}: {bad}"
            );
        }
        assert_eq!(
            written(&mut server, room_network_open(op, "missing", &network)).unwrap_err(),
            "no such network"
        );
    }
    server
        .fleet_db()
        .unwrap()
        .add_network(&network, "orchard", radio_link::fleet_db::Scope::Internal)
        .unwrap();
    for (op, room) in [("create_room", "plain"), ("deliberation_convene", "panel")] {
        assert!(
            written(&mut server, room_network_open(op, room, &network))
                .unwrap()
                .ok
        );
        assert_eq!(server.store.room(room).unwrap().unwrap().network, network);
    }
    // Simulate a retained index row after leaving, without starting a link.
    let db = rusqlite::Connection::open(fixture.0.join("fleet.db")).unwrap();
    db.execute(
        "UPDATE networks SET state = 'left' WHERE id = ?1",
        [&network],
    )
    .unwrap();
    for op in ["create_room", "deliberation_convene"] {
        assert_eq!(
            written(&mut server, room_network_open(op, "left-room", &network)).unwrap_err(),
            "that network was left"
        );
        assert!(server.store.room("left-room").unwrap().is_none());
    }
}

#[test]
fn room_network_ops_require_opt_in() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = "ab".repeat(32);
    server
        .fleet_db()
        .unwrap()
        .add_network(&network, "orchard", radio_link::fleet_db::Scope::Internal)
        .unwrap();
    written(
        &mut server,
        room_network_open("deliberation_convene", "panel", &network),
    )
    .unwrap();
    let author = serde_json::json!({"kind":"human","name":"wren"});
    for mut request in [
        serde_json::json!({"v":1,"op":"post","room":"panel","author":author,"body":"hello"}),
        serde_json::json!({"v":1,"op":"status_set","room":"panel","author":author,"key":"busy","line":"working"}),
        serde_json::json!({"v":1,"op":"status_clear","room":"panel","author":author,"key":"busy"}),
        serde_json::json!({"v":1,"op":"read","room":"panel"}),
        serde_json::json!({"v":1,"op":"status","room":"panel"}),
        serde_json::json!({"v":1,"op":"deliberation_state","room":"panel"}),
        serde_json::json!({"v":1,"op":"deliberation_result","room":"panel"}),
        serde_json::json!({"v":1,"op":"deliberation_time_box","room":"panel","author":author,"time_box":"15m"}),
        serde_json::json!({"v":1,"op":"deliberation_turn","room":"panel","author":author,"body":"hello\n```deliberation\nposition: \"propose\"\ndraft: \"An answer\"\n```"}),
        serde_json::json!({"v":1,"op":"deliberation_step","room":"panel","author":author}),
    ] {
        assert_eq!(
            server.dispatch(request.clone()).unwrap_err(),
            "no such room",
            "{}",
            request["op"]
        );
        request["networks"] = serde_json::json!(false);
        assert_eq!(
            server.dispatch(request.clone()).unwrap_err(),
            "no such room"
        );
        // Hidden and missing rooms must refuse every input in the same order.
        for author in [
            author.clone(),
            serde_json::json!({"kind":"helper","name":"stranger"}),
        ] {
            for (field, value) in [
                ("unchanged", serde_json::Value::Null),
                ("body", serde_json::json!("")),
                ("key", serde_json::json!("bad key")),
                ("time_box", serde_json::json!("bad box")),
                ("limit", serde_json::json!(0)),
            ] {
                let mut hidden = request.clone();
                if hidden.get("author").is_some() {
                    hidden["author"] = author.clone();
                }
                if hidden.get(field).is_some() || (field == "limit" && hidden["op"] == "read") {
                    hidden[field] = value;
                }
                let mut missing = hidden.clone();
                missing["room"] = serde_json::json!("missing-room");
                assert_eq!(
                    server.dispatch(hidden.clone()),
                    server.dispatch(missing),
                    "{hidden}"
                );
            }
        }
        server.confirm = Some(answering(Answer::Confirmed).0);
        request["networks"] = serde_json::json!(true);
        if request["op"] == "deliberation_result" {
            assert_eq!(
                server.dispatch(request).unwrap_err(),
                "no round has finished yet"
            );
        } else {
            let answer = serde_json::to_value(server.dispatch(request.clone()).unwrap()).unwrap();
            assert_eq!(answer["room_network"], network, "{}", request["op"]);
            assert_eq!(answer["room_scope"], "internal", "{}", request["op"]);
            assert!(answer.get("network").is_none());
            assert!(answer.get("scope").is_none());
            // The person's own writes wait for them.
            if ["post", "status_set", "status_clear", "deliberation_turn"]
                .contains(&request["op"].as_str().unwrap())
            {
                assert_eq!(answer["confirming"], true, "{}", request["op"]);
                assert!(server.settle_confirmations()[0].is_ok());
            } else {
                assert!(answer.get("confirming").is_none(), "{}", request["op"]);
            }
        }
    }
    let result = serde_json::to_value(
        server
            .dispatch(serde_json::json!({
                "v":1,"op":"deliberation_result","room":"panel","networks":true
            }))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(result["room_network"], network);
    assert_eq!(result["room_scope"], "internal");
    assert_eq!(server.store.since("panel", 0, 500).unwrap().len(), 4);
}

#[test]
fn room_network_listing_and_reads_label_only_when_opted_in() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    server
        .dispatch(serde_json::json!({"v":1,"op":"create_room","room":"garden","title":"Garden"}))
        .unwrap();
    let before = serde_json::to_value(
        server
            .dispatch(serde_json::json!({"v":1,"op":"list_rooms"}))
            .unwrap(),
    )
    .unwrap();
    let local_read = serde_json::to_value(
        server
            .dispatch(serde_json::json!({"v":1,"op":"read","room":"garden"}))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(local_read, serde_json::json!({"ok":true,"messages":[]}));
    for row in before["rooms"].as_array().unwrap() {
        assert_eq!(row.as_object().unwrap().len(), 5);
    }
    for (id, scope) in [
        ("a".repeat(64), "personal"),
        ("b".repeat(64), "internal"),
        ("c".repeat(64), "external"),
    ] {
        if scope == "personal" {
            server
                .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"home"}))
                .unwrap();
            let id = server
                .fleet_db()
                .unwrap()
                .personal_network()
                .unwrap()
                .unwrap()
                .id;
            written(
                &mut server,
                room_network_open("create_room", "personal-room", &id),
            )
            .unwrap();
        } else {
            server
                .fleet_db()
                .unwrap()
                .add_network(
                    &id,
                    scope,
                    radio_link::fleet_db::Scope::parse(scope).unwrap(),
                )
                .unwrap();
            written(&mut server, room_network_open("create_room", scope, &id)).unwrap();
        }
    }
    let legacy = serde_json::to_value(
        server
            .dispatch(serde_json::json!({"v":1,"op":"list_rooms"}))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(legacy, before);
    let labelled = serde_json::to_value(
        server
            .dispatch(serde_json::json!({"v":1,"op":"list_rooms","networks":true}))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(labelled["rooms"].as_array().unwrap().len(), 5);
    for row in labelled["rooms"].as_array().unwrap() {
        let read = serde_json::to_value(
            server
                .dispatch(serde_json::json!({"v":1,"op":"read","room":row["id"],"networks":true}))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(read["room_network"], row["network"]);
        assert_eq!(read["room_scope"], row["scope"]);
        assert_eq!(
            row["scope"],
            match row["id"].as_str().unwrap() {
                "personal-room" => "personal",
                "internal" => "internal",
                "external" => "external",
                _ => "local",
            }
        );
    }
}

#[test]
fn room_network_unknown_scope_and_paging() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = "ab".repeat(32);
    server
        .fleet_db()
        .unwrap()
        .add_network(&network, "orchard", radio_link::fleet_db::Scope::Internal)
        .unwrap();
    for room in ["a-hidden", "b-hidden"] {
        written(
            &mut server,
            room_network_open("create_room", room, &network),
        )
        .unwrap();
    }
    server
        .dispatch(serde_json::json!({"v":1,"op":"create_room","room":"c-local","title":"Local"}))
        .unwrap();
    let page = serde_json::to_value(
        server
            .dispatch(serde_json::json!({"v":1,"op":"list_rooms","limit":1}))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(page["rooms"][0]["id"], "c-local");
    let db = rusqlite::Connection::open(fixture.0.join("fleet.db")).unwrap();
    db.execute("DELETE FROM networks WHERE id = ?1", [&network])
        .unwrap();
    let read = serde_json::to_value(
        server
            .dispatch(serde_json::json!({"v":1,"op":"read","room":"a-hidden","networks":true}))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(read["room_network"], network);
    assert_eq!(read["room_scope"], "unknown");
    let listed = serde_json::to_value(
        server
            .dispatch(serde_json::json!({"v":1,"op":"list_rooms","networks":true,"limit":1}))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(listed["rooms"][0]["scope"], "unknown");
}

#[test]
fn room_network_opening_normalizes_store_errors() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let blocked = fixture.0.join("blocked");
    fs::write(&blocked, b"file").unwrap();
    server.fleet_db_path = Some(blocked.join("fleet.db"));
    for op in ["create_room", "deliberation_convene"] {
        assert_eq!(
            written(
                &mut server,
                room_network_open(op, "garden", &"ab".repeat(32))
            )
            .unwrap_err(),
            "the network folder is not usable"
        );
    }
}

#[test]
fn room_network_label_failure_writes_nothing() {
    let mut changed = Vec::new();
    for op in ["post", "status_set", "status_clear"] {
        let fixture = Fixture::new();
        let mut server = room_network_server(&fixture);
        let network = "ab".repeat(32);
        server
            .fleet_db()
            .unwrap()
            .add_network(&network, "orchard", radio_link::fleet_db::Scope::Internal)
            .unwrap();
        written(
            &mut server,
            room_network_open("create_room", "garden", &network),
        )
        .unwrap();
        let author = serde_json::json!({"kind":"human","name":"wren"});
        if op == "status_clear" {
            written(
                &mut server,
                serde_json::json!({
                    "v":1,"op":"status_set","room":"garden","author":author,
                    "key":"busy","line":"working","networks":true
                }),
            )
            .unwrap();
        }
        let before = server.store.room("garden").unwrap().unwrap().last_seq;
        server.link_dir = None;
        server.fleet_db_path = None;
        let request = match op {
            "post" => serde_json::json!({
                "v":1,"op":op,"room":"garden","author":author,"body":"hello","networks":true
            }),
            "status_set" => serde_json::json!({
                "v":1,"op":op,"room":"garden","author":author,
                "key":"busy","line":"working","networks":true
            }),
            _ => serde_json::json!({
                "v":1,"op":op,"room":"garden","author":author,"key":"busy","networks":true
            }),
        };
        assert_eq!(
            server.dispatch(request).unwrap_err(),
            "the link is not set up"
        );
        let after = server.store.room("garden").unwrap().unwrap().last_seq;
        let status = server.store.status("garden", now().unwrap()).unwrap();
        let status_unchanged = if op == "status_clear" {
            status.len() == 1 && status[0].key == "busy" && status[0].line == "working"
        } else {
            status.is_empty()
        };
        if after != before || !status_unchanged {
            changed.push(op);
        }
    }
    assert!(
        changed.is_empty(),
        "label failure changed room state for {changed:?}"
    );
}

#[test]
fn room_network_labels_normalize_index_errors() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = "ab".repeat(32);
    server
        .fleet_db()
        .unwrap()
        .add_network(&network, "orchard", radio_link::fleet_db::Scope::Internal)
        .unwrap();
    written(
        &mut server,
        room_network_open("create_room", "garden", &network),
    )
    .unwrap();
    let blocked = fixture.0.join("blocked");
    fs::write(&blocked, b"file").unwrap();
    server.fleet_db = None;
    server.fleet_db_path = Some(blocked.join("fleet.db"));
    let errors: Vec<_> = ["read", "list_rooms"]
        .into_iter()
        .map(|op| {
            let mut request = serde_json::json!({"v":1,"op":op,"networks":true});
            if op == "read" {
                request["room"] = serde_json::json!("garden");
            }
            server.dispatch(request).unwrap_err()
        })
        .collect();
    assert_eq!(errors, vec!["the network folder is not usable"; 2]);
}

#[test]
fn room_network_listing_local_needs_no_index() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    server.link_dir = None;
    server.fleet_db_path = None;
    let answer = server
        .dispatch(serde_json::json!({"v":1,"op":"list_rooms","networks":true}))
        .unwrap();
    let rooms = answer.rooms.unwrap();
    assert_eq!(rooms.len(), 1);
    assert_eq!(rooms[0].network.as_deref(), Some("local"));
    assert_eq!(rooms[0].scope.as_deref(), Some("local"));
}

fn scoped_leave_fixture() -> (Fixture, Server, String) {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let row = server
        .dispatch(
            serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"}),
        )
        .unwrap()
        .network
        .unwrap();
    written(
        &mut server,
        room_network_open("deliberation_convene", "panel", &row.id),
    )
    .unwrap();
    (fixture, server, row.id)
}

fn leave_index(fixture: &Fixture, network: &str) {
    rusqlite::Connection::open(fixture.0.join("fleet.db"))
        .unwrap()
        .execute(
            "UPDATE networks SET state = 'left' WHERE id = ?1",
            [network],
        )
        .unwrap();
}

fn network_tables(path: &std::path::Path) -> Vec<(String, Vec<Vec<String>>)> {
    let db = rusqlite::Connection::open(path).unwrap();
    let tables: Vec<String> = db
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    tables
        .into_iter()
        .map(|table| {
            let mut stmt = db
                .prepare(&format!("SELECT * FROM \"{}\"", table.replace('"', "\"\"")))
                .unwrap();
            let columns = stmt.column_count();
            let mut rows: Vec<Vec<String>> = stmt
                .query_map([], |row| {
                    (0..columns)
                        .map(|i| {
                            row.get::<_, rusqlite::types::Value>(i)
                                .map(|value| format!("{value:?}"))
                        })
                        .collect::<Result<Vec<_>, _>>()
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            rows.sort();
            (table, rows)
        })
        .collect()
}

fn room_contents(server: &Server) -> serde_json::Value {
    serde_json::json!({
        "rooms": format!("{:?}", server.store.rooms(None, 500).unwrap()),
        "posts": format!("{:?}", server.store.since("panel", 0, 500).unwrap()),
        "statuses": format!("{:?}", server.store.status("panel", 0.0).unwrap()),
        "record": server.store.deliberation("panel").unwrap(),
    })
}

#[test]
fn scoped_leave_retains_store_keys_and_rooms_and_answers_original_row() {
    let (fixture, mut server, network) = scoped_leave_fixture();
    let before = server.require_network(&network).unwrap();
    let store_path =
        radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), &network).unwrap();
    let original_record = radio_link::fleet_db::FleetDb::open(&store_path)
        .unwrap()
        .fleet()
        .unwrap();
    let rooms = room_contents(&server);
    let answer = server
        .stepped(serde_json::json!({"v":1,"op":"network_leave","network":network}))
        .unwrap();
    assert_eq!(answer.network, Some(before));
    assert_eq!(answer.delivered, Some(0));
    let listed = server
        .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
        .unwrap()
        .networks
        .unwrap();
    assert_eq!(
        listed.iter().find(|row| row.id == network).unwrap().state,
        "left"
    );
    assert!(store_path.is_file());
    assert!(
        fixture
            .0
            .join("link/networks")
            .join(format!("{network}.key"))
            .is_file()
    );
    assert!(
        fixture
            .0
            .join("link/networks")
            .join(format!("{network}.recovery.key"))
            .is_file()
    );
    assert_eq!(room_contents(&server), rooms);
    assert_eq!(
        radio_link::fleet_db::FleetDb::open(&store_path)
            .unwrap()
            .fleet()
            .unwrap(),
        original_record
    );
    assert_eq!(
        server
            .stepped(serde_json::json!({"v":1,"op":"network_leave","network":network}))
            .unwrap_err(),
        "that network was left"
    );
}

#[test]
fn scoped_leave_records_a_removal_with_its_network_key() {
    let (fixture, mut server, network) = scoped_leave_fixture();
    let path =
        radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), &network).unwrap();
    let key = radio_link::key::load_network_key(&fixture.0.join("link"), &network).unwrap();
    let db = rusqlite::Connection::open(&path).unwrap();
    let counter: i64 = db
        .query_row("SELECT next_counter FROM local", [], |r| r.get(0))
        .unwrap();
    server
        .stepped(serde_json::json!({"v":1,"op":"network_leave","network":network}))
        .unwrap();
    assert_eq!(
        db.query_row("SELECT next_counter FROM local", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        counter + 1
    );
    assert_eq!(
        db.query_row(
            "SELECT COUNT(*) FROM records WHERE signer = ?1 AND counter = ?2 AND kind = 'removal'",
            rusqlite::params![key.public().to_string(), counter],
            |r| r.get::<_, i64>(0),
        )
        .unwrap(),
        1
    );
}

#[test]
fn scoped_leave_succeeds_without_store_or_key() {
    for missing in ["store", "key"] {
        let (fixture, mut server, network) = scoped_leave_fixture();
        let path = if missing == "store" {
            radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), &network).unwrap()
        } else {
            fixture
                .0
                .join("link/networks")
                .join(format!("{network}.key"))
        };
        fs::remove_file(&path).unwrap();
        let answer = server
            .stepped(serde_json::json!({"v":1,"op":"network_leave","network":network}))
            .unwrap();
        assert_eq!(answer.delivered, Some(0));
        assert_eq!(server.require_network(&network).unwrap().state, "left");
        assert!(!path.exists());
        assert!(server.store.room("panel").unwrap().is_some());
    }
}

#[test]
fn left_network_code_list_omits_expired_codes_without_writing() {
    let (fixture, mut server, network) = scoped_leave_fixture();
    let expired = server
        .dispatch(serde_json::json!({"v":1,"op":"network_code_create","network":network}))
        .unwrap()
        .code_id
        .unwrap();
    let live = server
        .dispatch(serde_json::json!({"v":1,"op":"network_code_create","network":network}))
        .unwrap()
        .code_id
        .unwrap();
    let path =
        radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), &network).unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE codes SET expires_at = 0 WHERE id = ?1", [&expired])
        .unwrap();
    leave_index(&fixture, &network);
    let before = network_tables(&path);
    let answer = server
        .dispatch(serde_json::json!({"v":1,"op":"network_code_list","network":network}))
        .unwrap();
    assert_eq!(answer.network.unwrap().state, "left");
    let codes = answer.codes.unwrap();
    assert_eq!(codes.len(), 1);
    assert_eq!(codes[0].id, live);
    assert_eq!(network_tables(&path), before);
}

#[test]
fn left_network_refuses_each_index_and_store_write_but_lists_codes() {
    let (fixture, mut server, network) = scoped_leave_fixture();
    leave_index(&fixture, &network);
    let store_path =
        radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), &network).unwrap();
    let store_before = network_tables(&store_path);
    let index_before = network_tables(&fixture.0.join("fleet.db"));
    for request in [
        serde_json::json!({"v":1,"op":"network_scope_set","network":network,"scope":"external"}),
        serde_json::json!({"v":1,"op":"network_code_create","network":network}),
        serde_json::json!({"v":1,"op":"network_code_revoke","network":network,"id":"unknown"}),
        serde_json::json!({"v":1,"op":"network_admitter_add","network":network,"computer":"ab".repeat(32)}),
        serde_json::json!({"v":1,"op":"network_admitter_remove","network":network,"computer":"ab".repeat(32)}),
        serde_json::json!({"v":1,"op":"network_moderator_add","network":network,"computer":"ab".repeat(32)}),
        serde_json::json!({"v":1,"op":"network_moderator_remove","network":network,"computer":"ab".repeat(32)}),
        serde_json::json!({"v":1,"op":"network_leave","network":network}),
    ] {
        assert_eq!(
            server.dispatch(request.clone()).unwrap_err(),
            "that network was left",
            "{request}"
        );
        assert_eq!(network_tables(&store_path), store_before);
        assert_eq!(network_tables(&fixture.0.join("fleet.db")), index_before);
    }
    let answer = server
        .dispatch(serde_json::json!({"v":1,"op":"network_code_list","network":network}))
        .unwrap();
    assert_eq!(answer.network.unwrap().state, "left");
}

#[test]
fn retained_network_rooms_refuse_each_write_after_membership_and_input_checks() {
    for state in ["left", "missing"] {
        let (fixture, mut server, network) = scoped_leave_fixture();
        written(&mut server, serde_json::json!({"v":1,"op":"status_set","room":"panel","networks":true,"author":{"kind":"human","name":"wren"},"key":"busy","line":"working"})).unwrap();
        written(&mut server, serde_json::json!({
            "v":1,"op":"deliberation_turn","room":"panel","networks":true,
            "author":{"kind":"human","name":"wren"},
            "body":"A proposal\n```deliberation\nposition: \"propose\"\ndraft: \"An answer\"\n```"
        })).unwrap();
        server
            .dispatch(serde_json::json!({
                "v":1,"op":"deliberation_step","room":"panel","networks":true,
                "author":{"kind":"human","name":"wren"}
            }))
            .unwrap();
        let completed = server
            .dispatch(serde_json::json!({
                "v":1,"op":"deliberation_result","room":"panel","networks":true
            }))
            .unwrap();
        assert!(completed.result.is_some());
        assert!(completed.markdown.is_some());
        if state == "left" {
            leave_index(&fixture, &network);
        } else {
            rusqlite::Connection::open(fixture.0.join("fleet.db"))
                .unwrap()
                .execute("DELETE FROM networks WHERE id = ?1", [&network])
                .unwrap();
        }
        let before = room_contents(&server);
        for op in [
            "post",
            "status_set",
            "status_clear",
            "deliberation_turn",
            "deliberation_time_box",
            "deliberation_step",
        ] {
            let mut request = serde_json::json!({"v":1,"op":op,"room":"panel","author":{"kind":"human","name":"wren"},"networks":true});
            match op {
                "post" | "deliberation_turn" => request["body"] = serde_json::json!("hello"),
                "status_set" => {
                    request["key"] = serde_json::json!("busy");
                    request["line"] = serde_json::json!("changed");
                }
                "status_clear" => request["key"] = serde_json::json!("busy"),
                "deliberation_time_box" => request["time_box"] = serde_json::json!("15m"),
                _ => {}
            }
            for author in [
                serde_json::json!({"kind":"human","name":"wren"}),
                serde_json::json!({"kind":"helper","name":"outsider"}),
            ] {
                request["author"] = author;
                assert_eq!(
                    server.dispatch(request.clone()).unwrap_err(),
                    if request["author"]["kind"] == "helper" {
                        "not a member"
                    } else if state == "left" {
                        "that network was left"
                    } else {
                        "no such network"
                    },
                    "{request}"
                );
                assert_eq!(room_contents(&server), before, "{op} wrote while {state}");
                let mut hidden = request.clone();
                hidden["networks"] = serde_json::json!(false);
                assert_eq!(
                    server.dispatch(hidden).unwrap_err(),
                    if request["author"]["kind"] == "helper" {
                        "not a member"
                    } else {
                        "no such room"
                    }
                );
                assert_eq!(room_contents(&server), before);
            }
        }
        for op in [
            "read",
            "status",
            "deliberation_state",
            "deliberation_result",
        ] {
            let answer = server
                .dispatch(serde_json::json!({
                    "v":1,"op":op,"room":"panel","networks":true
                }))
                .unwrap();
            assert!(answer.ok);
            if op == "deliberation_result" {
                assert_eq!(answer.result, completed.result);
                assert_eq!(answer.markdown, completed.markdown);
            }
        }
        assert!(
            server
                .dispatch(serde_json::json!({"v":1,"op":"list_rooms","networks":true}))
                .unwrap()
                .rooms
                .unwrap()
                .iter()
                .any(|row| row.id == "panel")
        );
        assert_eq!(room_contents(&server), before);
    }
}

#[test]
fn room_write_input_refusals_precede_room_lookup() {
    for state in ["member", "left", "missing"] {
        let (fixture, mut server, network) = scoped_leave_fixture();
        if state == "left" {
            leave_index(&fixture, &network);
        } else if state == "missing" {
            rusqlite::Connection::open(fixture.0.join("fleet.db"))
                .unwrap()
                .execute("DELETE FROM networks WHERE id = ?1", [&network])
                .unwrap();
        }
        let before = room_contents(&server);
        for (op, fields, error) in [
            (
                "post",
                serde_json::json!({"body":""}),
                radio_rooms::MESSAGE_INVALID,
            ),
            (
                "post",
                serde_json::json!({"body":"a".repeat(4097)}),
                radio_rooms::MESSAGE_INVALID,
            ),
            (
                "status_set",
                serde_json::json!({"key":"bad key","line":"working"}),
                "not a status key",
            ),
            (
                "status_set",
                serde_json::json!({"key":"busy","line":""}),
                "the status line is empty or too long",
            ),
            (
                "status_set",
                serde_json::json!({"key":"busy","line":"working","expires_at":0}),
                "the expiry is not in the future",
            ),
            (
                "status_clear",
                serde_json::json!({"key":"bad key"}),
                "not a status key",
            ),
            (
                "deliberation_time_box",
                serde_json::json!({"time_box":"bad"}),
                TIME_BOX,
            ),
        ] {
            for (room, networks) in [("panel", true), ("panel", false), ("absent", true)] {
                let mut request = serde_json::json!({
                    "v":1,"op":op,"room":room,"networks":networks,
                    "author":{"kind":"human","name":"wren"}
                });
                request
                    .as_object_mut()
                    .unwrap()
                    .extend(fields.as_object().unwrap().clone());
                assert_eq!(
                    server.dispatch(request.clone()).unwrap_err(),
                    error,
                    "{request}"
                );
                request["author"] = serde_json::json!({"kind":"helper","name":"outsider"});
                assert_eq!(
                    server.dispatch(request.clone()).unwrap_err(),
                    NOT_MEMBER,
                    "{request}"
                );
                assert_eq!(room_contents(&server), before);
            }
        }
    }
}

#[test]
fn left_network_expired_time_box_reads_return_stored_record_without_writes() {
    let (fixture, mut server, network) = scoped_leave_fixture();
    server.dispatch(serde_json::json!({"v":1,"op":"deliberation_time_box","room":"panel","networks":true,"author":{"kind":"human","name":"wren"},"time_box":"15m"})).unwrap();
    let mut record: serde_json::Value =
        serde_json::from_str(&server.store.deliberation("panel").unwrap().unwrap()).unwrap();
    record["time_box"]["convened_at"] = serde_json::json!(0.0);
    server
        .store
        .replace_deliberation("panel", &record.to_string())
        .unwrap();
    leave_index(&fixture, &network);
    let before = room_contents(&server);
    let answer = serde_json::to_value(
        server
            .dispatch(
                serde_json::json!({"v":1,"op":"deliberation_state","room":"panel","networks":true}),
            )
            .unwrap(),
    )
    .unwrap();
    assert_eq!(answer["deliberation"]["outcome"], "open");
    assert_eq!(room_contents(&server), before);
    assert_eq!(
        server
            .dispatch(
                serde_json::json!({"v":1,"op":"deliberation_result","room":"panel","networks":true})
            )
            .unwrap_err(),
        "no round has finished yet"
    );
    assert_eq!(room_contents(&server), before);
}

#[test]
fn scoped_forget_removes_rooms_messages_index_and_all_network_files() {
    let (fixture, mut server, network) = scoped_leave_fixture();
    human_posted(
        &mut server,
        serde_json::json!({"v":1,"op":"post","room":"panel","networks":true,"author":{"kind":"human","name":"wren"},"body":"retained"}),
    );
    server
        .store
        .create_room("other", "test-host", "Other", 1.0, "local")
        .unwrap();
    leave_index(&fixture, &network);
    let before = server.require_network(&network).unwrap();
    let answer = server
        .stepped(serde_json::json!({"v":1,"op":"network_forget","network":network}))
        .unwrap();
    assert_eq!(answer.network, Some(before));
    assert!(server.store.room("panel").unwrap().is_none());
    assert!(server.store.since("panel", 0, 500).unwrap().is_empty());
    assert!(server.store.deliberation("panel").unwrap().is_none());
    assert!(server.store.room("other").unwrap().is_some());
    assert_eq!(
        server.require_network(&network).unwrap_err(),
        "no such network"
    );
    for (folder, suffix) in [
        ("link/networks", ".key"),
        ("link/networks", ".recovery.key"),
        ("networks", ".db"),
        ("networks", ".db-wal"),
        ("networks", ".db-shm"),
    ] {
        assert!(
            !fixture
                .0
                .join(folder)
                .join(format!("{network}{suffix}"))
                .exists()
        );
    }
}

#[test]
fn scoped_forget_refuses_member_personal_missing_and_malformed_ids() {
    let (_fixture, mut server, network) = scoped_leave_fixture();
    let personal = server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"garden"}))
        .unwrap()
        .network
        .unwrap()
        .id;
    let before = room_contents(&server);
    for (network, error) in [
        (&network, "leave the network first"),
        (
            &personal,
            "the personal network is never forgotten; leave it instead",
        ),
        (&"ab".repeat(32), "no such network"),
        (&"bad".to_owned(), "not a network"),
    ] {
        assert_eq!(
            server
                .stepped(serde_json::json!({"v":1,"op":"network_forget","network":network}))
                .unwrap_err(),
            error
        );
        assert_eq!(room_contents(&server), before);
    }
}

#[test]
fn scoped_forget_file_failure_keeps_row_deleted_and_init_retries_cleanup() {
    let (fixture, mut server, network) = scoped_leave_fixture();
    leave_index(&fixture, &network);
    let folder = fixture.0.join("link/networks");
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o500)).unwrap();
    let answer = server.stepped(serde_json::json!({"v":1,"op":"network_forget","network":network}));
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(answer.unwrap_err(), "the network folder is not usable");
    assert_eq!(
        server.require_network(&network).unwrap_err(),
        "no such network"
    );
    assert!(server.store.room("panel").unwrap().is_none());
    assert!(folder.join(format!("{network}.key")).exists());
    server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"meadow","scope":"internal"}))
        .unwrap();
    for (folder, suffix) in [
        ("link/networks", ".key"),
        ("link/networks", ".recovery.key"),
        ("networks", ".db"),
        ("networks", ".db-wal"),
        ("networks", ".db-shm"),
    ] {
        assert!(
            !fixture
                .0
                .join(folder)
                .join(format!("{network}{suffix}"))
                .exists()
        );
    }
}

#[test]
fn scoped_network_join_without_hints_refuses_without_writes() {
    let (fixture, mut server, network) = scoped_leave_fixture();
    let code = server
        .dispatch(serde_json::json!({"v":1,"op":"network_code_create","network":network}))
        .unwrap()
        .code
        .unwrap();
    for state in ["member", "left"] {
        if state == "left" {
            leave_index(&fixture, &network);
        }
        let before = room_contents(&server);
        let index = network_tables(&fixture.0.join("fleet.db"));
        let store = radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), &network)
            .unwrap();
        let stored = network_tables(&store);
        assert_eq!(
            server
                .dispatch(serde_json::json!({"v":1,"op":"network_join","code":code}))
                .unwrap_err(),
            "the join code has no address to dial"
        );
        assert_eq!(network_tables(&fixture.0.join("fleet.db")), index);
        assert_eq!(network_tables(&store), stored);
        assert_eq!(server.require_network(&network).unwrap().state, state);
        assert_eq!(room_contents(&server), before);
    }
}

#[test]
fn relay_operations_check_membership_and_personal_scope_first() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let personal = server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"garden"}))
        .unwrap()
        .network
        .unwrap()
        .id;
    let network = server
        .dispatch(
            serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"}),
        )
        .unwrap()
        .network
        .unwrap()
        .id;
    leave_index(&fixture, &network);
    let fake = Arc::new(RelayFake::default());
    server = server.with_relay_transport(fake.clone());
    let before = relay_stored(&server, &network);
    let personal_before = serde_json::to_vec(&server.fleet_db().unwrap().fleet().unwrap()).unwrap();
    for op in [
        "network_relay_add",
        "network_relay_remove",
        "network_relay_list",
        "network_relay_weight",
    ] {
        for (id, error) in [
            (&personal, "the personal network has no relays"),
            (&network, "that network was left"),
            (&"ab".repeat(32), "no such network"),
        ] {
            let mut request = serde_json::json!({"v":1,"op":op,"network":id});
            if op != "network_relay_list" {
                request["url"] = "https://relay.example".into();
            }
            if op == "network_relay_weight" {
                request["weight"] = 1.into();
            }
            if op == "network_relay_add" {
                request["token"] =
                    "rt1.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into();
            }
            assert_eq!(server.dispatch(request).unwrap_err(), error);
            assert_eq!(relay_stored(&server, &network), before);
            assert_eq!(
                serde_json::to_vec(&server.fleet_db().unwrap().fleet().unwrap()).unwrap(),
                personal_before
            );
            assert!(fake.calls.lock().unwrap().is_empty());
            assert!(server.pending_relay.is_none());
        }
    }
}

fn relay_fixture() -> (Fixture, Server, String) {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = server
        .dispatch(
            serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"}),
        )
        .unwrap()
        .network
        .unwrap()
        .id;
    (fixture, server, network)
}

fn relay_stored(server: &Server, network: &str) -> Vec<u8> {
    let (db, _) = server.network_store_and_key(network).unwrap();
    serde_json::to_vec(&db.fleet().unwrap().unwrap()).unwrap()
}

#[test]
fn relay_add_refuses_bad_addresses_and_non_founders_without_changing_record() {
    let (fixture, server, network) = relay_fixture();
    let fake = Arc::new(RelayFake::default());
    let mut server = server.with_relay_transport(fake.clone());
    let before = relay_stored(&server, &network);
    for url in [
        "http://relay.example".to_owned(),
        "https://127.0.0.1".to_owned(),
        format!("https://relay.example/{}", "a".repeat(256)),
    ] {
        assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"network_relay_add","network":network,"url":url,"token":"rt1.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"})).unwrap_err(), "not a relay address");
        assert_eq!(relay_stored(&server, &network), before);
    }
    let key = fixture
        .0
        .join("link/networks")
        .join(format!("{network}.key"));
    fs::write(key, radio_link::SecretKey::generate().to_bytes()).unwrap();
    for url in ["https://relay.example", "http://relay.example"] {
        assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"network_relay_add","network":network,"url":url,"token":"rt1.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"})).unwrap_err(), "only the founder changes the network's record");
    }
    assert_eq!(relay_stored(&server, &network), before);
    assert!(fake.calls.lock().unwrap().is_empty());
    assert!(server.pending_relay.is_none());
}

type RelayAnswer = Result<(u16, Vec<u8>), &'static str>;

#[derive(Default)]
struct RelayFake {
    calls: Mutex<Vec<(radio_link::relay_client::RelayMethod, String, Vec<u8>)>>,
    answers: Mutex<std::collections::VecDeque<RelayAnswer>>,
}

impl radio_link::relay_client::RelayTransport for RelayFake {
    fn send(
        &self,
        method: radio_link::relay_client::RelayMethod,
        url: &str,
        body: Vec<u8>,
    ) -> Result<(u16, Vec<u8>), &'static str> {
        self.calls.lock().unwrap().push((method, url.into(), body));
        self.answers
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected relay call")
    }
}

fn relay_add_request(network: &str) -> serde_json::Value {
    serde_json::json!({"v":1,"op":"network_relay_add","network":network,"url":"https://relay.example/","token":"rt1.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"})
}

fn finish_relay(server: &mut Server, value: serde_json::Value) -> Result<Response, String> {
    server.dispatch(value)?;
    server
        .pending_relay
        .take()
        .expect("relay worker was not queued")
        .run()
}

#[test]
fn relay_add_stores_only_after_success_and_sends_signed_history() {
    let (fixture, server, network) = relay_fixture();
    let (mut db, founder) = server.network_store_and_key(&network).unwrap();
    let member = radio_link::SecretKey::generate();
    let (code, _) = db
        .create_network_code(&founder, None, None, None, 10.0)
        .unwrap();
    let consent = radio_link::membership::consent(
        &member,
        &network,
        &founder.public().to_string(),
        "cedar",
        &[],
    );
    db.admit_network(
        &founder,
        &code,
        &member.public(),
        "cedar",
        &[],
        &consent,
        10.0,
    )
    .unwrap();
    db.admit_accept(&founder, &waiting_computer(&db), 10.0)
        .unwrap();
    assert!(!db.relay_history().unwrap().history.is_empty());
    let fake = Arc::new(RelayFake::default());
    fake.answers.lock().unwrap().extend([
        Ok((403, b"not a live token".to_vec())),
        Ok((500, b"untrusted answer from relay".to_vec())),
        Ok((201, br#"{"registered":true}"#.to_vec())),
    ]);
    let mut server = server.with_relay_transport(fake.clone());
    let before = relay_stored(&server, &network);
    for error in [
        "the relay did not take the token",
        "the relay refused the network",
    ] {
        assert_eq!(
            finish_relay(&mut server, relay_add_request(&network)).unwrap_err(),
            error
        );
        assert_eq!(relay_stored(&server, &network), before);
    }
    let answer = finish_relay(&mut server, relay_add_request(&network)).unwrap();
    let answer = answer.network.unwrap();
    assert_eq!(answer.version, Some(2));
    assert_eq!(answer.relays, Some(vec!["https://relay.example/".into()]));
    let stored: radio_link::fleet::FleetRecord =
        serde_json::from_slice(&relay_stored(&server, &network)).unwrap();
    assert_eq!(stored.body.version, 2);
    assert_eq!(stored.body.relays, vec!["https://relay.example/"]);
    let calls = fake.calls.lock().unwrap();
    assert_eq!(calls.len(), 3);
    assert!(matches!(
        calls[2].0,
        radio_link::relay_client::RelayMethod::Post
    ));
    assert_eq!(calls[2].1, "https://relay.example/radio/v1/networks");
    let body: serde_json::Value = serde_json::from_slice(&calls[2].2).unwrap();
    assert_eq!(
        body["token"],
        "rt1.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    );
    assert_eq!(body["record"], serde_json::to_value(&stored).unwrap());
    let (db, _) = server.network_store_and_key(&network).unwrap();
    assert_eq!(
        body["history"],
        serde_json::to_value(db.relay_history().unwrap().history).unwrap()
    );
    assert!(radio_link::network_rule::verify_registration_proof(
        &stored.body.founder,
        "https://relay.example/",
        &network,
        body["token"].as_str().unwrap(),
        body["proof"].as_str().unwrap()
    ));
    fn check_files(dir: &Path) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                check_files(&path);
            } else {
                assert!(
                    !fs::read(path)
                        .unwrap()
                        .windows(b"rt1.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".len())
                        .any(|value| value == b"rt1.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
                );
            }
        }
    }
    check_files(&fixture.0);
}

#[test]
fn relay_add_refuses_other_spellings_without_transport_or_changing_record() {
    let (_fixture, server, network) = relay_fixture();
    let fake = Arc::new(RelayFake::default());
    let mut server = server.with_relay_transport(fake.clone());
    let (mut db, key) = server.network_store_and_key(&network).unwrap();
    let record = db
        .relay_record(&key, vec!["https://relay.example".into()], vec![])
        .unwrap();
    db.store_record(&record).unwrap();
    let before = relay_stored(&server, &network);
    for url in ["https://relay.example/", "https://relay.example:443"] {
        assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"network_relay_add","network":network,"url":url,"token":"rt1.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"})).unwrap_err(), "that relay is already in the network's record");
        assert_eq!(relay_stored(&server, &network), before);
        assert!(server.pending_relay.is_none());
    }
    assert!(fake.calls.lock().unwrap().is_empty());
}

#[test]
fn relay_add_checks_duplicate_and_limit_without_transport() {
    let (_fixture, server, network) = relay_fixture();
    let fake = Arc::new(RelayFake::default());
    let mut server = server.with_relay_transport(fake.clone());
    let (mut db, key) = server.network_store_and_key(&network).unwrap();
    let relays: Vec<String> = (0..8)
        .map(|i| format!("https://relay{i}.example"))
        .collect();
    let record = db.relay_record(&key, relays, vec![]).unwrap();
    db.store_record(&record).unwrap();
    let before = relay_stored(&server, &network);
    for (url, error) in [
        (
            "https://relay0.example",
            "that relay is already in the network's record",
        ),
        ("https://relay.example", "a network names at most 8 relays"),
    ] {
        assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"network_relay_add","network":network,"url":url,"token":"rt1.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"})).unwrap_err(), error);
        assert_eq!(relay_stored(&server, &network), before);
        assert!(server.pending_relay.is_none());
    }
    assert!(fake.calls.lock().unwrap().is_empty());
}

struct RemovalRelay {
    path: PathBuf,
    answer: Result<(u16, Vec<u8>), &'static str>,
}
impl radio_link::relay_client::RelayTransport for RemovalRelay {
    fn send(
        &self,
        method: radio_link::relay_client::RelayMethod,
        url: &str,
        body: Vec<u8>,
    ) -> Result<(u16, Vec<u8>), &'static str> {
        assert!(matches!(method, radio_link::relay_client::RelayMethod::Put));
        let db = radio_link::fleet_db::FleetDb::open(&self.path).unwrap();
        let record = db.fleet().unwrap().unwrap();
        assert!(
            record.body.relays.is_empty(),
            "remove must store before contacting the relay"
        );
        assert_eq!(record.body.version, 3);
        assert_eq!(
            serde_json::from_slice::<radio_link::fleet::FleetRecord>(&body).unwrap(),
            record
        );
        assert_eq!(
            url,
            format!("https://relay.example/radio/v1/networks/{}", record.body.id)
        );
        self.answer.clone()
    }
}

#[test]
fn relay_remove_keeps_record_when_unreachable_and_reports_whether_relay_was_told() {
    for (answer, told) in [
        (Err("the relay could not be reached"), false),
        (Ok((200, br#"{"registered":false}"#.to_vec())), true),
        (Ok((404, vec![])), true),
        (Ok((500, b"untrusted answer".to_vec())), false),
        (Ok((200, br#"{"registered":true}"#.to_vec())), false),
    ] {
        let (fixture, server, network) = relay_fixture();
        let (mut db, key) = server.network_store_and_key(&network).unwrap();
        let record = db
            .relay_record(&key, vec!["https://relay.example/".into()], vec![])
            .unwrap();
        db.store_record(&record).unwrap();
        let transport = RemovalRelay {
            path: radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), &network)
                .unwrap(),
            answer,
        };
        let mut server = server.with_relay_transport(Arc::new(transport));
        let response = finish_relay(&mut server, serde_json::json!({"v":1,"op":"network_relay_remove","network":network,"url":"https://relay.example/"})).unwrap();
        assert_eq!(response.relay_told, Some(told));
        assert_eq!(response.network.as_ref().unwrap().version, Some(3));
        assert_eq!(response.network.unwrap().relays, Some(vec![]));
        let (db, _) = server.network_store_and_key(&network).unwrap();
        assert!(db.fleet().unwrap().unwrap().body.relays.is_empty());
    }
}

#[test]
fn relay_list_is_available_to_non_founder_members() {
    let (_fixture, server, network) = relay_fixture();
    let (mut db, key) = server.network_store_and_key(&network).unwrap();
    let record = db
        .relay_record(&key, vec!["https://relay.example".into()], vec![])
        .unwrap();
    db.store_record(&record).unwrap();
    let member_fixture = Fixture::new();
    let mut member_server = room_network_server(&member_fixture);
    let member =
        radio_link::key::create_network_key(&member_fixture.0.join("link"), &network).unwrap();
    let (code, _) = db
        .create_network_code(&key, None, None, None, 10.0)
        .unwrap();
    let consent =
        radio_link::membership::consent(&member, &network, &key.public().to_string(), "cedar", &[]);
    db.admit_network(&key, &code, &member.public(), "cedar", &[], &consent, 10.0)
        .unwrap();
    db.admit_accept(&key, &waiting_computer(&db), 10.0).unwrap();
    let radio_link::membership::NetworkJoinAnswer::Admitted { view } = db
        .admit_network(&key, &code, &member.public(), "cedar", &[], &consent, 10.0)
        .unwrap()
    else {
        panic!("member is still waiting")
    };
    member_server
        .fleet_db()
        .unwrap()
        .add_network(&network, "orchard", radio_link::fleet_db::Scope::Internal)
        .unwrap();
    let path =
        radio_link::fleet_db::network_store_path(&member_fixture.0.join("fleet.db"), &network)
            .unwrap();
    let mut joined = radio_link::fleet_db::FleetDb::open(&path).unwrap();
    joined
        .joined_network(&member.public(), &code, &view, 10.0)
        .unwrap();
    assert_ne!(member.public().to_string(), record.body.founder);
    for missing_key in [false, true] {
        if missing_key {
            fs::remove_file(
                member_fixture
                    .0
                    .join("link/networks")
                    .join(format!("{network}.key")),
            )
            .unwrap();
        }
        let result = member_server
            .dispatch(serde_json::json!({"v":1,"op":"network_relay_list","network":network}))
            .unwrap();
        let network = result.network.unwrap();
        assert_eq!(network.relays, Some(vec!["https://relay.example".into()]));
        assert_eq!(network.relay_weights, Some(vec![1]));
    }
}

struct BlockingRelay {
    entered: std::sync::mpsc::SyncSender<()>,
    release: Mutex<std::sync::mpsc::Receiver<()>>,
}
impl radio_link::relay_client::RelayTransport for BlockingRelay {
    fn send(
        &self,
        _: radio_link::relay_client::RelayMethod,
        _: &str,
        _: Vec<u8>,
    ) -> Result<(u16, Vec<u8>), &'static str> {
        self.entered.send(()).unwrap();
        self.release
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        Ok((201, br#"{"registered":true}"#.to_vec()))
    }
}

#[test]
fn relay_worker_guards_only_its_network_and_never_logs_the_token() {
    let (fixture, server, network) = relay_fixture();
    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
    let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
    let log_path = fixture.0.join("relay.log");
    let mut server = server
        .with_relay_transport(Arc::new(BlockingRelay {
            entered: entered_tx,
            release: Mutex::new(release_rx),
        }))
        .with_log(Log::to_file(fs::File::create(&log_path).unwrap(), u64::MAX));
    let (mut client, stream) = UnixStream::pair().unwrap();
    writeln!(client, "{}", relay_add_request(&network)).unwrap();
    server.serve_one(stream);
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("worker did not contact transport");
    let computer = radio_link::SecretKey::generate().public().to_string();
    for value in [
        relay_add_request(&network),
        serde_json::json!({"v":1,"op":"network_relay_remove","network":network,"url":"https://relay.example/"}),
        serde_json::json!({"v":1,"op":"network_admitter_add","network":network,"computer":computer}),
        serde_json::json!({"v":1,"op":"network_admitter_remove","network":network,"computer":computer}),
        serde_json::json!({"v":1,"op":"network_moderator_add","network":network,"computer":computer}),
        serde_json::json!({"v":1,"op":"network_moderator_remove","network":network,"computer":computer}),
    ] {
        assert_eq!(
            server.dispatch(value).unwrap_err(),
            "a relay change for this network is still running"
        );
    }
    let other = server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"garden","scope":"external"}))
        .unwrap()
        .network
        .unwrap()
        .id;
    assert!(server.dispatch(serde_json::json!({"v":1,"op":"network_admitter_add","network":other,"computer":computer})).unwrap().ok);
    release_tx.send(()).unwrap();
    let mut line = String::new();
    BufReader::new(client).read_line(&mut line).unwrap();
    assert!(serde_json::from_str::<Response>(&line).unwrap().ok);
    assert!(server.relay_changes.lock().unwrap().held.is_empty());
    // A refused request exercises the log's op and fixed-error path too.
    let (mut client, stream) = UnixStream::pair().unwrap();
    writeln!(client, "{}", relay_add_request(&network)).unwrap();
    server.serve_one(stream);
    let mut line = String::new();
    BufReader::new(client).read_line(&mut line).unwrap();
    assert!(!serde_json::from_str::<Response>(&line).unwrap().ok);
    let log = fs::read_to_string(log_path).unwrap();
    assert!(log.contains("network_relay_add"));
    assert!(!log.contains("rt1.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
}

fn blocked_relay(
    server: &mut Server,
    request: serde_json::Value,
) -> (
    std::sync::mpsc::SyncSender<()>,
    std::thread::JoinHandle<Result<Response, String>>,
) {
    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
    let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
    server.relay_transport = Arc::new(BlockingRelay {
        entered: entered_tx,
        release: Mutex::new(release_rx),
    });
    server.dispatch(request).unwrap();
    let worker = server.pending_relay.take().unwrap();
    let handle = std::thread::spawn(move || worker.run());
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    (release_tx, handle)
}

#[test]
fn relay_worker_blocks_leave_and_forget() {
    for remove in [false, true] {
        let (fixture, mut server, network) = relay_fixture();
        let request = if remove {
            let (mut db, key) = server.network_store_and_key(&network).unwrap();
            let record = db
                .relay_record(&key, vec!["https://relay.example/".into()], vec![])
                .unwrap();
            db.store_record(&record).unwrap();
            serde_json::json!({"v":1,"op":"network_relay_remove","network":network,"url":"https://relay.example/"})
        } else {
            relay_add_request(&network)
        };
        let (release, worker) = blocked_relay(&mut server, request);
        let leave =
            server.stepped(serde_json::json!({"v":1,"op":"network_leave","network":network}));
        leave_index(&fixture, &network);
        let forget =
            server.stepped(serde_json::json!({"v":1,"op":"network_forget","network":network}));
        release.send(()).unwrap();
        let _ = worker.join().unwrap();
        assert_eq!(
            leave.unwrap_err(),
            "a relay change for this network is still running"
        );
        assert_eq!(
            forget.unwrap_err(),
            "a relay change for this network is still running"
        );
    }
}

#[test]
fn relay_worker_never_recreates_a_removed_store() {
    let (_fixture, mut server, network) = relay_fixture();
    let (release, worker) = blocked_relay(&mut server, relay_add_request(&network));
    let path = radio_link::fleet_db::network_store_path(
        server.fleet_db_path.as_deref().unwrap(),
        &network,
    )
    .unwrap();
    fs::remove_file(&path).unwrap();
    release.send(()).unwrap();
    assert_eq!(worker.join().unwrap().unwrap_err(), "no such network");
    assert!(!path.exists());
}

#[test]
fn relay_remove_hands_the_recovery_to_a_relay_that_missed_it() {
    use radio_link::fleet::{FleetRecord, Signer, sign};
    let (fixture, server, network) = relay_fixture();
    let (mut db, founder) = server.network_store_and_key(&network).unwrap();
    let record = db
        .relay_record(&founder, vec!["https://relay.example/".into()], vec![])
        .unwrap();
    db.store_record(&record).unwrap();
    let recovery: radio_link::SecretKey = fs::read_to_string(
        server
            .link_dir
            .as_ref()
            .unwrap()
            .join(format!("networks/{network}.recovery.key")),
    )
    .unwrap()
    .trim()
    .parse()
    .unwrap();
    let mut body = record.body;
    body.epoch += 1;
    let recovered = sign(body, Signer::Recovery, &recovery);
    db.store_record(&recovered).unwrap();
    drop(db);
    let fake = Arc::new(RelayFake::default());
    fake.answers.lock().unwrap().extend([
        Ok((400, b"only the recovery key starts a new epoch".to_vec())),
        Ok((200, br#"{"registered":true}"#.to_vec())),
        Ok((200, br#"{"registered":false}"#.to_vec())),
    ]);
    let mut server = server.with_relay_transport(fake.clone());
    let response = finish_relay(&mut server, serde_json::json!({"v":1,"op":"network_relay_remove","network":network,"url":"https://relay.example/"})).unwrap();
    assert_eq!(response.relay_told, Some(true));
    let stored: FleetRecord = serde_json::from_slice(&relay_stored(&server, &network)).unwrap();
    assert!(stored.body.relays.is_empty());
    let sent: Vec<FleetRecord> = fake
        .calls
        .lock()
        .unwrap()
        .iter()
        .map(|(_, _, body)| serde_json::from_slice(body).unwrap())
        .collect();
    assert_eq!(sent, [stored.clone(), recovered, stored]);
    drop(fixture);
}

#[test]
fn relay_remove_unlisted_url_stores_and_sends_record_two_versions_ahead() {
    for (answer, told) in [
        (Ok((200, br#"{"registered":false}"#.to_vec())), true),
        (Ok((404, vec![])), true),
        (Ok((200, br#"{"registered":true}"#.to_vec())), false),
        (Err("the relay could not be reached"), false),
    ] {
        let (_fixture, server, network) = relay_fixture();
        let fake = Arc::new(RelayFake::default());
        fake.answers.lock().unwrap().push_back(answer);
        let mut server = server.with_relay_transport(fake.clone());
        let before = relay_stored(&server, &network);
        let path = radio_link::fleet_db::network_store_path(
            server.fleet_db_path.as_deref().unwrap(),
            &network,
        )
        .unwrap();
        let response = finish_relay(&mut server, serde_json::json!({"v":1,"op":"network_relay_remove","network":network,"url":"https://relay.example/"})).unwrap();
        assert_eq!(response.relay_told, Some(told));
        let record: radio_link::fleet::FleetRecord = serde_json::from_slice(&before).unwrap();
        let info = response.network.unwrap();
        assert_eq!(info.version, Some(record.body.version + 2));
        assert_eq!(info.relays, Some(record.body.relays.clone()));
        let stored = relay_stored(&server, &network);
        let updated: radio_link::fleet::FleetRecord = serde_json::from_slice(&stored).unwrap();
        let mut expected = record.body.clone();
        expected.version += 2;
        assert_eq!(updated.body, expected);
        radio_link::fleet::accept(Some(&record), &updated).unwrap();
        assert_eq!(
            radio_link::fleet_db::FleetDb::open(&path)
                .unwrap()
                .fleet()
                .unwrap(),
            Some(updated)
        );
        let calls = fake.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert!(matches!(
            calls[0].0,
            radio_link::relay_client::RelayMethod::Put
        ));
        assert_eq!(
            calls[0].1,
            format!("https://relay.example/radio/v1/networks/{network}")
        );
        assert_eq!(calls[0].2, stored);
    }
}

// Simulates a registration taken by a relay whose answer never reaches the daemon.
#[derive(Default)]
struct LostRegistrationRelay {
    record: Mutex<Option<radio_link::fleet::FleetRecord>>,
}

impl radio_link::relay_client::RelayTransport for LostRegistrationRelay {
    fn send(
        &self,
        method: radio_link::relay_client::RelayMethod,
        url: &str,
        body: Vec<u8>,
    ) -> RelayAnswer {
        use radio_link::{fleet, relay_client::RelayMethod};
        let mut held = self.record.lock().unwrap();
        match method {
            RelayMethod::Post if url.ends_with("/records") => {
                let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
                let records: Vec<radio_link::membership::SignedRecord> =
                    serde_json::from_value(request["records"].clone()).unwrap();
                assert!(!records.is_empty());
                for record in records {
                    record.verify().unwrap();
                }
                Ok((if held.is_some() { 200 } else { 404 }, vec![]))
            }
            RelayMethod::Post => {
                if held.is_some() {
                    return Ok((409, vec![]));
                }
                let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
                let record: fleet::FleetRecord =
                    serde_json::from_value(request["record"].clone()).unwrap();
                fleet::accept(None, &record).unwrap();
                assert!(
                    record
                        .body
                        .relays
                        .contains(&"https://relay.example/".into())
                );
                *held = Some(record);
                Err("the relay could not be reached")
            }
            RelayMethod::Put => {
                let record: fleet::FleetRecord = serde_json::from_slice(&body).unwrap();
                let Some(current) = held.as_ref() else {
                    return Ok((404, vec![]));
                };
                if fleet::accept(Some(current), &record).is_err() {
                    return Ok((400, vec![]));
                }
                let registered = record
                    .body
                    .relays
                    .contains(&"https://relay.example/".into());
                *held = registered.then_some(record);
                Ok((
                    200,
                    serde_json::to_vec(&serde_json::json!({"registered":registered})).unwrap(),
                ))
            }
        }
    }
}

#[test]
fn relay_remove_recovers_registration_ahead_of_store_after_lost_answer() {
    use radio_link::relay_client::{RelayMethod, RelayTransport};
    let (_fixture, server, network) = relay_fixture();
    let relay = Arc::new(LostRegistrationRelay::default());
    let mut server = server.with_relay_transport(relay.clone());
    let before = relay_stored(&server, &network);
    let current: radio_link::fleet::FleetRecord = serde_json::from_slice(&before).unwrap();
    assert_eq!(
        finish_relay(&mut server, relay_add_request(&network)).unwrap_err(),
        "the relay could not be reached"
    );
    assert_eq!(relay_stored(&server, &network), before);
    assert_eq!(
        relay.record.lock().unwrap().as_ref().unwrap().body.version,
        current.body.version + 1
    );
    assert_eq!(
        finish_relay(&mut server, relay_add_request(&network)).unwrap_err(),
        "the network is already on that relay"
    );
    // The old removal cannot displace the registration's newer record.
    assert_eq!(
        radio_link::relay_client::update(relay.as_ref(), "https://relay.example/", &current, None),
        Err("the relay refused the record")
    );
    let response = finish_relay(&mut server, serde_json::json!({"v":1,"op":"network_relay_remove","network":network,"url":"https://relay.example/"})).unwrap();
    assert_eq!(response.relay_told, Some(true));
    assert_eq!(
        response.network.unwrap().version,
        Some(current.body.version + 2)
    );
    assert!(relay.record.lock().unwrap().is_none());
    let stored: radio_link::fleet::FleetRecord =
        serde_json::from_slice(&relay_stored(&server, &network)).unwrap();
    assert_eq!(stored.body.version, current.body.version + 2);
    assert_eq!(stored.body.relays, current.body.relays);
    let (_, founder) = server.network_store_and_key(&network).unwrap();
    let membership_record = radio_link::membership::sign(
        radio_link::membership::RecordBody::Removal {
            fleet: network.clone(),
            signer: founder.public().to_string(),
            counter: 1,
            subject: founder.public().to_string(),
        },
        &founder,
    );
    assert_eq!(
        relay
            .send(
                RelayMethod::Post,
                &format!("https://relay.example/radio/v1/networks/{network}/records"),
                serde_json::to_vec(&serde_json::json!({"records":[membership_record]})).unwrap()
            )
            .unwrap()
            .0,
        404
    );
}

#[test]
fn relay_remove_refuses_non_founder_for_listed_and_unlisted_urls_without_writes() {
    for listed in [false, true] {
        let (fixture, server, network) = relay_fixture();
        if listed {
            let (mut db, key) = server.network_store_and_key(&network).unwrap();
            let record = db
                .relay_record(&key, vec!["https://relay.example/".into()], vec![])
                .unwrap();
            db.store_record(&record).unwrap();
        }
        let before = relay_stored(&server, &network);
        let path = radio_link::fleet_db::network_store_path(
            server.fleet_db_path.as_deref().unwrap(),
            &network,
        )
        .unwrap();
        let bytes = fs::read(&path).unwrap();
        fs::write(
            fixture
                .0
                .join("link/networks")
                .join(format!("{network}.key")),
            radio_link::SecretKey::generate().to_bytes(),
        )
        .unwrap();
        let fake = Arc::new(RelayFake::default());
        let mut server = server.with_relay_transport(fake.clone());
        assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"network_relay_remove","network":network,"url":"https://relay.example/"})).unwrap_err(), "only the founder changes the network's record");
        assert_eq!(relay_stored(&server, &network), before);
        assert_eq!(fs::read(path).unwrap(), bytes);
        assert!(fake.calls.lock().unwrap().is_empty());
        assert!(server.pending_relay.is_none());
    }
}

#[test]
fn relay_remove_refuses_invalid_address_without_transport() {
    let (_fixture, server, network) = relay_fixture();
    let fake = Arc::new(RelayFake::default());
    let mut server = server.with_relay_transport(fake.clone());
    assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"network_relay_remove","network":network,"url":"http://relay.example"})).unwrap_err(), "not a relay address");
    assert!(fake.calls.lock().unwrap().is_empty());
}

#[test]
fn relay_workers_have_a_global_cap_before_any_store_change() {
    let (_fixture, mut server, first) = relay_fixture();
    let mut networks = vec![first];
    for _ in 0..4 {
        networks.push(server.dispatch(serde_json::json!({"v":1,"op":"network_init","name":"garden","scope":"internal"})).unwrap().network.unwrap().id);
    }
    let fifth = &networks[4];
    let (mut db, key) = server.network_store_and_key(fifth).unwrap();
    let record = db
        .relay_record(&key, vec!["https://relay.example/".into()], vec![])
        .unwrap();
    db.store_record(&record).unwrap();
    drop(db);
    let path =
        radio_link::fleet_db::network_store_path(server.fleet_db_path.as_deref().unwrap(), fifth)
            .unwrap();
    let before = fs::read(&path).unwrap();
    let mut workers = vec![];
    for network in &networks[..4] {
        workers.push(blocked_relay(&mut server, relay_add_request(network)));
    }
    let mut add = relay_add_request(fifth);
    add["url"] = "https://other.example/".into();
    let added = server.dispatch(add);
    // Drop any erroneously queued fifth worker before probing removal independently.
    drop(server.pending_relay.take());
    let removed = server.dispatch(serde_json::json!({"v":1,"op":"network_relay_remove","network":fifth,"url":"https://relay.example/"}));
    drop(server.pending_relay.take());
    let after = fs::read(&path).unwrap();
    for (release, worker) in workers {
        release.send(()).unwrap();
        worker.join().unwrap().unwrap();
    }
    assert_eq!(
        added.unwrap_err(),
        "too many relay changes at once; try again"
    );
    assert_eq!(
        removed.unwrap_err(),
        "too many relay changes at once; try again"
    );
    assert_eq!(after, before);
    // Completing workers releases the global slots as well as the network guards.
    server.dispatch(relay_add_request(fifth)).unwrap_err(); // The listed URL still has its duplicate refusal.
    let mut retry = relay_add_request(fifth);
    retry["url"] = "https://other.example/".into();
    assert!(server.dispatch(retry).unwrap().ok);
}

#[test]
fn relay_add_checks_token_shape_before_opening_any_store() {
    let (_fixture, server, network) = relay_fixture();
    let fake = Arc::new(RelayFake::default());
    let mut server = server.with_relay_transport(fake.clone());
    // A valid token would reach this missing store; malformed ones must fail first.
    let path = radio_link::fleet_db::network_store_path(
        server.fleet_db_path.as_deref().unwrap(),
        &network,
    )
    .unwrap();
    fs::remove_file(&path).unwrap();
    for token in [
        String::new(),
        format!("rt1.{}", "a".repeat(63)),
        format!("rt1.{}", "A".repeat(64)),
        format!("rt1.{}", "g".repeat(64)),
        "a".repeat(64),
        format!("rt1.{}", "a".repeat(65)),
    ] {
        let mut request = relay_add_request(&network);
        request["token"] = token.into();
        assert_eq!(server.dispatch(request).unwrap_err(), "not a relay token");
        assert!(server.pending_relay.is_none());
        assert!(fake.calls.lock().unwrap().is_empty());
    }
}

struct PushRelay {
    calls: AtomicUsize,
    posted: std::sync::mpsc::Sender<Vec<radio_link::membership::SignedRecord>>,
}

impl radio_link::relay_client::RelayTransport for PushRelay {
    fn send(
        &self,
        method: radio_link::relay_client::RelayMethod,
        _url: &str,
        body: Vec<u8>,
    ) -> Result<(u16, Vec<u8>), &'static str> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        match method {
            radio_link::relay_client::RelayMethod::Put => {
                Ok((200, br#"{"registered":true}"#.to_vec()))
            }
            radio_link::relay_client::RelayMethod::Post => {
                let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
                let records: Vec<radio_link::membership::SignedRecord> =
                    serde_json::from_value(value["records"].clone()).unwrap();
                let results = vec!["applied"; records.len()];
                self.posted.send(records).unwrap();
                Ok((
                    200,
                    serde_json::to_vec(&serde_json::json!({"results":results})).unwrap(),
                ))
            }
        }
    }
}

#[test]
fn served_network_changes_reach_relays_only_from_the_founder_and_stop_cleanly() {
    check_network_relay_push(true);
}

#[test]
fn relay_worker_pushes_only_founder_changes_and_stops_without_a_listener() {
    check_network_relay_push(false);
}

fn check_network_relay_push(served: bool) {
    use radio_link::fleet_db::{FleetDb, Scope, network_store_path};
    use radio_link::membership::{NetworkJoinAnswer, RecordBody};
    for founder_store in [true, false] {
        let (founder_fixture, founder_server, network) = relay_fixture();
        let (mut founder_db, founder) = founder_server.network_store_and_key(&network).unwrap();
        let member_fixture = Fixture::new();
        let mut member_server = room_network_server(&member_fixture);
        let member =
            radio_link::key::create_network_key(&member_fixture.0.join("link"), &network).unwrap();
        let (code, _) = founder_db
            .create_network_code(&founder, None, None, None, 10.0)
            .unwrap();
        let consent = radio_link::membership::consent(
            &member,
            &network,
            &founder.public().to_string(),
            "cedar",
            &[],
        );
        founder_db
            .admit_network(
                &founder,
                &code,
                &member.public(),
                "cedar",
                &[],
                &consent,
                10.0,
            )
            .unwrap();
        founder_db
            .admit_accept(&founder, &waiting_computer(&founder_db), 10.0)
            .unwrap();
        let record = founder_db
            .relay_record(&founder, vec!["https://relay.example".into()], vec![])
            .unwrap();
        founder_db.store_record(&record).unwrap();
        let NetworkJoinAnswer::Admitted { view } = founder_db
            .admit_network(
                &founder,
                &code,
                &member.public(),
                "cedar",
                &[],
                &consent,
                10.0,
            )
            .unwrap()
        else {
            panic!("member is still waiting")
        };
        member_server
            .fleet_db()
            .unwrap()
            .add_network(&network, "orchard", Scope::Internal)
            .unwrap();
        let mut joined = FleetDb::open(
            &network_store_path(&member_fixture.0.join("fleet.db"), &network).unwrap(),
        )
        .unwrap();
        joined
            .joined_network(&member.public(), &code, &view, 10.0)
            .unwrap();
        let unbound = if founder_store {
            founder_server
        } else {
            member_server
        };
        let fixture = if founder_store {
            &founder_fixture
        } else {
            &member_fixture
        };
        let (posted, received) = std::sync::mpsc::channel();
        let relay = Arc::new(PushRelay {
            calls: AtomicUsize::new(0),
            posted,
        });
        let server = if served {
            drop(unbound);
            fixture
                .bind()
                .with_link_dir(fixture.0.join("link"))
                .with_fleet_db(fixture.0.join("fleet.db"))
        } else {
            unbound
        }
        .with_relay_transport(relay.clone())
        .with_relay_push(
            Duration::from_millis(20),
            radio_link::fleet_db::RelayBackoff::default(),
        );
        let stopping = server.stopping();
        let changes = server.relay_changes.clone();
        if !served && founder_store {
            changes.lock().unwrap().held.insert(network.clone());
        }
        let (finished, stopped) = std::sync::mpsc::channel();
        let mut direct = None;
        let serving = if served {
            thread::spawn(move || {
                server.serve();
                finished.send(()).unwrap();
            })
        } else {
            let worker = server
                .start_relay_pusher()
                .expect("the relay pusher did not start");
            direct = Some(server);
            thread::spawn(move || {
                worker.join().unwrap();
                finished.send(()).unwrap();
            })
        };
        if !served && founder_store {
            assert!(received.recv_timeout(Duration::from_millis(100)).is_err());
            assert_eq!(relay.calls.load(Ordering::SeqCst), 0);
            changes.lock().unwrap().held.remove(&network);
        }
        if founder_store {
            let introduction = received
                .recv_timeout(Duration::from_secs(3))
                .expect("the relay pusher did not send the introduction");
            assert!(
                introduction
                    .iter()
                    .any(|record| matches!(record.body, RecordBody::Introduction { .. }))
            );
            founder_db
                .remove(&founder, &member.public().to_string(), 11.0)
                .unwrap();
        } else {
            joined.leave(&member, 11.0).unwrap();
        }
        if served {
            assert!(
                request(
                    &fixture.socket(),
                    &Request::NetworkRelayList {
                        network: network.clone()
                    }
                )
                .unwrap()
                .ok
            );
        } else {
            let (stream, mut caller) = UnixStream::pair().unwrap();
            writeln!(
                caller,
                "{}",
                serde_json::json!({
                    "v": 1, "op": "network_relay_list", "network": network
                })
            )
            .unwrap();
            direct.as_mut().unwrap().serve_one(stream);
            let mut line = String::new();
            BufReader::new(caller).read_line(&mut line).unwrap();
            assert!(serde_json::from_str::<Response>(&line).unwrap().ok);
        }
        if founder_store {
            let records = received
                .recv_timeout(Duration::from_secs(3))
                .expect("the relay pusher did not send the removal");
            assert_eq!(records.len(), 1);
            assert!(matches!(records[0].body, RecordBody::Removal { .. }));
        } else {
            assert!(received.recv_timeout(Duration::from_millis(100)).is_err());
            assert_eq!(relay.calls.load(Ordering::SeqCst), 0);
        }
        stopping.store(true, Ordering::SeqCst);
        let _ = UnixStream::connect(fixture.socket());
        stopped
            .recv_timeout(Duration::from_secs(3))
            .expect("the served daemon did not stop its pusher");
        serving.join().unwrap();
    }
}

#[test]
fn relay_push_wakes_only_after_successful_answers_that_name_networks() {
    let (_fixture, mut server, id) = relay_fixture();
    let network = server.require_network(&id).unwrap();
    let answers = [
        (
            Response {
                network: Some(network.clone()),
                ..Default::default()
            },
            false,
        ),
        (success(), false),
        (
            Response {
                room_network: Some("local".into()),
                ..success()
            },
            false,
        ),
        (
            Response {
                networks: Some(vec![]),
                ..success()
            },
            false,
        ),
        (
            Response {
                network: Some(network.clone()),
                ..success()
            },
            true,
        ),
        (
            Response {
                room_network: Some(id),
                ..success()
            },
            true,
        ),
        (
            Response {
                networks: Some(vec![network]),
                ..success()
            },
            true,
        ),
    ];
    for (answer, expected) in answers {
        let wake = Arc::new((Mutex::new(false), Condvar::new()));
        relay_push::wake_after_answer(&wake, &answer);
        assert_eq!(*wake.0.lock().unwrap(), expected);
    }
}

#[test]
fn membership_push_reserves_its_network_until_the_transport_returns() {
    let (_fixture, mut server, network) = relay_fixture();
    let (mut db, founder) = server.network_store_and_key(&network).unwrap();
    let record = db
        .relay_record(&founder, vec!["https://relay.example/".into()], vec![])
        .unwrap();
    db.store_record(&record).unwrap();
    let newer = db.bumped_record(&founder, 1).unwrap();
    db.store_record(&newer).unwrap();
    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
    let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
    server = server.with_relay_transport(Arc::new(BlockingRelay {
        entered: entered_tx,
        release: Mutex::new(release_rx),
    }));
    let worker = server.start_relay_pusher().unwrap();
    entered_rx
        .recv_timeout(Duration::from_secs(3))
        .expect("the relay pusher did not contact the transport");
    let refused = server.dispatch(serde_json::json!({
        "v": 1, "op": "network_relay_remove", "network": network, "url": "https://relay.example/"
    }));
    let leave = server.stepped(serde_json::json!({
        "v": 1, "op": "network_leave", "network": network
    }));
    let admitter = server.dispatch(serde_json::json!({
        "v": 1, "op": "network_admitter_add", "network": network,
        "computer": radio_link::SecretKey::generate().public().to_string()
    }));
    release_tx.send(()).unwrap();
    server.stopping.store(true, Ordering::SeqCst);
    server.relay_push_wake.1.notify_all();
    worker.join().unwrap();
    assert_eq!(
        refused.unwrap_err(),
        "a relay change for this network is still running"
    );
    assert_eq!(
        leave.unwrap_err(),
        "a relay change for this network is still running"
    );
    assert_eq!(
        admitter.unwrap_err(),
        "a relay change for this network is still running"
    );
    assert!(server.relay_changes.lock().unwrap().held.is_empty());
}

#[test]
fn local_network_changes_reserve_the_network_until_the_store_change_finishes() {
    for op in [
        "network_leave",
        "network_forget",
        "network_admitter_add",
        "network_admitter_remove",
        "network_moderator_add",
        "network_moderator_remove",
    ] {
        let (fixture, mut server, network) = relay_fixture();
        let computer = radio_link::SecretKey::generate().public().to_string();
        if let Some(role) = op.strip_suffix("_remove") {
            let named = serde_json::json!({"v":1,"op":format!("{role}_add"),"network":network,"computer":computer});
            server.dispatch(named).unwrap();
        }
        let path = if op == "network_forget" {
            server.fleet_db().unwrap().leave_network(&network).unwrap();
            fixture.db()
        } else {
            radio_link::fleet_db::network_store_path(
                server.fleet_db_path.as_deref().unwrap(),
                &network,
            )
            .unwrap()
        };
        let blocker = rusqlite::Connection::open(path).unwrap();
        blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
        let changes = server.relay_changes.clone();
        let id = network.clone();
        let (started, entered) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || {
            started.send(()).unwrap();
            if names_a_computer(op) {
                return server.dispatch(
                    serde_json::json!({"v":1,"op":op,"network":network,"computer":computer}),
                );
            }
            // Past the question for the person, which holds nothing while it waits.
            let request = serde_json::json!({"op":op,"network":network});
            server.network_request(serde_json::from_value(request).unwrap(), now().unwrap())
        });
        entered.recv_timeout(Duration::from_secs(10)).unwrap();
        // Stay under the store's 5-second busy limit so an op that waits for the store
        // before reserving its network still fails.
        let deadline = Instant::now() + Duration::from_secs(4);
        let reserved = loop {
            if changes.lock().unwrap().held.contains(&id) {
                break true;
            }
            if Instant::now() >= deadline {
                break false;
            }
            thread::sleep(Duration::from_millis(1));
        };
        let pusher_refused = relay_ops::RelayGuard::take(changes.clone(), &id, false).err();
        blocker.execute_batch("ROLLBACK").unwrap();
        let answer = worker.join().unwrap();
        assert!(reserved, "{op} did not reserve its network: {answer:?}");
        assert_eq!(
            pusher_refused,
            Some("a relay change for this network is still running")
        );
        assert!(answer.unwrap().ok);
        assert!(changes.lock().unwrap().held.is_empty());
    }
}

#[test]
fn relay_weighted_add_list_and_remove_keep_weights_with_urls() {
    let (_fixture, server, network) = relay_fixture();
    let fake = Arc::new(RelayFake::default());
    fake.answers.lock().unwrap().extend([
        Ok((201, br#"{"registered":true}"#.to_vec())),
        Ok((201, br#"{"registered":true}"#.to_vec())),
        Ok((200, br#"{"registered":false}"#.to_vec())),
    ]);
    let mut server = server.with_relay_transport(fake.clone());
    let first = finish_relay(&mut server, relay_add_request(&network)).unwrap();
    assert_eq!(
        serde_json::to_value(first).unwrap()["network"]["relay_weights"],
        serde_json::json!([1])
    );
    let mut request = relay_add_request(&network);
    request["url"] = "https://b.example/".into();
    request["weight"] = 7.into();
    let added = finish_relay(&mut server, request).unwrap();
    assert_eq!(
        serde_json::to_value(added).unwrap()["network"]["relay_weights"],
        serde_json::json!([1, 7])
    );
    let listed = server
        .dispatch(serde_json::json!({"v":1,"op":"network_relay_list","network":network}))
        .unwrap();
    assert_eq!(
        serde_json::to_value(listed).unwrap()["network"]["relay_weights"],
        serde_json::json!([1, 7])
    );
    let removed = finish_relay(&mut server, serde_json::json!({"v":1,"op":"network_relay_remove","network":network,"url":"https://b.example/"})).unwrap();
    assert_eq!(
        serde_json::to_value(removed).unwrap()["network"]["relay_weights"],
        serde_json::json!([1])
    );
    let stored: serde_json::Value =
        serde_json::from_slice(&relay_stored(&server, &network)).unwrap();
    assert!(stored["body"].get("relay_weights").is_none());
    let calls = fake.calls.lock().unwrap();
    let registration: serde_json::Value = serde_json::from_slice(&calls[1].2).unwrap();
    assert_eq!(
        registration["record"]["body"]["relay_weights"],
        serde_json::json!([1, 7])
    );
}

#[test]
fn relay_weight_change_and_reset_to_one_preserve_other_weights_and_mark_relays_due() {
    let (fixture, server, network) = relay_fixture();
    let fake = Arc::new(RelayFake::default());
    fake.answers.lock().unwrap().extend([
        Ok((201, br#"{"registered":true}"#.to_vec())),
        Ok((201, br#"{"registered":true}"#.to_vec())),
    ]);
    let mut server = server.with_relay_transport(fake.clone());
    finish_relay(&mut server, relay_add_request(&network)).unwrap();
    let mut added = relay_add_request(&network);
    added["url"] = "https://b.example/".into();
    added["weight"] = 7.into();
    finish_relay(&mut server, added).unwrap();
    let request = serde_json::json!({"v":1,"op":"network_relay_weight","network":network,"url":"https://relay.example/","weight":7});
    let path =
        radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), &network).unwrap();
    let conn = rusqlite::Connection::open(path).unwrap();
    assert_eq!(
        conn.execute("UPDATE relay_push SET record_due = 0", [])
            .unwrap(),
        2
    );
    let changed = server.dispatch(request.clone());
    assert!(changed.is_ok(), "weight change failed: {changed:?}");
    let changed = serde_json::to_value(changed.unwrap()).unwrap();
    assert_eq!(changed["network"]["version"], 4);
    assert_eq!(
        changed["network"]["relays"],
        serde_json::json!(["https://relay.example/", "https://b.example/"])
    );
    assert_eq!(
        changed["network"]["relay_weights"],
        serde_json::json!([7, 7])
    );
    let before = relay_stored(&server, &network);
    let unchanged = server.dispatch(request.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(unchanged).unwrap()["network"]["version"],
        4
    );
    assert_eq!(relay_stored(&server, &network), before);
    let due: bool = conn
        .query_row(
            "SELECT record_due FROM relay_push WHERE relay = ?1",
            ["https://relay.example/"],
            |r| r.get(0),
        )
        .unwrap();
    assert!(due);
    assert!(server.pending_relay.is_none());
    assert_eq!(fake.calls.lock().unwrap().len(), 2);
    let (db, _) = server.network_store_and_key(&network).unwrap();
    let stored = db.fleet().unwrap().unwrap();
    assert_eq!(stored.body.version, 4);
    assert_eq!(stored.verify(), Ok(()));
    let mut reset = request;
    reset["weight"] = 1.into();
    server.dispatch(reset.clone()).unwrap();
    let stored: serde_json::Value =
        serde_json::from_slice(&relay_stored(&server, &network)).unwrap();
    assert_eq!(stored["body"]["version"], 5);
    assert_eq!(stored["body"]["relay_weights"], serde_json::json!([1, 7]));
    reset["url"] = "https://b.example/".into();
    server.dispatch(reset).unwrap();
    let stored: serde_json::Value =
        serde_json::from_slice(&relay_stored(&server, &network)).unwrap();
    assert_eq!(stored["body"]["version"], 6);
    assert!(stored["body"].get("relay_weights").is_none());
}

#[test]
fn relay_weight_change_refusals_follow_the_shared_guards() {
    let (fixture, mut server, network) = relay_fixture();
    let request = |url: &str, weight: u16| serde_json::json!({"v":1,"op":"network_relay_weight","network":network,"url":url,"weight":weight});
    let before = relay_stored(&server, &network);
    for (url, weight, error) in [
        ("http://a.example", 0, "not a relay address"),
        ("https://a.example", 0, "not a relay weight; 1 to 100"),
        ("https://a.example", 101, "not a relay weight; 1 to 100"),
        (
            "https://a.example",
            1,
            "that relay is not in the network's record",
        ),
    ] {
        assert_eq!(server.dispatch(request(url, weight)).unwrap_err(), error);
        assert_eq!(relay_stored(&server, &network), before);
    }
    let guard = server.relay_guard(&network, false).unwrap();
    assert_eq!(
        server.dispatch(request("http://a.example", 0)).unwrap_err(),
        "a relay change for this network is still running"
    );
    drop(guard);
    fs::write(
        fixture
            .0
            .join("link/networks")
            .join(format!("{network}.key")),
        radio_link::SecretKey::generate().to_bytes(),
    )
    .unwrap();
    assert_eq!(
        server.dispatch(request("http://a.example", 0)).unwrap_err(),
        "only the founder changes the network's record"
    );
    assert_eq!(relay_stored(&server, &network), before);
}

#[test]
fn relay_add_checks_weight_after_address_before_registration() {
    let (_fixture, mut server, network) = relay_fixture();
    let before = relay_stored(&server, &network);
    for (url, weight, error) in [
        ("http://a.example", 0, "not a relay address"),
        ("https://a.example", 0, "not a relay weight; 1 to 100"),
        ("https://a.example", 101, "not a relay weight; 1 to 100"),
    ] {
        let mut request = relay_add_request(&network);
        request["url"] = url.into();
        request["weight"] = weight.into();
        assert_eq!(server.dispatch(request).unwrap_err(), error);
        assert_eq!(relay_stored(&server, &network), before);
        assert!(server.pending_relay.is_none());
    }
}

#[test]
fn known_relay_operation_lists_marks_and_unmarks_without_starting_a_link() {
    let fixture = Fixture::new();
    let fake = Arc::new(RelayFake::default());
    let mut server = room_network_server(&fixture).with_relay_transport(fake.clone());
    let log_path = fixture.0.join("radio.log");
    let log = Log::to_file(fs::File::create(&log_path).unwrap(), u64::MAX);
    server = server.with_log(log);
    let request = |url: Option<&str>, known: Option<bool>| {
        let mut value = serde_json::json!({"v":1,"op":"network_relay_known"});
        if let Some(url) = url {
            value["url"] = url.into();
        }
        if let Some(known) = known {
            value["known"] = known.into();
        }
        value
    };
    let listed = server.dispatch(request(None, None));
    assert!(listed.is_ok(), "{listed:?}");
    assert_eq!(
        serde_json::to_value(listed.unwrap()).unwrap()["known_relays"],
        serde_json::json!([])
    );
    for known in [None, Some(true)] {
        let answer = marked(&mut server, request(Some("https://relay.example"), known)).unwrap();
        assert_eq!(
            serde_json::to_value(answer).unwrap()["known_relays"],
            serde_json::json!(["https://relay.example/"])
        );
    }
    let unmarked = marked(
        &mut server,
        request(Some("https://relay.example/"), Some(false)),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(unmarked).unwrap()["known_relays"],
        serde_json::json!([])
    );
    let log = fs::read_to_string(log_path).unwrap();
    for action in ["listed", "marked", "unmarked"] {
        assert!(log.contains(&format!("network_relay_known {action}")));
    }
    assert!(!log.contains("relay.example"));
    assert!(server.link.is_none());
    assert!(server.pending_relay.is_none());
    assert!(fake.calls.lock().unwrap().is_empty());
    assert!(server.fleet_db().unwrap().networks().unwrap().is_empty());
}

#[test]
fn network_join_gate_without_index_refuses_relay_without_creating_store() {
    network_join_without_index_keeps_store_absent(true);
}

#[test]
fn network_join_without_relays_does_not_open_index_store() {
    network_join_without_index_keeps_store_absent(false);
}

fn network_join_without_index_keeps_store_absent(with_relay: bool) {
    let (_founder_fixture, mut founder, network) = relay_fixture();
    if with_relay {
        let fake = Arc::new(RelayFake::default());
        fake.answers
            .lock()
            .unwrap()
            .push_back(Ok((201, Vec::new())));
        founder = founder.with_relay_transport(fake);
        finish_relay(&mut founder, relay_add_request(&network)).unwrap();
    }
    let code = founder
        .dispatch(serde_json::json!({"v":1,"op":"network_code_create","network":network}))
        .unwrap()
        .code
        .unwrap();
    let fixture = Fixture::new();
    let mut joiner = room_network_server(&fixture);
    fs::create_dir_all(fixture.0.join("link")).unwrap();
    let path = fixture.0.join("fleet.db");
    assert!(!path.exists());
    assert!(joiner.fleet_db.is_none());
    assert_eq!(
        joiner
            .dispatch(serde_json::json!({"v":1,"op":"network_join","code":code}))
            .unwrap_err(),
        if with_relay {
            radio_link::relay_gate::REFUSED
        } else {
            "the join code has no address to dial"
        }
    );
    assert!(!path.exists(), "network_join created fleet.db");
    assert!(joiner.fleet_db.is_none());
}

#[test]
fn network_join_gate_refuses_unmarked_hints_without_writes_then_waits() {
    let (_founder_fixture, founder, network) = relay_fixture();
    let fake = Arc::new(RelayFake::default());
    fake.answers
        .lock()
        .unwrap()
        .push_back(Ok((201, Vec::new())));
    let mut founder = founder.with_relay_transport(fake.clone());
    finish_relay(&mut founder, relay_add_request(&network)).unwrap();
    let code = founder
        .dispatch(serde_json::json!({"v":1,"op":"network_code_create","network":network}))
        .unwrap()
        .code
        .unwrap();
    assert_eq!(
        radio_link::code::NetworkCode::parse(&code)
            .unwrap()
            .hints
            .relays,
        vec!["https://relay.example/"]
    );
    let (fixture, joiner, own_network) = scoped_leave_fixture();
    let asks = Arc::new(AtomicUsize::new(0));
    let called = asks.clone();
    let mut joiner = joiner
        .with_relay_transport(fake.clone())
        .with_network_ask(Arc::new(move |_, _, _, _, _, _| {
            called.fetch_add(1, Ordering::SeqCst);
            Ok(radio_link::join::NetworkAsk::Waiting)
        }));
    let index_path = fixture.0.join("fleet.db");
    let store_path = radio_link::fleet_db::network_store_path(&index_path, &own_network).unwrap();
    let rooms = room_contents(&joiner);
    let index = network_tables(&index_path);
    let stored = network_tables(&store_path);
    let mut files: Vec<_> = fs::read_dir(fixture.0.join("networks"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    files.sort();
    assert_eq!(
        joiner
            .dispatch(serde_json::json!({"v":1,"op":"network_join","code":code}))
            .unwrap_err(),
        "a relay this network uses is not marked as yours"
    );
    assert_eq!(network_tables(&index_path), index);
    assert_eq!(network_tables(&store_path), stored);
    assert_eq!(room_contents(&joiner), rooms);
    let mut after: Vec<_> = fs::read_dir(fixture.0.join("networks"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    after.sort();
    assert_eq!(after, files);
    assert_eq!(asks.load(Ordering::SeqCst), 0);
    assert!(!fixture.0.join("link/joining").exists());
    marked(
        &mut joiner,
        serde_json::json!({"v":1,"op":"network_relay_known","url":"https://relay.example"}),
    )
    .unwrap();
    let marked = network_tables(&index_path);
    assert_eq!(
        joiner
            .dispatch(serde_json::json!({"v":1,"op":"network_join","code":code}))
            .unwrap()
            .waiting,
        Some(true)
    );
    assert_eq!(asks.load(Ordering::SeqCst), 1);
    assert_eq!(network_tables(&index_path), marked);
    assert_eq!(network_tables(&store_path), stored);
    assert_eq!(room_contents(&joiner), rooms);
    assert!(joiner.link.is_none());
    assert_eq!(fake.calls.lock().unwrap().len(), 1);
}

#[test]
fn known_relay_without_url_refuses_without_opening_index() {
    known_relay_invalid_request_keeps_index_absent(
        serde_json::json!({"v":1,"op":"network_relay_known","known":true}),
        "known needs a url",
    );
}

#[test]
fn known_relay_invalid_url_refuses_without_opening_index() {
    for known in [false, true] {
        known_relay_invalid_request_keeps_index_absent(
            serde_json::json!({"v":1,"op":"network_relay_known","url":"http://relay.example","known":known}),
            "not a relay address",
        );
    }
}

fn known_relay_invalid_request_keeps_index_absent(request: serde_json::Value, error: &str) {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    fs::create_dir_all(fixture.0.join("link")).unwrap();
    let path = fixture.0.join("fleet.db");
    assert!(!path.exists());
    assert_eq!(server.dispatch(request).unwrap_err(), error);
    assert!(
        !path.exists(),
        "refused network_relay_known created fleet.db"
    );
    assert!(server.fleet_db.is_none());
    assert!(server.link.is_none());
}

#[test]
fn known_relay_refusals_are_fixed_and_do_not_change_marks() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    server
        .dispatch(serde_json::json!({"v":1,"op":"network_relay_known"}))
        .unwrap();
    let path = fixture.0.join("fleet.db");
    for known in [false, true] {
        let before = network_tables(&path);
        assert_eq!(
            server
                .dispatch(serde_json::json!({"v":1,"op":"network_relay_known","known":known}))
                .unwrap_err(),
            "known needs a url"
        );
        for url in ["http://relay.example", "https://127.0.0.1"] {
            assert_eq!(
                marked(
                    &mut server,
                    serde_json::json!({"v":1,"op":"network_relay_known","url":url,"known":known})
                )
                .unwrap_err(),
                "not a relay address"
            );
        }
        assert_eq!(network_tables(&path), before);
    }
    for i in 0..64 {
        marked(&mut server, serde_json::json!({"v":1,"op":"network_relay_known","url":format!("https://r{i}.example")})).unwrap();
    }
    let before = network_tables(&path);
    assert_eq!(
        marked(
            &mut server,
            serde_json::json!({"v":1,"op":"network_relay_known","url":"https://overflow.example"})
        )
        .unwrap_err(),
        "at most 64 relays are marked"
    );
    assert_eq!(network_tables(&path), before);
    assert!(server.link.is_none());
}

fn running_network_fixture() -> (Fixture, Server, String) {
    let (fixture, server, network) = relay_fixture();
    let fake = Arc::new(RelayFake::default());
    fake.answers.lock().unwrap().push_back(Ok((201, vec![])));
    let mut server = server.with_relay_transport(fake);
    assert!(
        finish_relay(&mut server, relay_add_request(&network))
            .unwrap()
            .ok
    );
    assert_eq!(
        server.network_links_for_test().running_for_test(),
        vec![(
            network.clone(),
            vec!["https://relay.example/".into()],
            vec![]
        )]
    );
    (fixture, server, network)
}

#[test]
fn network_links_require_a_relay_in_the_stored_record() {
    let (_fixture, server, _network) = relay_fixture();
    assert!(
        server
            .network_links_for_test()
            .running_for_test()
            .is_empty()
    );
}

#[test]
fn network_links_do_not_create_a_missing_member_store_on_startup() {
    let (fixture, mut server, network) = relay_fixture();
    let index_path = fixture.0.join("fleet.db");
    let path = radio_link::fleet_db::network_store_path(&index_path, &network).unwrap();
    assert_eq!(
        server.fleet_db().unwrap().networks().unwrap()[0].state,
        "member"
    );
    drop(server);
    fs::remove_file(&path).unwrap();
    let server = room_network_server(&fixture).start_link_now();
    assert!(
        server
            .network_links_for_test()
            .running_for_test()
            .is_empty()
    );
    assert!(!path.exists(), "daemon startup created the missing store");
}

#[test]
fn network_links_start_after_relay_registration_with_the_network_key() {
    let (fixture, server, network) = running_network_fixture();
    let key = radio_link::key::load_network_key(&fixture.0.join("link"), &network).unwrap();
    let personal = radio_link::key::load_or_create(&fixture.0.join("link")).unwrap();
    let links = server.network_links_for_test();
    let node = links.node_for_test(&network).unwrap();
    assert!(node.running());
    assert_eq!(node.id(), key.public());
    assert_ne!(node.id(), personal.public());
    assert!(node.addrs().is_empty());
    assert!(
        server.link.is_none(),
        "a network link needs no personal address"
    );
}

#[test]
fn network_links_restart_from_the_stored_memberships_without_a_request() {
    let (fixture, server, network) = running_network_fixture();
    drop(server);
    let server = room_network_server(&fixture).start_link_now();
    assert_eq!(
        server.network_links_for_test().running_for_test(),
        vec![(network, vec!["https://relay.example/".into()], vec![])]
    );
    assert!(server.link.is_none());
}

#[test]
fn network_links_rebind_after_relay_removal_and_stop_when_none_remain() {
    let (_fixture, mut server, network) = running_network_fixture();
    let fake = Arc::new(RelayFake::default());
    fake.answers.lock().unwrap().extend([
        Ok((201, vec![])),
        Ok((200, br#"{"registered":false}"#.to_vec())),
        Ok((200, br#"{"registered":false}"#.to_vec())),
    ]);
    server = server.with_relay_transport(fake);
    let mut second = relay_add_request(&network);
    second["url"] = "https://b.example/".into();
    assert!(finish_relay(&mut server, second).unwrap().ok);
    wait_for_record_push(|| {
        server
            .network_links_for_test()
            .running_for_test()
            .iter()
            .any(|(_, relays, _)| relays.len() == 2)
    });
    assert_eq!(
        server.network_links_for_test().running_for_test(),
        vec![(
            network.clone(),
            vec!["https://relay.example/".into(), "https://b.example/".into()],
            vec![]
        )]
    );
    assert!(finish_relay(&mut server, serde_json::json!({"v":1,"op":"network_relay_remove","network":network,"url":"https://b.example/"})).unwrap().ok);
    wait_for_record_push(|| {
        server
            .network_links_for_test()
            .running_for_test()
            .iter()
            .any(|(_, relays, _)| relays.len() == 1)
    });
    assert_eq!(
        server.network_links_for_test().running_for_test(),
        vec![(
            network.clone(),
            vec!["https://relay.example/".into()],
            vec![]
        )]
    );
    assert!(finish_relay(&mut server, serde_json::json!({"v":1,"op":"network_relay_remove","network":network,"url":"https://relay.example/"})).unwrap().ok);
    assert!(
        server
            .network_links_for_test()
            .running_for_test()
            .is_empty()
    );
}

#[test]
fn network_links_stop_on_leave_and_stay_stopped_after_forgetting() {
    let (_fixture, mut server, network) = running_network_fixture();
    let left = server
        .stepped(serde_json::json!({"v":1,"op":"network_leave","network":network}))
        .unwrap();
    assert_eq!(left.delivered, Some(0));
    assert!(
        server
            .network_links_for_test()
            .running_for_test()
            .is_empty()
    );
    assert!(
        server
            .stepped(serde_json::json!({"v":1,"op":"network_forget","network":network}))
            .unwrap()
            .ok
    );
    assert!(
        server
            .network_links_for_test()
            .running_for_test()
            .is_empty()
    );
}

#[test]
fn network_links_stop_on_leave_when_the_index_snapshot_is_missing() {
    let (fixture, mut server, network) = running_network_fixture();
    // The open index still accepts the leave, but reconciliation cannot reopen it.
    server.fleet_db_path = Some(fixture.0.join("missing.db"));
    assert!(
        server
            .stepped(serde_json::json!({"v":1,"op":"network_leave","network":network}))
            .unwrap()
            .ok
    );
    assert!(
        server
            .network_links_for_test()
            .running_for_test()
            .is_empty()
    );
}

#[test]
fn network_links_stop_all_when_the_index_snapshot_cannot_be_read() {
    let (fixture, mut server, _network) = running_network_fixture();
    let mut sync = server.network_sync().unwrap();
    for path in [fixture.0.join("missing.db"), fixture.0.join("broken.db")] {
        if path.ends_with("broken.db") {
            fs::write(&path, b"not a database").unwrap();
        }
        sync.index_path = path;
        assert!(sync.run().is_err());
        assert!(
            server
                .network_links_for_test()
                .running_for_test()
                .is_empty()
        );
        server.sync_network_links();
        assert_eq!(server.network_links_for_test().running_for_test().len(), 1);
    }
}

#[test]
fn network_links_stop_all_when_sync_config_cannot_be_built() {
    let (_fixture, mut server, _network) = running_network_fixture();
    server.link_dir = None;
    assert!(server.network_sync().is_err());
    server.sync_network_links();
    assert!(
        server
            .network_links_for_test()
            .running_for_test()
            .is_empty()
    );
}

#[test]
fn network_links_do_not_duplicate_the_personal_membership() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    assert!(
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"garden"}))
            .unwrap()
            .ok
    );
    let server = server.start_link_now();
    assert!(
        server
            .network_links_for_test()
            .running_for_test()
            .is_empty()
    );
}

fn check_personal_op_leaves_network_untouched(op: &str) {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    register_notes(&mut server);
    assert!(
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"garden"}))
            .unwrap()
            .ok
    );
    if op != "resign" {
        server = server.with_link_port(0);
        server
            .fleet_db()
            .unwrap()
            .add_link_address("127.0.0.1".parse().unwrap())
            .unwrap();
        server = server.start_link_now();
        assert!(server.link.as_ref().unwrap().running());
    }
    let member = radio_link::SecretKey::generate();
    let unknown = member.public().to_string();
    let mut value = serde_json::json!({"v":1,"op":op,"app":"notes"});
    match op {
        "send" => {
            value["computer"] = unknown.clone().into();
            value["name"] = "letter.txt".into();
            let path = fixture.0.join("letter.txt");
            fs::write(&path, b"hello").unwrap();
            value["file"] = path.to_string_lossy().into_owned().into();
        }
        "message" => {
            value["computer"] = unknown.clone().into();
            value["body"] = "hello".into();
        }
        "keep" => value["computers"] = serde_json::json!([unknown.clone()]),
        "resign" => value["section"] = "ready".into(),
        _ => unreachable!(),
    }
    let expected = server
        .dispatch(value.clone())
        .map(|answer| serde_json::to_value(answer).unwrap());
    if op == "resign" {
        assert!(expected.as_ref().unwrap()["ok"].as_bool().unwrap());
    } else {
        assert_eq!(expected.as_ref().unwrap_err(), "no such computer");
    }
    let network = server
        .dispatch(
            serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"}),
        )
        .unwrap()
        .network
        .unwrap()
        .id;
    if matches!(op, "send" | "message" | "keep") {
        let (mut db, founder) = server.network_store_and_key(&network).unwrap();
        let (code, _) = db
            .create_network_code(&founder, None, None, None, now().unwrap())
            .unwrap();
        let consent = radio_link::membership::consent(
            &member,
            &network,
            &founder.public().to_string(),
            "cedar",
            &[],
        );
        db.admit_network(
            &founder,
            &code,
            &member.public(),
            "cedar",
            &[],
            &consent,
            now().unwrap(),
        )
        .unwrap();
        db.admit_accept(&founder, &waiting_computer(&db), now().unwrap())
            .unwrap();
    }
    let fake = Arc::new(RelayFake::default());
    fake.answers.lock().unwrap().push_back(Ok((201, vec![])));
    server = server.with_relay_transport(fake);
    assert!(
        finish_relay(&mut server, relay_add_request(&network))
            .unwrap()
            .ok
    );
    let before = server.network_links_for_test().running_for_test();
    assert_eq!(
        before,
        vec![(
            network.clone(),
            vec!["https://relay.example/".into()],
            vec![]
        )]
    );
    let actual = server
        .dispatch(value)
        .map(|answer| serde_json::to_value(answer).unwrap());
    assert_eq!(actual, expected);
    assert_eq!(server.network_links_for_test().running_for_test(), before);
    let links = server.network_links_for_test();
    let node = links.node_for_test(&network).unwrap();
    assert!(node.running());
    assert_eq!(node.link().live_connections(), 0);
    assert!(node.kept("notes").is_empty());
    if op == "resign" {
        assert!(
            server
                .network_store(&network)
                .unwrap()
                .computer_records()
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn send_never_touches_a_running_network_link() {
    check_personal_op_leaves_network_untouched("send");
}

#[test]
fn message_never_touches_a_running_network_link() {
    check_personal_op_leaves_network_untouched("message");
}

#[test]
fn keep_never_touches_a_running_network_link() {
    check_personal_op_leaves_network_untouched("keep");
}

#[test]
fn resign_never_touches_a_running_network_link() {
    check_personal_op_leaves_network_untouched("resign");
}

/// The key of the one computer that waits to join, which has no other name here.
pub(super) fn waiting_computer(db: &radio_link::fleet_db::FleetDb) -> String {
    let computers = db.computers().unwrap();
    let mut waiting = computers
        .into_iter()
        .filter(|computer| computer.state == radio_link::fleet_db::State::Pending);
    let key = waiting.next().expect("nobody waits").key;
    assert!(waiting.next().is_none(), "more than one waits");
    key
}

struct NetworkJoinFixture {
    _founder: Fixture,
    db: Arc<Mutex<radio_link::fleet_db::FleetDb>>,
    key: radio_link::SecretKey,
    code: radio_link::code::NetworkCode,
}

impl NetworkJoinFixture {
    fn new() -> Self {
        let fixture = Fixture::new();
        let key = radio_link::SecretKey::generate();
        let mut db = radio_link::fleet_db::FleetDb::open(&fixture.0.join("fleet.db")).unwrap();
        let id = radio_link::fleet::new_network_id().unwrap();
        db.found_network(&key, &id, "garden", &fixture.0.join("recovery.key"))
            .unwrap();
        let record = db
            .relay_record(&key, vec!["https://relay.example/".into()], vec![1])
            .unwrap();
        db.store_record(&record).unwrap();
        let (code, _) = db
            .create_network_code(&key, None, None, Some(8), now().unwrap())
            .unwrap();
        Self {
            _founder: fixture,
            db: Arc::new(Mutex::new(db)),
            key,
            code,
        }
    }

    fn joiner(&self, fixture: &Fixture) -> Server {
        let mut server = room_network_server(fixture);
        marked(
            &mut server,
            serde_json::json!({"v":1,"op":"network_relay_known","url":"https://relay.example/"}),
        )
        .unwrap();
        let db = self.db.clone();
        let founder = self.key.clone();
        server.with_network_ask(Arc::new(move |key, relays, code, chosen, _sha, _limits| {
            let name = radio_link::wire::short_name(&key.public().to_string());
            assert_eq!(
                relays.iter().map(ToString::to_string).collect::<Vec<_>>(),
                code.hints.relays
            );
            let consent = radio_link::membership::consent(
                &key,
                &code.network,
                &code.inviter.to_string(),
                &name,
                &[],
            );
            let mut db = db.lock().unwrap();
            let answer = db.admit_network(
                &founder,
                code,
                &key.public(),
                &name,
                &[],
                &consent,
                now().unwrap(),
            )?;
            if let Some(chosen) = chosen {
                db.keep_join_name(&key.public(), chosen)?;
            }
            match answer {
                radio_link::membership::NetworkJoinAnswer::Waiting => {
                    Ok(radio_link::join::NetworkAsk::Waiting)
                }
                radio_link::membership::NetworkJoinAnswer::Admitted { view } => {
                    Ok(radio_link::join::NetworkAsk::Admitted(Box::new(view)))
                }
            }
        }))
    }

    fn ask(&self, server: &mut Server) -> Result<Response, String> {
        server.dispatch(serde_json::json!({"v":1,"op":"network_join","code":self.code.encode()}))
    }

    fn ask_as(&self, server: &mut Server, name: &str) -> Result<Response, String> {
        let code = self.code.encode();
        server.dispatch(serde_json::json!({"v":1,"op":"network_join","code":code,"name":name}))
    }

    fn accept(&self) {
        let mut db = self.db.lock().unwrap();
        let target = waiting_computer(&db);
        db.admit_accept(&self.key, &target, now().unwrap()).unwrap();
    }
}

#[test]
fn network_join_waits_with_one_key_then_stores_a_membership() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let mut joiner = source.joiner(&fixture);
    let id = &source.code.network;
    let joining = fixture.0.join("link/joining").join(format!("{id}.key"));
    let member = fixture.0.join("link/networks").join(format!("{id}.key"));
    let store = radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), id).unwrap();
    let before = network_tables(&fixture.0.join("fleet.db"));
    for _ in 0..2 {
        let response = source.ask(&mut joiner).unwrap();
        assert_eq!(
            serde_json::to_value(response).unwrap(),
            serde_json::json!({"ok":true,"waiting":true})
        );
        assert_eq!(network_tables(&fixture.0.join("fleet.db")), before);
        assert!(joining.exists());
        assert!(!member.exists());
        assert!(!store.exists());
    }
    let waiting_key =
        radio_link::key::load_or_create_joining_key(&fixture.0.join("link"), id).unwrap();
    let waiting = source.db.lock().unwrap().computers().unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].key, waiting_key.public().to_string());
    source.accept();
    let expected = source.db.lock().unwrap().fleet().unwrap().unwrap();
    let response = source.ask(&mut joiner).unwrap().network.unwrap();
    assert_eq!(response.id, *id);
    assert_eq!(response.scope, "external");
    assert_eq!(response.state, "member");
    assert_eq!(response.version, Some(expected.body.version));
    assert_eq!(response.founder, Some(expected.body.founder.clone()));
    assert_eq!(
        joiner.fleet_db().unwrap().network(id).unwrap().state,
        "member"
    );
    assert_eq!(
        radio_link::fleet_db::FleetDb::open_existing(&store)
            .unwrap()
            .fleet()
            .unwrap(),
        Some(expected)
    );
    assert_eq!(
        radio_link::key::load_network_key(&fixture.0.join("link"), id)
            .unwrap()
            .public(),
        waiting_key.public()
    );
    assert!(!joining.exists());
}

#[test]
fn network_join_gates_the_signed_record_and_reuses_the_waiting_key() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let mut joiner = source.joiner(&fixture);
    assert_eq!(source.ask(&mut joiner).unwrap().waiting, Some(true));
    source.accept();
    {
        let mut db = source.db.lock().unwrap();
        let record = db
            .relay_record(
                &source.key,
                vec![
                    "https://relay.example/".into(),
                    "https://second.example/".into(),
                ],
                vec![1, 1],
            )
            .unwrap();
        db.store_record(&record).unwrap();
    }
    let before = network_tables(&fixture.0.join("fleet.db"));
    let joining = fixture
        .0
        .join("link/joining")
        .join(format!("{}.key", source.code.network));
    let key =
        radio_link::key::load_or_create_joining_key(&fixture.0.join("link"), &source.code.network)
            .unwrap();
    assert_eq!(
        source.ask(&mut joiner).unwrap_err(),
        radio_link::relay_gate::REFUSED
    );
    assert_eq!(network_tables(&fixture.0.join("fleet.db")), before);
    assert!(joining.exists());
    assert!(
        !fixture
            .0
            .join("link/networks")
            .join(format!("{}.key", source.code.network))
            .exists()
    );
    assert!(
        !radio_link::fleet_db::network_store_path(
            &fixture.0.join("fleet.db"),
            &source.code.network
        )
        .unwrap()
        .exists()
    );
    marked(
        &mut joiner,
        serde_json::json!({"v":1,"op":"network_relay_known","url":"https://second.example/"}),
    )
    .unwrap();
    assert!(source.ask(&mut joiner).unwrap().network.is_some());
    assert_eq!(
        radio_link::key::load_network_key(&fixture.0.join("link"), &source.code.network)
            .unwrap()
            .public(),
        key.public()
    );
}

#[test]
fn network_join_starts_the_member_link_with_the_signed_relays() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let log_path = fixture.0.join("network.log");
    let mut joiner = source
        .joiner(&fixture)
        .with_log(Log::open(&log_path).unwrap());
    assert_eq!(source.ask(&mut joiner).unwrap().waiting, Some(true));
    source.accept();
    assert!(source.ask(&mut joiner).unwrap().network.is_some());
    assert_eq!(
        joiner.network_links_for_test().running_for_test(),
        vec![(
            source.code.network.clone(),
            vec!["https://relay.example/".into()],
            vec![]
        )],
        "{}",
        fs::read_to_string(log_path).unwrap()
    );
}

#[test]
fn network_join_rejects_an_invalid_record_before_touching_member_files() {
    for wrong_id in [true, false] {
        let source = NetworkJoinFixture::new();
        let other = NetworkJoinFixture::new();
        let fixture = Fixture::new();
        let mut joiner = source.joiner(&fixture);
        assert_eq!(source.ask(&mut joiner).unwrap().waiting, Some(true));
        source.accept();
        let store = radio_link::fleet_db::network_store_path(
            &fixture.0.join("fleet.db"),
            &source.code.network,
        )
        .unwrap();
        fs::create_dir_all(store.parent().unwrap()).unwrap();
        let during_ask = store.clone();
        let ask = joiner.network_ask.clone();
        let other_record = other.db.lock().unwrap().fleet().unwrap().unwrap();
        joiner =
            joiner.with_network_ask(Arc::new(move |key, relays, code, chosen, sha, limits| {
                let radio_link::join::NetworkAsk::Admitted(mut view) =
                    ask(key, relays, code, chosen, sha, limits)?
                else {
                    panic!("not admitted")
                };
                fs::write(&during_ask, b"keep").unwrap();
                if wrong_id {
                    view.fleet = other_record.clone();
                } else {
                    view.fleet.body.name = "changed".into();
                }
                Ok(radio_link::join::NetworkAsk::Admitted(view))
            }));
        let before = network_tables(&fixture.0.join("fleet.db"));
        assert_eq!(
            source.ask(&mut joiner).unwrap_err(),
            "the join answer is not valid"
        );
        assert_eq!(network_tables(&fixture.0.join("fleet.db")), before);
        assert_eq!(fs::read(store).unwrap(), b"keep");
        assert!(!fixture.0.join("link/networks").exists());
        assert!(
            fixture
                .0
                .join("link/joining")
                .join(format!("{}.key", source.code.network))
                .exists()
        );
    }
}

#[test]
fn network_join_checks_index_hints_and_name_before_asking() {
    for case in [
        "member", "left", "personal", "later", "no hints", "cap", "name",
    ] {
        let source = NetworkJoinFixture::new();
        let fixture = Fixture::new();
        let mut joiner = source
            .joiner(&fixture)
            .with_network_ask(Arc::new(|_, _, _, _, _, _| panic!("the ask must not run")));
        let mut code = source.code.clone();
        let expected = match case {
            "member" | "left" => {
                joiner
                    .fleet_db()
                    .unwrap()
                    .add_network(
                        &code.network,
                        "garden",
                        radio_link::fleet_db::Scope::Internal,
                    )
                    .unwrap();
                if case == "left" {
                    joiner
                        .fleet_db()
                        .unwrap()
                        .leave_network(&code.network)
                        .unwrap();
                    "that network was left"
                } else {
                    "already a member of that network"
                }
            }
            "personal" => {
                let answer = joiner
                    .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"orchard"}))
                    .unwrap();
                code.network = answer.network.unwrap().id;
                "already a member of that network"
            }
            "later" => {
                joiner
                    .fleet_db()
                    .unwrap()
                    .add_later_personal(&code.network, "grove", 7400)
                    .unwrap();
                "already a member of that network"
            }
            "no hints" => {
                code.hints.relays.clear();
                "the join code has no address to dial"
            }
            "cap" => {
                for _ in 0..8 {
                    let id = radio_link::fleet::new_network_id().unwrap();
                    joiner
                        .fleet_db()
                        .unwrap()
                        .add_network(&id, "orchard", radio_link::fleet_db::Scope::Internal)
                        .unwrap();
                }
                "too many networks; at most 8 besides the personal one"
            }
            "name" => {
                joiner.host = "bad name".into();
                NOT_LINK_NAME
            }
            _ => unreachable!(),
        };
        let before = network_tables(&fixture.0.join("fleet.db"));
        assert_eq!(
            joiner
                .dispatch(serde_json::json!({"v":1,"op":"network_join","code":code.encode()}))
                .unwrap_err(),
            expected,
            "{case}"
        );
        assert_eq!(network_tables(&fixture.0.join("fleet.db")), before);
        assert!(!fixture.0.join("link/joining").exists());
    }
}

#[test]
fn network_join_sweeps_orphan_member_files_before_asking() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let mut joiner = source.joiner(&fixture);
    let id = &source.code.network;
    let link = fixture.0.join("link");
    let orphan_key = radio_link::key::create_network_key(&link, id).unwrap();
    let member = link.join("networks").join(format!("{id}.key"));
    let store = radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), id).unwrap();
    fs::create_dir_all(store.parent().unwrap()).unwrap();
    fs::write(&store, b"orphan").unwrap();
    assert_eq!(source.ask(&mut joiner).unwrap().waiting, Some(true));
    assert!(!member.exists());
    assert!(!store.exists());
    let joining_key = radio_link::key::load_or_create_joining_key(&link, id).unwrap();
    assert_ne!(joining_key.public(), orphan_key.public());
    source.accept();
    assert_eq!(source.ask(&mut joiner).unwrap().network.unwrap().id, *id);
    assert!(store.is_file());
    assert_eq!(
        radio_link::key::load_network_key(&link, id)
            .unwrap()
            .public(),
        joining_key.public()
    );
}

#[test]
fn network_join_store_directory_collision_refuses_before_asking() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let mut joiner = source
        .joiner(&fixture)
        .with_network_ask(Arc::new(|_, _, _, _, _, _| panic!("the ask must not run")));
    let id = &source.code.network;
    let store = radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), id).unwrap();
    fs::create_dir_all(&store).unwrap();
    assert_eq!(
        source.ask(&mut joiner).unwrap_err(),
        "fleet.db could not be opened"
    );
    assert!(store.is_dir());
    assert!(!fixture.0.join("link/joining").exists());
}

#[test]
fn network_join_store_collisions_keep_the_joining_key_and_existing_files() {
    for suffix in ["", "-wal", "-shm"] {
        let source = NetworkJoinFixture::new();
        let fixture = Fixture::new();
        let mut joiner = source.joiner(&fixture);
        assert_eq!(source.ask(&mut joiner).unwrap().waiting, Some(true));
        source.accept();
        let id = &source.code.network;
        let key = radio_link::key::load_or_create_joining_key(&fixture.0.join("link"), id).unwrap();
        let store =
            radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), id).unwrap();
        fs::create_dir_all(store.parent().unwrap()).unwrap();
        let collision = store.with_file_name(format!("{id}.db{suffix}"));
        let ask = joiner.network_ask.clone();
        let during_ask = collision.clone();
        joiner =
            joiner.with_network_ask(Arc::new(move |key, relays, code, chosen, sha, limits| {
                let answer = ask(key, relays, code, chosen, sha, limits)?;
                fs::write(&during_ask, b"keep").unwrap();
                Ok(answer)
            }));
        let before = network_tables(&fixture.0.join("fleet.db"));
        assert_eq!(
            source.ask(&mut joiner).unwrap_err(),
            "fleet.db could not be opened"
        );
        assert_eq!(network_tables(&fixture.0.join("fleet.db")), before);
        assert_eq!(fs::read(collision).unwrap(), b"keep");
        assert_eq!(
            radio_link::key::load_or_create_joining_key(&fixture.0.join("link"), id)
                .unwrap()
                .public(),
            key.public()
        );
        assert!(
            !fixture
                .0
                .join("link/networks")
                .join(format!("{id}.key"))
                .exists()
        );
    }
}

#[test]
fn network_join_failed_membership_write_removes_files_and_demotes_the_key() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let mut joiner = source.joiner(&fixture);
    assert_eq!(source.ask(&mut joiner).unwrap().waiting, Some(true));
    source.accept();
    let id = &source.code.network;
    let key = radio_link::key::load_or_create_joining_key(&fixture.0.join("link"), id).unwrap();
    let ask = joiner.network_ask.clone();
    joiner = joiner.with_network_ask(Arc::new(move |key, relays, code, chosen, sha, limits| {
        let radio_link::join::NetworkAsk::Admitted(mut view) =
            ask(key, relays, code, chosen, sha, limits)?
        else {
            panic!("not admitted")
        };
        view.computers.clear();
        Ok(radio_link::join::NetworkAsk::Admitted(view))
    }));
    let before = network_tables(&fixture.0.join("fleet.db"));
    assert_eq!(
        source.ask(&mut joiner).unwrap_err(),
        "the join answer is not valid"
    );
    assert_eq!(network_tables(&fixture.0.join("fleet.db")), before);
    assert_eq!(
        radio_link::key::load_or_create_joining_key(&fixture.0.join("link"), id)
            .unwrap()
            .public(),
        key.public()
    );
    assert!(
        !fixture
            .0
            .join("link/networks")
            .join(format!("{id}.key"))
            .exists()
    );
    let store = radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), id).unwrap();
    for suffix in ["", "-wal", "-shm"] {
        assert!(!store.with_file_name(format!("{id}.db{suffix}")).exists());
    }
}

#[test]
fn network_join_index_write_error_survives_a_failed_key_demotion() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let mut joiner = source.joiner(&fixture);
    assert_eq!(source.ask(&mut joiner).unwrap().waiting, Some(true));
    source.accept();
    let id = &source.code.network;
    let index = fixture.0.join("fleet.db");
    let before = network_tables(&index);
    // Hold the final index write after promotion so rollback can be made to fail.
    let blocker = rusqlite::Connection::open(&index).unwrap();
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    let code = source.code.encode();
    let worker = thread::spawn(move || {
        joiner.dispatch(serde_json::json!({"v":1,"op":"network_join","code":code}))
    });
    let link = fixture.0.join("link");
    let member_key = link.join("networks").join(format!("{id}.key"));
    let deadline = Instant::now() + Duration::from_secs(2);
    while !member_key.exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(1));
    }
    assert!(member_key.exists(), "the joining key was not promoted");
    let joining = link.join("joining");
    fs::remove_dir(&joining).unwrap();
    fs::write(&joining, b"blocked").unwrap();
    let result = worker.join().unwrap();
    blocker.execute_batch("ROLLBACK").unwrap();
    assert_eq!(result.unwrap_err(), "fleet.db could not be written");
    assert_eq!(network_tables(&index), before);
    assert_eq!(fs::read(joining).unwrap(), b"blocked");
    assert!(member_key.exists());
    let store = radio_link::fleet_db::network_store_path(&index, id).unwrap();
    for suffix in ["", "-wal", "-shm"] {
        assert!(!store.with_file_name(format!("{id}.db{suffix}")).exists());
    }
}

#[test]
fn network_join_index_write_failure_rolls_back_store_and_key() {
    let source = NetworkJoinFixture::new();
    let fixture = Fixture::new();
    let mut joiner = source.joiner(&fixture);
    assert_eq!(source.ask(&mut joiner).unwrap().waiting, Some(true));
    source.accept();
    let id = &source.code.network;
    let key = radio_link::key::load_or_create_joining_key(&fixture.0.join("link"), id).unwrap();
    let index = fixture.0.join("fleet.db");
    // Force only the final index insert to fail, after the member store was written.
    rusqlite::Connection::open(&index).unwrap().execute_batch(
        "CREATE TRIGGER refuse_network_insert BEFORE INSERT ON networks BEGIN SELECT RAISE(ABORT, 'refused'); END;"
    ).unwrap();
    let before = network_tables(&index);
    assert!(source.ask(&mut joiner).is_err());
    assert_eq!(network_tables(&index), before);
    assert_eq!(
        radio_link::key::load_or_create_joining_key(&fixture.0.join("link"), id)
            .unwrap()
            .public(),
        key.public()
    );
    assert!(
        !fixture
            .0
            .join("link/networks")
            .join(format!("{id}.key"))
            .exists()
    );
    let store = radio_link::fleet_db::network_store_path(&index, id).unwrap();
    for suffix in ["", "-wal", "-shm"] {
        assert!(!store.with_file_name(format!("{id}.db{suffix}")).exists());
    }
}

#[test]
fn network_computer_accept_lets_a_waiter_in_on_a_scoped_network() {
    let (_fixture, mut server, network) = relay_fixture();
    let switched = marked(
        &mut server,
        serde_json::json!({
            "v":1,"op":"network_work_together_set","network":network,"on":true
        }),
    )
    .unwrap();
    assert!(switched.network.unwrap().work_together);
    let created = server
        .dispatch(serde_json::json!({"v":1,"op":"network_code_create","network":network}))
        .unwrap();
    let code = radio_link::code::NetworkCode::parse(created.code.as_deref().unwrap()).unwrap();
    let newcomer = radio_link::SecretKey::generate();
    let newcomer_id = newcomer.public().to_string();
    {
        let (mut db, founder) = server.network_store_and_key(&network).unwrap();
        let consent = radio_link::membership::consent(
            &newcomer,
            &network,
            &founder.public().to_string(),
            "cedar",
            &[],
        );
        assert!(matches!(
            db.admit_network(
                &founder,
                &code,
                &newcomer.public(),
                "cedar",
                &[],
                &consent,
                now().unwrap(),
            )
            .unwrap(),
            radio_link::membership::NetworkJoinAnswer::Waiting
        ));
    }
    let listed =
        server.dispatch(serde_json::json!({"v":1,"op":"network_computer_list","network":network}));
    assert!(listed.is_ok(), "the network list was refused: {listed:?}");
    let listed = listed.unwrap();
    let info = listed.network.unwrap();
    assert_eq!(info.id, network);
    assert!(info.work_together);
    let pending = listed.computers.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, newcomer_id);
    assert_eq!(pending[0].state, "pending");
    let accepted = server.dispatch(
        serde_json::json!({"v":1,"op":"network_computer_accept","network":network,"computer":newcomer_id}),
    );
    assert!(
        accepted.is_ok(),
        "the network accept was refused: {accepted:?}"
    );
    let accepted = accepted.unwrap();
    assert!(accepted.ok);
    assert_eq!(accepted.delivered, Some(0));
    let info = accepted.network.unwrap();
    assert_eq!(info.id, network);
    assert_eq!(info.scope, "internal");
    assert!(!info.work_together);
    let row = accepted.computer.unwrap();
    assert_eq!(row.id, newcomer_id);
    assert_eq!(row.state, "accepted");
    let listed = server
        .dispatch(serde_json::json!({"v":1,"op":"network_computer_list","network":network}))
        .unwrap();
    assert_eq!(listed.computers.unwrap(), vec![row]);
    assert!(
        server
            .network_links_for_test()
            .running_for_test()
            .is_empty()
    );
}

#[test]
fn network_computer_accept_refusals_on_a_scoped_network() {
    let (_fixture, mut server, network) = relay_fixture();
    let unknown = serde_json::json!({"v":1,"op":"network_computer_accept","network":network,"computer":"cedar"});
    assert_eq!(
        server.dispatch(unknown.clone()).unwrap_err(),
        "no such computer"
    );
    server
        .stepped(serde_json::json!({"v":1,"op":"network_leave","network":network}))
        .unwrap();
    assert_eq!(
        server.dispatch(unknown).unwrap_err(),
        "that network was left"
    );
    let listed = server
        .dispatch(serde_json::json!({"v":1,"op":"network_computer_list","network":network}))
        .unwrap();
    assert!(listed.ok);
    assert_eq!(listed.network.unwrap().state, "left");
    assert!(listed.computers.is_some());
}

#[test]
fn scoped_block_trust_remove_still_answer_no_such_network() {
    let (_fixture, mut server, network) = relay_fixture();
    for op in [
        "network_computer_block",
        "network_computer_trust",
        "network_computer_remove",
    ] {
        assert_eq!(
            server
                .dispatch(serde_json::json!({"v":1,"op":op,"network":network,"computer":"cedar"}))
                .unwrap_err(),
            "no such network",
            "{op}"
        );
    }
}

#[test]
fn network_scope_set_external_without_a_store_still_marks() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = "b".repeat(64);
    server
        .fleet_db()
        .unwrap()
        .add_network(&network, "birch", radio_link::fleet_db::Scope::Internal)
        .unwrap();
    let path =
        radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), &network).unwrap();
    assert!(!path.exists());
    let answer = marked(
        &mut server,
        serde_json::json!({
            "v":1,"op":"network_scope_set","network":network,"scope":"external"
        }),
    )
    .unwrap();
    assert!(answer.ok);
    assert_eq!(answer.network.unwrap().scope, "external");
    assert_eq!(server.require_network(&network).unwrap().scope, "external");
    assert!(!path.exists());
}

#[test]
fn network_scope_set_external_migrates_an_old_store() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = server
        .dispatch(serde_json::json!({
            "v":1,"op":"network_init","name":"orchard","scope":"internal"
        }))
        .unwrap()
        .network
        .unwrap()
        .id;
    let path = server.network_store_file(&network).unwrap();
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("DROP TABLE linked_networks; DROP TABLE blocked_participants; DROP TABLE out_notice; DROP TABLE relay_out; ALTER TABLE relay_outbox DROP COLUMN answered; DROP TABLE moderation; ALTER TABLE delivery_folders DROP COLUMN personal_only; ALTER TABLE computers DROP COLUMN last_seen; ALTER TABLE arrivals DROP COLUMN scope; ALTER TABLE arrivals DROP COLUMN network; DROP TABLE work_together; DROP TABLE later_personal; DROP TABLE shared_computer; PRAGMA user_version = 15;")
            .unwrap();
    }
    let answer = marked(
        &mut server,
        serde_json::json!({
            "v":1,"op":"network_scope_set","network":network,"scope":"external"
        }),
    )
    .unwrap();
    assert!(answer.ok);
    assert_eq!(answer.network.unwrap().scope, "external");
    let listed = server
        .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
        .unwrap();
    assert!(listed.ok);
    assert!(
        !listed
            .networks
            .unwrap()
            .iter()
            .find(|row| row.id == network)
            .unwrap()
            .work_together
    );
}

#[test]
fn network_work_together_set_on_a_one_member_internal_network() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let info = server
        .dispatch(serde_json::json!({
            "v":1,"op":"network_init","name":"orchard","scope":"internal"
        }))
        .unwrap()
        .network
        .unwrap();
    assert!(!info.work_together);
    let network = info.id;
    let answer = marked(
        &mut server,
        serde_json::json!({
            "v":1,"op":"network_work_together_set","network":network,"on":true
        }),
    );
    assert!(answer.is_ok(), "the switch was refused: {answer:?}");
    let answer = answer.unwrap();
    assert_eq!(answer.delivered, Some(0));
    assert!(answer.network.unwrap().work_together);
    let listed = server
        .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
        .unwrap();
    assert!(
        listed
            .networks
            .unwrap()
            .iter()
            .find(|row| row.id == network)
            .unwrap()
            .work_together
    );
    for (scope, expected) in [("external", false), ("internal", false)] {
        let answer = marked(
            &mut server,
            serde_json::json!({
                "v":1,"op":"network_scope_set","network":network,"scope":scope
            }),
        )
        .unwrap();
        assert_eq!(answer.network.unwrap().work_together, expected);
        let db = server.network_store(&network).unwrap();
        let record = db.own_work_together().unwrap().unwrap();
        assert!(!record.body.on);
        assert!(!db.works_together().unwrap());
    }
    assert!(
        marked(
            &mut server,
            serde_json::json!({
                "v":1,"op":"network_work_together_set","network":network,"on":true
            })
        )
        .unwrap()
        .network
        .unwrap()
        .work_together
    );
    let answer = marked(
        &mut server,
        serde_json::json!({
            "v":1,"op":"network_work_together_set","network":network,"on":false
        }),
    )
    .unwrap();
    assert_eq!(answer.delivered, Some(0));
    assert!(!answer.network.unwrap().work_together);
}

#[test]
fn network_work_together_set_refusals() {
    let (_fixture, mut server, network) = relay_fixture();
    let personal = server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"garden"}))
        .unwrap()
        .network
        .unwrap()
        .id;
    let external = server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"meadow","scope":"external"}))
        .unwrap()
        .network
        .unwrap()
        .id;
    assert!(
        marked(
            &mut server,
            serde_json::json!({
                "v":1,"op":"network_work_together_set","network":network,"on":true
            })
        )
        .unwrap()
        .network
        .unwrap()
        .work_together
    );
    let left = server
        .stepped(serde_json::json!({
            "v":1,"op":"network_leave","network":network
        }))
        .unwrap();
    assert!(!left.network.unwrap().work_together);
    for (id, error) in [
        (personal, "the personal network never works together"),
        (external.clone(), "an external network never works together"),
        ("ab".repeat(32), "no such network"),
        (network, "that network was left"),
    ] {
        assert_eq!(
            marked(
                &mut server,
                serde_json::json!({
                    "v":1,"op":"network_work_together_set","network":id,"on":true
                })
            )
            .unwrap_err(),
            error
        );
    }
    assert!(
        !server
            .network_store(&external)
            .unwrap()
            .works_together()
            .unwrap()
    );
    assert!(
        server
            .network_store(&external)
            .unwrap()
            .own_work_together()
            .unwrap()
            .is_none()
    );
}

#[test]
fn network_work_together_reads_false_when_its_store_is_missing() {
    let (fixture, mut server, network) = relay_fixture();
    let answer = marked(
        &mut server,
        serde_json::json!({
            "v":1,"op":"network_work_together_set","network":network,"on":true
        }),
    )
    .unwrap();
    assert!(answer.network.unwrap().work_together);
    let path =
        radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), &network).unwrap();
    let moved = path.with_extension("saved");
    fs::rename(&path, &moved).unwrap();
    let answer = server.dispatch(serde_json::json!({"v":1,"op":"network_list"}));
    assert!(!path.exists());
    fs::rename(&moved, &path).unwrap();
    let info = answer
        .unwrap()
        .networks
        .unwrap()
        .into_iter()
        .find(|row| row.id == network)
        .unwrap();
    assert!(!info.work_together);
    assert!(server.require_network(&network).unwrap().work_together);
}

#[test]
fn network_scope_external_keeps_the_mark_when_turning_off_fails() {
    let (_fixture, mut server, network) = relay_fixture();
    marked(
        &mut server,
        serde_json::json!({
            "v":1,"op":"network_work_together_set","network":network,"on":true
        }),
    )
    .unwrap();
    let key = server
        .link_dir
        .as_deref()
        .unwrap()
        .join("networks")
        .join(format!("{network}.key"));
    fs::remove_file(key).unwrap();
    assert!(
        marked(
            &mut server,
            serde_json::json!({
                "v":1,"op":"network_scope_set","network":network,"scope":"external"
            })
        )
        .is_err()
    );
    let info = server.require_network(&network).unwrap();
    assert_eq!(info.scope, "internal");
    assert!(info.work_together);
    assert!(
        server
            .network_store_reader(&network)
            .unwrap()
            .own_work_together()
            .unwrap()
            .unwrap()
            .body
            .on
    );
}

#[test]
fn scope_changes_refresh_a_running_network_link_without_restarting_it() {
    let (_fixture, mut server, network) = running_network_fixture();
    marked(
        &mut server,
        serde_json::json!({
            "v":1,"op":"network_work_together_set","network":network,"on":true
        }),
    )
    .unwrap();
    let endpoint = {
        let links = server.network_links_for_test();
        let node = links.node_for_test(&network).unwrap();
        assert!(node.together_allowed());
        node.link().endpoint().clone()
    };
    marked(
        &mut server,
        serde_json::json!({
            "v":1,"op":"network_scope_set","network":network,"scope":"external"
        }),
    )
    .unwrap();
    assert!(
        !server
            .network_links_for_test()
            .node_for_test(&network)
            .unwrap()
            .together_allowed()
    );
    assert!(
        !server
            .network_links_for_test()
            .together_for_test(&network)
            .unwrap()
            .internal()
    );
    // Restore the stored agreement independently of this computer's scope mark.
    let (mut db, key) = server.network_store_and_key(&network).unwrap();
    db.set_work_together(&key, true, now().unwrap()).unwrap();
    marked(
        &mut server,
        serde_json::json!({
            "v":1,"op":"network_scope_set","network":network,"scope":"internal"
        }),
    )
    .unwrap();
    assert!(
        server
            .network_links_for_test()
            .node_for_test(&network)
            .unwrap()
            .together_allowed()
    );
    assert!(
        server
            .network_links_for_test()
            .together_for_test(&network)
            .unwrap()
            .internal()
    );
    assert!(!endpoint.is_closed());
}

#[test]
fn app_network_refusals_never_start_the_personal_link() {
    let (_fixture, mut server, internal) = relay_fixture();
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"register","app":"notes","app_version":"1","members":[]}),
        )
        .unwrap();
    let mut ids = vec![("ab".repeat(32), "no such network")];
    for (scope, error) in [
        ("personal", "the personal network never works together"),
        ("external", "an external network never works together"),
    ] {
        let id = server
            .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"garden","scope":scope}))
            .unwrap()
            .network
            .unwrap()
            .id;
        ids.push((id, error));
    }
    let left = server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"meadow","scope":"internal"}))
        .unwrap()
        .network
        .unwrap()
        .id;
    server
        .stepped(serde_json::json!({"v":1,"op":"network_leave","network":left}))
        .unwrap();
    ids.push((left, "that network was left"));
    ids.push((internal.clone(), radio_link::node::NOT_TOGETHER));
    for (network, error) in ids {
        for op in ["send", "message", "keep", "kept"] {
            let mut request = serde_json::json!({"v":1,"op":op,"app":"notes","network":network});
            match op {
                "send" => {
                    request["computer"] = "garden".into();
                    request["name"] = "letter".into();
                    request["file"] = "/missing".into();
                }
                "message" => {
                    request["computer"] = "garden".into();
                    request["body"] = "hi".into();
                }
                "keep" => request["computers"] = serde_json::json!([]),
                "kept" => (),
                _ => unreachable!(),
            }
            if op == "kept" && network == internal {
                assert_eq!(server.dispatch(request).unwrap().kept, Some(vec![]));
            } else {
                assert_eq!(server.dispatch(request).unwrap_err(), error, "{op}");
            }
            assert!(server.link.is_none());
        }
    }
}

#[test]
fn app_network_keep_uses_only_the_running_network_link() {
    let (fixture, mut server, network) = running_network_fixture();
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"register","app":"notes","app_version":"1","members":[]}),
        )
        .unwrap();
    marked(
        &mut server,
        serde_json::json!({"v":1,"op":"network_work_together_set","network":network,"on":true}),
    )
    .unwrap();
    let source = fixture.0.join("letter");
    fs::write(&source, b"hello").unwrap();
    assert!(source.is_absolute());
    for request in [
        serde_json::json!({"v":1,"op":"message","app":"notes","network":network,"computer":"missing","body":"hi"}),
        serde_json::json!({"v":1,"op":"send","app":"notes","network":network,"computer":"missing","name":"letter","file":source}),
    ] {
        assert_eq!(server.dispatch(request).unwrap_err(), "no such computer");
        assert!(server.link.is_none());
        assert!(server.pending_send.is_none());
        assert!(server.pending_message.is_none());
    }
    for op in ["keep", "kept"] {
        let mut request = serde_json::json!({"v":1,"op":op,"app":"notes","network":network});
        if op == "keep" {
            request["computers"] = serde_json::json!([]);
        }
        assert_eq!(server.dispatch(request).unwrap().kept, Some(vec![]));
        assert!(server.link.is_none());
    }
}

#[test]
fn app_network_without_a_running_link_refuses_sending_but_reads_kept() {
    let (_fixture, mut server, network) = relay_fixture();
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"register","app":"notes","app_version":"1","members":[]}),
        )
        .unwrap();
    marked(
        &mut server,
        serde_json::json!({"v":1,"op":"network_work_together_set","network":network,"on":true}),
    )
    .unwrap();
    for request in [
        serde_json::json!({"v":1,"op":"send","app":"notes","network":network,"computer":"garden","name":"letter","file":"/missing"}),
        serde_json::json!({"v":1,"op":"message","app":"notes","network":network,"computer":"garden","body":"hi"}),
        serde_json::json!({"v":1,"op":"keep","app":"notes","network":network,"computers":[]}),
    ] {
        assert_eq!(server.dispatch(request).unwrap_err(), "the link stopped");
        assert!(server.link.is_none());
        assert!(server.pending_send.is_none());
        assert!(server.pending_message.is_none());
    }
    assert_eq!(
        server
            .dispatch(serde_json::json!({"v":1,"op":"kept","app":"notes","network":network}))
            .unwrap()
            .kept,
        Some(vec![])
    );
    assert!(server.link.is_none());
}

#[test]
fn network_direct_set_requires_a_link_address() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = server
        .dispatch(
            serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"}),
        )
        .unwrap()
        .network
        .unwrap()
        .id;
    assert_eq!(
        marked(
            &mut server,
            serde_json::json!({"v":1,"op":"network_direct_set","network":network,"port":7400})
        )
        .unwrap_err(),
        "this computer has no link address"
    );
}

fn direct_test_port() -> u16 {
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.local_addr().unwrap().port()
}

#[test]
fn network_direct_switch_rebinds_and_clears_before_answering() {
    let (_fixture, mut server, network) = running_network_fixture();
    server = server.with_link_port(0);
    server
        .dispatch(serde_json::json!({"v":1,"op":"link_address_add","address":"127.0.0.1"}))
        .unwrap();
    let port = direct_test_port();
    let answer = marked(
        &mut server,
        serde_json::json!({"v":1,"op":"network_direct_set","network":network,"port":port}),
    )
    .unwrap();
    assert_eq!(answer.network.unwrap().direct_port, Some(port));
    let addresses = Some(Some(vec![SocketAddr::new(
        "127.0.0.1".parse().unwrap(),
        port,
    )]));
    assert_eq!(
        server.network_links_for_test().direct_for_test(&network),
        addresses
    );
    let listed = server
        .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
        .unwrap();
    assert_eq!(
        listed
            .networks
            .unwrap()
            .iter()
            .find(|row| row.id == network)
            .unwrap()
            .direct_port,
        Some(port)
    );
    let off = marked(
        &mut server,
        serde_json::json!({"v":1,"op":"network_direct_set","network":network,"port":null}),
    )
    .unwrap();
    assert!(
        serde_json::to_value(off).unwrap()["network"]
            .get("direct_port")
            .is_none()
    );
    assert_eq!(
        server.network_links_for_test().direct_for_test(&network),
        Some(None)
    );
    marked(
        &mut server,
        serde_json::json!({"v":1,"op":"network_direct_set","network":network,"port":port}),
    )
    .unwrap();
    server
        .dispatch(serde_json::json!({"v":1,"op":"link_address_remove","address":"127.0.0.1"}))
        .unwrap();
    assert_eq!(
        server.network_links_for_test().direct_for_test(&network),
        Some(None)
    );
    assert_eq!(
        server.require_network(&network).unwrap().direct_port,
        Some(port)
    );
    server
        .dispatch(serde_json::json!({"v":1,"op":"link_address_add","address":"127.0.0.1"}))
        .unwrap();
    assert_eq!(
        server.network_links_for_test().direct_for_test(&network),
        addresses
    );
    let external = marked(
        &mut server,
        serde_json::json!({"v":1,"op":"network_scope_set","network":network,"scope":"external"}),
    )
    .unwrap();
    assert_eq!(external.network.unwrap().direct_port, None);
    assert_eq!(
        server.network_links_for_test().direct_for_test(&network),
        Some(None)
    );
}

#[test]
fn network_direct_refusals_through_the_socket() {
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"))
        .with_link_port(0);
    let personal = server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"garden"}))
        .unwrap()
        .network
        .unwrap()
        .id;
    let external = server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"meadow","scope":"external"}))
        .unwrap()
        .network
        .unwrap()
        .id;
    let left = server
        .dispatch(
            serde_json::json!({"v":1,"op":"network_init","name":"orchard","scope":"internal"}),
        )
        .unwrap()
        .network
        .unwrap()
        .id;
    server
        .stepped(serde_json::json!({"v":1,"op":"network_leave","network":left}))
        .unwrap();
    server
        .dispatch(serde_json::json!({"v":1,"op":"link_address_add","address":"127.0.0.1"}))
        .unwrap();
    let worker = start(server, 3);
    for (network, phrase) in [
        (personal, "the personal network's connection is fixed"),
        (external, "an external network is never direct"),
        (left, "that network was left"),
    ] {
        let answer = request(
            &fixture.socket(),
            &Request::NetworkDirectSet {
                network,
                port: Some(7400),
            },
        )
        .unwrap();
        assert!(!answer.ok);
        assert_eq!(answer.error.as_deref(), Some(phrase));
    }
    worker.join().unwrap();
}

#[test]
fn network_direct_bind_failure_leaves_the_link_off() {
    let (_fixture, mut server, network) = running_network_fixture();
    server
        .fleet_db()
        .unwrap()
        .add_link_address("127.0.0.1".parse().unwrap())
        .unwrap();
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    let answer = marked(
        &mut server,
        serde_json::json!({"v":1,"op":"network_direct_set","network":network,"port":port}),
    )
    .unwrap();
    assert_eq!(answer.network.unwrap().direct_port, Some(port));
    assert_eq!(
        server.network_links_for_test().direct_for_test(&network),
        None
    );
}

#[test]
fn network_direct_leave_answer_drops_the_port() {
    let (_fixture, mut server, network) = relay_fixture();
    server
        .fleet_db()
        .unwrap()
        .set_network_direct(&network, Some(7400))
        .unwrap();
    let answer = server
        .stepped(serde_json::json!({"v":1,"op":"network_leave","network":network}))
        .unwrap();
    assert!(
        serde_json::to_value(answer).unwrap()["network"]
            .get("direct_port")
            .is_none()
    );
    assert_eq!(server.require_network(&network).unwrap().direct_port, None);
}

#[test]
fn network_direct_scope_refusals_come_before_the_link_address() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let external = server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"meadow","scope":"external"}))
        .unwrap()
        .network
        .unwrap()
        .id;
    assert_eq!(
        marked(
            &mut server,
            serde_json::json!({"v":1,"op":"network_direct_set","network":external,"port":7400})
        )
        .unwrap_err(),
        "an external network is never direct"
    );
}

#[test]
fn a_shared_join_marks_the_computer() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    // The computer's own room, opened at every start, is empty and never counts.
    assert_eq!(server.store.rooms(None, 10).unwrap().len(), 1);
    assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"network_join","code":joining_code(false),"shared":true})).unwrap_err(), "the join code has no address to dial");
    assert_eq!(
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
            .unwrap()
            .shared,
        Some(true)
    );
    server
        .apply(Request::FleetInit {
            name: "garden".into(),
        })
        .unwrap();
    assert_eq!(
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
            .unwrap()
            .shared,
        Some(false)
    );
}

#[test]
fn a_shared_join_refuses_own_rooms_and_members() {
    for case in ["room", "own room message", "member"] {
        let fixture = Fixture::new();
        let mut server = room_network_server(&fixture);
        match case {
            "room" => {
                server.apply(create()).unwrap();
            }
            "own room message" => {
                server
                    .apply(Request::Post {
                        network: None,
                        networks: false,
                        room: server.host.clone(),
                        author: Member {
                            kind: "human".into(),
                            name: "sam".into(),
                        },
                        body: "hello".into(),
                        drafted_from: None,
                        leak_check: None,
                    })
                    .unwrap();
            }
            _ => {
                server.apply(register(vec![helper()])).unwrap();
            }
        }
        assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"network_join","code":joining_code(false),"shared":true})).unwrap_err(), "this computer holds rooms or members of its own; it can't be shared");
        assert_eq!(
            server
                .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
                .unwrap()
                .shared,
            Some(false)
        );
    }
}

#[test]
fn a_shared_computer_refuses_members_rooms_and_personal_app_ops() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    let who = serde_json::json!({"kind":"human","name":"someone"});
    for value in [
        serde_json::json!({"v":1,"op":"register","app":"notes","app_version":"1","members":[who.clone()]}),
        serde_json::json!({"v":1,"op":"post","room":"missing","author":who,"body":"hello","networks":true}),
        serde_json::json!({"v":1,"op":"status_set","room":"missing","author":who,"key":"busy","line":"hello"}),
        serde_json::json!({"v":1,"op":"status_clear","room":"missing","author":who,"key":"busy"}),
        serde_json::json!({"v":1,"op":"deliberation_convene","room":"council","title":"Council","author":who,"kind":"text","seats":[who.clone()],"network":"missing"}),
        serde_json::json!({"v":1,"op":"deliberation_turn","room":"missing","author":who,"body":"hello"}),
        serde_json::json!({"v":1,"op":"deliberation_time_box","room":"missing","author":who,"time_box":"15m"}),
        serde_json::json!({"v":1,"op":"deliberation_step","room":"missing","author":who}),
        serde_json::json!({"v":1,"op":"quote_post","from":"missing","room":"missing","author":who}),
        serde_json::json!({"v":1,"op":"read","room":"missing","reader":who}),
    ] {
        assert_eq!(
            server.dispatch(value.clone()).unwrap_err(),
            "a shared computer has no members of its own",
            "{value}"
        );
    }
    assert_eq!(
        server.apply(create()).unwrap_err(),
        "a shared computer holds no rooms of its own"
    );
    for value in [
        serde_json::json!({"v":1,"op":"send","app":"missing","computer":"birch","name":"letter","file":"relative"}),
        serde_json::json!({"v":1,"op":"message","app":"missing","computer":"birch","body":""}),
        serde_json::json!({"v":1,"op":"keep","app":"missing","computers":[]}),
        serde_json::json!({"v":1,"op":"resign","app":"missing"}),
        serde_json::json!({"v":1,"op":"computer_records","app":"!"}),
    ] {
        assert_eq!(
            server.dispatch(value.clone()).unwrap_err(),
            "a shared computer's personal networks carry rooms only",
            "{value}"
        );
    }
    register_notes(&mut server);
    assert!(
        server
            .dispatch(serde_json::json!({"v":1,"op":"kept","app":"notes"}))
            .unwrap()
            .ok
    );
    assert!(
        server
            .dispatch(serde_json::json!({"v":1,"op":"list_rooms"}))
            .unwrap()
            .ok
    );
    // Explicit networks still use the existing registration and scope checks.
    for op in ["keep", "message", "send"] {
        let mut value = serde_json::json!({"v":1,"op":op,"app":"missing","network":"unknown","computer":"birch","computers":[],"body":"hello","name":"letter","file":"relative"});
        let object = value.as_object_mut().unwrap();
        match op {
            "keep" => {
                for key in ["computer", "body", "name", "file"] {
                    object.remove(key);
                }
            }
            "message" => {
                for key in ["computers", "name", "file"] {
                    object.remove(key);
                }
            }
            _ => {
                for key in ["computers", "body"] {
                    object.remove(key);
                }
            }
        }
        assert_eq!(
            server.dispatch(value).unwrap_err(),
            "the app is not registered"
        );
    }
}

#[test]
fn a_join_must_match_the_mark() {
    for shared in [false, true] {
        let fixture = Fixture::new();
        let mut server = room_network_server(&fixture);
        server
            .apply(Request::FleetInit {
                name: "garden".into(),
            })
            .unwrap();
        server
            .fleet_db()
            .unwrap()
            .set_shared_computer(shared)
            .unwrap();
        if shared {
            for op in ["join", "network_join"] {
                assert_eq!(
                    server
                        .dispatch(serde_json::json!({"v":1,"op":op,"code":joining_code(false)}))
                        .unwrap_err(),
                    "this computer is shared; join with --shared"
                );
            }
            for value in [
                serde_json::json!({"v":1,"op":"fleet_init","name":"garden"}),
                serde_json::json!({"v":1,"op":"network_init","name":"garden"}),
                serde_json::json!({"v":1,"op":"network_init","name":"garden","scope":"internal"}),
                serde_json::json!({"v":1,"op":"network_init","name":"garden","scope":"external"}),
            ] {
                assert_eq!(
                    server.dispatch(value).unwrap_err(),
                    "a shared computer founds no network"
                );
            }
            assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"network_join","code":joining_code(false),"shared":true})).unwrap_err(), "a shared computer's later personal network needs --port <port>");
        } else {
            assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"network_join","code":joining_code(false),"shared":true})).unwrap_err(), "this computer is not shared; --shared needs a computer in no network");
        }
    }
}

#[test]
fn a_shared_computers_personal_link_takes_no_app_ops() {
    for shared in [false, true] {
        let source = Fixture::new();
        let mut sender = source
            .bind()
            .with_link_dir(source.0.join("link"))
            .with_fleet_db(source.0.join("fleet.db"))
            .with_link_port(0);
        register_notes(&mut sender);
        sender
            .apply(Request::LinkAddressAdd {
                address: "127.0.0.1".into(),
            })
            .unwrap();
        sender
            .apply(Request::FleetInit {
                name: "garden".into(),
            })
            .unwrap();
        let key = radio_link::key::load_or_create(&source.0.join("link")).unwrap();
        let hints = radio_link::code::Hints {
            direct: sender.link.as_ref().unwrap().addrs(),
        };
        let code = sender
            .fleet_db()
            .unwrap()
            .create_code(&key, None, None, hints, now().unwrap())
            .unwrap()
            .0;

        let record = sender
            .apply(Request::Resign {
                app: "notes".into(),
                section: Some("opaque".into()),
                roles: None,
            })
            .unwrap();
        assert!(record.ok);

        let target = Fixture::new();
        let mut receiver = Server::bind(&target.socket(), &target.db(), "birch".into())
            .unwrap()
            .with_link_dir(target.0.join("link"))
            .with_fleet_db(target.0.join("fleet.db"))
            .with_link_port(0);
        register_notes(&mut receiver);
        let dir = target.0.canonicalize().unwrap();
        let clients = dir.join("clients");
        fs::create_dir(&clients).unwrap();
        fs::set_permissions(&clients, fs::Permissions::from_mode(0o700)).unwrap();
        let handler = dir.join("handler");
        fs::write(&handler, "#!/bin/sh\nprintf seen\n").unwrap();
        fs::set_permissions(&handler, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(
            clients.join("notes.json"),
            serde_json::to_vec(&serde_json::json!({
                "app":"notes","app_version":"1.0.0","majors":[1],"handler":handler,"at":0
            }))
            .unwrap(),
        )
        .unwrap();
        receiver = receiver
            .with_clients_dir(clients.clone())
            .with_handlers(Arc::new(crate::handler::Handler::new(
                Some(clients),
                dir.clone(),
                Log::open(&target.0.join("audit.log")).unwrap(),
                Duration::from_secs(3),
            )));
        let inbox = dir.join("inbox");
        receiver
            .fleet_db()
            .unwrap()
            .set_delivery_folder("notes", &inbox, None)
            .unwrap();
        receiver
            .apply(Request::LinkAddressAdd {
                address: "127.0.0.1".into(),
            })
            .unwrap();
        receiver
            .apply(Request::NetworkJoin {
                code: code.encode(),
                shared,
                port: None,
                name: None,
            })
            .unwrap();
        let stored = receiver
            .fleet_db()
            .unwrap()
            .computer_record(&key.public())
            .unwrap();
        if shared {
            assert!(stored.is_none());
        } else {
            assert_eq!(
                stored.unwrap().body.apps.get("notes").map(String::as_str),
                Some("opaque")
            );
        }
        let file = source.0.join("letter");
        fs::write(&file, b"hello").unwrap();
        let worker = start(sender, 3);
        let message = call(
            &source.socket(),
            serde_json::json!({"v":1,"op":"message","app":"notes","computer":"birch","body":"hello"}),
        );
        let send = call(
            &source.socket(),
            serde_json::json!({"v":1,"op":"send","app":"notes","computer":"birch","name":"letter","file":file}),
        );
        if shared {
            assert_eq!(
                message["error"],
                "that app takes no messages on that computer"
            );
            assert_eq!(send["error"], "that app takes no files on that computer");
            assert!(!inbox.join("letter").exists());
        } else {
            assert_eq!(
                message,
                serde_json::json!({"ok":true,"reply":"seen","exit":0})
            );
            assert_eq!(send["ok"], true);
            assert_eq!(fs::read(inbox.join("letter")).unwrap(), b"hello");
        }
        assert!(request(&source.socket(), &Request::Hello {}).unwrap().ok);
        worker.join().unwrap();
    }
}

#[test]
fn later_personal_memberships_are_isolated_and_restart_and_leave() {
    fn founder(fixture: &Fixture, host: &str, name: &str) -> (Server, String) {
        let mut server = Server::bind(&fixture.socket(), &fixture.db(), host.into())
            .unwrap()
            .with_link_dir(fixture.0.join("link"))
            .with_fleet_db(fixture.0.join("fleet.db"))
            .with_link_port(0);
        server
            .apply(Request::LinkAddressAdd {
                address: "127.0.0.1".into(),
            })
            .unwrap();
        let id = server
            .apply(Request::FleetInit { name: name.into() })
            .unwrap()
            .fleet
            .unwrap()
            .id;
        (server, id)
    }
    fn code(server: &mut Server) -> String {
        let key = radio_link::key::load_or_create(server.link_dir.as_deref().unwrap()).unwrap();
        let hints = radio_link::code::Hints {
            direct: server.link.as_ref().unwrap().addrs(),
        };
        server
            .fleet_db()
            .unwrap()
            .create_code(&key, None, None, hints, now().unwrap())
            .unwrap()
            .0
            .encode()
    }
    let first_fixture = Fixture::new();
    let second_fixture = Fixture::new();
    let shared_fixture = Fixture::new();
    let (mut first, first_id) = founder(&first_fixture, "birch", "garden");
    let (mut second, second_id) = founder(&second_fixture, "cedar", "orchard");
    for server in [&mut first, &mut second] {
        register_notes(server);
        server
            .apply(Request::Resign {
                app: "notes".into(),
                section: None,
                roles: None,
            })
            .unwrap();
    }
    let mut shared = Server::bind(&shared_fixture.socket(), &shared_fixture.db(), "elm".into())
        .unwrap()
        .with_link_dir(shared_fixture.0.join("link"))
        .with_fleet_db(shared_fixture.0.join("fleet.db"))
        .with_link_port(direct_test_port());
    shared
        .apply(Request::LinkAddressAdd {
            address: "127.0.0.1".into(),
        })
        .unwrap();
    shared
        .apply(Request::NetworkJoin {
            code: code(&mut first),
            shared: true,
            port: None,
            name: None,
        })
        .unwrap();
    let first_key = shared.link.as_ref().unwrap().id();
    let first_addrs = shared.link.as_ref().unwrap().addrs();
    let mut port = direct_test_port();
    while port == shared.link_port || port == radio_link::endpoint::PORT {
        port = direct_test_port();
    }
    let answer = shared
        .apply(Request::NetworkJoin {
            code: code(&mut second),
            shared: true,
            port: Some(port),
            name: None,
        })
        .unwrap();
    let info = answer.network.unwrap();
    let record = second.fleet_db().unwrap().fleet().unwrap().unwrap();
    assert_eq!(info.id, second_id);
    assert_eq!(info.name, record.body.name);
    assert_eq!(info.scope, "personal");
    assert_eq!(info.state, "member");
    assert!(!info.work_together);
    assert_eq!(info.direct_port, Some(port));
    assert_eq!(info.version, Some(record.body.version));
    assert_eq!(info.founder, Some(record.body.founder));
    let rows = shared.apply(Request::NetworkList {}).unwrap();
    assert_eq!(rows.shared, Some(true));
    let listed = rows.networks.unwrap();
    assert_eq!(
        listed.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        vec![first_id.as_str(), second_id.as_str()]
    );
    assert_eq!(listed[1], info);
    let second_key = shared
        .network_links_for_test()
        .later_node(&second_id)
        .unwrap()
        .id();
    assert_ne!(first_key, second_key);
    let second_record = second
        .fleet_db()
        .unwrap()
        .computer(&second_key.to_string())
        .unwrap();
    assert!(!second_record.addrs.is_empty());
    assert!(second_record.addrs.iter().all(|addr| addr.port() == port));
    let first_founder = first.link.as_ref().unwrap().id();
    let second_founder = second.link.as_ref().unwrap().id();
    assert!(
        shared
            .fleet_db()
            .unwrap()
            .computer_record(&first_founder)
            .unwrap()
            .is_some()
    );
    assert!(
        shared
            .network_store(&second_id)
            .unwrap()
            .computer_record(&first_founder)
            .unwrap()
            .is_none()
    );
    assert!(
        shared
            .network_store(&second_id)
            .unwrap()
            .computer_record(&second_founder)
            .unwrap()
            .is_some()
    );
    assert!(
        shared
            .fleet_db()
            .unwrap()
            .computer_record(&second_founder)
            .unwrap()
            .is_none()
    );
    for key in [first_founder, first_key] {
        assert!(
            shared
                .network_store(&second_id)
                .unwrap()
                .computer(&key.to_string())
                .is_err()
        );
    }
    for key in [second_founder, second_key] {
        assert!(
            shared
                .fleet_db()
                .unwrap()
                .computer(&key.to_string())
                .is_err()
        );
    }
    assert!(
        first
            .fleet_db()
            .unwrap()
            .computer(&second_key.to_string())
            .is_err()
    );
    assert!(
        first
            .fleet_db()
            .unwrap()
            .computer_record(&second_key)
            .unwrap()
            .is_none()
    );
    // The hostile peer uses B's authenticated key with a permissive local gate,
    // so only the receiving A endpoint can refuse this connection.
    struct Hostile(radio_link::EndpointId);
    impl radio_link::admit::Admission for Hostile {
        fn standing(&self, key: &radio_link::EndpointId) -> radio_link::admit::Standing {
            if *key == self.0 {
                radio_link::admit::Standing::Accepted
            } else {
                radio_link::admit::Standing::Refused
            }
        }
        fn join_open(&self) -> bool {
            false
        }
        fn fleet(&self) -> Option<String> {
            None
        }
    }
    let hostile_key = radio_link::key::load_or_create(second.link_dir.as_deref().unwrap()).unwrap();
    let outsider = second.link.as_ref().unwrap();
    let target = shared.link.as_ref().unwrap().link().endpoint().addr();
    outsider
        .probe(async {
            let raw = radio_link::endpoint::bind(
                hostile_key,
                &["127.0.0.1:0".parse().unwrap()],
                Arc::new(radio_link::admit::Gate::new(
                    Arc::new(Hostile(first_key)),
                    radio_link::admit::Limits::default(),
                )),
            )
            .await
            .unwrap();
            match raw.connect(target, radio_link::endpoint::ALPN).await {
                Ok(connection) => {
                    let reason = connection.closed().await;
                    assert_eq!(reason.to_string(), "closed by peer: 1");
                }
                Err(error) => assert!(error.to_string().contains("closed by peer: 1"), "{error}"),
            }
            raw.close().await;
            let (id, addrs) = {
                let links = shared.network_links_for_test();
                let node = links.later_node(&second_id).unwrap();
                (node.id(), node.addrs())
            };
            let peer = outsider.link().dial(id, &addrs).await.unwrap();
            assert_eq!(peer.fetch(&first_founder).await, Err("no such record"));
        })
        .unwrap();
    // Mirror the hostile connection with A's key against the receiving B gate.
    let hostile_key = radio_link::key::load_or_create(first.link_dir.as_deref().unwrap()).unwrap();
    let outsider = first.link.as_ref().unwrap();
    let target = {
        let links = shared.network_links_for_test();
        links
            .later_node(&second_id)
            .unwrap()
            .link()
            .endpoint()
            .addr()
    };
    outsider
        .probe(async {
            let raw = radio_link::endpoint::bind(
                hostile_key,
                &["127.0.0.1:0".parse().unwrap()],
                Arc::new(radio_link::admit::Gate::new(
                    Arc::new(Hostile(second_key)),
                    radio_link::admit::Limits::default(),
                )),
            )
            .await
            .unwrap();
            match raw.connect(target, radio_link::endpoint::ALPN).await {
                Ok(connection) => {
                    let reason = connection.closed().await;
                    assert_eq!(reason.to_string(), "closed by peer: 1");
                }
                Err(error) => assert!(error.to_string().contains("closed by peer: 1"), "{error}"),
            }
            raw.close().await;
            assert!(
                outsider
                    .link()
                    .dial(second_key, &second_record.addrs)
                    .await
                    .is_err()
            );
            let peer = outsider.link().dial(first_key, &first_addrs).await.unwrap();
            assert_eq!(peer.fetch(&second_founder).await, Err("no such record"));
        })
        .unwrap();
    let index = shared_fixture.0.join("fleet.db");
    let store = radio_link::fleet_db::network_store_path(&index, &second_id).unwrap();
    let member_key = shared_fixture
        .0
        .join("link/networks")
        .join(format!("{second_id}.key"));
    drop(shared);
    let mut shared = Server::bind(&shared_fixture.socket(), &shared_fixture.db(), "elm".into())
        .unwrap()
        .with_link_dir(shared_fixture.0.join("link"))
        .with_fleet_db(index)
        .with_link_port(first_addrs[0].port())
        .start_link_now();
    assert_eq!(shared.link.as_ref().unwrap().id(), first_key);
    assert!(shared.link.as_ref().unwrap().running());
    assert_eq!(
        shared
            .network_links_for_test()
            .later_node(&second_id)
            .unwrap()
            .id(),
        second_key
    );
    for value in [
        serde_json::json!({"v":1,"op":"network_code_list","network":second_id}),
        serde_json::json!({"v":1,"op":"network_computer_list","network":second_id}),
    ] {
        assert_eq!(shared.dispatch(value).unwrap_err(), "no such network");
    }
    assert_eq!(
        shared
            .apply(Request::NetworkForget {
                network: second_id.clone()
            })
            .unwrap_err(),
        "the personal network is never forgotten; leave it instead"
    );
    let left = shared
        .apply(Request::NetworkLeave {
            network: second_id.clone(),
        })
        .unwrap();
    assert!(left.delivered.is_some());
    assert!(
        shared
            .network_links_for_test()
            .later_node(&second_id)
            .is_none()
    );
    assert!(
        shared
            .fleet_db()
            .unwrap()
            .later_personals()
            .unwrap()
            .is_empty()
    );
    assert!(!store.exists());
    assert!(!store.with_file_name(format!("{second_id}.db-wal")).exists());
    assert!(!store.with_file_name(format!("{second_id}.db-shm")).exists());
    assert!(!member_key.exists());
    assert!(shared.link.as_ref().unwrap().running());
    assert_eq!(shared.link.as_ref().unwrap().id(), first_key);
    assert_eq!(
        shared.fleet_db().unwrap().fleet().unwrap().unwrap().body.id,
        first_id
    );
    let remaining = shared
        .apply(Request::NetworkList {})
        .unwrap()
        .networks
        .unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, first_id);
}

#[test]
fn a_network_code_join_checks_the_mark_after_the_relay_gate() {
    let source = NetworkJoinFixture::new();
    let code = source.code.encode();
    let shared = |server: &mut Server| {
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_list"}))
            .unwrap()
            .shared
    };

    // In no network, a shared ask marks the computer, even while it waits.
    let fixture = Fixture::new();
    let mut joiner = source.joiner(&fixture);
    let answer = joiner
        .dispatch(serde_json::json!({"v":1,"op":"network_join","code":code,"shared":true}))
        .unwrap();
    assert_eq!(answer.waiting, Some(true));
    assert_eq!(shared(&mut joiner), Some(true));

    // With a membership, the ask must match the mark.
    let fixture = Fixture::new();
    let mut joiner = source.joiner(&fixture);
    joiner
        .apply(Request::FleetInit {
            name: "garden".into(),
        })
        .unwrap();
    assert_eq!(
        joiner
            .dispatch(serde_json::json!({"v":1,"op":"network_join","code":code,"shared":true}))
            .unwrap_err(),
        "this computer is not shared; --shared needs a computer in no network"
    );
    joiner
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    assert_eq!(
        joiner
            .dispatch(serde_json::json!({"v":1,"op":"network_join","code":code}))
            .unwrap_err(),
        "this computer is shared; join with --shared"
    );
}

#[test]
fn reading_the_shared_mark_never_makes_fleet_db_and_fails_closed() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let index = fixture.0.join("fleet.db");
    assert!(!index.exists());
    server.apply(post_to_own_room(&server)).unwrap();
    assert!(!index.exists(), "a post made fleet.db");

    fs::write(&index, b"not a database").unwrap();
    assert!(server.apply(post_to_own_room(&server)).is_err());
}

fn post_to_own_room(server: &Server) -> Request {
    Request::Post {
        network: None,
        networks: false,
        room: server.host.clone(),
        author: Member {
            kind: "human".into(),
            name: "sam".into(),
        },
        body: "hello".into(),
        drafted_from: None,
        leak_check: None,
    }
}

#[test]
fn relay_weight_changes_rebind_but_unchanged_weights_keep_the_node() {
    let (_fixture, mut server, network) = running_network_fixture();
    let endpoint = server
        .network_links_for_test()
        .node_for_test(&network)
        .unwrap()
        .link()
        .endpoint()
        .clone();
    server.dispatch(serde_json::json!({"v":1,"op":"network_relay_weight","network":network,"url":"https://relay.example/","weight":7})).unwrap();
    wait_for_record_push(|| endpoint.is_closed());
    assert_eq!(
        server.network_links_for_test().running_for_test(),
        vec![(
            network.clone(),
            vec!["https://relay.example/".into()],
            vec![7]
        )]
    );
    assert!(
        endpoint.is_closed(),
        "a changed weight must close the old endpoint"
    );
    let endpoint = server
        .network_links_for_test()
        .node_for_test(&network)
        .unwrap()
        .link()
        .endpoint()
        .clone();
    server.dispatch(serde_json::json!({"v":1,"op":"network_relay_weight","network":network,"url":"https://relay.example/","weight":7})).unwrap();
    assert!(
        !endpoint.is_closed(),
        "an unchanged weight must keep the endpoint"
    );
    assert_eq!(
        server.network_links_for_test().running_for_test(),
        vec![(
            network.clone(),
            vec!["https://relay.example/".into()],
            vec![7]
        )]
    );
    server.dispatch(serde_json::json!({"v":1,"op":"network_relay_weight","network":network,"url":"https://relay.example/","weight":1})).unwrap();
    wait_for_record_push(|| endpoint.is_closed());
    assert!(endpoint.is_closed());
    assert_eq!(
        server.network_links_for_test().running_for_test(),
        vec![(network, vec!["https://relay.example/".into()], vec![])]
    );
}

// Cargo names the package under test in the environment, and a dependency's build script watches
// those names. Without them this build matches one made outside the tests, and compiles nothing again.
fn record_test_relay_build() -> std::process::Command {
    let mut build = std::process::Command::new(env!("CARGO"));
    build
        .args([
            "build",
            "-j",
            "2",
            "--locked",
            "-p",
            "radio-relay",
            "--message-format=json",
        ])
        .current_dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."));
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        if text.starts_with("CARGO_PKG_") || text.starts_with("CARGO_MANIFEST_") {
            build.env_remove(&name);
        }
    }
    build
}

#[test]
fn the_relay_build_leaves_out_the_package_under_test() {
    let build = record_test_relay_build();
    for name in [
        "CARGO_MANIFEST_DIR",
        "CARGO_PKG_NAME",
        "CARGO_PKG_VERSION_MAJOR",
    ] {
        assert!(std::env::var_os(name).is_some(), "cargo sets {name}");
        assert!(
            build
                .get_envs()
                .any(|(removed, value)| removed == name && value.is_none()),
            "{name} reaches the relay build"
        );
    }
}

// Build the standalone relay once; the daemon itself never enables the server feature.
fn record_test_relay_binary() -> &'static PathBuf {
    static BINARY: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BINARY.get_or_init(|| {
        let build_dir = Fixture::new();
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&build_dir.0)
            .unwrap();
        let stdout_path = build_dir.0.join("build.stdout");
        let stderr_path = build_dir.0.join("build.stderr");
        let mut child = record_test_relay_build()
            .stdout(fs::File::create(&stdout_path).unwrap())
            .stderr(fs::File::create(&stderr_path).unwrap())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(600);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the relay build did not finish within 600 seconds");
            }
            thread::sleep(Duration::from_millis(20));
        };
        let output = std::process::Output {
            status,
            stdout: fs::read(stdout_path).unwrap(),
            stderr: fs::read(stderr_path).unwrap(),
        };
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .filter_map(|line| {
                let value: serde_json::Value = serde_json::from_str(line).ok()?;
                (value["target"]["name"] == "radio-relay")
                    .then(|| value["executable"].as_str().map(PathBuf::from))
                    .flatten()
            })
            .next_back()
            .expect("the relay binary was built")
    })
}

struct RecordTestRelay(std::process::Child);

impl RecordTestRelay {
    fn start(folder: &std::path::Path, address: SocketAddr) -> Option<Self> {
        let stderr_path = folder.with_file_name(format!("relay-{}.stderr", address.port()));
        let mut child = Self(
            std::process::Command::new(record_test_relay_binary())
                .args(["serve", "--state"])
                .arg(folder)
                .args(["--http", &address.to_string()])
                .stdout(std::process::Stdio::piped())
                .stderr(fs::File::create(&stderr_path).unwrap())
                .spawn()
                .unwrap(),
        );
        let stdout = child.0.stdout.take().unwrap();
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let reader = thread::spawn(move || {
            let line = BufReader::new(stdout).lines().next();
            let _ = sender.send(line);
        });
        let line = receiver
            .recv_timeout(Duration::from_secs(10))
            .expect("the relay did not start in ten seconds");
        reader.join().unwrap();
        let Some(line) = line else {
            child.0.wait().unwrap();
            let stderr = fs::read_to_string(&stderr_path).unwrap();
            assert!(stderr.contains("the relay could not start"), "{stderr}");
            return None;
        };
        let line = line.unwrap();
        assert!(line.ends_with(&address.to_string()), "{line}");
        Some(child)
    }
}

impl Drop for RecordTestRelay {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_test_relay_reports_a_taken_port() {
    let fixture = Fixture::new();
    let folder = fixture.0.join("test-relays");
    fs::create_dir_all(&folder).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    assert!(RecordTestRelay::start(&folder, listener.local_addr().unwrap()).is_none());
}

// The record names HTTPS relays; initial nodes use the loopback HTTP transports below.
// Reconciliation uses the stored URLs, so pushing after rebinding cannot reach the old nodes.
struct RecordPushFixture {
    founder: Server,
    member: Server,
    network: String,
    founder_key: radio_link::SecretKey,
    member_key: radio_link::SecretKey,
    transports: Vec<String>,
    weight_url: String,
    _founder_dir: Fixture,
    _member_dir: Fixture,
    _relays: Vec<RecordTestRelay>,
}

impl RecordPushFixture {
    fn new() -> Self {
        Self::with_relay_count(2)
    }

    fn with_relay_count(relay_count: usize) -> Self {
        // A released port can be taken before its relay binds, so rebuild the signed addresses.
        for _ in 0..5 {
            if let Some(fixture) = Self::try_with_relay_count(relay_count) {
                return fixture;
            }
        }
        panic!("the relays lost their ports five times");
    }

    fn try_with_relay_count(relay_count: usize) -> Option<Self> {
        use radio_link::{
            fleet_db::{FleetDb, Scope, network_store_path},
            membership::{self, NetworkJoinAnswer},
        };
        let (founder_dir, mut founder, network) = relay_fixture();
        founder.log = Log::open(&founder_dir.0.join("record.log")).unwrap();
        let member_dir = Fixture::new();
        let mut member = room_network_server(&member_dir);
        let (mut db, founder_key) = founder.network_store_and_key(&network).unwrap();
        record_test_relay_binary();
        let listeners: Vec<_> = (0..relay_count)
            .map(|_| std::net::TcpListener::bind("127.0.0.1:0").unwrap())
            .collect();
        let addresses: Vec<_> = listeners
            .iter()
            .map(|listener| listener.local_addr().unwrap())
            .collect();
        let transports: Vec<_> = addresses
            .iter()
            .map(|addr| format!("http://{addr}/"))
            .collect();
        let relays = transports
            .iter()
            .map(|url| url.replace("http://127.0.0.1:", "https://localhost:"))
            .collect::<Vec<_>>();
        // Choose a member whose home moves when the other relay gets weight 100.
        let member_key = (0..1000)
            .find_map(|_| {
                let key_path = member_dir
                    .0
                    .join("link/networks")
                    .join(format!("{network}.key"));
                let _ = fs::remove_file(key_path);
                let key = radio_link::key::create_network_key(&member_dir.0.join("link"), &network)
                    .unwrap();
                if relay_count == 1 {
                    return Some((key, 0));
                }
                let before =
                    radio_link::home_relay::home_relays_of(&key.public(), &relays, &[]).unwrap();
                let other = usize::from(before.home == relays[0]);
                let mut weights = vec![1, 1];
                weights[other] = 100;
                let after =
                    radio_link::home_relay::home_relays_of(&key.public(), &relays, &weights)
                        .unwrap();
                (before.home != after.home).then_some((key, other))
            })
            .expect("a member whose home moves");
        let (member_key, changed_index) = member_key;
        let weight_url = relays[changed_index].clone();
        let record = db
            .relay_record(&founder_key, relays.clone(), vec![])
            .unwrap();
        db.store_record(&record).unwrap();
        let time = now().unwrap();
        let (code, _) = db
            .create_network_code(&founder_key, None, None, None, time)
            .unwrap();
        let consent = membership::consent(
            &member_key,
            &network,
            &founder_key.public().to_string(),
            "orchard",
            &[],
        );
        db.admit_network(
            &founder_key,
            &code,
            &member_key.public(),
            "orchard",
            &[],
            &consent,
            time,
        )
        .unwrap();
        db.admit_accept(&founder_key, &waiting_computer(&db), time)
            .unwrap();
        let NetworkJoinAnswer::Admitted { view } = db
            .admit_network(
                &founder_key,
                &code,
                &member_key.public(),
                "orchard",
                &[],
                &consent,
                time,
            )
            .unwrap()
        else {
            panic!("member was not admitted")
        };
        member
            .fleet_db()
            .unwrap()
            .add_network(&network, "orchard", Scope::Internal)
            .unwrap();
        let member_path = network_store_path(&member_dir.0.join("fleet.db"), &network).unwrap();
        FleetDb::open(&member_path)
            .unwrap()
            .joined_network(&member_key.public(), &code, &view, time)
            .unwrap();
        let relay_folder = founder_dir.0.join("test-relays");
        fs::create_dir_all(&relay_folder).unwrap();
        fs::set_permissions(&relay_folder, fs::Permissions::from_mode(0o700)).unwrap();
        let registry_path = relay_folder.join(format!("{network}.json"));
        fs::write(&registry_path, serde_json::to_vec(&serde_json::json!({"members":[founder_key.public().to_string(), member_key.public().to_string()]})).unwrap()).unwrap();
        fs::set_permissions(registry_path, fs::Permissions::from_mode(0o600)).unwrap();
        drop(listeners);
        let relays_processes = addresses
            .into_iter()
            .map(|address| RecordTestRelay::start(&relay_folder, address))
            .collect::<Option<Vec<_>>>()?;
        drop(db);
        start_test_link(&mut founder, &network, founder_key.clone(), &transports);
        start_test_link(&mut member, &network, member_key.clone(), &transports);
        Some(Self {
            founder,
            member,
            network,
            founder_key,
            member_key,
            transports,
            weight_url,
            _founder_dir: founder_dir,
            _member_dir: member_dir,
            _relays: relays_processes,
        })
    }

    #[track_caller]
    fn wait_for(&self, check: impl Fn() -> bool) {
        wait_for_record_push(check);
    }

    fn stop_founder_link(&mut self) {
        self.founder
            .network_links
            .lock()
            .unwrap()
            .stop_one(&self.network, &self.founder.log);
    }

    fn start_founder_link(&mut self) {
        start_test_link(
            &mut self.founder,
            &self.network,
            self.founder_key.clone(),
            &self.transports,
        );
    }
}

/// Starts `server`'s link in `network` through the test relays at `transports`.
fn start_test_link(
    server: &mut Server,
    network: &str,
    key: radio_link::SecretKey,
    transports: &[String],
) {
    use radio_link::fleet_db::{FleetDb, network_store_path};
    let sync = server.network_sync().unwrap();
    let path = network_store_path(&sync.index_path, network).unwrap();
    let together = Arc::new(radio_link::link::Together::new(network.into(), true));
    let store = FleetDb::open_existing(&path).unwrap();
    let relays = store.fleet().unwrap().unwrap().body.relays;
    let link = sync
        .start(
            network,
            key,
            radio_link::endpoint::NetworkRelays::new(transports, &[]).unwrap(),
            None,
            store,
            together.clone(),
        )
        .unwrap();
    server.network_links.lock().unwrap().insert_for_test(
        network.into(),
        link,
        relays,
        vec![],
        together,
    );
}

/// Posts to the home, and again when the dial used up its whole time, as the outbox does: a busy
/// disk can hold a link that long. A dial that fails sooner is a fault, and is returned.
fn post_to_home(
    pusher: &radio_link::node::RoomPusher,
    home: radio_link::EndpointId,
    post: &radio_link::wire::RoomPost,
) -> Result<u64, &'static str> {
    let dial = radio_link::admit::Limits::default().dial;
    for _ in 0..4 {
        let started = Instant::now();
        let answer = pusher.post(home, post);
        if answer != Err("the computer could not be reached") || started.elapsed() < dial {
            return answer;
        }
    }
    pusher.post(home, post)
}

impl Drop for RecordPushFixture {
    fn drop(&mut self) {
        self.founder
            .network_links
            .lock()
            .unwrap()
            .stop_one(&self.network, &self.founder.log);
        self.member
            .network_links
            .lock()
            .unwrap()
            .stop_one(&self.network, &self.member.log);
    }
}

#[test]
fn pushed_weight_changes_rebind_the_members_network_link() {
    let mut fixture = RecordPushFixture::new();
    let (db, _) = fixture
        .member
        .network_store_and_key(&fixture.network)
        .unwrap();
    let before = db.fleet().unwrap().unwrap();
    drop(db);
    fixture.founder.dispatch(serde_json::json!({"v":1,"op":"network_relay_weight","network":fixture.network,"url":fixture.weight_url,"weight":100})).unwrap();
    let (db, _) = fixture
        .founder
        .network_store_and_key(&fixture.network)
        .unwrap();
    let after = db.fleet().unwrap().unwrap();
    drop(db);
    assert_ne!(
        radio_link::home_relay::home_relays(&fixture.member_key.public(), &before.body)
            .unwrap()
            .home,
        radio_link::home_relay::home_relays(&fixture.member_key.public(), &after.body)
            .unwrap()
            .home
    );
    fixture.wait_for(|| {
        fixture.member.network_links_for_test().running_for_test()
            == vec![(
                fixture.network.clone(),
                after.body.relays.clone(),
                after.body.relay_weights.clone(),
            )]
    });
    fixture.wait_for(|| {
        fs::read_to_string(fixture._founder_dir.0.join("record.log"))
            .unwrap()
            .lines()
            .any(|line| line.contains("record_push") && line.contains("delivered=1"))
    });
}

#[test]
fn pushed_admitter_changes_reach_the_members_store() {
    let mut fixture = RecordPushFixture::new();
    fixture.founder.dispatch(serde_json::json!({"v":1,"op":"network_admitter_add","network":fixture.network,"computer":fixture.member_key.public().to_string()})).unwrap();
    fixture.wait_for(|| {
        let (db, _) = fixture
            .member
            .network_store_and_key(&fixture.network)
            .unwrap();
        db.fleet()
            .unwrap()
            .unwrap()
            .body
            .admitters
            .contains(&fixture.member_key.public().to_string())
    });
}

#[test]
fn pushed_moderator_changes_reach_the_members_store() {
    let mut fixture = RecordPushFixture::new();
    let computer = fixture.member_key.public().to_string();
    for (op, expected) in [
        ("network_moderator_add", vec![computer.clone()]),
        ("network_moderator_remove", vec![]),
    ] {
        let request =
            serde_json::json!({"v":1,"op":op,"network":fixture.network,"computer":computer});
        assert!(fixture.founder.dispatch(request).unwrap().ok);
        fixture.wait_for(|| {
            let (db, _) = fixture
                .member
                .network_store_and_key(&fixture.network)
                .unwrap();
            db.fleet().unwrap().unwrap().body.moderators == expected
        });
        // Named a moderator or not, the member is not the founder and names nobody.
        let other = radio_link::SecretKey::generate().public().to_string();
        let request = serde_json::json!({"v":1,"op":"network_moderator_add","network":fixture.network,"computer":other});
        assert_eq!(
            fixture.member.dispatch(request).unwrap_err(),
            "only the founder changes the network's record"
        );
    }
}

#[test]
fn network_computer_list_reports_stored_and_live_last_seen() {
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let member_id: radio_link::EndpointId = fixture.member_key.public();
    // The member's ask for a newer record connects too, but closes as soon as it is answered.
    // Only a connection the founder keeps is still up when the list is read.
    fixture
        .founder
        .network_links_for_test()
        .node_for_test(&fixture.network)
        .unwrap()
        .link()
        .keep("test", vec![member_id]);
    fixture.wait_for(|| {
        fixture
            .founder
            .network_links_for_test()
            .node_for_test(&fixture.network)
            .is_some_and(|node| {
                node.link()
                    .kept("test")
                    .iter()
                    .any(|peer| peer.state == radio_link::KeptState::Connected)
            })
    });
    let other_id = radio_link::SecretKey::generate().public().to_string();
    {
        let conn = rusqlite::Connection::open(
            fixture
                .founder
                .network_store_file(&fixture.network)
                .unwrap(),
        )
        .unwrap();
        conn.execute("INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added) VALUES (?1, 'birch', 'accepted', NULL, 0, '[]', 0)", [&other_id]).unwrap();
        conn.execute("UPDATE computers SET last_seen = 123", [])
            .unwrap();
    }
    let current = now().unwrap() as u64;
    let response = fixture
        .founder
        .dispatch(serde_json::json!({"v":1,"op":"network_computer_list","network":fixture.network}))
        .unwrap();
    assert!(response.ok);
    let computers = response.computers.unwrap();
    let member = computers
        .iter()
        .find(|row| row.id == member_id.to_string())
        .unwrap();
    assert!((current - 2..=current + 2).contains(&member.last_seen.unwrap()));
    assert!(computers.iter().any(|row| row.id == other_id));
    for row in computers
        .iter()
        .filter(|row| row.id != member_id.to_string())
    {
        assert_eq!(row.last_seen, Some(123));
    }
}

#[test]
fn record_changes_without_a_running_link_do_not_log_a_push() {
    let (fixture, mut server, network) = relay_fixture();
    server.log = Log::open(&fixture.0.join("record.log")).unwrap();
    let key = radio_link::SecretKey::generate().public().to_string();
    assert!(server.dispatch(serde_json::json!({"v":1,"op":"network_admitter_add","network":network,"computer":key})).unwrap().ok);
    assert!(
        !fs::read_to_string(fixture.0.join("record.log"))
            .unwrap()
            .contains("record_push")
    );
}

#[test]
fn the_network_record_hook_does_not_keep_links_alive() {
    let fixture = Fixture::new();
    let links = Arc::new(Mutex::new(network_links::NetworkLinks::default()));
    let weak = Arc::downgrade(&links);
    let config = network_links::NetworkSync {
        links,
        link_dir: fixture.0.join("link"),
        index_path: fixture.0.join("fleet.db"),
        host: "garden".into(),
        sha: "a".repeat(64),
        log: Log::none(),
        handlers: Arc::new(radio_link::handler::NoHandlers),
        deliveries: Arc::new(Mutex::new(
            radio_link::fleet_db::FleetDb::open(&fixture.0.join("fleet.db")).unwrap(),
        )),
        clients: None,
        shared: Arc::default(),
        rooms: None,
        changes: Arc::default(),
    };
    let hook = config.record_hook();
    hook();
    drop(config);
    assert!(weak.upgrade().is_none());
    hook();
}

#[test]
fn pushed_relay_removal_reaches_the_members_store() {
    let mut fixture = RecordPushFixture::new();
    assert!(fixture.founder.dispatch(serde_json::json!({"v":1,"op":"network_relay_remove","network":fixture.network,"url":fixture.weight_url})).unwrap().ok);
    fixture.wait_for(|| {
        let (db, _) = fixture
            .member
            .network_store_and_key(&fixture.network)
            .unwrap();
        db.fleet().unwrap().unwrap().body.relays.len() == 1
    });
    fixture.wait_for(|| {
        fs::read_to_string(fixture._founder_dir.0.join("record.log"))
            .unwrap()
            .lines()
            .any(|line| line.contains("record_push") && line.contains("delivered=1"))
    });
}

#[test]
fn pushed_admitter_removal_reaches_the_members_store() {
    let mut fixture = RecordPushFixture::new();
    let computer = fixture.member_key.public().to_string();
    assert!(fixture.founder.dispatch(serde_json::json!({"v":1,"op":"network_admitter_add","network":fixture.network,"computer":computer})).unwrap().ok);
    fixture.wait_for(|| {
        let (db, _) = fixture
            .member
            .network_store_and_key(&fixture.network)
            .unwrap();
        db.fleet()
            .unwrap()
            .unwrap()
            .body
            .admitters
            .contains(&computer)
    });
    assert!(fixture.founder.dispatch(serde_json::json!({"v":1,"op":"network_admitter_remove","network":fixture.network,"computer":computer})).unwrap().ok);
    fixture.wait_for(|| {
        let (db, _) = fixture
            .member
            .network_store_and_key(&fixture.network)
            .unwrap();
        !db.fleet()
            .unwrap()
            .unwrap()
            .body
            .admitters
            .contains(&computer)
    });
}

#[test]
fn the_last_relay_removal_is_not_pushed() {
    let mut fixture = RecordPushFixture::with_relay_count(1);
    assert!(fixture.founder.dispatch(serde_json::json!({"v":1,"op":"network_relay_remove","network":fixture.network,"url":fixture.weight_url})).unwrap().ok);
    let (db, _) = fixture
        .founder
        .network_store_and_key(&fixture.network)
        .unwrap();
    assert!(db.fleet().unwrap().unwrap().body.relays.is_empty());
    // A rejected push would log synchronously; an accepted push logs before releasing its count.
    // The member's stored record proves nothing here: the member asks for a newer one as its own
    // link starts, and an answer after the removal brings the new record without a push.
    fixture.wait_for(|| {
        !fixture
            .founder
            .network_links_for_test()
            .pushing_for_test(&fixture.network)
    });
    assert!(
        !fs::read_to_string(fixture._founder_dir.0.join("record.log"))
            .unwrap()
            .contains("record_push")
    );
}

#[test]
fn a_pushing_network_defers_rebinding_until_the_push_ends() {
    let (_fixture, mut server, network) = running_network_fixture();
    server
        .network_links_for_test()
        .set_pushing_for_test(&network, 1);
    let (mut db, key) = server.network_store_and_key(&network).unwrap();
    let record = db
        .relay_record(&key, vec!["https://relay.example/".into()], vec![7])
        .unwrap();
    db.store_record(&record).unwrap();
    drop(db);
    server.sync_network_links();
    assert_eq!(
        server.network_links_for_test().running_for_test(),
        vec![(
            network.clone(),
            vec!["https://relay.example/".into()],
            vec![]
        )]
    );
    server
        .network_links_for_test()
        .set_pushing_for_test(&network, 0);
    server.sync_network_links();
    assert_eq!(
        server.network_links_for_test().running_for_test(),
        vec![(network, vec!["https://relay.example/".into()], vec![7])]
    );
}

fn wait_until_no_push(server: &Server, network: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while server.network_links_for_test().pushing_for_test(network) {
        assert!(std::time::Instant::now() < deadline, "the push did not end");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn changes_during_a_push_fold_into_one_push_of_the_newest_record() {
    let (fixture, mut server, network) = running_network_fixture();
    wait_until_no_push(&server, &network);
    let log_path = fixture.0.join("push.log");
    server.log = Log::open(&log_path).unwrap();
    let sync = server.network_sync().unwrap();
    server
        .network_links_for_test()
        .set_pushing_for_test(&network, 1);
    let (mut db, key) = server.network_store_and_key(&network).unwrap();
    let mut versions = Vec::new();
    for weight in [3, 5] {
        let record = db
            .relay_record(&key, vec!["https://relay.example/".into()], vec![weight])
            .unwrap();
        db.store_record(&record).unwrap();
        versions.push(record.body.version);
        network_links::start_network_push(&sync, &network, &record);
    }
    drop(db);
    assert_eq!(
        server
            .network_links_for_test()
            .push_count_for_test(&network),
        1,
        "a change started a second push while one was in flight"
    );
    network_links::finish_network_push(&sync, &network);
    wait_until_no_push(&server, &network);
    let log = fs::read_to_string(&log_path).unwrap();
    let pushes: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("record_push"))
        .collect();
    assert_eq!(pushes.len(), 1, "one owed push, got: {log}");
    assert!(
        pushes[0].contains(&format!(" version={} ", versions[1])),
        "the owed push must carry the newest stored record: {log}"
    );
    let rebound = vec![(network, vec!["https://relay.example/".into()], vec![5])];
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while server.network_links_for_test().running_for_test() != rebound {
        assert!(
            std::time::Instant::now() < deadline,
            "the founder rebinds once the owed push ends"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn an_owed_push_whose_store_cannot_be_read_releases_the_network() {
    let (fixture, mut server, network) = running_network_fixture();
    wait_until_no_push(&server, &network);
    let log_path = fixture.0.join("push.log");
    server.log = Log::open(&log_path).unwrap();
    let mut sync = server.network_sync().unwrap();
    server
        .network_links_for_test()
        .set_pushing_for_test(&network, 1);
    let (mut db, key) = server.network_store_and_key(&network).unwrap();
    let record = db
        .relay_record(&key, vec!["https://relay.example/".into()], vec![3])
        .unwrap();
    db.store_record(&record).unwrap();
    drop(db);
    network_links::start_network_push(&sync, &network, &record);
    sync.index_path = fixture.0.join("gone").join("fleet.db");
    network_links::finish_network_push(&sync, &network);
    assert_eq!(
        server
            .network_links_for_test()
            .push_count_for_test(&network),
        0
    );
    let log = fs::read_to_string(&log_path).unwrap();
    assert!(
        log.lines()
            .any(|line| line.contains("record_push") && line.contains("error=")),
        "{log}"
    );
}

#[test]
fn a_push_that_ends_with_nothing_owed_starts_no_other() {
    let (fixture, mut server, network) = running_network_fixture();
    wait_until_no_push(&server, &network);
    let log_path = fixture.0.join("push.log");
    server.log = Log::open(&log_path).unwrap();
    let sync = server.network_sync().unwrap();
    server
        .network_links_for_test()
        .set_pushing_for_test(&network, 1);
    network_links::finish_network_push(&sync, &network);
    assert_eq!(
        server
            .network_links_for_test()
            .push_count_for_test(&network),
        0
    );
    assert!(
        !fs::read_to_string(&log_path)
            .unwrap()
            .contains("record_push")
    );
}

#[test]
fn the_network_record_hook_waits_and_coalesces() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    server.log = Log::open(&fixture.0.join("record.log")).unwrap();
    let mut sync = server.network_sync().unwrap();
    sync.index_path = fixture.0.join("missing.db");
    let hook = sync.record_hook();
    hook();
    hook();
    thread::sleep(Duration::from_millis(100));
    let read = || fs::read_to_string(fixture.0.join("record.log")).unwrap();
    assert!(
        !read().contains("sync_off"),
        "the hook must wait before rebinding"
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while !read().contains("sync_off") {
        assert!(Instant::now() < deadline, "the hook did not reconcile");
        thread::sleep(Duration::from_millis(20));
    }
    thread::sleep(Duration::from_millis(100));
    assert_eq!(
        read()
            .lines()
            .filter(|line| line.contains("sync_off"))
            .count(),
        1
    );
    hook();
    let deadline = Instant::now() + Duration::from_secs(5);
    while read()
        .lines()
        .filter(|line| line.contains("sync_off"))
        .count()
        < 2
    {
        assert!(
            Instant::now() < deadline,
            "the hook did not reconcile again"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        read()
            .lines()
            .filter(|line| line.contains("sync_off"))
            .count(),
        2
    );
}

#[track_caller]
fn wait_for_record_push(check: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !check() {
        assert!(
            Instant::now() < deadline,
            "the record change did not finish within 20 seconds"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

fn member_room_post() -> radio_link::wire::RoomPost {
    radio_link::wire::RoomPost {
        room: "garden".into(),
        id: "ab".repeat(16),
        author_kind: "human".into(),
        author: "wren".into(),
        body: "A message from another computer".into(),
        sent: (now().unwrap() * 1000.0) as u64,
        at: (now().unwrap() * 1000.0) as u64,
        quote: None,
    }
}

fn room_post_network(server: &mut Server) -> String {
    server
        .dispatch(serde_json::json!({"v":1,"op":"network_init","name":"home"}))
        .unwrap();
    server
        .fleet_db()
        .unwrap()
        .personal_network()
        .unwrap()
        .unwrap()
        .id
}

#[test]
fn member_room_post_is_visible_through_the_socket() {
    use radio_link::room::Incoming;
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = room_post_network(&mut server);
    written(
        &mut server,
        room_network_open("create_room", "garden", &network),
    )
    .unwrap();
    let home = server
        .room_home()
        .unwrap()
        .expect("a personal computer serves its room home");
    let post = member_room_post();
    let incoming = Incoming {
        from: radio_link::SecretKey::from_bytes(&[71; 32]).public(),
        from_name: "birch",
        network: &network,
        post: &post,
    };
    assert_eq!(
        home.post(&incoming),
        Ok(1),
        "the home numbers a member's post"
    );
    drop(server);
    let server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"));
    let worker = start(server, 1);
    let read: Request = serde_json::from_value(serde_json::json!({
        "op":"read","room":"garden","networks":true
    }))
    .unwrap();
    let answer = request(&fixture.socket(), &read).unwrap();
    worker.join().unwrap();
    assert!(answer.ok);
    let messages = answer.messages.unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].seq, 1);
    assert_eq!(messages[0].author_host, "birch");
    assert_eq!(messages[0].author.kind, "human");
    assert_eq!(messages[0].author.name, "wren");
    assert_eq!(messages[0].body, post.body);
    assert_eq!(messages[0].sent_at, post.sent as f64 / 1000.0);
    assert!(messages[0].delivered_at.is_some());
}

#[test]
fn member_room_posts_hide_other_rooms_and_networks() {
    use radio_link::{room::Incoming, wire::NO_ROOM};
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = room_post_network(&mut server);
    for (room, home, room_network) in [
        ("garden", "test-host", network.as_str()),
        ("local-room", "test-host", "local"),
        ("another-network", "test-host", &"ef".repeat(32)),
        ("another-home", "cedar", network.as_str()),
    ] {
        server
            .store
            .create_room(room, home, "Room", 1.0, room_network)
            .unwrap();
    }
    let home = server.room_home().unwrap().unwrap();
    let mut post = member_room_post();
    for (room, incoming_network) in [
        ("garden", "cd".repeat(32)),
        ("local-room", network.clone()),
        ("another-network", network.clone()),
        ("another-home", network.clone()),
        ("missing", network.clone()),
    ] {
        post.room = room.into();
        let incoming = Incoming {
            from: radio_link::SecretKey::from_bytes(&[71; 32]).public(),
            from_name: "birch",
            network: &incoming_network,
            post: &post,
        };
        assert_eq!(home.post(&incoming), Err(NO_ROOM), "{room}");
    }
    for room in ["garden", "local-room", "another-network", "another-home"] {
        assert!(
            server.store.since(room, 0, 500).unwrap().is_empty(),
            "{room}"
        );
    }
}

#[test]
fn shared_computers_never_open_a_room_home() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    let missing = fixture.0.join("unopened/rooms.db");
    server.rooms_db_path = missing.clone();
    assert!(server.room_home().unwrap().is_none());
    assert!(
        !missing.parent().unwrap().exists(),
        "a shared computer must not open a room store"
    );
}

#[test]
fn member_room_posts_require_current_personal_membership() {
    use radio_link::{room::Incoming, wire::NO_ROOM};
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let post = member_room_post();
    let mut incoming = Incoming {
        from: radio_link::SecretKey::from_bytes(&[71; 32]).public(),
        from_name: "birch",
        network: &"ab".repeat(32),
        post: &post,
    };
    let home = server.room_home().unwrap().unwrap();
    assert_eq!(
        home.post(&incoming),
        Err(NO_ROOM),
        "a missing personal membership is hidden"
    );
    let network = room_post_network(&mut server);
    incoming.network = &network;
    server
        .store
        .create_room("garden", "test-host", "Garden", 1.0, &network)
        .unwrap();
    let conn = rusqlite::Connection::open(fixture.0.join("fleet.db")).unwrap();
    conn.execute(
        "UPDATE networks SET state = 'left' WHERE id = ?1",
        [&network],
    )
    .unwrap();
    assert_eq!(
        home.post(&incoming),
        Err(NO_ROOM),
        "a left personal membership is hidden"
    );
    conn.execute(
        "UPDATE networks SET state = 'member' WHERE id = ?1",
        [&network],
    )
    .unwrap();
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    assert_eq!(
        home.post(&incoming),
        Err(NO_ROOM),
        "a computer marked shared serves no room home"
    );
    assert!(server.store.since("garden", 0, 500).unwrap().is_empty());
}

#[test]
fn member_room_posts_map_cleaning_and_store_failures() {
    use radio_link::{
        room::Incoming,
        wire::{BAD_POST, ROOM_STORE},
    };
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = room_post_network(&mut server);
    server
        .store
        .create_room("garden", "test-host", "Garden", 1.0, &network)
        .unwrap();
    let home = server.room_home().unwrap().unwrap();
    for (kind, author, body) in [
        ("human", "wren", " "),
        ("human", " ", "A message"),
        ("INVALID", "wren", "A message"),
    ] {
        let mut post = member_room_post();
        post.author_kind = kind.into();
        post.author = author.into();
        post.body = body.into();
        assert_eq!(
            home.post(&Incoming {
                from: radio_link::SecretKey::from_bytes(&[71; 32]).public(),
                from_name: "birch",
                network: &network,
                post: &post,
            }),
            Err(BAD_POST)
        );
    }
    assert!(server.store.since("garden", 0, 500).unwrap().is_empty());
    rusqlite::Connection::open(fixture.db())
        .unwrap()
        .execute_batch("DROP TABLE remote_posts")
        .unwrap();
    let post = member_room_post();
    assert_eq!(
        home.post(&Incoming {
            from: radio_link::SecretKey::from_bytes(&[71; 32]).public(),
            from_name: "birch",
            network: &network,
            post: &post,
        }),
        Err(ROOM_STORE)
    );
    assert!(server.store.since("garden", 0, 500).unwrap().is_empty());
}

#[test]
fn member_room_status_edits_map_refusals_and_answers() {
    use radio_link::{
        room::IncomingStatus,
        wire::{BAD_POST, NO_ROOM, ROOM_STORE, RoomStatusEdit},
    };
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = room_post_network(&mut server);
    server
        .store
        .create_room("garden", "test-host", "Garden", 1.0, &network)
        .unwrap();
    server
        .store
        .set_status(
            "garden",
            "taken",
            "Mine",
            "test-host",
            &radio_rooms::Author::member("helper", "cedar"),
            None,
            now().unwrap(),
        )
        .unwrap();
    let home = server.room_home().unwrap().unwrap();
    let from = radio_link::SecretKey::from_bytes(&[71; 32]).public();
    let mut next = 0;
    let mut edit = |room: &str, key: &str, line: Option<&str>, expires: Option<u64>| {
        next += 1;
        RoomStatusEdit {
            room: room.into(),
            id: format!("{next:032x}"),
            author_kind: "helper".into(),
            author: "wren".into(),
            key: key.into(),
            line: line.map(Into::into),
            expires,
            sent: (now().unwrap() * 1000.0) as u64,
            at: (now().unwrap() * 1000.0) as u64,
        }
    };
    let apply = |edit: RoomStatusEdit| {
        home.status(&IncomingStatus {
            from,
            from_name: "birch",
            network: &network,
            edit: &edit,
        })
    };
    let first = apply(edit("garden", "work", Some("Ready"), None));
    assert!(matches!(first, Ok(Some(_))), "{first:?}");
    assert_eq!(apply(edit("garden", "absent", None, None)), Ok(None));
    for refused in [
        edit("garden", "taken", Some("Changed"), None),
        edit("garden", "taken", None, None),
        edit("garden", "work", Some("Late"), Some(1)),
        edit("garden", "not a key", Some("Ready"), None),
    ] {
        assert_eq!(apply(refused), Err(BAD_POST), "a refusal for good");
    }
    assert_eq!(
        apply(edit("orchard", "work", Some("Ready"), None)),
        Err(NO_ROOM)
    );
    rusqlite::Connection::open(fixture.db())
        .unwrap()
        .execute_batch("DROP TABLE remote_edits")
        .unwrap();
    assert_eq!(
        apply(edit("garden", "work", Some("Again"), None)),
        Err(ROOM_STORE),
        "only a store fault is worth a retry"
    );
}

#[test]
fn member_room_post_reuse_maps_to_bad_post() {
    use radio_link::{room::Incoming, wire::BAD_POST};
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = room_post_network(&mut server);
    for room in ["garden", "orchard"] {
        server
            .store
            .create_room(room, "test-host", room, 1.0, &network)
            .unwrap();
    }
    let home = server.room_home().unwrap().unwrap();
    let mut post = member_room_post();
    let from = radio_link::SecretKey::from_bytes(&[71; 32]).public();
    assert_eq!(
        home.post(&Incoming {
            from,
            from_name: "birch",
            network: &network,
            post: &post
        }),
        Ok(1)
    );
    post.room = "orchard".into();
    assert_eq!(
        home.post(&Incoming {
            from,
            from_name: "birch",
            network: &network,
            post: &post
        }),
        Err(BAD_POST)
    );
}

#[test]
fn a_member_posts_to_the_real_home_over_a_real_link() {
    let target = Fixture::new();
    let mut receiver = Server::bind(&target.socket(), &target.db(), "birch".into())
        .unwrap()
        .with_link_dir(target.0.join("link"))
        .with_fleet_db(target.0.join("fleet.db"))
        .with_link_port(0);
    receiver
        .apply(Request::LinkAddressAdd {
            address: "127.0.0.1".into(),
        })
        .unwrap();
    receiver
        .apply(Request::FleetInit {
            name: "garden".into(),
        })
        .unwrap();
    let network = receiver
        .fleet_db()
        .unwrap()
        .personal_network()
        .unwrap()
        .unwrap()
        .id;
    written(
        &mut receiver,
        room_network_open("create_room", "garden", &network),
    )
    .unwrap();
    let key = radio_link::key::load_or_create(&target.0.join("link")).unwrap();
    let home_id = receiver.link.as_ref().unwrap().id();
    let home_addrs = receiver.link.as_ref().unwrap().addrs();
    let hints = radio_link::code::Hints {
        direct: home_addrs.clone(),
    };
    let code = receiver
        .fleet_db()
        .unwrap()
        .create_code(&key, None, None, hints, now().unwrap())
        .unwrap()
        .0;

    let sender = Fixture::new();
    let mut member = sender
        .bind()
        .with_link_dir(sender.0.join("link"))
        .with_fleet_db(sender.0.join("fleet.db"))
        .with_link_port(0);
    member
        .apply(Request::LinkAddressAdd {
            address: "127.0.0.1".into(),
        })
        .unwrap();
    member
        .apply(Request::Join {
            code: code.encode(),
        })
        .unwrap();
    let post = member_room_post();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let link = member.link.as_ref().unwrap().link();
    let (first, retry) = runtime.block_on(async {
        let peer = link.peer(home_id, &home_addrs).await.unwrap();
        let first = peer.send_room_post(&post).await;
        let retry = peer.send_room_post(&post).await;
        (first, retry)
    });
    assert_eq!(first, Ok(1), "the home numbers the member's post");
    assert_eq!(retry, Ok(1), "a retry answers the first seq");

    for server in [&mut receiver, &mut member] {
        let path = server.fleet_db_path.as_ref().unwrap();
        rusqlite::Connection::open(path)
            .unwrap()
            .execute("UPDATE computers SET last_seen = 123", [])
            .unwrap();
        let current = now().unwrap() as u64;
        let rows = server
            .apply(Request::ComputerList {})
            .unwrap()
            .computers
            .unwrap();
        let at = rows[0].last_seen.unwrap();
        assert!((current.saturating_sub(2)..=current + 2).contains(&at));
    }

    let worker = start(receiver, 1);
    let read: Request = serde_json::from_value(serde_json::json!({
        "op":"read","room":"garden","networks":true
    }))
    .unwrap();
    let answer = request(&target.socket(), &read).unwrap();
    worker.join().unwrap();
    assert!(answer.ok);
    let messages = answer.messages.unwrap();
    assert_eq!(messages.len(), 1, "the retry wrote nothing");
    assert_eq!(
        messages[0].author_host, member.host,
        "the author's computer comes from the link's admission"
    );
    assert_eq!(messages[0].body, post.body);
}

fn serve_room_test(mut server: Server) -> (Arc<AtomicBool>, JoinHandle<()>) {
    let stopping = Arc::new(AtomicBool::new(false));
    let stopped = stopping.clone();
    server
        .listener
        .as_ref()
        .unwrap()
        .set_nonblocking(true)
        .unwrap();
    let worker = thread::spawn(move || {
        while !stopped.load(Ordering::Acquire) {
            match server.listener.as_ref().unwrap().accept() {
                Ok((stream, _)) => server.serve_one(stream),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("socket accept failed: {error}"),
            }
        }
    });
    (stopping, worker)
}

#[test]
fn the_home_pushes_rooms_and_recovers_a_dropped_member_cache() {
    let home_files = Fixture::new();
    let mut home = Server::bind(&home_files.socket(), &home_files.db(), "birch".into())
        .unwrap()
        .with_link_dir(home_files.0.join("link"))
        .with_fleet_db(home_files.0.join("fleet.db"))
        .with_link_port(0);
    home.apply(Request::LinkAddressAdd {
        address: "127.0.0.1".into(),
    })
    .unwrap();
    home.apply(Request::FleetInit {
        name: "garden".into(),
    })
    .unwrap();
    home.start_link().expect("the home link must start");
    let network = home
        .fleet_db()
        .unwrap()
        .personal_network()
        .unwrap()
        .unwrap()
        .id;
    written(
        &mut home,
        room_network_open("create_room", "garden", &network),
    )
    .unwrap();
    home.apply(Request::CreateRoom {
        shared_with: None,
        room: "private".into(),
        title: "Private".into(),
        network: None,
        author: None,
        drafted_from: None,
        leak_check: None,
    })
    .unwrap();
    let key = radio_link::key::load_or_create(&home_files.0.join("link")).unwrap();
    let hints = radio_link::code::Hints {
        direct: home.link.as_ref().unwrap().addrs(),
    };
    let code = home
        .fleet_db()
        .unwrap()
        .create_code(&key, None, None, hints, now().unwrap())
        .unwrap()
        .0;
    let member_files = Fixture::new();
    let mut member = member_files
        .bind()
        .with_link_dir(member_files.0.join("link"))
        .with_fleet_db(member_files.0.join("fleet.db"))
        .with_link_port(0);
    member
        .apply(Request::LinkAddressAdd {
            address: "127.0.0.1".into(),
        })
        .unwrap();
    member
        .apply(Request::Join {
            code: code.encode(),
        })
        .unwrap();
    let (home_stop, home_worker) = serve_room_test(home);
    let (member_stop, member_worker) = serve_room_test(member);
    let run = std::panic::catch_unwind(|| {
        let who = serde_json::json!({"kind":"human","name":"wren"});
        let socket_request = |socket: &std::path::Path, value: serde_json::Value| {
            request(socket, &serde_json::from_value::<Request>(value).unwrap()).unwrap()
        };
        for room in ["garden", "private"] {
            let response = socket_request(
                &home_files.socket(),
                serde_json::json!({
                    "op":"post","room":room,"networks":true,"author":who,"body":"A fresh message"
                }),
            );
            assert!(response.ok, "home post: {:?}", response.error);
        }
        let response = socket_request(
            &home_files.socket(),
            serde_json::json!({
                "op":"status_set","room":"garden","networks":true,"author":who,"key":"work","line":"Ready"
            }),
        );
        assert!(response.ok, "home status: {:?}", response.error);
        let await_messages = |expected: usize| {
            let deadline = Instant::now() + Duration::from_secs(12);
            loop {
                let response = socket_request(
                    &member_files.socket(),
                    serde_json::json!({
                        "op":"read","room":"garden","networks":true
                    }),
                );
                if response
                    .messages
                    .as_ref()
                    .is_some_and(|messages| messages.len() == expected)
                {
                    return response.messages.unwrap();
                }
                assert!(
                    Instant::now() < deadline,
                    "the home must push both room messages to the member cache"
                );
                thread::sleep(Duration::from_millis(50));
            }
        };
        let messages = await_messages(2);
        assert_eq!(
            messages
                .iter()
                .map(|message| message.seq)
                .collect::<Vec<_>>(),
            vec![1, 2]
        );
        let rooms = socket_request(
            &member_files.socket(),
            serde_json::json!({"op":"list_rooms","networks":true}),
        );
        let room = rooms
            .rooms
            .unwrap()
            .into_iter()
            .find(|room| room.id == "garden")
            .unwrap();
        assert_eq!(
            room.home, "birch",
            "the cache records the admitted home's name"
        );
        let status = socket_request(
            &member_files.socket(),
            serde_json::json!({"op":"status","room":"garden","networks":true}),
        );
        assert_eq!(status.status.unwrap()[0].line, "Ready");
        let queued = socket_request(
            &member_files.socket(),
            serde_json::json!({"op":"post","room":"garden","networks":true,"author":who,"body":"A member post"}),
        );
        assert!(queued.ok, "a member post must queue: {:?}", queued.error);
        let queued = serde_json::to_value(queued).unwrap();
        assert_eq!(queued["queued"], true);
        assert!(queued["post_id"].is_string());
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            let response = socket_request(
                &member_files.socket(),
                serde_json::json!({"op":"read","room":"garden","networks":true}),
            );
            let answer = serde_json::to_value(response).unwrap();
            if answer["messages"]
                .as_array()
                .is_some_and(|messages| messages.len() == 3)
                && answer["outbox"] == serde_json::json!([])
            {
                assert_eq!(answer["messages"][2]["seq"], 3);
                assert_eq!(answer["messages"][2]["body"], "A member post");
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the queued post must wake the worker and reach the member cache within four seconds: {answer}"
            );
            thread::sleep(Duration::from_millis(20));
        }
        let registration = socket_request(
            &member_files.socket(),
            serde_json::to_value(register(vec![
                helper(),
                Member {
                    kind: "helper".into(),
                    name: "cedar".into(),
                },
            ]))
            .unwrap(),
        );
        assert!(registration.ok);
        let queued = socket_request(
            &member_files.socket(),
            serde_json::json!({
                "op":"status_set","room":"garden","networks":true,
                "author":helper(),"key":"member-work","line":"Thinking"
            }),
        );
        assert!(
            queued.ok,
            "the member status must queue: {:?}",
            queued.error
        );
        assert_eq!(queued.queued, Some(true));
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            let status = socket_request(
                &member_files.socket(),
                serde_json::json!({
                    "op":"status","room":"garden","networks":true
                }),
            );
            let read = socket_request(
                &member_files.socket(),
                serde_json::json!({
                    "op":"read","room":"garden","networks":true
                }),
            );
            if status.status.as_ref().is_some_and(|lines| {
                lines
                    .iter()
                    .any(|line| line.key == "member-work" && line.line == "Thinking")
            }) && read.outbox.as_ref().is_some_and(Vec::is_empty)
            {
                let home_status = socket_request(
                    &home_files.socket(),
                    serde_json::json!({
                        "op":"status","room":"garden","networks":true
                    }),
                );
                assert!(
                    home_status
                        .status
                        .unwrap()
                        .iter()
                        .any(|line| line.key == "member-work" && line.line == "Thinking")
                );
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the home must apply and push the status within four seconds"
            );
            thread::sleep(Duration::from_millis(20));
        }
        let denied = socket_request(
            &member_files.socket(),
            serde_json::json!({
                "op":"status_clear","room":"garden","networks":true,
                "author":{"kind":"helper","name":"cedar"},"key":"member-work"
            }),
        );
        assert_eq!(denied.error.as_deref(), Some(radio_rooms::OWNED));
        let private = socket_request(
            &member_files.socket(),
            serde_json::json!({"op":"read","room":"private","networks":true}),
        );
        assert_eq!(
            private.error.as_deref(),
            Some("no such room"),
            "local rooms never leave the home"
        );
        let connection = rusqlite::Connection::open(member_files.db()).unwrap();
        connection
            .execute_batch("PRAGMA foreign_keys=ON; DELETE FROM rooms WHERE id='garden';")
            .unwrap();
        let response = socket_request(
            &home_files.socket(),
            serde_json::json!({
                "op":"post","room":"garden","networks":true,"author":who,"body":"After the cache reset"
            }),
        );
        assert!(response.ok);
        let recovered = await_messages(5);
        assert_eq!(
            recovered
                .iter()
                .map(|message| message.seq)
                .collect::<Vec<_>>(),
            vec![1, 2, 3, 4, 5],
            "a wiped cache catches up from the start"
        );
    });
    home_stop.store(true, Ordering::Release);
    member_stop.store(true, Ordering::Release);
    home_worker.join().unwrap();
    member_worker.join().unwrap();
    if let Err(error) = run {
        std::panic::resume_unwind(error);
    }
}

pub(super) fn pushed_room() -> radio_link::wire::RoomPush {
    let at = (now().unwrap() * 1000.0) as u64;
    radio_link::wire::RoomPush {
        room: "garden".into(),
        title: "Garden".into(),
        created: at,
        after: 0,
        from_start: true,
        at,
        messages: vec![radio_link::wire::PushedMessage {
            seq: 1,
            kind: "post".into(),
            author_host: "birch".into(),
            author_kind: "human".into(),
            author: "wren".into(),
            body: "A message".into(),
            sent_at: at,
            delivered_at: None,
            quote: None,
        }],
        status: vec![],
        participants: None,
        shared: None,
    }
}

#[test]
fn a_shared_computer_keeps_a_personal_room_cache() {
    use radio_link::room::IncomingPush;
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = room_post_network(&mut server);
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    let cache = server.room_cache().unwrap();
    let mut push = pushed_room();
    push.status.push(radio_link::wire::PushedStatus {
        key: "work".into(),
        line: "Ready".into(),
        set_by_kind: "human".into(),
        set_by: "wren".into(),
        set_at: push.at,
        expires_at: None,
        set_by_key: None,
    });
    assert_eq!(
        cache.push(&IncomingPush {
            from: radio_link::SecretKey::from_bytes(&[71; 32]).public(),
            from_name: "birch",
            network: &network,
            push: &push,
        }),
        Ok(radio_link::room::Cached {
            through: 1,
            participants: None,
        }),
        "a shared computer accepts its personal room cache"
    );
    let read = server
        .dispatch(serde_json::json!({
            "v":1,"op":"read","room":"garden","networks":true,
        }))
        .unwrap();
    assert_eq!(read.room_network.as_deref(), Some(network.as_str()));
    let messages = read.messages.unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].body, "A message");
    assert_eq!(messages[0].author_host, "birch");
    assert_eq!(messages[0].author.name, "wren");
    let listed = server
        .dispatch(serde_json::json!({"v":1,"op":"list_rooms","networks":true}))
        .unwrap();
    let rooms = listed.rooms.unwrap();
    let cached = rooms.iter().find(|room| room.id == "garden").unwrap();
    assert_eq!(cached.home, "birch");
    assert_eq!(cached.network.as_deref(), Some(network.as_str()));
    assert_eq!(cached.scope.as_deref(), Some("personal"));
    let status = server
        .dispatch(serde_json::json!({"v":1,"op":"status","room":"garden","networks":true}))
        .unwrap();
    let status = status.status.unwrap();
    assert_eq!(status.len(), 1);
    assert_eq!(status[0].line, "Ready");
    assert_eq!(status[0].set_by.name, "wren");
    for op in ["read", "status"] {
        assert_eq!(
            server
                .dispatch(serde_json::json!({"v":1,"op":op,"room":"garden"}))
                .unwrap_err(),
            "no such room",
            "{op}"
        );
    }
    let hidden = server
        .dispatch(serde_json::json!({"v":1,"op":"list_rooms"}))
        .unwrap();
    assert!(!hidden.rooms.unwrap().iter().any(|room| room.id == "garden"));
    assert_eq!(
        server
            .apply(Request::CreateRoom {
                shared_with: None,
                room: "garden".into(),
                title: "Garden".into(),
                network: Some(network.clone()),
                author: None,
                drafted_from: None,
                leak_check: None,
            })
            .unwrap_err(),
        "the room already exists",
        "a cached identifier is already held on a shared computer",
    );
    assert_eq!(
        server
            .apply(Request::CreateRoom {
                shared_with: None,
                room: "another-room".into(),
                title: "Another room".into(),
                network: None,
                author: None,
                drafted_from: None,
                leak_check: None,
            })
            .unwrap_err(),
        SHARED_NO_ROOMS,
        "a shared computer still opens no room of its own",
    );
    for op in [
        "post",
        "status_set",
        "status_clear",
        "deliberation_turn",
        "deliberation_time_box",
        "deliberation_step",
    ] {
        let mut value = serde_json::json!({"v":1,"op":op,"room":"garden","networks":true,"author":{"kind":"human","name":"wren"}});
        match op {
            "post" | "deliberation_turn" => value["body"] = serde_json::json!("A write"),
            "status_set" => {
                value["key"] = serde_json::json!("work");
                value["line"] = serde_json::json!("Ready");
            }
            "status_clear" => value["key"] = serde_json::json!("work"),
            "deliberation_time_box" => value["time_box"] = serde_json::json!("15m"),
            _ => {}
        }
        assert_eq!(
            server.dispatch(value).unwrap_err(),
            if matches!(op, "post" | "status_set" | "status_clear") {
                SHARED_NO_MEMBERS
            } else {
                "the room is homed on another computer"
            },
            "{op}"
        );
    }
}

#[test]
fn cached_room_posts_wait_in_the_outbox_and_keep_other_writes_refused() {
    use radio_link::room::IncomingPush;
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = room_post_network(&mut server);
    let cache = server.room_cache().unwrap();
    let push = pushed_room();
    cache
        .push(&IncomingPush {
            from: radio_link::SecretKey::from_bytes(&[71; 32]).public(),
            from_name: "birch",
            network: &network,
            push: &push,
        })
        .unwrap();
    let who = serde_json::json!({"kind":"human","name":"wren"});
    let (wake, receiver) = std::sync::mpsc::sync_channel(1);
    server.room_push_wake = Some(wake);
    let log_path = fixture.0.join("events");
    server = server.with_log(Log::open(&log_path).unwrap());
    let (mut client, stream) = UnixStream::pair().unwrap();
    let mut line = serde_json::to_vec(&serde_json::json!({
        "v":1,"op":"post","room":"garden","networks":true,
        "author":who,"body":"A queued post"
    }))
    .unwrap();
    line.push(b'\n');
    client.write_all(&line).unwrap();
    server.serve_one(stream);
    let mut line = String::new();
    BufReader::new(client).read_line(&mut line).unwrap();
    let answer: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(answer["ok"], true, "a cached room post must wait: {answer}");
    let logged = fs::read_to_string(log_path).unwrap();
    assert!(
        logged.is_empty(),
        "a successful queued post must not be logged"
    );
    assert!(!logged.contains("A queued post"));
    assert!(!logged.contains("wren"));
    assert!(
        receiver.try_recv().is_ok(),
        "a queued post must wake the room worker"
    );
    assert!(answer.get("seq").is_none());
    let id = answer["post_id"].as_str().unwrap();
    assert_eq!(id.len(), 32);
    assert!(
        id.bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    );
    let response = server
        .dispatch(serde_json::json!({
            "v":1,"op":"read","room":"garden","networks":true,"since":999,"limit":1
        }))
        .unwrap();
    let read = serde_json::to_value(response).unwrap();
    assert_eq!(read["messages"], serde_json::json!([]));
    assert_eq!(read["outbox"].as_array().unwrap().len(), 1);
    assert_eq!(read["outbox"][0]["post_id"], id);
    assert_eq!(read["outbox"][0]["body"], "A queued post");
    assert_eq!(read["outbox"][0]["author_host"], "test-host");
    assert_eq!(read["outbox"][0]["unreachable"], false);
    assert!(read["outbox"][0].get("seq").is_none_or(|seq| seq.is_null()));
    for op in ["status_set", "status_clear"] {
        let mut edit = serde_json::json!({
            "v":1,"op":op,"room":"garden","networks":true,
            "author":who,"key":"work"
        });
        if op == "status_set" {
            edit["line"] = serde_json::json!("Ready");
        }
        let response = server
            .dispatch(edit)
            .expect("a cached status edit must queue");
        let answer = serde_json::to_value(response).unwrap();
        assert_eq!(answer["queued"], true);
        assert!(answer["post_id"].is_string());
        assert!(answer.get("seq").is_none());
        assert!(answer.get("removed").is_none());
    }
    let read = serde_json::to_value(
        server
            .dispatch(serde_json::json!({
                "v":1,"op":"read","room":"garden","networks":true
            }))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(read["outbox"][1]["kind"], "status_set");
    assert_eq!(read["outbox"][1]["key"], "work");
    assert_eq!(read["outbox"][2]["kind"], "status_clear");
    assert_eq!(
        server
            .dispatch(serde_json::json!({
                "v":1,"op":"status_set","room":"garden","author":who,"key":"work","line":"Hidden"
            }))
            .unwrap_err(),
        "no such room"
    );
    assert_eq!(
        server
            .dispatch(serde_json::json!({
                "v":1,"op":"deliberation_step","room":"garden","networks":true,"author":who
            }))
            .unwrap_err(),
        radio_rooms::HOMED_ELSEWHERE
    );
    assert_eq!(
        server
            .dispatch(serde_json::json!({
                "v":1,"op":"post","room":"garden","author":who,"body":"Hidden"
            }))
            .unwrap_err(),
        "no such room"
    );
    assert_eq!(
        server
            .dispatch(serde_json::json!({
                "v":1,"op":"post","room":"garden","networks":true,
                "author":who,"body":" "
            }))
            .unwrap_err(),
        radio_rooms::MESSAGE_INVALID
    );
    assert_eq!(
        server
            .dispatch(serde_json::json!({
                "v":1,"op":"post","room":"garden","networks":true,
                "author":{"kind":"helper","name":"unregistered"},"body":"A post"
            }))
            .unwrap_err(),
        NOT_MEMBER
    );
    assert_eq!(
        server
            .dispatch(serde_json::json!({
                "v":1,"op":"post","room":"garden","networks":true,
                "author":{"kind":"human","name":"é".repeat(33)},"body":"A post"
            }))
            .unwrap_err(),
        "not a name",
        "a name the home's link would refuse must not wait in the outbox"
    );
    assert!(
        server
            .dispatch(serde_json::json!({
                "v":1,"op":"post","room":"garden","networks":true,
                "author":{"kind":"human","name":"é".repeat(32)},"body":"A post"
            }))
            .is_ok(),
        "a 64-byte name still queues"
    );
    let local = server
        .dispatch(serde_json::json!({
            "v":1,"op":"post","room":"test-host","author":who,"body":"A local post"
        }))
        .unwrap();
    let local = serde_json::to_value(local).unwrap();
    assert!(local["seq"].is_number());
    assert!(local.get("queued").is_none());
    assert!(local.get("post_id").is_none());
    let local = server
        .dispatch(serde_json::json!({
            "v":1,"op":"read","room":"test-host"
        }))
        .unwrap();
    assert!(serde_json::to_value(local).unwrap().get("outbox").is_none());
    assert_eq!(answer["queued"], true);
    let waiting = server.store.outbox("garden").unwrap().len();
    rusqlite::Connection::open(fixture.0.join("fleet.db"))
        .unwrap()
        .execute(
            "UPDATE networks SET state = 'left' WHERE id = ?1",
            [&network],
        )
        .unwrap();
    assert_eq!(
        server
            .dispatch(serde_json::json!({
                "v":1,"op":"post","room":"garden","networks":true,
                "author":who,"body":"After leaving"
            }))
            .unwrap_err(),
        "that network was left",
        "a cached room of a left network takes no queued post"
    );
    assert_eq!(server.store.outbox("garden").unwrap().len(), waiting);
}

#[test]
fn cached_status_owned_by_another_member_is_refused_before_queueing() {
    use radio_link::{room::IncomingPush, wire::PushedStatus};
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = room_post_network(&mut server);
    server.apply(register(vec![helper()])).unwrap();
    let mut push = pushed_room();
    push.status.push(PushedStatus {
        key: "work".into(),
        line: "Ready".into(),
        set_by_kind: "helper".into(),
        set_by: "cedar".into(),
        set_at: push.at,
        expires_at: None,
        set_by_key: None,
    });
    server
        .room_cache()
        .unwrap()
        .push(&IncomingPush {
            from: radio_link::SecretKey::from_bytes(&[71; 32]).public(),
            from_name: "birch",
            network: &network,
            push: &push,
        })
        .unwrap();
    for op in ["status_set", "status_clear"] {
        let mut value = serde_json::json!({
            "v":1,"op":op,"room":"garden","networks":true,"author":helper(),"key":"work"
        });
        if op == "status_set" {
            value["line"] = serde_json::json!("Thinking");
        }
        assert_eq!(server.dispatch(value).unwrap_err(), radio_rooms::OWNED);
    }
    assert!(server.store.outbox("garden").unwrap().is_empty());
}

#[test]
fn later_personal_join_refuses_before_creating_files() {
    for (fleet, marked, shared, port, phrase) in [
        (
            true,
            true,
            true,
            None,
            "a shared computer's later personal network needs --port <port>",
        ),
        (
            true,
            true,
            false,
            Some(7400),
            "--port is only for a shared computer's later personal network",
        ),
        (
            false,
            false,
            true,
            Some(7400),
            "--port is only for a shared computer's later personal network",
        ),
        (
            true,
            true,
            true,
            Some(7341),
            radio_link::endpoint::NETWORK_PORT,
        ),
        (
            true,
            true,
            true,
            Some(1023),
            radio_link::fleet_db::DIRECT_PORT_RANGE,
        ),
        (
            true,
            true,
            true,
            Some(7401),
            radio_link::fleet_db::DIRECT_PORT_TAKEN,
        ),
        (
            true,
            true,
            true,
            Some(7402),
            radio_link::fleet_db::DIRECT_PORT_TAKEN,
        ),
    ] {
        let fixture = Fixture::new();
        let mut server = room_network_server(&fixture).with_link_port(7401);
        if fleet {
            server
                .apply(Request::FleetInit {
                    name: "garden".into(),
                })
                .unwrap();
        }
        {
            let mut db = server.fleet_db().unwrap();
            db.set_shared_computer(marked).unwrap();
            let id = "bc".repeat(32);
            db.add_network(&id, "orchard", radio_link::fleet_db::Scope::Internal)
                .unwrap();
            db.set_network_direct(&id, Some(7402)).unwrap();
        }
        assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"network_join","code":joining_code(true),"shared":shared,"port":port})).unwrap_err(), phrase);
        assert!(!fixture.0.join("networks").exists());
        assert!(!fixture.0.join("link/networks").exists());
        assert!(
            server
                .fleet_db()
                .unwrap()
                .later_personals()
                .unwrap()
                .is_empty()
        );
    }
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let source = NetworkJoinFixture::new();
    assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"network_join","code":source.code.encode(),"shared":true,"port":7400})).unwrap_err(), "--port is only for a shared computer's later personal network");
    assert!(!fixture.0.join("networks").exists());
}

#[test]
fn orphan_cleanup_preserves_later_personal_files() {
    let fixture = Fixture::new();
    let link = fixture.0.join("link");
    let index = fixture.0.join("fleet.db");
    let mut db = radio_link::fleet_db::FleetDb::open(&index).unwrap();
    let id = "de".repeat(32);
    db.add_later_personal(&id, "garden", 7400).unwrap();
    let mut files = vec![];
    for (folder, suffixes) in [
        (link.join("networks"), &[".key"][..]),
        (
            fixture.0.join("networks"),
            &[".db", ".db-wal", ".db-shm"][..],
        ),
    ] {
        fs::create_dir_all(&folder).unwrap();
        for suffix in suffixes {
            let file = folder.join(format!("{id}{suffix}"));
            fs::write(&file, b"keep").unwrap();
            files.push(file);
        }
    }
    remove_orphan_network_files(
        &link,
        &index,
        &db.networks().unwrap(),
        &db.later_personals().unwrap(),
    )
    .unwrap();
    for file in files {
        assert_eq!(fs::read(file).unwrap(), b"keep");
    }
}

#[test]
fn later_personal_join_duplicates_and_ports_leave_no_files_or_rows() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let first = server
        .apply(Request::FleetInit {
            name: "garden".into(),
        })
        .unwrap()
        .fleet
        .unwrap()
        .id;
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    let later = "ab".repeat(32);
    server
        .fleet_db()
        .unwrap()
        .add_later_personal(&later, "orchard", 7400)
        .unwrap();
    for (id, port, phrase) in [
        (first.as_str(), None, "already in that personal network"),
        (
            later.as_str(),
            Some(7401),
            "already in that personal network",
        ),
        (
            &"cd".repeat(32),
            Some(7400),
            radio_link::fleet_db::DIRECT_PORT_TAKEN,
        ),
    ] {
        let code = radio_link::code::JoinCode::new(
            id.into(),
            radio_link::SecretKey::generate().public(),
            radio_link::code::Hints { direct: vec![] },
        )
        .unwrap();
        assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"network_join","code":code.encode(),"shared":true,"port":port})).unwrap_err(), phrase);
        assert_eq!(
            server.fleet_db().unwrap().later_personals().unwrap().len(),
            1
        );
        assert!(!fixture.0.join("networks").exists());
        assert!(!fixture.0.join("link/networks").exists());
    }
}

#[test]
fn later_personal_join_at_the_cap_makes_no_files() {
    use radio_link::fleet_db::{LATER_PERSONAL_FULL, LATER_PERSONAL_MAX};
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    server
        .apply(Request::FleetInit {
            name: "garden".into(),
        })
        .unwrap();
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    for n in 0..LATER_PERSONAL_MAX {
        server
            .fleet_db()
            .unwrap()
            .add_later_personal(&format!("{n:064x}"), "orchard", 7400 + n as u16)
            .unwrap();
    }
    let before = server.fleet_db().unwrap().later_personals().unwrap();
    let code = radio_link::code::JoinCode::new(
        "cd".repeat(32),
        radio_link::SecretKey::generate().public(),
        radio_link::code::Hints {
            direct: vec!["127.0.0.1:7341".parse().unwrap()],
        },
    )
    .unwrap();
    for port in [Some(7499), Some(7341), Some(7400), None] {
        assert_eq!(
            server
                .dispatch(serde_json::json!({"v":1,"op":"network_join","code":code.encode(),"shared":true,"port":port}))
                .unwrap_err(),
            LATER_PERSONAL_FULL,
            "{port:?}"
        );
    }
    assert_eq!(
        server.fleet_db().unwrap().later_personals().unwrap(),
        before
    );
    assert!(!fixture.0.join("networks").exists());
    assert!(!fixture.0.join("link/networks").exists());
}

#[test]
fn later_personal_join_address_refusals_make_no_membership_files() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    server
        .apply(Request::FleetInit {
            name: "garden".into(),
        })
        .unwrap();
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    for (hints, phrase) in [
        (false, "the join code has no address to dial"),
        (true, radio_link::endpoint::NO_OWN_ADDRESS),
    ] {
        assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"network_join","code":joining_code(hints),"shared":true,"port":7400})).unwrap_err(), phrase);
        assert!(
            server
                .fleet_db()
                .unwrap()
                .later_personals()
                .unwrap()
                .is_empty()
        );
        assert!(!fixture.0.join("networks").exists());
        assert!(!fixture.0.join("link/networks").exists());
    }
}

#[test]
fn later_personal_port_on_an_empty_computer_creates_no_index() {
    for shared in [false, true] {
        let fixture = Fixture::new();
        let mut server = room_network_server(&fixture);
        assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"network_join","code":joining_code(true),"shared":shared,"port":7400})).unwrap_err(), "--port is only for a shared computer's later personal network");
        assert!(!fixture.0.join("fleet.db").exists());
        assert!(!fixture.0.join("link").exists());
        assert!(!fixture.0.join("networks").exists());
    }
}

#[test]
fn later_personal_membership_keeps_the_shared_mark_after_first_leave() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    server
        .apply(Request::FleetInit {
            name: "garden".into(),
        })
        .unwrap();
    {
        let mut db = server.fleet_db().unwrap();
        db.set_shared_computer(true).unwrap();
        db.add_later_personal(&"ab".repeat(32), "orchard", 7400)
            .unwrap();
        db.forget().unwrap();
    }
    assert_eq!(
        server
            .apply(Request::FleetInit {
                name: "meadow".into()
            })
            .unwrap_err(),
        SHARED_FOUNDS_NONE
    );
    assert_eq!(
        server
            .dispatch(serde_json::json!({"v":1,"op":"network_join","code":joining_code(false)}))
            .unwrap_err(),
        SHARED_JOIN
    );
    assert!(server.shared_computer().unwrap());
    assert_eq!(
        server.fleet_db().unwrap().later_personals().unwrap().len(),
        1
    );
}

#[test]
fn later_personal_bind_failure_removes_new_files() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    server
        .apply(Request::FleetInit {
            name: "garden".into(),
        })
        .unwrap();
    {
        let mut db = server.fleet_db().unwrap();
        db.set_shared_computer(true).unwrap();
        db.add_link_address("127.0.0.1".parse().unwrap()).unwrap();
    }
    let occupied = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = occupied.local_addr().unwrap().port();
    let encoded = joining_code(true);
    let id = radio_link::code::JoinCode::parse(&encoded).unwrap().fleet;
    assert_eq!(server.dispatch(serde_json::json!({"v":1,"op":"network_join","code":encoded,"shared":true,"port":port})).unwrap_err(), "the link port could not be bound");
    assert!(
        server
            .fleet_db()
            .unwrap()
            .later_personals()
            .unwrap()
            .is_empty()
    );
    let path = radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), &id).unwrap();
    for file in [
        path.clone(),
        path.with_file_name(format!("{id}.db-wal")),
        path.with_file_name(format!("{id}.db-shm")),
        fixture.0.join("link/networks").join(format!("{id}.key")),
    ] {
        assert!(!file.exists(), "{}", file.display());
    }
}

fn later_cleanup_fixture(fixture: &Fixture, record: bool) -> (Server, String, PathBuf, PathBuf) {
    let mut server = room_network_server(fixture);
    let id = "ef".repeat(32);
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    server
        .fleet_db()
        .unwrap()
        .add_later_personal(&id, "orchard", 7400)
        .unwrap();
    let path = radio_link::fleet_db::network_store_path(&fixture.0.join("fleet.db"), &id).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut db = radio_link::fleet_db::FleetDb::open(&path).unwrap();
    db.found_network(
        &radio_link::SecretKey::generate(),
        &id,
        "orchard",
        &fixture.0.join("recovery.key"),
    )
    .unwrap();
    drop(db);
    if !record {
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute("DELETE FROM fleet", [])
            .unwrap();
    }
    let key = fixture.0.join("link/networks").join(format!("{id}.key"));
    fs::create_dir_all(key.parent().unwrap()).unwrap();
    fs::write(&key, b"retired key").unwrap();
    (server, id, path, key)
}

#[test]
fn later_removed_list_prunes_files_and_last_membership() {
    let fixture = Fixture::new();
    let (mut server, id, path, key) = later_cleanup_fixture(&fixture, false);
    let answer = server.apply(Request::NetworkList {}).unwrap();
    assert!(!answer.networks.unwrap().iter().any(|row| row.id == id));
    assert!(
        server
            .fleet_db()
            .unwrap()
            .later_personals()
            .unwrap()
            .is_empty()
    );
    assert!(server.fleet_db().unwrap().in_no_network().unwrap());
    assert!(!path.exists());
    assert!(!key.exists());
}

#[test]
fn later_removed_leave_prunes_before_lookup() {
    let fixture = Fixture::new();
    let (mut server, id, path, key) = later_cleanup_fixture(&fixture, false);
    assert_eq!(
        server
            .apply(Request::NetworkLeave { network: id })
            .unwrap_err(),
        "no such network"
    );
    assert!(!path.exists());
    assert!(!key.exists());
}

#[test]
fn later_unreadable_store_is_listed_and_kept() {
    let fixture = Fixture::new();
    let (mut server, id, path, _) = later_cleanup_fixture(&fixture, false);
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    let rows = server
        .apply(Request::NetworkList {})
        .unwrap()
        .networks
        .unwrap();
    let row = rows.iter().find(|row| row.id == id).unwrap();
    assert_eq!(row.name, "orchard");
    assert_eq!(row.version, None);
    assert_eq!(row.founder, None);
    assert_eq!(
        server.fleet_db().unwrap().later_personals().unwrap().len(),
        1
    );
}

#[test]
fn later_unreadable_store_can_still_be_left() {
    let fixture = Fixture::new();
    let (mut server, id, path, _) = later_cleanup_fixture(&fixture, true);
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    let answer = server.apply(Request::NetworkLeave { network: id }).unwrap();
    assert_eq!(answer.delivered, Some(0));
    assert_eq!(answer.network.unwrap().name, "orchard");
    assert!(
        server
            .fleet_db()
            .unwrap()
            .later_personals()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn later_stopped_link_leaves_locally() {
    let fixture = Fixture::new();
    let (mut server, id, path, key) = later_cleanup_fixture(&fixture, true);
    let answer = server.apply(Request::NetworkLeave { network: id }).unwrap();
    assert_eq!(answer.delivered, Some(0));
    assert!(
        server
            .fleet_db()
            .unwrap()
            .later_personals()
            .unwrap()
            .is_empty()
    );
    assert!(!path.exists());
    assert!(!key.exists());
}

#[test]
fn later_duplicate_join_without_first_fleet_changes_nothing() {
    let fixture = Fixture::new();
    let (mut server, id, path, key) = later_cleanup_fixture(&fixture, true);
    let code = radio_link::code::JoinCode::new(
        id,
        radio_link::SecretKey::generate().public(),
        radio_link::code::Hints { direct: vec![] },
    )
    .unwrap()
    .encode();
    for value in [
        serde_json::json!({"v":1,"op":"join","code":code}),
        serde_json::json!({"v":1,"op":"network_join","code":code}),
        serde_json::json!({"v":1,"op":"network_join","code":code,"shared":true}),
        serde_json::json!({"v":1,"op":"network_join","code":code,"shared":true,"port":7401}),
    ] {
        assert_eq!(
            server.dispatch(value).unwrap_err(),
            "already in that personal network"
        );
        assert!(path.exists());
        assert!(key.exists());
        assert!(server.shared_computer().unwrap());
    }
}

fn bound_fixture() -> (Fixture, Server, String, String) {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let (home, away) = ("ab".repeat(32), "cd".repeat(32));
    for (id, name) in [(&home, "orchard"), (&away, "meadow")] {
        server
            .fleet_db()
            .unwrap()
            .add_network(id, name, radio_link::fleet_db::Scope::Internal)
            .unwrap();
    }
    written(
        &mut server,
        room_network_open("create_room", "cedar", &home),
    )
    .unwrap();
    written(
        &mut server,
        room_network_open("create_room", "birch", &away),
    )
    .unwrap();
    server
        .dispatch(serde_json::json!({"v":1,"op":"create_room","room":"elm","title":"Elm"}))
        .unwrap();
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"register","app":"lantern","app_version":"1.0","members":[
                {"kind":"helper","name":"juniper","network":home},
                {"kind":"helper","name":"wren"}
            ]}),
        )
        .unwrap();
    (fixture, server, home, away)
}

fn bound_write(op: &str, room: &str, author: &serde_json::Value) -> serde_json::Value {
    let mut request =
        serde_json::json!({"v":1,"op":op,"room":room,"author":author,"networks":true});
    match op {
        "post" => request["body"] = serde_json::json!("hello"),
        "status_set" => {
            request["key"] =
                serde_json::json!(format!("busy-{}", author["name"].as_str().unwrap()));
            request["line"] = serde_json::json!("working");
        }
        "status_clear" => {
            request["key"] = serde_json::json!(format!("busy-{}", author["name"].as_str().unwrap()))
        }
        _ => {}
    }
    request
}

#[test]
fn a_bound_member_writes_only_in_its_own_networks_rooms() {
    let (_fixture, mut server, home, away) = bound_fixture();
    let juniper = serde_json::json!({"kind":"helper","name":"juniper"});
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let human = serde_json::json!({"kind":"human","name":"sam"});
    for op in ["post", "status_set", "status_clear"] {
        server.dispatch(bound_write(op, "cedar", &juniper)).unwrap();
        for room in ["birch", "elm"] {
            let before = room_contents(&server);
            assert_eq!(
                server
                    .dispatch(bound_write(op, room, &juniper))
                    .unwrap_err(),
                "the member is bound to another network",
                "{op} {room}"
            );
            assert_eq!(room_contents(&server), before, "{op} wrote in {room}");
            server.dispatch(bound_write(op, room, &wren)).unwrap();
            // The person's own post into a network's room waits for their confirmation.
            if op == "post" && room == "birch" {
                human_posted(&mut server, bound_write(op, room, &human));
            } else {
                server.dispatch(bound_write(op, room, &human)).unwrap();
            }
        }
        // A hidden room still answers as a missing one.
        let mut hidden = bound_write(op, "birch", &juniper);
        hidden["networks"] = serde_json::json!(false);
        assert_eq!(server.dispatch(hidden).unwrap_err(), "no such room");
    }
    // The refusal is marked refused.
    assert_eq!(
        failure("the member is bound to another network".into()).refused,
        Some(true)
    );
    // Another app listing the member unbound never widens the binding.
    server
        .dispatch(serde_json::json!({"v":1,"op":"register","app":"lantern-2","app_version":"1.0","members":[juniper]}))
        .unwrap();
    assert_eq!(
        server
            .dispatch(bound_write("post", "birch", &juniper))
            .unwrap_err(),
        "the member is bound to another network"
    );
    server
        .dispatch(bound_write("post", "cedar", &juniper))
        .unwrap();
    // Two apps binding one member to two networks leaves it nowhere to write.
    server
        .dispatch(serde_json::json!({"v":1,"op":"register","app":"lantern-2","app_version":"1.1","members":[
            {"kind":"helper","name":"juniper","network":away}
        ]}))
        .unwrap();
    for room in ["cedar", "birch", "elm"] {
        assert_eq!(
            server
                .dispatch(bound_write("post", room, &juniper))
                .unwrap_err(),
            "the member is bound to another network",
            "{room}"
        );
    }
    let _ = home;
}

#[test]
fn a_bound_member_convenes_seats_and_turns_only_in_its_own_network() {
    let (_fixture, mut server, home, away) = bound_fixture();
    let juniper = serde_json::json!({"kind":"helper","name":"juniper"});
    let sam = serde_json::json!({"kind":"human","name":"sam"});
    let convene = |room: &str, network: Option<&str>, author: &serde_json::Value| {
        let mut request = serde_json::json!({"v":1,"op":"deliberation_convene","room":room,"title":"Panel","author":author,"kind":"text","seats":[sam, juniper]});
        if let Some(network) = network {
            request["network"] = serde_json::json!(network);
        }
        request
    };
    for (room, network) in [("p-away", Some(away.as_str())), ("p-local", None)] {
        for author in [&juniper, &sam] {
            assert_eq!(
                server.dispatch(convene(room, network, author)).unwrap_err(),
                "the member is bound to another network",
                "{room} {author}"
            );
        }
    }
    server
        .dispatch(convene("p-home", Some(&home), &juniper))
        .unwrap();
    let turn = |author: &serde_json::Value| {
        serde_json::json!({"v":1,"op":"deliberation_turn","room":"p-home","networks":true,"author":author,
            "body":"A proposal\n```deliberation\nposition: \"propose\"\ndraft: \"An answer\"\n```"})
    };
    server.dispatch(turn(&juniper)).unwrap();
    written(&mut server, turn(&sam)).unwrap();
    server
        .dispatch(serde_json::json!({"v":1,"op":"deliberation_time_box","room":"p-home","networks":true,"author":juniper,"time_box":"15m"}))
        .unwrap();
    // Bound elsewhere now: the member's next turn, time box and step are refused.
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"register","app":"lantern","app_version":"1.1","members":[
                {"kind":"helper","name":"juniper","network":away}
            ]}),
        )
        .unwrap();
    for request in [
        turn(&juniper),
        serde_json::json!({"v":1,"op":"deliberation_time_box","room":"p-home","networks":true,"author":juniper,"time_box":"15m"}),
        serde_json::json!({"v":1,"op":"deliberation_step","room":"p-home","networks":true,"author":juniper}),
    ] {
        assert_eq!(
            server.dispatch(request.clone()).unwrap_err(),
            "the member is bound to another network",
            "{request}"
        );
    }
}

#[test]
fn deliberation_result_labels_each_authors_network() {
    let (_fixture, mut server, home, _away) = bound_fixture();
    let juniper = serde_json::json!({"kind":"helper","name":"juniper"});
    let sam = serde_json::json!({"kind":"human","name":"sam"});
    for (room, network, label) in [
        ("p-home", Some(home.as_str()), home.as_str()),
        ("p-local", None, "local"),
    ] {
        let author = if network.is_some() { &juniper } else { &sam };
        let seats = if network.is_some() {
            serde_json::json!([sam, juniper])
        } else {
            serde_json::json!([sam, {"kind":"helper","name":"wren"}])
        };
        let mut request = serde_json::json!({"v":1,"op":"deliberation_convene","room":room,"title":"Panel","author":author,"kind":"text","seats":seats});
        if let Some(network) = network {
            request["network"] = serde_json::json!(network);
        }
        server.dispatch(request).unwrap();
        for seat in seats.as_array().unwrap() {
            written(&mut server, serde_json::json!({"v":1,"op":"deliberation_turn","room":room,"networks":true,"author":seat,
                    "body":"A proposal\n```deliberation\nposition: \"propose\"\ndraft: \"An answer\"\n```"}))
                .unwrap();
        }
        // The last seat's turn steps the round.
        let result = server
            .dispatch(
                serde_json::json!({"v":1,"op":"deliberation_result","room":room,"networks":true}),
            )
            .unwrap()
            .result
            .unwrap();
        let expected: Vec<_> = seats
            .as_array()
            .unwrap()
            .iter()
            .map(|seat| radio_client::ResultAuthor {
                kind: seat["kind"].as_str().unwrap().into(),
                name: seat["name"].as_str().unwrap().into(),
                network: label.into(),
            })
            .collect();
        assert_eq!(result.authors, expected, "{room}");
    }
}

#[test]
fn register_refuses_a_bad_binding_and_writes_nothing() {
    let (_fixture, mut server, home, away) = bound_fixture();
    for (members, error) in [
        (
            serde_json::json!([{"kind":"helper","name":"juniper","network":"local"}]),
            "not a network",
        ),
        (
            serde_json::json!([{"kind":"helper","name":"juniper","network":"AB".repeat(32)}]),
            "not a network",
        ),
        (
            serde_json::json!([{"kind":"human","name":"sam","network":home}]),
            "not a member kind",
        ),
        (
            serde_json::json!([{"kind":"helper","name":"juniper","network":home},{"kind":"helper","name":"juniper","network":away}]),
            "a member is bound to two networks",
        ),
    ] {
        assert_eq!(
            server
                .dispatch(serde_json::json!({"v":1,"op":"register","app":"lantern","app_version":"1.1","members":members}))
                .unwrap_err(),
            error,
            "{members}"
        );
    }
    // The earlier list stands: juniper is still bound to its home network.
    server
        .dispatch(bound_write(
            "post",
            "cedar",
            &serde_json::json!({"kind":"helper","name":"juniper"}),
        ))
        .unwrap();
    assert_eq!(
        server
            .dispatch(bound_write(
                "post",
                "elm",
                &serde_json::json!({"kind":"helper","name":"juniper"})
            ))
            .unwrap_err(),
        "the member is bound to another network"
    );
}

#[test]
fn a_bound_member_queues_nothing_for_a_cached_room_of_another_network() {
    use radio_link::room::IncomingPush;
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    let network = room_post_network(&mut server);
    let push = pushed_room();
    server
        .room_cache()
        .unwrap()
        .push(&IncomingPush {
            from: radio_link::SecretKey::from_bytes(&[71; 32]).public(),
            from_name: "birch",
            network: &network,
            push: &push,
        })
        .unwrap();
    let helper = serde_json::to_value(helper()).unwrap();
    let bind = |network: &str| {
        let mut member = helper.clone();
        member["network"] = serde_json::json!(network);
        serde_json::json!({"v":1,"op":"register","app":"lantern","app_version":"1.0.0","members":[member]})
    };
    let write = |op: &str| {
        let mut value =
            serde_json::json!({"v":1,"op":op,"room":"garden","networks":true,"author":helper});
        match op {
            "post" => value["body"] = serde_json::json!("hello"),
            "status_set" => {
                value["key"] = serde_json::json!("work");
                value["line"] = serde_json::json!("Thinking");
            }
            _ => value["key"] = serde_json::json!("work"),
        }
        value
    };
    server.dispatch(bind(&"ef".repeat(32))).unwrap();
    for op in ["post", "status_set", "status_clear"] {
        assert_eq!(
            server.dispatch(write(op)).unwrap_err(),
            "the member is bound to another network",
            "{op}"
        );
    }
    assert!(server.store.outbox("garden").unwrap().is_empty());
    server.dispatch(bind(&network)).unwrap();
    assert_eq!(server.dispatch(write("post")).unwrap().queued, Some(true));
}

/// Rooms in an external (`cedar`), an internal (`birch`) and an unknown (`thorn`) network, a
/// member bound to the external one (`juniper`) and an unbound one (`wren`).
fn held_fixture() -> (Fixture, Server, String, String) {
    use radio_link::fleet_db::Scope;
    let fixture = Fixture::new();
    let mut server =
        room_network_server(&fixture).with_confirm(Some(answering(Answer::Confirmed).0));
    let (outside, inside) = ("ab".repeat(32), "cd".repeat(32));
    for (id, name, scope) in [
        (&outside, "orchard", Scope::External),
        (&inside, "meadow", Scope::Internal),
    ] {
        server
            .fleet_db()
            .unwrap()
            .add_network(id, name, scope)
            .unwrap();
    }
    written(
        &mut server,
        room_network_open("create_room", "cedar", &outside),
    )
    .unwrap();
    written(
        &mut server,
        room_network_open("create_room", "birch", &inside),
    )
    .unwrap();
    let host = server.host.clone();
    server
        .store
        .create_room("thorn", &host, "Thorn", now().unwrap(), &"ef".repeat(32))
        .unwrap();
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"register","app":"lantern","app_version":"1.0","members":[
                {"kind":"helper","name":"juniper","network":outside},
                {"kind":"helper","name":"wren"}
            ]}),
        )
        .unwrap();
    (fixture, server, outside, inside)
}

fn held_write(op: &str, room: &str, author: &serde_json::Value) -> serde_json::Value {
    let mut request = bound_write(op, room, author);
    if op == "deliberation_turn" {
        request["body"] = serde_json::json!(
            "A proposal\n```deliberation\nposition: \"propose\"\ndraft: \"An answer\"\n```"
        );
    }
    request
}

fn held_list(server: &mut Server) -> Vec<serde_json::Value> {
    let listed = server
        .dispatch(serde_json::json!({"v":1,"op":"outbox_list"}))
        .unwrap();
    serde_json::to_value(listed).unwrap()["held_posts"]
        .as_array()
        .unwrap()
        .clone()
}

fn held_id(response: Response) -> String {
    assert_eq!(response.held, Some(true), "{response:?}");
    assert_eq!(response.seq, None);
    assert_eq!(response.queued, None);
    assert_eq!(response.post_id, None);
    let id = response.held_id.unwrap();
    assert_eq!(id.len(), 32);
    assert!(
        id.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    id
}

fn messages(server: &Server, room: &str) -> Vec<radio_rooms::Message> {
    server.store.since(room, 0, 500).unwrap()
}

#[test]
fn an_unbound_members_write_into_an_external_or_unknown_room_is_held() {
    let (_fixture, mut server, outside, _) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    for (n, op) in ["post", "status_set"].into_iter().enumerate() {
        let id = held_id(server.dispatch(held_write(op, "cedar", &wren)).unwrap());
        assert!(messages(&server, "cedar").is_empty(), "{op} wrote");
        assert!(server.store.status("cedar", 0.0).unwrap().is_empty());
        let listed = held_list(&mut server);
        assert_eq!(listed.len(), n + 1);
        let last = listed.last().unwrap();
        assert_eq!(last["id"], id);
        assert_eq!(last["room"], "cedar");
        assert_eq!(last["author"], wren);
        assert_eq!(last["leak_check"], "not_run");
        assert_eq!(last["kind"], if op == "post" { "post" } else { "status" });
    }
    let only = server
        .dispatch(serde_json::json!({"v":1,"op":"outbox_list","network":outside}))
        .unwrap();
    assert_eq!(only.held_posts.unwrap().len(), 2);
    assert_eq!(
        server
            .dispatch(serde_json::json!({"v":1,"op":"outbox_list","network":"12".repeat(32)}))
            .unwrap_err(),
        "no such network"
    );
    // A room of a network with no index row takes no write at all, and would be held if it did.
    assert_eq!(
        server
            .dispatch(held_write("post", "thorn", &wren))
            .unwrap_err(),
        "no such network"
    );
    let unbound = radio_rooms::Author::member("helper", "wren");
    let plain = HeldWrite {
        kind: HeldKind::Post,
        key: None,
        expires_at: None,
        drafted_from: None,
        leak_check: LeakCheck::NotRun,
    };
    assert_eq!(server.must_hold("thorn", &unbound, &plain), Ok(true));
    // A turn is held too, once its round would take it.
    let sam = serde_json::json!({"kind":"human","name":"sam"});
    written(&mut server, serde_json::json!({"v":1,"op":"deliberation_convene","room":"panel","title":"Panel","author":sam,"kind":"text","seats":[sam, wren],"network":outside}))
        .unwrap();
    let record = server.store.deliberation("panel").unwrap();
    held_id(
        server
            .dispatch(held_write("deliberation_turn", "panel", &wren))
            .unwrap(),
    );
    assert_eq!(server.store.deliberation("panel").unwrap(), record);
    assert!(messages(&server, "panel").is_empty());
    // A turn its round refuses is refused, not held.
    let stranger = serde_json::json!({"kind":"helper","name":"juniper"});
    assert!(
        server
            .dispatch(held_write("deliberation_turn", "panel", &stranger))
            .is_err()
    );
    assert_eq!(held_list(&mut server).len(), 3);
}

#[test]
fn bound_members_the_person_and_internal_rooms_are_not_held() {
    let (_fixture, mut server, outside, inside) = held_fixture();
    let juniper = serde_json::json!({"kind":"helper","name":"juniper"});
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let sam = serde_json::json!({"kind":"human","name":"sam"});
    for op in ["post", "status_set"] {
        for (room, author) in [("cedar", &juniper), ("cedar", &sam), ("birch", &wren)] {
            let write = held_write(op, room, author);
            let answer = if *author == sam {
                human_posted(&mut server, write)
            } else {
                server.dispatch(write).unwrap()
            };
            assert_eq!(answer.held, None, "{op} {room} {author}");
            assert!(answer.seq.is_some());
        }
        // CN4.2's bound check still comes first.
        assert_eq!(
            server
                .dispatch(held_write(op, "birch", &juniper))
                .unwrap_err(),
            "the member is bound to another network"
        );
    }
    // A member bound elsewhere is refused even when the write would otherwise be held.
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"register","app":"lantern","app_version":"1.1","members":[
                {"kind":"helper","name":"juniper","network":outside},
                {"kind":"helper","name":"wren"},
                {"kind":"helper","name":"rowan","network":inside}
            ]}),
        )
        .unwrap();
    let rowan = serde_json::json!({"kind":"helper","name":"rowan"});
    for op in ["post", "status_set"] {
        let mut drafted = held_write(op, "cedar", &rowan);
        drafted["drafted_from"] = serde_json::json!("local");
        assert_eq!(
            server.dispatch(drafted).unwrap_err(),
            "the member is bound to another network",
            "{op}"
        );
    }
    assert!(held_list(&mut server).is_empty());
}

#[test]
fn a_write_drafted_in_a_higher_network_is_held() {
    let (_fixture, mut server, outside, inside) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let sam = serde_json::json!({"kind":"human","name":"sam"});
    let drafted = |from: &str, author: &serde_json::Value| {
        let mut request = held_write("post", "birch", author);
        request["drafted_from"] = serde_json::json!(from);
        request["leak_check"] = serde_json::json!("flagged");
        request
    };
    let unknown = "12".repeat(32);
    for from in ["local", unknown.as_str()] {
        let id = held_id(server.dispatch(drafted(from, &wren)).unwrap());
        let listed = held_list(&mut server);
        let row = listed.iter().find(|row| row["id"] == id).unwrap();
        assert_eq!(row["drafted_from"], from);
        assert_eq!(row["leak_check"], "flagged");
    }
    for from in [inside.as_str(), outside.as_str()] {
        assert!(
            server.dispatch(drafted(from, &wren)).unwrap().seq.is_some(),
            "{from}"
        );
    }
    // Internal ranks above external: a bound member's draft from an internal network into its
    // own external room is held.
    let juniper = serde_json::json!({"kind":"helper","name":"juniper"});
    let mut down = held_write("post", "cedar", &juniper);
    down["drafted_from"] = serde_json::json!(inside);
    held_id(server.dispatch(down).unwrap());
    assert_eq!(
        ["local", "personal", "internal", "external", "unknown"].map(scope_rank),
        [3, 3, 2, 1, 1]
    );
    // The person's own posts are never held; one into another network waits for their word.
    assert!(
        human_posted(&mut server, drafted("local", &sam))
            .seq
            .is_some()
    );
    let mut bad = drafted("local", &wren);
    bad["drafted_from"] = serde_json::json!("nearby");
    assert_eq!(server.dispatch(bad).unwrap_err(), "not a network");
    let mut bad = drafted("local", &wren);
    bad["leak_check"] = serde_json::json!("not_run");
    assert_eq!(server.dispatch(bad).unwrap_err(), "not a leak check result");
    assert_eq!(held_list(&mut server).len(), 3);
}

#[test]
fn approving_a_held_write_sends_it_once_and_declining_drops_it() {
    let (_fixture, mut server, _, _) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let juniper = serde_json::json!({"kind":"helper","name":"juniper"});
    let first = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    let approve = |id: &str| serde_json::json!({"v":1,"op":"outbox_approve","id":id});
    let sent = confirmed(&mut server, approve(&first)).unwrap();
    let posted = messages(&server, "cedar");
    assert_eq!(posted.len(), 1);
    assert_eq!(sent.seq, Some(posted[0].seq));
    assert_eq!(posted[0].author.kind, "human");
    assert_eq!(posted[0].body, "hello");
    assert_eq!(
        confirmed(&mut server, approve(&first)).unwrap_err(),
        "no such held post"
    );
    assert_eq!(messages(&server, "cedar").len(), 1);
    // An edited text needs its leak check again; `as` must be bound to the room's network.
    let second = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    let mut edited = approve(&second);
    edited["body"] = serde_json::json!("hello, edited");
    assert_eq!(
        confirmed(&mut server, edited.clone()).unwrap_err(),
        "an edited post needs its leak check again"
    );
    let mut unbound = approve(&second);
    unbound["as"] = wren.clone();
    assert_eq!(
        confirmed(&mut server, unbound).unwrap_err(),
        "that member is not bound to that network"
    );
    assert_eq!(messages(&server, "cedar").len(), 1);
    edited["leak_check"] = serde_json::json!("passed");
    edited["as"] = juniper.clone();
    confirmed(&mut server, edited).unwrap();
    let posted = messages(&server, "cedar");
    assert_eq!(posted.len(), 2);
    assert_eq!(posted[1].author.name, "juniper");
    assert_eq!(posted[1].body, "hello, edited");
    // A held status line is set by its approver.
    let third = held_id(
        server
            .dispatch(held_write("status_set", "cedar", &wren))
            .unwrap(),
    );
    confirmed(&mut server, approve(&third)).unwrap();
    let lines = server.store.status("cedar", 0.0).unwrap();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].set_by.kind, "human");
    // Declining drops it for good.
    let fourth = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    let declined = confirmed(
        &mut server,
        serde_json::json!({"v":1,"op":"outbox_decline","id":fourth}),
    )
    .unwrap();
    assert_eq!(declined.declined, Some(true));
    assert_eq!(
        confirmed(&mut server, approve(&fourth)).unwrap_err(),
        "no such held post"
    );
    assert_eq!(
        confirmed(
            &mut server,
            serde_json::json!({"v":1,"op":"outbox_decline","id":fourth})
        )
        .unwrap_err(),
        "no such held post"
    );
    // The two posts and the status line's logged set.
    assert_eq!(messages(&server, "cedar").len(), 3);
    assert!(held_list(&mut server).is_empty());
}

#[test]
fn an_approval_after_leaving_the_network_sends_nothing_and_keeps_the_row() {
    let (_fixture, mut server, outside, _) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let id = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    server.fleet_db().unwrap().leave_network(&outside).unwrap();
    assert_eq!(
        confirmed(
            &mut server,
            serde_json::json!({"v":1,"op":"outbox_approve","id":id})
        )
        .unwrap_err(),
        "that network was left"
    );
    assert!(messages(&server, "cedar").is_empty());
    assert_eq!(held_list(&mut server).len(), 1);
}

#[test]
fn a_held_turn_is_sent_with_its_round_at_approval() {
    let (_fixture, mut server, outside, _) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let sam = serde_json::json!({"kind":"human","name":"sam"});
    written(&mut server, serde_json::json!({"v":1,"op":"deliberation_convene","room":"panel","title":"Panel","author":sam,"kind":"text","seats":[sam, wren],"network":outside}))
        .unwrap();
    let id = held_id(
        server
            .dispatch(held_write("deliberation_turn", "panel", &wren))
            .unwrap(),
    );
    let mut approve = serde_json::json!({"v":1,"op":"outbox_approve","id":id,"as":sam});
    // A turn is its seat's: the person approves it, and it is sent as that seat.
    assert_eq!(
        confirmed(&mut server, approve.clone()).unwrap_err(),
        "a held turn is sent as its seat"
    );
    approve.as_object_mut().unwrap().remove("as");
    let sent = confirmed(&mut server, approve).unwrap();
    assert!(sent.seq.is_some());
    let posted = messages(&server, "panel");
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0].author.name, "wren");
    let view = sent.deliberation.unwrap();
    assert_eq!(view.posted.len(), 1);
    assert_eq!(view.turns[0].round, 1);
    assert_eq!(view.turns[0].seqs, vec![sent.seq.unwrap()]);
    assert!(held_list(&mut server).is_empty());
}

#[test]
fn a_network_holds_at_most_a_hundred_writes_through_the_socket() {
    let (_fixture, mut server, _, _) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    for _ in 0..radio_rooms::HELD_MAX {
        held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    }
    assert_eq!(
        server
            .dispatch(held_write("post", "cedar", &wren))
            .unwrap_err(),
        "too many posts held for that network; at most 100"
    );
    assert_eq!(held_list(&mut server).len(), radio_rooms::HELD_MAX);
    // The cap is per network: a write drafted locally into the internal room is still held.
    let mut drafted = held_write("post", "birch", &wren);
    drafted["drafted_from"] = serde_json::json!("local");
    held_id(server.dispatch(drafted).unwrap());
}

#[test]
fn a_held_post_into_a_cached_room_is_queued_at_approval() {
    let (_fixture, mut server, outside, _) = held_fixture();
    let at = now().unwrap();
    server
        .store
        .cache_push(
            &outside,
            "home",
            &"a".repeat(64),
            &radio_rooms::CachedPush {
                room: "garden".into(),
                title: "Garden".into(),
                created: at,
                after: 0,
                from_start: true,
                messages: vec![radio_rooms::Message {
                    seq: 1,
                    kind: radio_rooms::MessageKind::Post,
                    author_host: "home".into(),
                    author: radio_rooms::Author::human("member"),
                    body: "First".into(),
                    sent_at: at,
                    delivered_at: None,
                }],
                status: vec![],
                quotes: Default::default(),
            },
            at,
        )
        .unwrap();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let id = held_id(
        server
            .dispatch(held_write("post", "garden", &wren))
            .unwrap(),
    );
    assert!(server.store.outbox("garden").unwrap().is_empty());
    let sent = confirmed(
        &mut server,
        serde_json::json!({"v":1,"op":"outbox_approve","id":id}),
    )
    .unwrap();
    assert_eq!(sent.queued, Some(true));
    let queued = server.store.outbox("garden").unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(Some(queued[0].post_id.clone()), sent.post_id);
    assert!(held_list(&mut server).is_empty());
}

#[test]
fn a_held_turn_whose_seat_was_bound_elsewhere_since_is_refused_at_approval() {
    let (_fixture, mut server, outside, inside) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let sam = serde_json::json!({"kind":"human","name":"sam"});
    written(&mut server, serde_json::json!({"v":1,"op":"deliberation_convene","room":"panel","title":"Panel","author":sam,"kind":"text","seats":[sam, wren],"network":outside}))
        .unwrap();
    let id = held_id(
        server
            .dispatch(held_write("deliberation_turn", "panel", &wren))
            .unwrap(),
    );
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"register","app":"lantern","app_version":"1.1","members":[
                {"kind":"helper","name":"juniper","network":outside},
                {"kind":"helper","name":"wren","network":inside}
            ]}),
        )
        .unwrap();
    assert_eq!(
        confirmed(
            &mut server,
            serde_json::json!({"v":1,"op":"outbox_approve","id":id})
        )
        .unwrap_err(),
        "the member is bound to another network"
    );
    assert!(messages(&server, "panel").is_empty());
    assert_eq!(held_list(&mut server).len(), 1);
    // A seat no app registers any more is refused too.
    server
        .dispatch(serde_json::json!({"v":1,"op":"register","app":"lantern","app_version":"1.2","members":[]}))
        .unwrap();
    assert_eq!(
        confirmed(
            &mut server,
            serde_json::json!({"v":1,"op":"outbox_approve","id":id})
        )
        .unwrap_err(),
        "not a member"
    );
    assert_eq!(held_list(&mut server).len(), 1);
}

#[test]
fn an_approval_into_a_cached_room_refuses_a_name_its_home_would_refuse() {
    let (_fixture, mut server, outside, _) = held_fixture();
    let at = now().unwrap();
    server
        .store
        .cache_push(
            &outside,
            "home",
            &"a".repeat(64),
            &radio_rooms::CachedPush {
                room: "garden".into(),
                title: "Garden".into(),
                created: at,
                after: 0,
                from_start: true,
                messages: vec![radio_rooms::Message {
                    seq: 1,
                    kind: radio_rooms::MessageKind::Post,
                    author_host: "home".into(),
                    author: radio_rooms::Author::human("member"),
                    body: "First".into(),
                    sent_at: at,
                    delivered_at: None,
                }],
                status: vec![],
                quotes: Default::default(),
            },
            at,
        )
        .unwrap();
    let long = "é".repeat(40);
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"register","app":"lantern","app_version":"1.1","members":[
                {"kind":"helper","name":"wren"},
                {"kind":"helper","name":long,"network":outside}
            ]}),
        )
        .unwrap();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let id = held_id(
        server
            .dispatch(held_write("post", "garden", &wren))
            .unwrap(),
    );
    assert_eq!(
        confirmed(&mut server, serde_json::json!({"v":1,"op":"outbox_approve","id":id,"as":{"kind":"helper","name":long}}))
            .unwrap_err(),
        "not a name"
    );
    assert!(server.store.outbox("garden").unwrap().is_empty());
    assert_eq!(held_list(&mut server).len(), 1);
}

fn held_room(room: &str, network: &str, author: Option<&serde_json::Value>) -> serde_json::Value {
    let mut request =
        serde_json::json!({"v":1,"op":"create_room","room":room,"title":"Porch","network":network});
    if let Some(author) = author {
        request["author"] = author.clone();
    }
    request
}

fn held_convene(room: &str, network: &str, author: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({"v":1,"op":"deliberation_convene","room":room,"title":"Which way?",
        "author":author,"kind":"list","n":2,"seats":[author,{"kind":"human","name":"sam"}],
        "time_box":"15m","network":network})
}

#[test]
fn an_unbound_members_room_and_convene_in_an_external_network_are_held() {
    let (_fixture, mut server, outside, _) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let room = held_id(
        server
            .dispatch(held_room("porch", &outside, Some(&wren)))
            .unwrap(),
    );
    let convene = held_id(
        server
            .dispatch(held_convene("stoop", &outside, &wren))
            .unwrap(),
    );
    for opened in ["porch", "stoop"] {
        assert_eq!(server.store.room(opened).unwrap(), None, "{opened}");
        assert_eq!(server.store.deliberation(opened).unwrap(), None);
    }
    let listed = held_list(&mut server);
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["id"], room);
    assert_eq!(listed[0]["kind"], "room");
    assert_eq!(listed[0]["room"], "porch");
    assert_eq!(listed[0]["network"], outside);
    assert_eq!(listed[0]["body"], "Porch");
    assert_eq!(listed[0]["author"], wren);
    assert!(listed[0].get("convene").is_none());
    assert_eq!(listed[1]["id"], convene);
    assert_eq!(listed[1]["kind"], "convene");
    assert_eq!(listed[1]["body"], "Which way?");
    assert_eq!(
        listed[1]["convene"],
        serde_json::json!({"kind":"list","n":2,"seats":[wren,{"kind":"human","name":"sam"}],"time_box":"15m"})
    );
    // A convene its terms refuse is refused, not held, and so is a room id already taken.
    let mut bad = held_convene("yard", &outside, &wren);
    bad["n"] = serde_json::json!(99);
    assert!(server.dispatch(bad).is_err());
    assert_eq!(
        server
            .dispatch(held_room("cedar", &outside, Some(&wren)))
            .unwrap_err(),
        "the room already exists"
    );
    assert_eq!(held_list(&mut server).len(), 2);
}

#[test]
fn bound_members_the_person_and_internal_networks_open_rooms_at_once() {
    let (_fixture, mut server, outside, inside) = held_fixture();
    let juniper = serde_json::json!({"kind":"helper","name":"juniper"});
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let sam = serde_json::json!({"kind":"human","name":"sam"});
    for (room, network, author) in [
        ("porch", &outside, Some(&juniper)),
        ("deck", &outside, Some(&sam)),
        ("shed", &outside, None),
        ("loft", &inside, Some(&wren)),
    ] {
        let request = held_room(room, network, author);
        // The person's own room waits for them in Radio's alert; no room here is held.
        let answer = if author.is_none_or(|author| *author == sam) {
            confirmed(&mut server, request).unwrap()
        } else {
            server.dispatch(request).unwrap()
        };
        assert_eq!((answer.held, answer.confirming), (None, None), "{room}");
        assert!(server.store.room(room).unwrap().is_some(), "{room}");
    }
    for (room, network, author) in [("stoop", &outside, &juniper), ("attic", &inside, &wren)] {
        let answer = server
            .dispatch(held_convene(room, network, author))
            .unwrap();
        assert_eq!(answer.held, None, "{room}");
        assert!(server.store.deliberation(room).unwrap().is_some(), "{room}");
    }
    // A named author is checked as a member, and its binding comes before the hold.
    assert_eq!(
        server
            .dispatch(held_room("cellar", &inside, Some(&juniper)))
            .unwrap_err(),
        "the member is bound to another network"
    );
    assert_eq!(server.store.room("cellar").unwrap(), None);
    // A draft the hold would take is still refused first for a member bound elsewhere.
    let mut drafted = held_room("cellar", &inside, Some(&juniper));
    drafted["drafted_from"] = serde_json::json!("local");
    assert_eq!(
        server.dispatch(drafted).unwrap_err(),
        "the member is bound to another network"
    );
    assert_eq!(server.store.room("cellar").unwrap(), None);
    assert_eq!(
        server
            .dispatch(held_room(
                "cellar",
                &outside,
                Some(&serde_json::json!({"kind":"helper","name":"nobody"}))
            ))
            .unwrap_err(),
        "not a member"
    );
    assert!(held_list(&mut server).is_empty());
}

#[test]
fn a_room_drafted_in_a_higher_network_is_held() {
    let (_fixture, mut server, outside, inside) = held_fixture();
    let juniper = serde_json::json!({"kind":"helper","name":"juniper"});
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let sam = serde_json::json!({"kind":"human","name":"sam"});
    let mut local = held_room("loft", &inside, Some(&wren));
    local["drafted_from"] = serde_json::json!("local");
    local["leak_check"] = serde_json::json!("passed");
    let id = held_id(server.dispatch(local).unwrap());
    let mut down = held_convene("stoop", &outside, &juniper);
    down["drafted_from"] = serde_json::json!(inside);
    held_id(server.dispatch(down).unwrap());
    let listed = held_list(&mut server);
    assert_eq!(listed[0]["id"], id);
    assert_eq!(listed[0]["drafted_from"], "local");
    assert_eq!(listed[0]["leak_check"], "passed");
    // The person's own rooms are never held; a room with no author is the person's.
    for (room, author) in [("attic", Some(&sam)), ("porch", None)] {
        let mut mine = held_room(room, &inside, author);
        mine["drafted_from"] = serde_json::json!("local");
        assert_eq!(server.dispatch(mine).unwrap().held, None);
    }
    let mut bad = held_room("yard", &inside, Some(&wren));
    bad["leak_check"] = serde_json::json!("not_run");
    assert_eq!(server.dispatch(bad).unwrap_err(), "not a leak check result");
    let mut bad = held_room("yard", &inside, Some(&wren));
    bad["drafted_from"] = serde_json::json!("nearby");
    assert_eq!(server.dispatch(bad).unwrap_err(), "not a network");
    assert_eq!(held_list(&mut server).len(), 2);
}

#[test]
fn approving_a_held_room_opens_it_once_and_declining_drops_it() {
    let (_fixture, mut server, outside, _) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let approve = |id: &str| serde_json::json!({"v":1,"op":"outbox_approve","id":id});
    let room = held_id(
        server
            .dispatch(held_room("porch", &outside, Some(&wren)))
            .unwrap(),
    );
    let mut chosen = approve(&room);
    chosen["as"] = serde_json::json!({"kind":"helper","name":"juniper"});
    assert_eq!(
        confirmed(&mut server, chosen).unwrap_err(),
        "a held room is opened by this computer"
    );
    let mut edited = approve(&room);
    edited["body"] = serde_json::json!("Front porch");
    assert_eq!(
        confirmed(&mut server, edited.clone()).unwrap_err(),
        "an edited post needs its leak check again"
    );
    assert_eq!(server.store.room("porch").unwrap(), None);
    edited["leak_check"] = serde_json::json!("passed");
    let opened = confirmed(&mut server, edited).unwrap();
    assert_eq!(opened.seq, None);
    let row = server.store.room("porch").unwrap().unwrap();
    assert_eq!(row.title, "Front porch");
    assert_eq!(row.home, server.host);
    assert_eq!(row.network, outside);
    assert_eq!(server.store.deliberation("porch").unwrap(), None);
    assert_eq!(
        confirmed(&mut server, approve(&room)).unwrap_err(),
        "no such held post"
    );
    // A held deliberation is convened at approval, its time box counted from then.
    let convene = held_id(
        server
            .dispatch(held_convene("stoop", &outside, &wren))
            .unwrap(),
    );
    let before = now().unwrap();
    confirmed(&mut server, approve(&convene)).unwrap();
    assert_eq!(
        server.store.room("stoop").unwrap().unwrap().title,
        "Which way?"
    );
    let state = server
        .dispatch(
            serde_json::json!({"v":1,"op":"deliberation_state","room":"stoop","networks":true}),
        )
        .unwrap()
        .deliberation
        .unwrap();
    let state = serde_json::to_value(state).unwrap();
    assert_eq!(state["kind"], "list");
    assert_eq!(
        state["seats"],
        serde_json::json!([wren, {"kind":"human","name":"sam"}])
    );
    assert_eq!(state["time_box"], "15m");
    let record: serde_json::Value =
        serde_json::from_str(&server.store.deliberation("stoop").unwrap().unwrap()).unwrap();
    assert!(
        record["time_box"]["convened_at"].as_f64().unwrap() >= before,
        "{record}"
    );
    // Declining drops it for good.
    let dropped = held_id(
        server
            .dispatch(held_room("shed", &outside, Some(&wren)))
            .unwrap(),
    );
    confirmed(
        &mut server,
        serde_json::json!({"v":1,"op":"outbox_decline","id":dropped}),
    )
    .unwrap();
    assert_eq!(
        confirmed(&mut server, approve(&dropped)).unwrap_err(),
        "no such held post"
    );
    assert_eq!(server.store.room("shed").unwrap(), None);
    assert!(held_list(&mut server).is_empty());
}

#[test]
fn a_refused_room_approval_opens_nothing_and_keeps_the_row() {
    let (_fixture, mut server, outside, _) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let approve = |id: &str| serde_json::json!({"v":1,"op":"outbox_approve","id":id});
    let taken = held_id(
        server
            .dispatch(held_room("porch", &outside, Some(&wren)))
            .unwrap(),
    );
    let convene = held_id(
        server
            .dispatch(held_convene("stoop", &outside, &wren))
            .unwrap(),
    );
    // The id was taken since.
    written(&mut server, held_room("porch", &outside, None)).unwrap();
    assert_eq!(
        confirmed(&mut server, approve(&taken)).unwrap_err(),
        "the room already exists"
    );
    // A seat unregistered since is refused at approval.
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"register","app":"lantern","app_version":"1.1","members":[
                {"kind":"helper","name":"juniper","network":outside}
            ]}),
        )
        .unwrap();
    assert_eq!(
        confirmed(&mut server, approve(&convene)).unwrap_err(),
        "not a member"
    );
    assert_eq!(server.store.room("stoop").unwrap(), None);
    // A left network refuses it too.
    server.fleet_db().unwrap().leave_network(&outside).unwrap();
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"register","app":"lantern","app_version":"1.2","members":[
                {"kind":"helper","name":"wren"}
            ]}),
        )
        .unwrap();
    assert_eq!(
        confirmed(&mut server, approve(&convene)).unwrap_err(),
        "that network was left"
    );
    assert_eq!(server.store.room("stoop").unwrap(), None);
    assert_eq!(held_list(&mut server).len(), 2);
}

#[test]
fn held_rooms_count_toward_their_networks_hundred() {
    let (_fixture, mut server, outside, _) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    for _ in 0..radio_rooms::HELD_MAX - 1 {
        held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    }
    held_id(
        server
            .dispatch(held_room("porch", &outside, Some(&wren)))
            .unwrap(),
    );
    assert_eq!(
        server
            .dispatch(held_convene("stoop", &outside, &wren))
            .unwrap_err(),
        "too many posts held for that network; at most 100"
    );
    assert_eq!(
        server
            .dispatch(held_write("post", "cedar", &wren))
            .unwrap_err(),
        "too many posts held for that network; at most 100"
    );
}

#[test]
fn about_and_log_read_use_the_state_files_and_name_a_stop() {
    let fixture = Fixture::new();
    let mut server = fixture.bind();
    let about = serde_json::json!({"v":1,"op":"about"});
    let log_read = serde_json::json!({"v":1,"op":"log_read","after":0});
    assert_eq!(
        server.dispatch(log_read.clone()).unwrap_err(),
        crate::log::UNREADABLE
    );
    let bare = server.dispatch(about.clone()).unwrap().about.unwrap();
    assert_eq!((bare.state.as_str(), bare.installed_by), ("running", None));
    let state = fixture.0.join("state");
    let clients = state.join("clients");
    fs::create_dir_all(&clients).unwrap();
    fs::write(
        state.join("install.json"),
        r#"{"version":"0.4.0","sha256":"00","path":"/x","installed_by":"wren-notes","at":1,"previous":null}"#,
    )
    .unwrap();
    fs::write(
        clients.join("aster.json"),
        r#"{"app":"aster","app_version":"1.1","majors":[1],"handler":"/h","at":1}"#,
    )
    .unwrap();
    fs::write(state.join("radio.log"), "one\ntwo\n").unwrap();
    server = server
        .with_clients_dir(clients)
        .with_state_files(state.join("radio.log"), state.join("install.json"));
    let page = server.dispatch(log_read).unwrap().log.unwrap();
    assert_eq!(
        (page.lines, page.cursor),
        (vec!["one".into(), "two".into()], 8)
    );
    server.stopping().store(true, Ordering::SeqCst);
    let named = server.dispatch(about).unwrap().about.unwrap();
    assert_eq!(named.state, "stopping");
    assert_eq!(named.installed_by.as_deref(), Some("wren-notes"));
    assert_eq!(named.installed_version.as_deref(), Some("0.4.0"));
    assert_eq!(named.apps.len(), 1);
    assert_eq!(named.version, env!("CARGO_PKG_VERSION"));
}

#[test]
fn about_names_this_computer_and_counts_each_apps_members() {
    let fixture = Fixture::new();
    let clients = fixture.0.join("state/clients");
    fs::create_dir_all(&clients).unwrap();
    for app in ["aster", "birch"] {
        fs::write(
            clients.join(format!("{app}.json")),
            format!(r#"{{"app":"{app}","app_version":"1.0","majors":[1],"handler":"/h","at":1}}"#),
        )
        .unwrap();
    }
    let mut server = fixture.bind().with_clients_dir(clients);
    let fern = serde_json::json!({"kind":"helper","name":"fern"});
    let moss = serde_json::json!({"kind":"helper","name":"moss"});
    server
        .dispatch(serde_json::json!({"v":1,"op":"register","app":"aster","app_version":"1.0","members":[fern,moss]}))
        .unwrap();
    server
        .dispatch(serde_json::json!({"v":1,"op":"register","app":"cedar","app_version":"1.0","members":[fern]}))
        .unwrap();
    let about = server
        .dispatch(serde_json::json!({"v":1,"op":"about"}))
        .unwrap()
        .about
        .unwrap();
    assert_eq!(about.name.as_deref(), Some("test-host"));
    let counts: Vec<_> = about
        .apps
        .iter()
        .map(|entry| (entry.app.as_str(), entry.members))
        .collect();
    assert_eq!(counts, [("aster", Some(2)), ("birch", Some(0))]);
    rusqlite::Connection::open(fixture.db())
        .unwrap()
        .execute_batch("DROP TABLE members")
        .unwrap();
    let unread = server
        .dispatch(serde_json::json!({"v":1,"op":"about"}))
        .unwrap()
        .about
        .unwrap();
    assert_eq!(unread.name.as_deref(), Some("test-host"));
    assert!(unread.apps.iter().all(|entry| entry.members.is_none()));
    assert_eq!(unread.apps.len(), 2);
}

fn counted_turn_view(mut send: impl FnMut(serde_json::Value) -> serde_json::Value) {
    let sam = serde_json::json!({"kind":"human","name":"sam"});
    let fern = serde_json::json!({"kind":"helper","name":"fern"});
    assert_eq!(
        send(
            serde_json::json!({"v":1,"op":"register","app":"lantern","app_version":"1","members":[fern]})
        )["ok"],
        true
    );
    let body = "```deliberation\nposition: propose\ndraft: \"Plant trees\"\n```";
    assert_eq!(
        send(
            serde_json::json!({"v":1,"op":"deliberation_convene","room":"council","title":"Council","author":sam,"kind":"text","seats":[sam,fern]})
        )["ok"],
        true
    );
    let sent = send(
        serde_json::json!({"v":1,"op":"deliberation_turn","room":"council","author":sam,"body":body}),
    );
    let plain =
        send(serde_json::json!({"v":1,"op":"post","room":"council","author":fern,"body":body}));
    let view = send(serde_json::json!({"v":1,"op":"deliberation_state","room":"council"}));
    let read = send(serde_json::json!({"v":1,"op":"read","room":"council"}));
    assert_eq!(
        sent["deliberation"]["turns"],
        serde_json::json!([{"round":1,"seqs":[sent["seq"]]}])
    );
    assert_eq!(view["deliberation"]["turns"], sent["deliberation"]["turns"]);
    assert_eq!(read["messages"].as_array().unwrap().len(), 2);
    assert_ne!(plain["seq"], sent["seq"]);
}

fn counted_held_turn_view(
    outside: &str,
    mut send: impl FnMut(serde_json::Value) -> serde_json::Value,
) {
    let sam = serde_json::json!({"kind":"human","name":"sam"});
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    assert_eq!(
        send(
            serde_json::json!({"v":1,"op":"deliberation_convene","room":"panel","title":"Panel","author":sam,"kind":"text","seats":[sam,wren],"network":outside})
        )["ok"],
        true
    );
    let held = send(held_write("deliberation_turn", "panel", &wren));
    let mut turn = held_write("deliberation_turn", "panel", &sam);
    turn.as_object_mut().unwrap().remove("drafted_from");
    assert_eq!(send(turn)["ok"], true);
    assert_eq!(
        send(
            serde_json::json!({"v":1,"op":"deliberation_step","room":"panel","author":sam,"networks":true})
        )["ok"],
        true
    );
    let sent = send(serde_json::json!({"v":1,"op":"outbox_approve","id":held["held_id"]}));
    let state =
        send(serde_json::json!({"v":1,"op":"deliberation_state","room":"panel","networks":true}));
    assert_eq!(
        sent["deliberation"]["turns"],
        serde_json::json!([{"round":1,"seqs":[1]},{"round":2,"seqs":[sent["seq"]]}])
    );
    assert_eq!(
        state["deliberation"]["turns"],
        sent["deliberation"]["turns"]
    );
}

#[test]
fn socket_turn_views_list_only_counted_message_seqs() {
    let fixture = Fixture::new();
    let worker = start(fixture.bind(), 6);
    counted_turn_view(|value| call(&fixture.socket(), value));
    worker.join().unwrap();
}

#[test]
fn socket_held_turn_counts_in_the_round_open_at_release() {
    let (fixture, mut server, outside, _) = held_fixture();
    fs::create_dir_all(fixture.socket().parent().unwrap()).unwrap();
    server.listener = Some(UnixListener::bind(fixture.socket()).unwrap());
    // The approval answers `confirming`; its confirmed result is applied after that request.
    let (settled_tx, settled) = std::sync::mpsc::channel();
    let worker = thread::spawn(move || {
        for _ in 0..6 {
            let (stream, _) = server.listener.as_ref().unwrap().accept().unwrap();
            server.serve_one(stream);
            for result in server.settle_confirmations() {
                settled_tx.send(result).unwrap();
            }
        }
    });
    counted_held_turn_view(&outside, |value| {
        let answer = call(&fixture.socket(), value);
        if answer["confirming"] != true {
            return answer;
        }
        let result = settled.recv_timeout(Duration::from_secs(5)).unwrap();
        serde_json::to_value(result.unwrap()).unwrap()
    });
    worker.join().unwrap();
}

#[test]
fn dispatch_turn_views_list_only_counted_message_seqs() {
    let fixture = Fixture::new();
    let mut server = room_network_server(&fixture);
    counted_turn_view(|value| serde_json::to_value(server.dispatch(value).unwrap()).unwrap());
}

#[test]
fn dispatch_held_turn_counts_in_the_round_open_at_release() {
    let (_fixture, mut server, outside, _) = held_fixture();
    counted_held_turn_view(&outside, |value| {
        serde_json::to_value(written(&mut server, value).unwrap()).unwrap()
    });
}

#[test]
fn computer_list_reports_unknown_and_stored_last_seen() {
    let fixture = Fixture::new();
    let mut server = fixture
        .bind()
        .with_link_dir(fixture.0.join("link"))
        .with_fleet_db(fixture.0.join("fleet.db"));
    server
        .apply(Request::FleetInit {
            name: "garden".into(),
        })
        .unwrap();
    let key = radio_link::SecretKey::generate().public().to_string();
    {
        let conn = rusqlite::Connection::open(fixture.0.join("fleet.db")).unwrap();
        conn.execute("INSERT INTO computers (key, name, state, invited_by, trusted, addrs, added) VALUES (?1, 'birch', 'accepted', NULL, 0, '[]', 0)", [&key]).unwrap();
    }
    let response = serde_json::to_value(server.apply(Request::ComputerList {}).unwrap()).unwrap();
    assert_eq!(
        response["computers"][0].get("last_seen"),
        Some(&serde_json::Value::Null)
    );
    server.fleet_db().unwrap().seen(&key, 123).unwrap();
    let response = serde_json::to_value(server.apply(Request::ComputerList {}).unwrap()).unwrap();
    assert_eq!(response["computers"][0]["last_seen"], 123);
}

/// Puts a computer named `name` in the network's waiting list, as a network code's join does.
fn network_waiter(server: &mut Server, network: &str, name: &str) -> radio_link::SecretKey {
    let newcomer = radio_link::SecretKey::generate();
    network_waits(server, network, name, &newcomer);
    newcomer
}

/// The computer that holds `newcomer` asks to join `network` and waits for an answer.
fn network_waits(server: &mut Server, network: &str, name: &str, newcomer: &radio_link::SecretKey) {
    let created = server
        .dispatch(serde_json::json!({"v":1,"op":"network_code_create","network":network}))
        .unwrap();
    let code = radio_link::code::NetworkCode::parse(created.code.as_deref().unwrap()).unwrap();
    let (mut db, founder) = server.network_store_and_key(network).unwrap();
    let consent = radio_link::membership::consent(
        newcomer,
        network,
        &founder.public().to_string(),
        name,
        &[],
    );
    db.admit_network(
        &founder,
        &code,
        &newcomer.public(),
        name,
        &[],
        &consent,
        now().unwrap(),
    )
    .unwrap();
}

/// An internal network with a room `garden` on it and an accepted computer `cedar`; answers the
/// network, this computer's key in it and cedar's key.
fn invite_fixture() -> (Fixture, Server, String, String, radio_link::SecretKey) {
    let (fixture, mut server, network) = relay_fixture();
    written(
        &mut server,
        room_network_open("create_room", "garden", &network),
    )
    .unwrap();
    let cedar = network_waiter(&mut server, &network, "cedar");
    server
        .dispatch(serde_json::json!({
            "v":1,"op":"network_computer_accept","network":network,"computer":cedar.public().to_string()
        }))
        .unwrap();
    let opener = server
        .network_store_and_key(&network)
        .unwrap()
        .1
        .public()
        .to_string();
    (fixture, server, network, opener, cedar)
}

/// The rate a network has when its founder has set none.
const RATE: radio_rooms::Rate = radio_rooms::Rate {
    minute: 20,
    day: 600,
};

/// The network's own store, as its link holds it.
fn members(server: &Server, network: &str) -> Arc<Mutex<radio_link::fleet_db::FleetDb>> {
    Arc::new(Mutex::new(server.network_store_and_key(network).unwrap().0))
}

/// Invites `computer`, to which the person says yes, and answers who is in the room then.
fn room_invite(
    server: &mut Server,
    room: &str,
    computer: &str,
    networks: bool,
) -> Result<Vec<String>, String> {
    let invite = serde_json::json!({
        "v":1,"op":"room_invite","room":room,"computer":computer,"networks":networks
    });
    written(server, invite).map(|answer| {
        answer
            .participants
            .expect("room_invite answers its participants")
    })
}

#[test]
fn room_invite_adds_an_accepted_member_after_the_opener() {
    let (_fixture, mut server, _network, opener, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    let both = vec![opener.clone(), cedar.clone()];
    assert_eq!(
        room_invite(&mut server, "garden", &cedar, true),
        Ok(both.clone())
    );
    assert_eq!(
        room_invite(&mut server, "garden", &cedar, true),
        Ok(both.clone()),
        "a repeat changes nothing"
    );
    assert_eq!(
        room_invite(&mut server, "garden", &opener, true),
        Ok(both),
        "the opener is already in"
    );
    assert!(
        server.store.since("garden", 0, 500).unwrap().is_empty(),
        "an invitation posts no room message"
    );
}

#[test]
fn room_invite_refuses_in_order() {
    let (_fixture, mut server, network, _opener, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    let personal = room_post_network(&mut server);
    server
        .dispatch(serde_json::json!({"v":1,"op":"create_room","room":"porch","title":"Porch"}))
        .unwrap();
    written(
        &mut server,
        room_network_open("create_room", "hearth", &personal),
    )
    .unwrap();
    for (room, computer, networks, error) in [
        ("garden", cedar.as_str(), false, "no such room"),
        ("missing", cedar.as_str(), true, "no such room"),
        ("porch", "not a key", true, NO_INVITATIONS),
        ("hearth", "not a key", true, NO_INVITATIONS),
    ] {
        assert_eq!(
            room_invite(&mut server, room, computer, networks),
            Err(error.into()),
            "{room}"
        );
    }
    for bad in [
        String::new(),
        cedar.to_uppercase(),
        cedar[..63].to_owned(),
        "g".repeat(64),
    ] {
        assert_eq!(
            room_invite(&mut server, "garden", &bad, true),
            Err(NOT_COMPUTER_ID.into()),
            "{bad}"
        );
    }
    let waiting = network_waiter(&mut server, &network, "birch")
        .public()
        .to_string();
    let stranger = radio_link::SecretKey::generate().public().to_string();
    for outsider in [waiting, stranger] {
        assert_eq!(
            room_invite(&mut server, "garden", &outsider, true),
            Err(NOT_NETWORK_MEMBER.into())
        );
    }
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    for (room, computer) in [("garden", cedar.as_str()), ("missing", "not a key")] {
        assert_eq!(
            room_invite(&mut server, room, computer, true),
            Err(SHARED_NO_ROOMS.into()),
            "a shared computer refuses before any other check"
        );
    }
}

fn room_remove(
    server: &mut Server,
    room: &str,
    computer: &str,
    networks: bool,
) -> Result<Vec<String>, String> {
    server
        .dispatch(serde_json::json!({
            "v":1,"op":"room_remove","room":room,"computer":computer,"networks":networks
        }))
        .map(|answer| {
            answer
                .participants
                .expect("room_remove answers its participants")
        })
}

#[test]
fn room_remove_takes_a_participant_out_and_an_invitation_lets_it_back() {
    let (_fixture, mut server, network, opener, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    room_invite(&mut server, "garden", &cedar, true).unwrap();
    assert_eq!(
        room_remove(&mut server, "garden", &cedar, true),
        Ok(vec![opener.clone()])
    );
    assert_eq!(
        room_remove(&mut server, "garden", &cedar, true),
        Ok(vec![opener.clone()]),
        "a repeat changes nothing"
    );
    assert!(
        server.store.since("garden", 0, 500).unwrap().is_empty(),
        "a removal posts no room message"
    );
    let both = vec![opener.clone(), cedar.clone()];
    assert_eq!(
        room_invite(&mut server, "garden", &cedar, true),
        Ok(both),
        "the person may ask it back"
    );
    // A computer that is no longer accepted in the network can still be taken out of the room.
    let (mut db, _) = server.network_store_and_key(&network).unwrap();
    db.block(&cedar).unwrap();
    assert_eq!(
        room_invite(&mut server, "garden", &cedar, true),
        Err(NOT_NETWORK_MEMBER.into())
    );
    assert_eq!(
        room_remove(&mut server, "garden", &cedar, true),
        Ok(vec![opener])
    );
}

#[test]
fn room_remove_refuses_in_order() {
    let (_fixture, mut server, _network, opener, cedar) = invite_fixture();
    let cedar = cedar.public().to_string();
    let personal = room_post_network(&mut server);
    server
        .dispatch(serde_json::json!({"v":1,"op":"create_room","room":"porch","title":"Porch"}))
        .unwrap();
    written(
        &mut server,
        room_network_open("create_room", "hearth", &personal),
    )
    .unwrap();
    for (room, computer, networks, error) in [
        ("garden", cedar.as_str(), false, "no such room"),
        ("missing", cedar.as_str(), true, "no such room"),
        ("porch", "not a key", true, NO_PARTICIPANTS),
        ("hearth", "not a key", true, NO_PARTICIPANTS),
        ("garden", "not a key", true, NOT_COMPUTER_ID),
        ("garden", opener.as_str(), true, radio_rooms::HOME_STAYS),
        ("garden", cedar.as_str(), true, radio_rooms::NOT_PARTICIPANT),
    ] {
        assert_eq!(
            room_remove(&mut server, room, computer, networks),
            Err(error.into()),
            "{room} {computer}"
        );
    }
    assert_eq!(
        room_remove(&mut server, "garden", &cedar.to_uppercase(), true),
        Err(NOT_COMPUTER_ID.into())
    );
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    assert_eq!(
        room_remove(&mut server, "missing", "not a key", true),
        Err(SHARED_NO_ROOMS.into()),
        "a shared computer refuses before any other check"
    );
}

#[test]
fn nobody_joins_a_room_between_an_ask_and_its_approval() {
    let (_fixture, server, network, opener, cedar) = invite_fixture();
    let mut server = server.with_confirm(Some(answering(Answer::Confirmed).0));
    let cedar = cedar.public().to_string();
    marked(
        &mut server,
        serde_json::json!({"v":1,"op":"network_scope_set","network":network,"scope":"external"}),
    )
    .unwrap();
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"register","app":"lantern","app_version":"1.0","members":[
                {"kind":"helper","name":"wren"}
            ]}),
        )
        .unwrap();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    for (op, answer) in [("post", "outbox_approve"), ("status_set", "outbox_decline")] {
        let held = held_id(server.dispatch(held_write(op, "garden", &wren)).unwrap());
        let key = if op == "post" {
            cedar.clone()
        } else {
            let birch = network_waiter(&mut server, &network, "birch");
            server
                .dispatch(serde_json::json!({
                    "v":1,"op":"network_computer_accept","network":network,"computer":birch.public().to_string()
                }))
                .unwrap();
            birch.public().to_string()
        };
        assert_eq!(
            room_invite(&mut server, "garden", &key, true),
            Err(radio_rooms::ROOM_AWAITS_APPROVAL.into()),
            "{op}"
        );
        assert!(
            room_invite(&mut server, "garden", &opener, true).is_ok(),
            "one already in changes nothing"
        );
        confirmed(
            &mut server,
            serde_json::json!({"v":1,"op":answer,"id":held}),
        )
        .unwrap();
        let joined = room_invite(&mut server, "garden", &key, true).unwrap();
        assert_eq!(joined.last(), Some(&key), "{op}");
    }
}

#[test]
fn a_network_room_takes_posts_from_its_participants_only() {
    use radio_link::{
        room::{Incoming, RoomHome},
        wire::NO_ROOM,
    };
    let (fixture, mut server, network, opener, cedar) = invite_fixture();
    let cedar_id = cedar.public().to_string();
    room_invite(&mut server, "garden", &cedar_id, true).unwrap();
    server
        .dispatch(serde_json::json!({"v":1,"op":"create_room","room":"porch","title":"Porch"}))
        .unwrap();
    server
        .store
        .create_room("elsewhere", "test-host", "Room", 1.0, &"ef".repeat(32))
        .unwrap();
    let (wake, woken) = std::sync::mpsc::sync_channel(1);
    let home = room_home::NetworkHome::open(
        room_home::LinkStore::new(&fixture.db(), None),
        "test-host".into(),
        network.clone(),
        opener,
        wake,
        members(&server, &network),
        crate::server::shared_links::SharedLinks::none(),
    );
    let mut post = member_room_post();
    post.author_kind = "helper".into();
    let stranger = radio_link::SecretKey::generate().public();
    let other_network = "cd".repeat(32);
    for (room, from, arrived_on) in [
        ("garden", stranger, network.as_str()),
        ("garden", cedar.public(), other_network.as_str()),
        ("porch", cedar.public(), network.as_str()),
        ("elsewhere", cedar.public(), network.as_str()),
        ("missing", cedar.public(), network.as_str()),
    ] {
        post.room = room.into();
        let incoming = Incoming {
            from,
            from_name: "cedar",
            network: arrived_on,
            post: &post,
        };
        assert_eq!(home.post(&incoming), Err(NO_ROOM), "{room} from {from}");
    }
    for room in ["garden", "porch", "elsewhere"] {
        assert!(
            server.store.since(room, 0, 500).unwrap().is_empty(),
            "{room}"
        );
    }
    post.room = "garden".into();
    post.author_kind = "human".into();
    let human = Incoming {
        from: cedar.public(),
        from_name: "cedar",
        network: &network,
        post: &post,
    };
    assert_eq!(
        home.post(&human),
        Err(radio_link::wire::BAD_POST),
        "another network's author is never the person here"
    );
    post.author_kind = "hidden".into();
    let incoming = Incoming {
        from: cedar.public(),
        from_name: "cedar",
        network: &network,
        post: &post,
    };
    assert_eq!(home.post(&incoming), Err(radio_link::wire::BAD_POST));
    assert!(server.store.since("garden", 0, 500).unwrap().is_empty());
    assert!(woken.try_recv().is_err(), "a refused post wakes nothing");
    post.author_kind = "helper".into();
    let incoming = Incoming {
        from: cedar.public(),
        from_name: "cedar",
        network: &network,
        post: &post,
    };
    assert_eq!(home.post(&incoming), Ok(1));
    assert!(
        woken.try_recv().is_ok(),
        "a post wakes the worker that pushes it on"
    );
    assert_eq!(home.post(&incoming), Ok(1), "a retried post keeps its seq");
    let read = server
        .dispatch(serde_json::json!({"v":1,"op":"read","room":"garden","networks":true}))
        .unwrap();
    let messages = read.messages.unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].author_host, "cedar");
    assert_eq!(messages[0].body, post.body);

    while woken.try_recv().is_ok() {}
    room_remove(&mut server, "garden", &cedar_id, true).unwrap();
    assert_eq!(
        home.post(&incoming),
        Err(NO_ROOM),
        "a removed computer is answered as if the room did not exist, its retries too"
    );
    assert!(woken.try_recv().is_err());
    assert_eq!(
        server.store.since("garden", 0, 500).unwrap().len(),
        1,
        "what it said before stays"
    );
}

#[test]
fn a_network_room_takes_status_edits_from_its_participants_only() {
    use radio_link::{
        room::{IncomingStatus, RoomHome},
        wire::{BAD_POST, NO_ROOM},
    };
    let (fixture, mut server, network, opener, cedar) = invite_fixture();
    room_invite(&mut server, "garden", &cedar.public().to_string(), true).unwrap();
    server
        .dispatch(serde_json::json!({"v":1,"op":"create_room","room":"porch","title":"Porch"}))
        .unwrap();
    let (wake, woken) = std::sync::mpsc::sync_channel(1);
    let home = room_home::NetworkHome::open(
        room_home::LinkStore::new(&fixture.db(), None),
        "test-host".into(),
        network.clone(),
        opener,
        wake,
        members(&server, &network),
        crate::server::shared_links::SharedLinks::none(),
    );
    let stranger = radio_link::SecretKey::generate().public();
    let time = (now().unwrap() * 1000.0) as u64;
    let edit = radio_link::wire::RoomStatusEdit {
        room: "garden".into(),
        id: "ab".repeat(16),
        author_kind: "helper".into(),
        author: "wren".into(),
        key: "work".into(),
        line: Some("Digging".into()),
        expires: None,
        sent: time,
        at: time,
    };
    let send = |edit: &radio_link::wire::RoomStatusEdit, from, arrived_on: &str| {
        home.status(&IncomingStatus {
            from,
            from_name: "cedar",
            network: arrived_on,
            edit,
        })
    };
    let changed = |change: fn(&mut radio_link::wire::RoomStatusEdit)| {
        let mut other = edit.clone();
        change(&mut other);
        other
    };
    assert_eq!(send(&edit, stranger, &network), Err(NO_ROOM));
    assert_eq!(send(&edit, cedar.public(), &"cd".repeat(32)), Err(NO_ROOM));
    for room in ["porch", "missing"] {
        let mut elsewhere = edit.clone();
        elsewhere.room = room.into();
        assert_eq!(send(&elsewhere, cedar.public(), &network), Err(NO_ROOM));
    }
    let human = changed(|edit| edit.author_kind = "human".into());
    assert_eq!(
        send(&human, cedar.public(), &network),
        Err(BAD_POST),
        "another network's author is never the person here"
    );
    let hidden = changed(|edit| edit.author_kind = "hidden".into());
    assert_eq!(send(&hidden, cedar.public(), &network), Err(BAD_POST));
    assert!(woken.try_recv().is_err(), "a refused edit wakes nothing");
    assert!(server.store.since("garden", 0, 500).unwrap().is_empty());
    assert_eq!(send(&edit, cedar.public(), &network), Ok(Some(1)));
    assert!(woken.try_recv().is_ok(), "an edit is pushed on at once");
    assert_eq!(
        send(&edit, cedar.public(), &network),
        Ok(Some(1)),
        "a retry"
    );
    let absent = changed(|edit| {
        edit.id = "cd".repeat(16);
        edit.key = "absent".into();
        edit.line = None;
    });
    assert_eq!(send(&absent, cedar.public(), &network), Ok(None));
    // A member here of the same kind and name is somebody else.
    server
        .dispatch(
            serde_json::json!({"v":1,"op":"register","app":"lantern","app_version":"1.0","members":[
                {"kind":"helper","name":"wren"}
            ]}),
        )
        .unwrap();
    assert_eq!(
        server.dispatch(serde_json::json!({
            "v":1,"op":"status_clear","room":"garden","networks":true,"key":"work",
            "author":{"kind":"helper","name":"wren"}
        })),
        Err(radio_rooms::OWNED.into())
    );
    assert_eq!(
        server.store.status("garden", now().unwrap()).unwrap().len(),
        1
    );
    room_remove(&mut server, "garden", &cedar.public().to_string(), true).unwrap();
    let late = changed(|edit| edit.id = "ef".repeat(16));
    assert_eq!(
        send(&late, cedar.public(), &network),
        Err(NO_ROOM),
        "a computer taken out of the room changes nothing in it"
    );
}

#[test]
fn a_network_home_whose_store_does_not_open_asks_for_a_retry() {
    use radio_link::{
        room::{Incoming, RoomHome},
        wire::ROOM_STORE,
    };
    let fixture = Fixture::new();
    let path = fixture.0.join("late.db");
    fs::create_dir_all(&path).unwrap();
    let (wake, _woken) = std::sync::mpsc::sync_channel(1);
    let network = "ab".repeat(32);
    let own = radio_link::SecretKey::generate().public();
    let members = radio_link::fleet_db::FleetDb::open(&fixture.0.join("members.db")).unwrap();
    let home = room_home::NetworkHome::open(
        room_home::LinkStore::new(&path, None),
        "test-host".into(),
        network.clone(),
        own.to_string(),
        wake,
        Arc::new(Mutex::new(members)),
        crate::server::shared_links::SharedLinks::none(),
    );
    let mut post = member_room_post();
    post.author_kind = "helper".into();
    let incoming = Incoming {
        from: own,
        from_name: "cedar",
        network: &network,
        post: &post,
    };
    assert_eq!(
        home.post(&incoming),
        Err(ROOM_STORE),
        "a fault the sender tries again, never a refusal that ends its post"
    );
}

/// `hearth`, a room of `network` that another computer keeps and this one caches, showing `status`.
fn cache_hearth(fixture: &Fixture, network: &str, status: Vec<radio_rooms::StatusLine>) {
    let own = radio_link::SecretKey::generate().public().to_string();
    let home = radio_link::SecretKey::generate().public().to_string();
    let time = now().unwrap();
    let push = radio_rooms::ParticipantPush {
        batch: radio_rooms::CachedPush {
            room: "hearth".into(),
            title: "Hearth".into(),
            created: time,
            after: 0,
            from_start: true,
            messages: Vec::new(),
            status,
            quotes: Default::default(),
        },
        after: 0,
        keys: vec![home.clone(), own.clone()],
        shared: None,
    };
    radio_rooms::RoomStore::open(&fixture.db())
        .unwrap()
        .cache_participant_push(network, &own, "maple", &home, &push, |_| None, RATE, time)
        .unwrap();
}

#[test]
fn the_alert_says_when_a_network_rooms_home_is_another_computer() {
    let (fixture, server, outside, _) = held_fixture();
    let (confirm, asked) = answering(Answer::Cancelled);
    let mut server = server.with_confirm(Some(confirm));
    cache_hearth(&fixture, &outside, Vec::new());
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    for room in ["hearth", "cedar"] {
        let id = held_id(server.dispatch(held_write("post", room, &wren)).unwrap());
        server.dispatch(approve_request(&id)).unwrap();
        server.settle_confirmations();
    }
    let asked = asked.lock().unwrap();
    let kept = "Kept by: another computer, which chooses who gets it, now and later";
    assert!(asked[0].message.contains(kept), "{}", asked[0].message);
    assert!(
        !asked[1].message.contains("Kept by"),
        "{}",
        asked[1].message
    );
}

#[test]
fn an_unbound_members_clear_leaves_only_for_a_line_the_room_shows() {
    let (fixture, mut server, outside, _) = held_fixture();
    let line = radio_rooms::StatusLine {
        key: "work".into(),
        line: "Digging".into(),
        set_by: radio_rooms::Author::member("helper", "wren"),
        set_at: now().unwrap(),
        expires_at: None,
        set_by_key: None,
    };
    cache_hearth(&fixture, &outside, vec![line]);
    let mut clear = |name: &str, key: &str| {
        server
            .dispatch(
                serde_json::json!({"v":1,"op":"status_clear","room":"hearth","key":key,
                "author":{"kind":"helper","name":name},"networks":true}),
            )
            .unwrap()
    };
    // The key is the member's own words, which nobody approved.
    let secret = clear("wren", "the-launch-is-friday");
    assert_eq!((secret.removed, secret.queued), (Some(false), None));
    assert_eq!(clear("wren", "work").queued, Some(true));
    // A member bound to the network writes there with no hold, as its posts do.
    assert_eq!(clear("juniper", "watering").queued, Some(true));
    let keys: Vec<_> = server
        .store
        .outbox("hearth")
        .unwrap()
        .into_iter()
        .map(|row| row.status_key.unwrap())
        .collect();
    assert_eq!(keys, ["work", "watering"]);
}

/// A push of `garden` as its home, `home`, sends it to a participant, `member`.
fn participant_push(home: &str, member: &str) -> radio_link::wire::RoomPush {
    let mut push = pushed_room();
    push.messages[0].author_host = home.into();
    push.messages[0].author_kind = "helper".into();
    push.participants = Some(radio_link::wire::PushedParticipants {
        after: 0,
        keys: vec![home.into(), member.into()],
    });
    push
}

#[test]
fn a_network_cache_takes_only_its_own_networks_rooms_and_names_authors_itself() {
    use radio_link::{
        room::{Cached, IncomingPush, RoomCache},
        wire::{BAD_POST, NO_ROOM},
    };
    let (fixture, mut server, network, own, cedar) = invite_fixture();
    let birch = network_waiter(&mut server, &network, "birch");
    server
        .dispatch(serde_json::json!({
            "v":1,"op":"network_computer_accept","network":network,"computer":birch.public().to_string()
        }))
        .unwrap();
    let cedar_id = cedar.public().to_string();
    let birch_id = birch.public().to_string();
    let (members, _) = server.network_store_and_key(&network).unwrap();
    let index = server.network_sync().unwrap().deliveries;
    let cache = room_cache::NetworkCache::open(
        &fixture.db(),
        index,
        Arc::new(Mutex::new(members)),
        network.clone(),
        (own.clone(), "test-host".into()),
        crate::server::shared_links::SharedLinks::none(),
    );
    let mut push = participant_push(&cedar_id, &own);
    push.room = "meadow".into();
    push.messages.push(radio_link::wire::PushedMessage {
        seq: 2,
        author_host: own.clone(),
        ..push.messages[0].clone()
    });
    push.messages.push(radio_link::wire::PushedMessage {
        seq: 3,
        author_host: birch_id.clone(),
        ..push.messages[0].clone()
    });
    push.participants.as_mut().unwrap().keys.push(birch_id);
    let send = |push: &radio_link::wire::RoomPush, arrived_on: &str| {
        cache.push(&IncomingPush {
            from: cedar.public(),
            from_name: "cedar",
            network: arrived_on,
            push,
        })
    };
    assert_eq!(send(&push, &"cd".repeat(32)), Err(NO_ROOM));
    let mut stranger = push.clone();
    stranger.messages[1].author_host = "ab".repeat(32);
    assert_eq!(send(&stranger, &network), Err(BAD_POST));
    let mut human = push.clone();
    human.messages[0].author_kind = "human".into();
    assert_eq!(send(&human, &network), Err(BAD_POST));
    assert!(server.store.room("meadow").unwrap().is_none());
    let mut here = push.clone();
    here.room = "garden".into();
    assert_eq!(
        send(&here, &network),
        Err(BAD_POST),
        "a room homed here is never filled from elsewhere, and its sender is not told it exists"
    );
    assert_eq!(
        send(&push, &network),
        Ok(Cached {
            through: 3,
            participants: Some(3),
        })
    );
    let shown: Vec<_> = server
        .store
        .since("meadow", 0, 10)
        .unwrap()
        .into_iter()
        .map(|message| message.author_host)
        .collect();
    let from_key = radio_link::wire::short_name(&birch.public().to_string());
    assert_eq!(shown, ["cedar", "test-host", &from_key]);
    rusqlite::Connection::open(server.fleet_db_path.as_ref().unwrap())
        .unwrap()
        .execute(
            "UPDATE networks SET state = 'left' WHERE id = ?1",
            [&network],
        )
        .unwrap();
    assert_eq!(send(&push, &network), Err(NO_ROOM), "a left network");
}

#[test]
fn an_invited_member_gets_the_room_and_its_new_messages_and_no_other_room() {
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let network = fixture.network.clone();
    let member_id = fixture.member_key.public().to_string();
    for room in ["garden", "unshared"] {
        written(
            &mut fixture.founder,
            room_network_open("create_room", room, &network),
        )
        .unwrap();
    }
    let who = serde_json::json!({"kind":"human","name":"wren"});
    let say = |server: &mut Server, room: &str, body: &str| {
        human_posted(
            server,
            serde_json::json!({
                "v":1,"op":"post","room":room,"networks":true,"author":who,"body":body
            }),
        );
    };
    say(&mut fixture.founder, "garden", "before the invitation");
    say(&mut fixture.founder, "unshared", "for nobody else");
    room_invite(&mut fixture.founder, "garden", &member_id, true).unwrap();
    let cached = |fixture: &RecordPushFixture, count: usize| {
        fixture.wait_for(|| {
            fixture
                .member
                .store
                .since("garden", 0, 10)
                .is_ok_and(|messages| messages.len() == count)
        });
    };
    cached(&fixture, 1);
    say(&mut fixture.founder, "garden", "after it");
    cached(&fixture, 2);

    // The participant's own post is numbered at the home and comes back like any other.
    let mut post = member_room_post();
    post.author_kind = "helper".into();
    let home = fixture
        .founder
        .network_store_and_key(&network)
        .unwrap()
        .1
        .public();
    let pusher = fixture
        .member
        .network_links_for_test()
        .node_for_test(&network)
        .unwrap()
        .room_pusher();
    assert_eq!(post_to_home(&pusher, home, &post), Ok(3));
    cached(&fixture, 3);

    let room = fixture.member.store.room("garden").unwrap().unwrap();
    let home_name = radio_link::wire::short_name(&home.to_string());
    assert_eq!((&room.home, &room.network), (&home_name, &network));
    let shown: Vec<_> = fixture
        .member
        .store
        .since("garden", 0, 10)
        .unwrap()
        .into_iter()
        .map(|message| (message.author_host, message.author.kind))
        .collect();
    assert_eq!(
        shown,
        [
            (home_name.clone(), "person".to_owned()),
            (home_name, "person".to_owned()),
            ("test-host".to_owned(), "helper".to_owned()),
        ],
        "the home by the name this network knows it by, its person as a person"
    );
    assert!(
        fixture.member.store.room("unshared").unwrap().is_none(),
        "a room nobody was invited to never leaves its home"
    );

    // Taken out of the room, it gets nothing more of it, though the link still brings it others.
    room_remove(&mut fixture.founder, "garden", &member_id, true).unwrap();
    say(&mut fixture.founder, "garden", "after the removal");
    room_invite(&mut fixture.founder, "unshared", &member_id, true).unwrap();
    fixture.wait_for(|| fixture.member.store.is_cached("unshared") == Ok(true));
    assert_eq!(
        fixture.member.store.since("garden", 0, 10).unwrap().len(),
        3,
        "it keeps what it had and is sent nothing new"
    );
    post.id = "8".repeat(32);
    assert_eq!(pusher.post(home, &post), Err(radio_link::wire::NO_ROOM));

    room_invite(&mut fixture.founder, "garden", &member_id, true).unwrap();
    cached(&fixture, 4);
}

#[test]
fn a_participant_that_never_heard_of_a_rate_keeps_every_message_it_allows() {
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let network = fixture.network.clone();
    written(
        &mut fixture.founder,
        room_network_open("create_room", "garden", &network),
    )
    .unwrap();
    // Straight into the store, so nothing but the room's own worker can tell the member.
    let (mut db, key) = fixture.founder.network_store_and_key(&network).unwrap();
    let rate = radio_link::fleet::Rate {
        minute: 40,
        day: 1200,
    };
    let version = db.set_rate(&key, rate).unwrap().body.version;
    let host = fixture.founder.host.clone();
    let author = radio_rooms::Author::member("helper", "wren");
    let time = now().unwrap();
    for _ in 0..30 {
        fixture
            .founder
            .store
            .post("garden", &host, &author, "hello", time)
            .unwrap();
    }
    let member = fixture.member_key.public().to_string();
    room_invite(&mut fixture.founder, "garden", &member, true).unwrap();
    fixture.wait_for(|| {
        let room = fixture.member.store.room("garden");
        room.is_ok_and(|room| room.is_some_and(|room| room.last_seq == 30))
    });
    let kept = fixture.member.store.since("garden", 0, 100).unwrap();
    assert_eq!(kept.len(), 30, "none was left out");
    let (held, _) = fixture.member.network_store_and_key(&network).unwrap();
    assert_eq!(held.fleet().unwrap().unwrap().body.version, version);
}

/// Says `op` with `rest` at `server`, into a room it holds a copy of, and answers the write's id.
fn queued(server: &mut Server, op: &str, rest: serde_json::Value) -> String {
    let mut request = serde_json::json!({"v":1,"op":op,"room":"garden","networks":true});
    request
        .as_object_mut()
        .unwrap()
        .extend(rest.as_object().unwrap().clone());
    let answer = written(server, request).unwrap();
    assert_eq!(answer.queued, Some(true), "{op}");
    answer.post_id.unwrap()
}

#[test]
fn a_participants_writes_wait_for_the_home_and_are_numbered_there_in_order() {
    let mut fixture = RecordPushFixture::with_relay_count(1);
    let network = fixture.network.clone();
    let member_id = fixture.member_key.public().to_string();
    written(
        &mut fixture.founder,
        room_network_open("create_room", "garden", &network),
    )
    .unwrap();
    room_invite(&mut fixture.founder, "garden", &member_id, true).unwrap();
    fixture.wait_for(|| fixture.member.store.is_cached("garden") == Ok(true));

    // The home goes away: what is written meanwhile waits, in the order it was written.
    fixture.stop_founder_link();
    let wren = serde_json::json!({"kind":"human","name":"wren"});
    // The person's own post waits for them in Radio's alert, and is queued once they confirm it.
    let posted = human_posted(
        &mut fixture.member,
        serde_json::json!({"v":1,"op":"post","room":"garden","networks":true,"author":wren,"body":"while you were away"}),
    );
    assert_eq!(posted.queued, Some(true));
    assert!(posted.post_id.is_some());
    queued(
        &mut fixture.member,
        "status_set",
        serde_json::json!({"author":wren,"key":"work","line":"Digging"}),
    );
    std::thread::sleep(Duration::from_millis(500));
    let waiting = fixture.member.store.outbox("garden").unwrap();
    assert_eq!(waiting.len(), 2);
    assert!(
        waiting
            .iter()
            .all(|row| row.seq.is_none() && row.failed_at.is_none()),
        "a home that is off is not a refusal: {waiting:?}"
    );
    fixture.start_founder_link();
    fixture.wait_for(|| {
        fixture
            .member
            .store
            .since("garden", 0, 10)
            .is_ok_and(|messages| messages.len() == 2)
            && fixture.member.store.outbox("garden").unwrap().is_empty()
    });
    let at_home = fixture.founder.store.since("garden", 0, 10).unwrap();
    let member = radio_link::wire::short_name(&member_id);
    let shown: Vec<_> = at_home
        .iter()
        .map(|message| {
            (
                message.author_host.as_str(),
                message.author.kind.as_str(),
                message.author.name.as_str(),
                message.body.as_str(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            (member.as_str(), "person", "wren", "while you were away"),
            (member.as_str(), "person", "wren", "work: Digging"),
        ],
        "the person at a participant's computer is a person here, never this computer's human"
    );
    let line = &fixture
        .member
        .store
        .status("garden", now().unwrap())
        .unwrap()[0];
    assert_eq!((line.key.as_str(), line.line.as_str()), ("work", "Digging"));

    queued(
        &mut fixture.member,
        "status_clear",
        serde_json::json!({"author":wren,"key":"work"}),
    );
    fixture.wait_for(|| {
        fixture
            .member
            .store
            .status("garden", now().unwrap())
            .is_ok_and(|lines| lines.is_empty())
    });
}

#[test]
fn a_computer_with_no_personal_link_still_drops_what_its_caches_keep_no_longer() {
    let (fixture, mut server, network, own, cedar) = invite_fixture();
    let cedar_id = cedar.public().to_string();
    let mut store = radio_rooms::RoomStore::open(&fixture.db()).unwrap();
    let old = now().unwrap() - 31.0 * 86400.0;
    let push = radio_rooms::ParticipantPush {
        batch: radio_rooms::CachedPush {
            room: "meadow".into(),
            title: "Meadow".into(),
            created: old,
            after: 0,
            from_start: true,
            messages: Vec::new(),
            status: Vec::new(),
            quotes: Default::default(),
        },
        after: 0,
        keys: vec![cedar_id.clone(), own.clone()],
        shared: None,
    };
    store
        .cache_participant_push(
            &network,
            &own,
            "cedar",
            &cedar_id,
            &push,
            |_| None,
            RATE,
            old,
        )
        .unwrap();
    assert!(server.link.is_none(), "no personal link runs here");
    let (mut client, stream) = UnixStream::pair().unwrap();
    client
        .write_all(b"{\"v\":1,\"op\":\"list_rooms\",\"networks\":true}\n")
        .unwrap();
    server.serve_one(stream);
    let mut line = String::new();
    BufReader::new(client).read_line(&mut line).unwrap();
    let response: Response = serde_json::from_str(&line).unwrap();
    let rooms: Vec<_> = response
        .rooms
        .unwrap()
        .into_iter()
        .map(|room| room.id)
        .collect();
    assert!(rooms.contains(&"garden".to_owned()), "{rooms:?}");
    assert!(!rooms.contains(&"meadow".to_owned()), "{rooms:?}");
}

#[test]
fn network_links_get_the_room_store_except_on_a_shared_computer() {
    let (_fixture, mut server, _network) = relay_fixture();
    assert_eq!(
        server.network_sync().unwrap().rooms,
        Some(server.rooms_db_path.clone())
    );
    server
        .fleet_db()
        .unwrap()
        .set_shared_computer(true)
        .unwrap();
    assert_eq!(server.network_sync().unwrap().rooms, None);
}

/// A confirmation backend that answers `answer` and records each alert it was asked to show.
fn answering(answer: Answer) -> (Arc<confirm::Confirm>, Arc<Mutex<Vec<Ask>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    let confirm: Arc<confirm::Confirm> = Arc::new(move |ask: &Ask| {
        seen.lock().unwrap().push(ask.clone());
        answer
    });
    (confirm, asked)
}

/// A backend that keeps each alert open until the test drops `release`, then answers Cancelled.
/// `shown` receives one message per alert put on screen.
fn holding() -> (
    Arc<confirm::Confirm>,
    std::sync::mpsc::Receiver<()>,
    std::sync::mpsc::Sender<()>,
) {
    let (shown_tx, shown) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let released = Mutex::new(released);
    let confirm: Arc<confirm::Confirm> = Arc::new(move |_: &Ask| {
        let _ = shown_tx.send(());
        let _ = released.lock().unwrap().recv();
        Answer::Cancelled
    });
    (confirm, shown, release)
}

/// Asks for one of the person's steps, checks that it waits for confirmation, then applies it as
/// the person confirmed it and answers the applied step's result.
fn confirmed(server: &mut Server, request: serde_json::Value) -> Result<Response, String> {
    let asked = server.dispatch(request)?;
    assert_eq!(asked.confirming, Some(true), "{asked:?}");
    assert_eq!((asked.seq, asked.declined), (None, None));
    assert_eq!((&asked.network, &asked.known_relays), (&None, &None));
    let mut settled = server.settle_confirmations();
    assert_eq!(settled.len(), 1);
    settled.pop().unwrap()
}

/// Changes a mark as the person confirms it, and answers the applied change's result. A server
/// with no alert of its own is given one that confirms.
pub(super) fn marked(server: &mut Server, request: serde_json::Value) -> Result<Response, String> {
    if server.confirm.is_none() {
        server.confirm = Some(answering(Answer::Confirmed).0);
    }
    confirmed(server, request)
}

/// Opens a room of `network` here in the store alone, where a step still waits for the person.
fn store_room(server: &mut Server, room: &str, network: &str) {
    let host = server.host.clone();
    server
        .store
        .create_room(room, &host, "Orchard", now().unwrap(), network)
        .unwrap();
}

impl Server {
    /// Answers `request` as [`written`] does: a step that waits for the person is confirmed by them.
    pub(super) fn stepped(&mut self, request: serde_json::Value) -> Result<Response, String> {
        written(self, request)
    }
}

/// Makes a write of the person's: as they confirm it when it waits for them, whatever alert the
/// server has, and as `dispatch` does otherwise.
pub(super) fn written(server: &mut Server, request: serde_json::Value) -> Result<Response, String> {
    let kept = server.confirm.replace(answering(Answer::Confirmed).0);
    let answer = match server.dispatch(request) {
        Ok(asked) if asked.confirming == Some(true) => server.settle_confirmations().remove(0),
        answer => answer,
    };
    server.confirm = kept;
    answer
}

/// Asks for a post by the person into another network's room, and applies it as they confirmed it.
fn human_posted(server: &mut Server, request: serde_json::Value) -> Response {
    server.confirm = Some(answering(Answer::Confirmed).0);
    confirmed(server, request).unwrap()
}

fn approve_request(id: &str) -> serde_json::Value {
    serde_json::json!({"v":1,"op":"outbox_approve","id":id})
}

fn decline_request(id: &str) -> serde_json::Value {
    serde_json::json!({"v":1,"op":"outbox_decline","id":id})
}

#[test]
fn an_approval_over_the_socket_changes_nothing_until_confirmed() {
    let (_fixture, mut server, _, _) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let id = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    let asked = server.dispatch(approve_request(&id)).unwrap();
    assert_eq!(asked.confirming, Some(true));
    assert_eq!(
        serde_json::to_value(&asked).unwrap(),
        serde_json::json!({"ok":true,"confirming":true})
    );
    assert_eq!(held_list(&mut server).len(), 1);
    assert!(messages(&server, "cedar").is_empty());
}

#[test]
fn a_decline_over_the_socket_changes_nothing_until_confirmed() {
    let (_fixture, mut server, _, _) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let id = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    let asked = server.dispatch(decline_request(&id)).unwrap();
    assert_eq!(
        serde_json::to_value(&asked).unwrap(),
        serde_json::json!({"ok":true,"confirming":true})
    );
    assert_eq!(held_list(&mut server).len(), 1);
    let settled = server.settle_confirmations();
    assert_eq!(settled.len(), 1);
    assert_eq!(settled[0].as_ref().unwrap().declined, Some(true));
    assert!(held_list(&mut server).is_empty());
    assert!(messages(&server, "cedar").is_empty());
}

#[test]
fn a_confirmed_approval_applies_the_asked_step_once() {
    let (_fixture, server, _, _) = held_fixture();
    let (confirm, asked) = answering(Answer::Confirmed);
    let mut server = server.with_confirm(Some(confirm));
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let id = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    let other = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    server.dispatch(approve_request(&id)).unwrap();
    assert!(messages(&server, "cedar").is_empty());
    let settled = server.settle_confirmations();
    assert_eq!(settled.len(), 1);
    let posted = messages(&server, "cedar");
    assert_eq!(posted.len(), 1);
    assert_eq!(settled[0].as_ref().unwrap().seq, Some(posted[0].seq));
    assert_eq!(posted[0].body, "hello");
    assert!(server.settle_confirmations().is_empty());
    assert_eq!(messages(&server, "cedar").len(), 1);
    let listed = held_list(&mut server);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], other);
    assert_eq!(asked.lock().unwrap().len(), 1);
}

#[test]
fn a_cancelled_timed_out_or_failed_alert_keeps_the_row_held() {
    for answer in [Answer::Cancelled, Answer::TimedOut, Answer::Failed] {
        let (_fixture, server, _, _) = held_fixture();
        let (confirm, asked) = answering(answer);
        let mut server = server.with_confirm(Some(confirm));
        let wren = serde_json::json!({"kind":"helper","name":"wren"});
        let approved = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
        let declined = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
        server.dispatch(approve_request(&approved)).unwrap();
        server.dispatch(decline_request(&declined)).unwrap();
        assert!(server.settle_confirmations().is_empty(), "{answer:?}");
        assert_eq!(asked.lock().unwrap().len(), 2, "{answer:?}");
        assert_eq!(held_list(&mut server).len(), 2, "{answer:?}");
        assert!(messages(&server, "cedar").is_empty(), "{answer:?}");
    }
}

#[test]
fn with_no_alert_both_steps_are_refused_and_nothing_changes() {
    let (_fixture, server, _, _) = held_fixture();
    let mut server = server.with_confirm(None);
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let id = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    for request in [approve_request(&id), decline_request(&id)] {
        assert_eq!(server.dispatch(request).unwrap_err(), NO_CONFIRM);
    }
    assert_eq!(NO_CONFIRM, "this computer cannot show Radio's confirmation");
    // What can be checked with no change is still checked first.
    assert_eq!(
        server
            .dispatch(approve_request(&"0".repeat(32)))
            .unwrap_err(),
        "no such held post"
    );
    assert!(server.settle_confirmations().is_empty());
    assert_eq!(held_list(&mut server).len(), 1);
    assert!(messages(&server, "cedar").is_empty());
}

#[test]
fn a_second_ask_for_a_waiting_held_post_is_refused() {
    let (_fixture, server, _, _) = held_fixture();
    let (confirm, shown, release) = holding();
    let mut server = server.with_confirm(Some(confirm));
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let on_screen = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    let waiting = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    server.dispatch(approve_request(&on_screen)).unwrap();
    shown.recv_timeout(Duration::from_secs(5)).unwrap();
    server.dispatch(decline_request(&waiting)).unwrap();
    for id in [&on_screen, &waiting] {
        for request in [approve_request(id), decline_request(id)] {
            assert_eq!(server.dispatch(request).unwrap_err(), ALREADY_ASKED);
        }
    }
    assert_eq!(
        ALREADY_ASKED,
        "that held post already waits for confirmation"
    );
    drop(release);
    assert!(server.settle_confirmations().is_empty());
    assert_eq!(held_list(&mut server).len(), 2);
}

#[test]
fn at_most_sixteen_steps_wait_for_confirmation() {
    let (_fixture, server, _, _) = held_fixture();
    let (confirm, shown, release) = holding();
    let mut server = server.with_confirm(Some(confirm));
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let ids: Vec<_> = (0..WAITING_MAX + 2)
        .map(|_| held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap()))
        .collect();
    server.dispatch(approve_request(&ids[0])).unwrap();
    shown.recv_timeout(Duration::from_secs(5)).unwrap();
    for id in &ids[1..=WAITING_MAX] {
        assert_eq!(
            server.dispatch(approve_request(id)).unwrap().confirming,
            Some(true)
        );
    }
    assert_eq!(
        server
            .dispatch(decline_request(&ids[WAITING_MAX + 1]))
            .unwrap_err(),
        TOO_MANY_ASKS
    );
    assert_eq!(
        (WAITING_MAX, TOO_MANY_ASKS),
        (16, "too many steps wait for confirmation")
    );
    drop(release);
    assert!(server.settle_confirmations().is_empty());
    assert_eq!(held_list(&mut server).len(), WAITING_MAX + 2);
    assert!(messages(&server, "cedar").is_empty());
}

/// A backend that confirms every alert, with when each was shown and closed.
#[allow(clippy::type_complexity)]
fn timed() -> (Arc<confirm::Confirm>, Arc<Mutex<Vec<(Instant, Instant)>>>) {
    let alerts = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&alerts);
    let confirm: Arc<confirm::Confirm> = Arc::new(move |_: &Ask| {
        let shown = Instant::now();
        seen.lock().unwrap().push((shown, Instant::now()));
        Answer::Confirmed
    });
    (confirm, alerts)
}

/// Waits until `ready`, and fails with `what` when it does not come.
fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn radio_leaves_a_second_between_two_alerts() {
    let fixture = Fixture::new();
    assert_eq!(fixture.bind().alert_pause, confirm::ALERT_PAUSE);
    assert_eq!(confirm::ALERT_PAUSE, Duration::from_secs(1));
}

#[test]
fn the_next_alert_waits_for_the_pause() {
    let pause = Duration::from_millis(300);
    let (_fixture, server, _, _) = held_fixture();
    let (confirm, alerts) = timed();
    let mut server = server.with_confirm(Some(confirm)).with_alert_pause(pause);
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let ids: Vec<_> = (0..3)
        .map(|_| held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap()))
        .collect();
    server.dispatch(approve_request(&ids[0])).unwrap();
    server.dispatch(approve_request(&ids[1])).unwrap();
    // Asked with nothing left waiting: it takes the pause all the same.
    wait_until("two alerts are shown", || alerts.lock().unwrap().len() == 2);
    server.dispatch(approve_request(&ids[2])).unwrap();
    let settled = server.settle_confirmations();
    assert_eq!(settled.len(), 3);
    assert!(settled.iter().all(Result::is_ok), "{settled:?}");
    let alerts = alerts.lock().unwrap();
    for pair in alerts.windows(2) {
        assert!(pair[1].0 - pair[0].1 >= pause, "{alerts:?}");
    }
}

#[test]
fn the_pause_holds_up_neither_a_confirmed_step_nor_an_ask() {
    // A pause no test outlasts: the second alert is never shown.
    let (_fixture, server, _, _) = held_fixture();
    let (confirm, alerts) = timed();
    let mut server = server
        .with_confirm(Some(confirm))
        .with_alert_pause(Duration::from_secs(3600));
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let ids: Vec<_> = (0..2)
        .map(|_| held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap()))
        .collect();
    server.dispatch(approve_request(&ids[0])).unwrap();
    // `try_lock`, so a pause that kept the queue would fail this test and not hang it.
    wait_until("the first step is confirmed and the queue is free", || {
        let queue = server.confirmations.try_lock();
        queue.is_ok_and(|queue| queue.confirmed.len() == 1)
    });
    thread::sleep(Duration::from_millis(50));
    assert!(server.confirmations.try_lock().is_ok());
    assert_eq!(
        server
            .dispatch(approve_request(&ids[1]))
            .unwrap()
            .confirming,
        Some(true)
    );
    assert_eq!(
        server.dispatch(decline_request(&ids[1])).unwrap_err(),
        ALREADY_ASKED
    );
    let applied = server.apply_confirmed();
    assert_eq!(applied.len(), 1);
    assert!(applied[0].is_ok(), "{applied:?}");
    assert_eq!(messages(&server, "cedar").len(), 1);
    assert_eq!(alerts.lock().unwrap().len(), 1);
}

#[test]
fn an_alert_that_breaks_drops_its_step_and_the_next_is_shown() {
    let (_fixture, server, _, _) = held_fixture();
    let (shown_tx, shown) = std::sync::mpsc::channel::<()>();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let released = Mutex::new(released);
    let first = AtomicBool::new(true);
    let confirm: Arc<confirm::Confirm> = Arc::new(move |_: &Ask| {
        if first.swap(false, Ordering::SeqCst) {
            let _ = shown_tx.send(());
            let _ = released.lock().unwrap().recv();
            panic!("the alert broke");
        }
        Answer::Confirmed
    });
    let mut server = server.with_confirm(Some(confirm));
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let ids: Vec<_> = (0..=WAITING_MAX)
        .map(|_| held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap()))
        .collect();
    server.dispatch(approve_request(&ids[0])).unwrap();
    shown.recv_timeout(Duration::from_secs(5)).unwrap();
    // Every place is taken before the alert breaks, and nothing is asked for after it.
    for id in &ids[1..] {
        server.dispatch(approve_request(id)).unwrap();
    }
    drop(release);
    let settled = server.settle_confirmations();
    assert_eq!(settled.len(), WAITING_MAX);
    assert!(settled.iter().all(Result::is_ok), "{settled:?}");
    assert_eq!(
        held_list(&mut server).len(),
        1,
        "the broken alert's post stays held"
    );
    // Its step was dropped, so it can be asked for again.
    confirmed(&mut server, approve_request(&ids[0])).unwrap();
    assert!(held_list(&mut server).is_empty());
}

#[test]
fn the_alert_shows_the_edited_text_its_network_and_room() {
    let (_fixture, server, outside, _) = held_fixture();
    let (confirm, asked) = answering(Answer::Cancelled);
    let mut server = server.with_confirm(Some(confirm));
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let id = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    let edited = "Plant the cedar\n  beside the gate, <b>not</b> the fence";
    let mut approve = approve_request(&id);
    approve["body"] = serde_json::json!(edited);
    approve["leak_check"] = serde_json::json!("passed");
    approve["as"] = serde_json::json!({"kind":"helper","name":"juniper"});
    server.dispatch(approve).unwrap();
    server.settle_confirmations();
    server.dispatch(decline_request(&id)).unwrap();
    server.settle_confirmations();
    // An `as` that would break the alert's lines is shown on one line (and refused if confirmed).
    let mut forged = approve_request(&id);
    forged["as"] = serde_json::json!({"kind":"helper","name":"juniper\n\nForged text"});
    server.dispatch(forged).unwrap();
    server.settle_confirmations();
    let asked = asked.lock().unwrap();
    assert_eq!(
        asked[2].message,
        format!(
            "Network: {outside} (orchard)\nRoom: cedar\nKind: post\nFrom: helper wren\n\
             Sent as: helper juniper  Forged text\nText: 1 line, 5 bytes\n\nhello"
        )
    );
    assert_eq!(
        asked[..2],
        [
            Ask {
                confirm_label: "Approve".into(),
                header: "Approve a held post?".into(),
                message: format!(
                    "Network: {outside} (orchard)\nRoom: cedar\nKind: post\nFrom: helper wren\n\
                     Sent as: helper juniper\nText: 2 lines, {} bytes\n\n{edited}",
                    edited.len()
                ),
            },
            Ask {
                confirm_label: "Decline".into(),
                header: "Decline a held post?".into(),
                message: format!(
                    "Network: {outside} (orchard)\nRoom: cedar\nKind: post\nFrom: helper wren\n\
                     Text: 1 line, 5 bytes\n\nhello"
                ),
            },
        ]
    );
}

#[test]
fn a_confirmed_approval_no_longer_allowed_changes_nothing() {
    let (_fixture, mut server, outside, _) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let id = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    server.dispatch(approve_request(&id)).unwrap();
    server.fleet_db().unwrap().leave_network(&outside).unwrap();
    let settled = server.settle_confirmations();
    assert_eq!(settled, [Err("that network was left".to_owned())]);
    assert!(messages(&server, "cedar").is_empty());
    assert_eq!(held_list(&mut server).len(), 1);
}

#[test]
fn the_serve_loop_applies_a_confirmed_step_without_another_request() {
    let (fixture, server, _, _) = held_fixture();
    let log_path = fixture.0.join("radio.log");
    let mut server = server.with_log(Log::open(&log_path).unwrap());
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let id = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    fs::create_dir_all(fixture.socket().parent().unwrap()).unwrap();
    server.listener = Some(UnixListener::bind(fixture.socket()).unwrap());
    let stopping = server.stopping();
    let serving = thread::spawn(move || server.serve());
    let asked = call(&fixture.socket(), approve_request(&id));
    assert_eq!(asked, serde_json::json!({"ok":true,"confirming":true}));
    // The store is read directly, so no further request reaches the socket meanwhile.
    let reader = fixture.reader();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !reader.held_list(None).unwrap().is_empty() {
        assert!(
            Instant::now() < deadline,
            "the confirmed step was not applied"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(reader.since("cedar", 0, 10).unwrap().len(), 1);
    let listed = call(
        &fixture.socket(),
        serde_json::json!({"v":1,"op":"outbox_list"}),
    );
    assert_eq!(listed["held_posts"], serde_json::json!([]));
    stopping.store(true, Ordering::SeqCst);
    serving.join().unwrap();
    let log = fs::read_to_string(&log_path).unwrap();
    assert!(log.contains("confirmed"), "{log}");
    assert!(log.contains("applied"), "{log}");
    assert!(!log.contains("hello"), "{log}");
}

#[test]
fn the_serve_loop_prunes_old_caches_without_a_request() {
    let (fixture, mut server, outside, _) = held_fixture();
    // Stored as it came, forty days ago; no request reaches the socket after that.
    let long_ago = now().unwrap() - 40.0 * 86_400.0;
    server
        .store
        .cache_push(
            &outside,
            "home",
            &"a".repeat(64),
            &radio_rooms::CachedPush {
                room: "garden".into(),
                title: "Garden".into(),
                created: long_ago,
                after: 0,
                from_start: true,
                messages: vec![radio_rooms::Message {
                    seq: 1,
                    kind: radio_rooms::MessageKind::Post,
                    author_host: "home".into(),
                    author: radio_rooms::Author::human("member"),
                    body: "First".into(),
                    sent_at: long_ago,
                    delivered_at: None,
                }],
                status: vec![],
                quotes: Default::default(),
            },
            long_ago,
        )
        .unwrap();
    let reader = fixture.reader();
    assert_eq!(reader.is_cached("garden"), Ok(true));
    fs::create_dir_all(fixture.socket().parent().unwrap()).unwrap();
    server.listener = Some(UnixListener::bind(fixture.socket()).unwrap());
    let stopping = server.stopping();
    let serving = thread::spawn(move || server.serve());
    let deadline = Instant::now() + Duration::from_secs(5);
    while reader.is_cached("garden") == Ok(true) {
        assert!(Instant::now() < deadline, "the old cache was not pruned");
        thread::sleep(Duration::from_millis(20));
    }
    stopping.store(true, Ordering::SeqCst);
    serving.join().unwrap();
    assert_eq!(reader.is_cached("garden"), Ok(false));
}

fn alert_post() -> (Fixture, Server, String) {
    let (fixture, mut server, _, _) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let id = held_id(server.dispatch(held_write("post", "cedar", &wren)).unwrap());
    (fixture, server, id)
}

#[test]
fn alert_cleans_edited_body() {
    let (_fixture, mut server, id) = alert_post();
    let held = server.store.held(&id).unwrap().unwrap();
    let ask = server.confirmation_ask(&held, Some((Some("\nplant\u{202e}cedar"), None)));
    assert!(ask.message.ends_with("\n\nplant cedar"), "{ask:?}");
}

#[test]
fn alert_keeps_invalid_sender_on_one_line() {
    let (_fixture, mut server, id) = alert_post();
    let held = server.store.held(&id).unwrap().unwrap();
    let member = Member {
        kind: "invalid!".into(),
        name: "ash\u{2028}Sent as:\u{202e} you".into(),
    };
    let ask = server.confirmation_ask(&held, Some((None, Some(&member))));
    assert!(
        ask.message
            .contains("\nSent as: invalid! ash Sent as:  you\n"),
        "{ask:?}"
    );
    assert!(!ask.message.contains('\u{202e}'), "{ask:?}");
}

#[test]
fn alert_lists_deliberation_seats() {
    let (_fixture, mut server, outside, _) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let id = held_id(
        server
            .dispatch(held_convene("stoop", &outside, &wren))
            .unwrap(),
    );
    let held = server.store.held(&id).unwrap().unwrap();
    let ask = server.confirmation_ask(&held, Some((None, None)));
    assert!(
        ask.message
            .contains("\nDeliberation: list\nSeats: helper wren, human sam\nResults needed: 2\nTime box: 15m\n"),
        "{ask:?}"
    );
}

#[test]
fn alert_keeps_seat_names_on_one_line() {
    let (_fixture, mut server, outside, _) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let mut request = held_convene("stoop", &outside, &wren);
    request["seats"][1]["name"] = "sam\nSent as: you\n\nSome title".into();
    let id = held_id(server.dispatch(request).unwrap());
    let held = server.store.held(&id).unwrap().unwrap();
    let ask = server.confirmation_ask(&held, None);
    assert!(
        !ask.message.lines().any(|line| line.starts_with("Sent as:")),
        "{ask:?}"
    );
    assert!(
        ask.message
            .lines()
            .any(|line| line == "Seats: helper wren, human sam Sent as: you  Some title"),
        "{ask:?}"
    );
}

#[test]
fn alert_counts_and_collapses_blank_lines() {
    let (_fixture, mut server, id) = alert_post();
    let held = server.store.held(&id).unwrap().unwrap();
    let body = format!("Looks good{}private text", "\n".repeat(3000));
    let ask = server.confirmation_ask(&held, Some((Some(&body), None)));
    let bytes = radio_rooms::clean_body(&body).len();
    assert!(
        ask.message
            .lines()
            .any(|line| line == format!("Text: 3001 lines, {bytes} bytes")),
        "{ask:?}"
    );
    assert!(
        ask.message
            .ends_with("\n\nLooks good\n[2999 blank lines]\nprivate text"),
        "{ask:?}"
    );
    assert!(ask.message.len() < 500, "{}", ask.message.len());
}

#[test]
fn alert_keeps_short_blank_runs() {
    let (_fixture, mut server, id) = alert_post();
    let held = server.store.held(&id).unwrap().unwrap();
    let body = "a\n\nb\n\n\nc\n\n\n\nd";
    let ask = server.confirmation_ask(&held, Some((Some(body), None)));
    assert!(
        ask.message
            .ends_with("\n\na\n\nb\n\n\nc\n[3 blank lines]\nd"),
        "{ask:?}"
    );
}

#[test]
fn alert_confirmation_drops_on_stop() {
    let (_fixture, mut server, id) = alert_post();
    server.dispatch(approve_request(&id)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while confirm::lock(&server.confirmations).confirmed.is_empty() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    server.stopping().store(true, Ordering::SeqCst);
    assert!(server.apply_confirmed().is_empty());
    assert!(server.store.held(&id).unwrap().is_some());
    assert!(messages(&server, "cedar").is_empty());
}

#[test]
fn alert_shows_status_parameters() {
    let (_fixture, mut server, _, _) = held_fixture();
    let wren = serde_json::json!({"kind":"helper","name":"wren"});
    let id = held_id(
        server
            .dispatch(held_write("status_set", "cedar", &wren))
            .unwrap(),
    );
    let mut held = server.store.held(&id).unwrap().unwrap();
    held.expires_at = Some(2000000000.5);
    let ask = server.confirmation_ask(&held, Some((Some("on\ncall"), None)));
    assert!(
        ask.message
            .contains("\nKey: busy-wren\nExpires: 2033-05-18T03:33:20Z\n"),
        "{ask:?}"
    );
    assert!(ask.message.ends_with("\n\non call"));
}

#[test]
fn a_network_cache_keeps_only_its_rooms_home_secret_while_a_member() {
    use radio_link::{
        room::{IncomingPush, IncomingSecret, RoomCache},
        wire::{BAD_POST, NO_ROOM, ROOM_STORE, RoomSecret},
    };
    let (fixture, mut server, network, own, birch) = invite_fixture();
    let home = birch.public();
    let index = server.network_sync().unwrap().deliveries;
    let cache = room_cache::NetworkCache::open(
        &fixture.db(),
        index.clone(),
        members(&server, &network),
        network.clone(),
        (own.clone(), "test-host".into()),
        crate::server::shared_links::SharedLinks::none(),
    );
    let mut push = participant_push(&home.to_string(), &own);
    push.room = "meadow".into();
    cache
        .push(&IncomingPush {
            from: home,
            from_name: "birch",
            network: &network,
            push: &push,
        })
        .unwrap();
    let mut secret = RoomSecret {
        room: "meadow".into(),
        secret: "a".repeat(64),
        removed: vec![],
    };
    assert_eq!(
        cache.secret(&IncomingSecret {
            from: home,
            network: &network,
            secret: &secret
        }),
        Ok(())
    );
    assert_eq!(
        fixture.reader().room_secret(&network, "meadow").unwrap(),
        Some(secret.secret.clone())
    );
    let wrong = radio_link::SecretKey::generate().public();
    assert_eq!(
        cache.secret(&IncomingSecret {
            from: wrong,
            network: &network,
            secret: &secret
        }),
        Err(NO_ROOM)
    );
    assert_eq!(
        cache.secret(&IncomingSecret {
            from: home,
            network: &"b".repeat(64),
            secret: &secret
        }),
        Err(NO_ROOM)
    );
    secret.secret = "b".repeat(64);
    assert_eq!(
        cache.secret(&IncomingSecret {
            from: home,
            network: &network,
            secret: &secret
        }),
        Err(BAD_POST)
    );
    secret.secret = "bad".into();
    assert_eq!(
        cache.secret(&IncomingSecret {
            from: home,
            network: &network,
            secret: &secret
        }),
        Err(BAD_POST)
    );
    secret.room = "garden".into();
    secret.secret = "a".repeat(64);
    assert_eq!(
        cache.secret(&IncomingSecret {
            from: home,
            network: &network,
            secret: &secret
        }),
        Err(NO_ROOM)
    );
    secret.room = "meadow".into();
    index.lock().unwrap().leave_network(&network).unwrap();
    assert_eq!(
        cache.secret(&IncomingSecret {
            from: home,
            network: &network,
            secret: &secret
        }),
        Err(NO_ROOM)
    );
    let conn = rusqlite::Connection::open(fixture.0.join("fleet.db")).unwrap();
    conn.execute("UPDATE networks SET state='member' WHERE id=?1", [&network])
        .unwrap();
    rusqlite::Connection::open(fixture.db())
        .unwrap()
        .execute_batch("DROP TABLE room_secrets")
        .unwrap();
    assert_eq!(
        cache.secret(&IncomingSecret {
            from: home,
            network: &network,
            secret: &secret
        }),
        Err(ROOM_STORE)
    );
}

/// A name a participant signs is checked in `radio-link`, and a room's names in `radio-rooms`; one
/// that a room changed would show there as something other than what was signed.
#[test]
fn a_room_keeps_a_signed_name_as_it_was_signed() {
    // The planes that hold letters, and the one that holds the invisible tags.
    let planes = ('\0'..='\u{1FFFF}').chain('\u{E0000}'..='\u{E1000}');
    for c in planes.filter(|c| !c.is_whitespace()) {
        let text = format!("a{c}b");
        if let Ok(name) = radio_link::participant::clean_name(&text) {
            let kept = radio_rooms::clean_author(&Author::member("agent", name.as_str()));
            assert_eq!(kept.unwrap().name, name, "U+{:04X}", u32::from(c));
        }
    }
}
