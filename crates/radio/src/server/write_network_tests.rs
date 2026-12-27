use super::human_post_tests::cached_garden;
use super::*;

const ELSEWHERE: &str = "the room is in another network";
const OPS: [&str; 3] = ["post", "status_set", "status_clear"];

/// A write by `author` into `room`, naming `network` when there is one.
fn write(
    op: &str,
    room: &str,
    author: &serde_json::Value,
    network: Option<&str>,
) -> serde_json::Value {
    let mut value = serde_json::json!({"v":1,"op":op,"room":room,"networks":true,"author":author});
    match op {
        "post" => value["body"] = serde_json::json!("Hello"),
        "status_set" => {
            value["key"] = serde_json::json!("work");
            value["line"] = serde_json::json!("Digging");
        }
        _ => value["key"] = serde_json::json!("old"),
    }
    if let Some(network) = network {
        value["network"] = serde_json::json!(network);
    }
    value
}

/// A member bound to the external network, one with no binding, and the person.
fn authors() -> [serde_json::Value; 3] {
    [
        serde_json::json!({"kind":"helper","name":"juniper"}),
        serde_json::json!({"kind":"helper","name":"wren"}),
        serde_json::json!({"kind":"human","name":"ash"}),
    ]
}

/// [`held_fixture`] with `garden`, a room of the external network kept on another computer, the
/// local room `shed`, and in each room kept here a line `old` that anybody here may clear.
fn rooms() -> (Fixture, Server, String, String) {
    let (fixture, mut server, outside, inside) = held_fixture();
    cached_garden(&mut server, &outside);
    let (host, at) = (server.host.clone(), now().unwrap());
    server
        .store
        .create_room("shed", &host, "Shed", at, "local")
        .unwrap();
    (fixture, server, outside, inside)
}

fn show_line(server: &mut Server, room: &str, author: &serde_json::Value) {
    let (host, at) = (server.host.clone(), now().unwrap());
    let by = Author {
        kind: author["kind"].as_str().unwrap().into(),
        name: author["name"].as_str().unwrap().into(),
    };
    server
        .store
        .set_status_visible(room, "old", "Resting", &host, &by, None, at, true)
        .unwrap();
}

/// Everything a write could leave behind in `room`.
fn left(server: &mut Server, room: &str) -> (usize, Vec<String>, usize, usize, bool) {
    let lines = server.store.status(room, now().unwrap()).unwrap();
    (
        messages(server, room).len(),
        lines.into_iter().map(|line| line.key).collect(),
        server.store.outbox(room).unwrap().len(),
        held_list(server).len(),
        confirm::lock(&server.confirmations).writes_into(room),
    )
}

#[test]
fn a_write_that_names_another_network_leaves_nothing_behind() {
    for author in authors() {
        let (_fixture, mut server, outside, inside) = rooms();
        let wrong = [
            ("shed", [&outside, &inside]),
            ("birch", [&outside, &"local".to_owned()]),
            ("cedar", [&inside, &"local".to_owned()]),
            ("garden", [&inside, &"local".to_owned()]),
        ]
        .map(|(room, networks)| (room, networks.map(Clone::clone)));
        for (room, networks) in wrong {
            if room != "garden" {
                show_line(&mut server, room, &author);
            }
            let before = left(&mut server, room);
            for (op, network) in OPS
                .iter()
                .flat_map(|op| networks.iter().map(move |n| (op, n)))
            {
                let request = write(op, room, &author, Some(network));
                assert_eq!(
                    server.dispatch(request.clone()).unwrap_err(),
                    ELSEWHERE,
                    "{request}"
                );
                assert_eq!(left(&mut server, room), before, "{request}");
            }
        }
        assert!(
            server.settle_confirmations().is_empty(),
            "nothing was asked"
        );
    }
}

#[test]
fn a_write_that_names_the_rooms_network_answers_as_one_that_names_none() {
    let shape = |answer: Result<Response, String>| {
        answer.map(|mut answer| {
            answer.post_id = answer.post_id.map(|_| "id".into());
            answer.held_id = answer.held_id.map(|_| "id".into());
            answer
        })
    };
    for author in authors() {
        for room in ["shed", "birch", "cedar", "garden"] {
            for op in OPS {
                let mut answers = Vec::new();
                for named in [false, true] {
                    let (_fixture, mut server, outside, inside) = rooms();
                    if room != "garden" {
                        show_line(&mut server, room, &author);
                    }
                    let network = match room {
                        "shed" => "local",
                        "birch" => &inside,
                        _ => &outside,
                    };
                    let request = write(op, room, &author, named.then_some(network));
                    answers.push((shape(server.dispatch(request)), left(&mut server, room)));
                }
                assert_eq!(answers[0], answers[1], "{op} {room} {author}");
            }
        }
    }
}

#[test]
fn a_hidden_or_missing_room_answers_the_same_whatever_network_is_named() {
    let (_fixture, mut server, outside, inside) = rooms();
    let person = &authors()[2];
    for op in OPS {
        for network in [&outside, &inside, "local"] {
            for room in ["cedar", "garden", "nowhere"] {
                let mut request = write(op, room, person, Some(network));
                request.as_object_mut().unwrap().remove("networks");
                assert_eq!(
                    server.dispatch(request).unwrap_err(),
                    "no such room",
                    "{op}"
                );
            }
            let mut request = write(op, "shed", person, Some(network));
            request.as_object_mut().unwrap().remove("networks");
            let answer = server.dispatch(request).err();
            let expected = (network != "local").then(|| ELSEWHERE.to_owned());
            assert_eq!(answer, expected, "{op} {network}");
            let request = write(op, "nowhere", person, Some(network));
            assert_eq!(
                server.dispatch(request).unwrap_err(),
                "no such room",
                "{op}"
            );
        }
        for bad in ["", "LOCAL", &"A".repeat(64), &"a".repeat(63), "orchard"] {
            for room in ["shed", "cedar", "nowhere"] {
                let request = write(op, room, person, Some(bad));
                assert_eq!(
                    server.dispatch(request).unwrap_err(),
                    "not a network",
                    "{op} {room} {bad}"
                );
            }
        }
    }
}

#[test]
fn the_named_network_is_checked_before_the_rooms_other_refusals() {
    let (_fixture, mut server, outside, inside) = rooms();
    let [bound, ..] = authors();
    for op in OPS {
        // Bound elsewhere: the refusal says the room is not the one the app meant.
        assert_eq!(
            server
                .dispatch(write(op, "birch", &bound, Some(&outside)))
                .unwrap_err(),
            ELSEWHERE
        );
        assert_eq!(
            server
                .dispatch(write(op, "birch", &bound, Some(&inside)))
                .unwrap_err(),
            "the member is bound to another network"
        );
    }
}
