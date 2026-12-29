use super::*;
use serde_json::json;

#[test]
fn an_answer_sent_before_the_close_is_read() {
    let (stream, mut peer) = UnixStream::pair().unwrap();
    peer.write_all(b"{\"ok\":false,\"error\":\"refused: another user\",\"refused\":true}\n")
        .unwrap();
    drop(peer);

    let response = exchange(stream, &json!({"v":1,"op":"hello"}), TIMEOUT);
    assert!(response.is_ok(), "{response:?}");
    let (response, _) = response.unwrap();
    assert_eq!(response.refused, Some(true));
    assert_eq!(response.error.as_deref(), Some("refused: another user"));
}

#[test]
fn a_close_without_an_answer_is_no_answer() {
    let (stream, peer) = UnixStream::pair().unwrap();
    drop(peer);

    assert_eq!(
        exchange(stream, &json!({"v":1,"op":"hello"}), TIMEOUT).unwrap_err(),
        NO_ANSWER
    );
}

#[test]
fn a_partial_answer_before_the_close_is_no_answer() {
    let (stream, mut peer) = UnixStream::pair().unwrap();
    peer.write_all(b"{\"ok\":true").unwrap();
    drop(peer);

    assert_eq!(
        exchange(stream, &json!({"v":1,"op":"hello"}), TIMEOUT).unwrap_err(),
        NO_ANSWER
    );
}

fn answer_from_listener(answer: Vec<u8>) -> Result<(Response, String), String> {
    use std::{
        fs,
        os::unix::net::UnixListener,
        sync::atomic::{AtomicU64, Ordering},
        thread,
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let socket = std::env::temp_dir().join(format!(
        "rd-line-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let listener = UnixListener::bind(&socket).unwrap();
    let worker = thread::spawn(move || {
        let (mut peer, _) = listener.accept().unwrap();
        let mut request = String::new();
        BufReader::new(&peer).read_line(&mut request).unwrap();
        peer.write_all(&answer).unwrap();
    });
    let result = request_line(&socket, &Request::Hello {});
    worker.join().unwrap();
    fs::remove_file(socket).unwrap();
    result
}

#[test]
fn answer_line_preserves_unknown_fields_spacing_and_order() {
    let answer = "{\"ok\":true,  \"later\":{\"b\":1,\"a\":2}}";
    let (response, line) = answer_from_listener(format!("{answer}\n").into_bytes()).unwrap();
    assert!(response.ok);
    assert_eq!(line, answer);
}

#[test]
fn invalid_utf8_answer_is_no_answer() {
    assert_eq!(
        answer_from_listener(b"{\"ok\":true,\"later\":\"\xff\"}\n".to_vec()).unwrap_err(),
        NO_ANSWER
    );
}

#[test]
fn buffered_answer_bytes_and_encoding_are_preserved() {
    let answer = b"{\"ok\":true,  \"later\":{\"b\":1,\"a\":2}}\n";
    let (stream, mut peer) = UnixStream::pair().unwrap();
    peer.write_all(answer).unwrap();
    drop(peer);
    let (response, line) = exchange(stream, &json!({"v":1,"op":"hello"}), TIMEOUT).unwrap();
    assert!(response.ok);
    assert_eq!(line.as_bytes(), &answer[..answer.len() - 1]);

    let (stream, mut peer) = UnixStream::pair().unwrap();
    peer.write_all(b"{\"ok\":true,\"later\":\"\xff\"}\n")
        .unwrap();
    drop(peer);
    assert_eq!(
        exchange(stream, &json!({"v":1,"op":"hello"}), TIMEOUT).unwrap_err(),
        NO_ANSWER
    );
}

#[test]
fn network_ops_wait_for_deliveries() {
    for request in [
        Request::Join {
            code: "rj1.nope".into(),
        },
        Request::ComputerRemove {
            computer: "birch".into(),
        },
        Request::Leave {},
    ] {
        assert_eq!(answer_wait(&request), Duration::from_secs(120));
    }
    for request in [
        Request::Hello {},
        Request::ComputerBlock {
            computer: "birch".into(),
        },
        Request::Resign {
            app: "lantern".into(),
            section: None,
            roles: None,
        },
    ] {
        assert_eq!(answer_wait(&request), Duration::from_secs(5));
    }
}

#[test]
fn file_sends_wait_for_the_node_deadline() {
    let request: Request = serde_json::from_value(
        json!({"op":"send","app":"notes","computer":"garden","name":"letter","file":"/letter"}),
    )
    .unwrap();
    assert_eq!(answer_wait(&request), Duration::from_secs(150));
}

#[test]
fn messages_wait_sixty_seconds_for_the_daemon() {
    let request: Request = serde_json::from_value(
        json!({"op":"message","app":"notes","computer":"birch","body":"hello"}),
    )
    .unwrap();
    assert_eq!(answer_wait(&request), Duration::from_secs(60));
}

#[test]
fn scoped_network_ops_wait_for_deliveries() {
    for value in [
        json!({"op":"network_join","code":"rj1.nope"}),
        json!({"op":"network_scope_set","network":"garden","scope":"external"}),
        json!({"op":"network_work_together_set","network":"garden","on":true}),
        json!({"op":"network_computer_accept","network":"garden","computer":"birch"}),
        json!({"op":"network_computer_remove","network":"garden","computer":"birch"}),
        json!({"op":"network_leave","network":"garden"}),
    ] {
        let request: Request = serde_json::from_value(value).unwrap();
        assert_eq!(answer_wait(&request), Duration::from_secs(120));
    }
    for value in [
        json!({"op":"network_list"}),
        json!({"op":"network_computer_block","network":"garden","computer":"birch"}),
    ] {
        let request: Request = serde_json::from_value(value).unwrap();
        assert_eq!(answer_wait(&request), Duration::from_secs(5));
    }
}

#[test]
fn relay_changes_wait_for_the_relay_but_listing_does_not() {
    for (value, seconds) in [
        (
            json!({"op":"network_relay_add","network":"garden","url":"https://relay.example","token":"temporary"}),
            60,
        ),
        (
            json!({"op":"network_relay_remove","network":"garden","url":"https://relay.example"}),
            120,
        ),
    ] {
        let request: Request = serde_json::from_value(value).unwrap();
        assert_eq!(answer_wait(&request), Duration::from_secs(seconds));
    }
    let list: Request =
        serde_json::from_value(json!({"op":"network_relay_list","network":"garden"})).unwrap();
    assert_eq!(answer_wait(&list), Duration::from_secs(5));
}

fn no_socket() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("rd-none-{}", std::process::id()))
}

#[test]
fn call_json_refuses_an_op_radio_does_not_name() {
    for op in ["", "Hello", "hello ", "fleet", "v"] {
        assert_eq!(
            call_json(&no_socket(), op, json!({})).unwrap_err(),
            "unknown op",
            "{op:?}"
        );
    }
}

#[test]
fn call_json_refuses_a_request_that_is_not_an_object() {
    for request in [json!(null), json!([]), json!("hello"), json!(1)] {
        assert_eq!(
            call_json(&no_socket(), "hello", request).unwrap_err(),
            "the request must be an object"
        );
    }
}

#[test]
fn call_json_refuses_a_request_that_names_another_op() {
    for named in [json!("about"), json!("Hello"), json!(1), json!(null)] {
        assert_eq!(
            call_json(&no_socket(), "hello", json!({"op": named})).unwrap_err(),
            "the request names another op"
        );
    }
}

#[test]
fn call_json_refuses_a_field_the_op_does_not_take() {
    for (op, request) in [
        ("hello", json!({"extra": 1})),
        ("hello", json!({"v": 1})),
        ("log_read", json!({"limit": 3, "follow": true})),
        ("log_read", json!({"limit": "3"})),
        ("read", json!({})),
    ] {
        assert_eq!(
            call_json(&no_socket(), op, request).unwrap_err(),
            format!("not a request for {op}")
        );
    }
}

#[test]
fn call_json_sends_only_the_typed_request() {
    use std::{
        fs,
        os::unix::net::UnixListener,
        sync::atomic::{AtomicU64, Ordering},
        thread,
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for (op, request, sent) in [
        (
            "log_read",
            json!({"limit": 3, "after": 5}),
            json!({"v": 1, "op": "log_read", "after": 5, "limit": 3}),
        ),
        (
            "log_read",
            json!({"op": "log_read", "after": null}),
            json!({"v": 1, "op": "log_read"}),
        ),
        ("about", json!({}), json!({"v": 1, "op": "about"})),
    ] {
        let socket = std::env::temp_dir().join(format!(
            "rd-json-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let listener = UnixListener::bind(&socket).unwrap();
        let worker = thread::spawn(move || {
            let (mut peer, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&peer).read_line(&mut line).unwrap();
            peer.write_all(b"{\"ok\":true,\"radio\":\"9.9.9\"}\n")
                .unwrap();
            line
        });
        let response = call_json(&socket, op, request).unwrap();
        let line = worker.join().unwrap();
        fs::remove_file(socket).unwrap();
        assert!(response.ok);
        assert_eq!(response.radio.as_deref(), Some("9.9.9"));
        assert!(line.ends_with('\n'));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&line).unwrap(),
            sent
        );
    }
}
