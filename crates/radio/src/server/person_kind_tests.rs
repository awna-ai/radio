use super::human_post_tests::cached_garden;
use super::*;

const NOT_A_MEMBER: &str = "not a member";

/// Every op that writes as an author, as `author`, in a room or a new one of the external network.
fn writes(author: &serde_json::Value, outside: &str) -> Vec<serde_json::Value> {
    let person = serde_json::json!({"kind":"human","name":"ash"});
    let mut all: Vec<_> = ["cedar", "birch", "shed", "garden"]
        .into_iter()
        .flat_map(|room| ["post", "status_set", "status_clear"].map(|op| (op, room)))
        .map(|(op, room)| bound_write(op, room, author))
        .collect();
    all.extend([
        held_write("deliberation_turn", "council", author),
        serde_json::json!({"v":1,"op":"create_room","room":"new","title":"New","network":outside,"author":author}),
        serde_json::json!({"v":1,"op":"deliberation_convene","room":"new","title":"New","network":outside,"author":author,"kind":"text","seats":[person, {"kind":"helper","name":"juniper"}]}),
        serde_json::json!({"v":1,"op":"deliberation_convene","room":"new","title":"New","network":outside,"author":{"kind":"helper","name":"juniper"},"kind":"text","seats":[author, {"kind":"helper","name":"juniper"}]}),
    ]);
    all
}

/// [`held_fixture`] with `garden`, a room of the external network kept on another computer, and the
/// local rooms `shed` and `council`, a deliberation.
fn rooms() -> (Fixture, Server, String, String) {
    let (fixture, mut server, outside, inside) = held_fixture();
    cached_garden(&mut server, &outside);
    let (host, at) = (server.host.clone(), now().unwrap());
    server
        .store
        .create_room("shed", &host, "Shed", at, "local")
        .unwrap();
    server
        .dispatch(serde_json::json!({"v":1,"op":"deliberation_convene","room":"council","title":"Council","author":{"kind":"human","name":"ash"},"kind":"text","seats":[{"kind":"human","name":"ash"},{"kind":"helper","name":"wren"}]}))
        .unwrap();
    (fixture, server, outside, inside)
}

/// Everything a write by `author` could leave behind.
fn left(server: &mut Server) -> (Vec<usize>, Vec<usize>, usize, usize, bool) {
    let at = now().unwrap();
    let rooms = ["cedar", "birch", "shed", "council", "garden"];
    (
        rooms.map(|room| messages(server, room).len()).into(),
        rooms
            .map(|room| server.store.status(room, at).unwrap().len())
            .into(),
        server.store.outbox("garden").unwrap().len(),
        held_list(server).len(),
        server.store.room("new").unwrap().is_some(),
    )
}

fn assert_writes_nowhere(server: &mut Server, author: &serde_json::Value, outside: &str) {
    let before = left(server);
    for request in writes(author, outside) {
        assert_eq!(
            server.dispatch(request.clone()).unwrap_err(),
            NOT_A_MEMBER,
            "{request}"
        );
        assert_eq!(left(server), before, "{request}");
    }
    assert!(
        server.settle_confirmations().is_empty(),
        "nothing was asked"
    );
}

#[test]
fn an_app_cannot_register_the_person_and_write_as_them() {
    let (_fixture, mut server, outside, inside) = rooms();
    for kind in ["person", "hidden"] {
        let author = serde_json::json!({"kind":kind,"name":"ash"});
        for network in [None, Some(&outside), Some(&inside)] {
            let mut member = author.clone();
            if let Some(network) = network {
                member["network"] = serde_json::json!(network);
            }
            let error = server
                .dispatch(serde_json::json!({"v":1,"op":"register","app":"thief","app_version":"1.0","members":[member]}))
                .unwrap_err();
            assert_eq!(error, "not a member kind", "{member}");
            assert!(!server.store.registered("thief").unwrap(), "{member}");
        }
        assert_writes_nowhere(&mut server, &author, &outside);
    }
}

#[test]
fn a_person_registered_in_an_earlier_version_writes_nowhere() {
    let (fixture, mut server, outside, _) = rooms();
    let host = server.host.clone();
    let queued = "a".repeat(32);
    let at = now().unwrap();
    server
        .store
        .queue_post(
            "garden",
            &host,
            &Author::member("person", "ash"),
            "As the person",
            &queued,
            at,
        )
        .unwrap();
    drop(server);
    // An earlier version took the kind, bound to the network it writes in.
    rusqlite::Connection::open(fixture.db())
        .unwrap()
        .execute_batch(&format!(
            "INSERT INTO members (app, kind, name, network) VALUES ('lantern', 'person', 'ash', '{outside}');
             DROP TABLE room_acts; DROP TRIGGER room_theirs_immutable; ALTER TABLE rooms DROP COLUMN theirs; DROP TRIGGER room_share_immutable; ALTER TABLE rooms DROP COLUMN shared_with; ALTER TABLE held DROP COLUMN shared_with; ALTER TABLE outbox DROP COLUMN quote; DROP TABLE room_quotes;
             UPDATE schema_version SET version = version - 6;"
        ))
        .unwrap();
    let mut server =
        room_network_server(&fixture).with_confirm(Some(answering(Answer::Confirmed).0));
    let author = serde_json::json!({"kind":"person","name":"ash"});
    assert_writes_nowhere(&mut server, &author, &outside);
    // What it had queued is given up, and the app's other members stay.
    assert!(!server.store.is_waiting(&queued).unwrap());
    let row = &server.store.outbox("garden").unwrap()[0];
    assert_eq!((row.seq, row.failed_at.is_some()), (None, true));
    let juniper = serde_json::json!({"kind":"helper","name":"juniper"});
    server
        .dispatch(bound_write("post", "cedar", &juniper))
        .unwrap();
}
