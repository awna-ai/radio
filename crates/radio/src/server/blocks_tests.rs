//! A person's own block: what it leaves out of this computer's answers, and that it does nothing
//! else.
use super::*;

const RATE: radio_rooms::Rate = radio_rooms::Rate {
    minute: 20,
    day: 200,
};

fn block(
    server: &mut Server,
    network: &str,
    computer: &str,
    on: bool,
) -> Result<Vec<String>, String> {
    server
        .dispatch(serde_json::json!({
            "v":1,"op":"network_participant_block","network":network,"computer":computer,"on":on
        }))
        .map(|answer| answer.blocked.unwrap())
}

fn blocked(server: &mut Server, network: &str) -> Vec<String> {
    let list = serde_json::json!({"v":1,"op":"network_participant_block","network":network});
    server.dispatch(list).unwrap().blocked.unwrap()
}

/// The numbers a `read` without `since` answers.
fn newest(server: &mut Server, limit: usize) -> Vec<u64> {
    let read = serde_json::json!({"v":1,"op":"read","room":"garden","limit":limit,"networks":true});
    let answer = server.dispatch(read).unwrap();
    let messages = answer.messages.unwrap();
    messages.into_iter().map(|message| message.seq).collect()
}

fn status_keys(server: &mut Server) -> Vec<String> {
    let answer = status_answer(server, "garden");
    let lines = answer.as_array().unwrap();
    lines
        .iter()
        .map(|line| line["key"].as_str().unwrap().to_owned())
        .collect()
}

/// The home numbers a post of the member's computer.
pub(super) fn member_says(fixture: &mut RecordPushFixture, id: &str, body: &str) -> u64 {
    let at = now().unwrap();
    let host = fixture.founder.host.clone();
    fixture
        .founder
        .store
        .post_from_participant(
            "garden",
            &fixture.network,
            &host,
            &fixture.member_key.public().to_string(),
            &id.repeat(16),
            "birch",
            &Author::member("helper", "wren"),
            body,
            at,
            at,
            &fixture.founder_key.public().to_string(),
            RATE,
            false,
        )
        .unwrap()
}

fn copy_holds(fixture: &RecordPushFixture, count: usize) {
    fixture.founder.network_links_for_test().wake_rooms();
    fixture.wait_for(|| fixture.member.store.since("garden", 0, 20).unwrap().len() == count);
}

/// `garden` with message 1 by the home, 2 and 3 by the member and 4 by the home, on both computers.
fn conversation() -> RecordPushFixture {
    let mut fixture = shared_room();
    assert_eq!(member_says(&mut fixture, "a1", "one"), 2);
    assert_eq!(member_says(&mut fixture, "a2", "two"), 3);
    say(&mut fixture.founder, "garden", "last");
    copy_holds(&fixture, 4);
    fixture
}

#[test]
fn a_block_leaves_out_all_a_participant_wrote_on_this_computer_and_on_no_other() {
    let mut fixture = conversation();
    let network = fixture.network.clone();
    let member = fixture.member_key.public().to_string();
    let home = fixture.founder_key.public().to_string();

    assert_eq!(
        block(&mut fixture.founder, &network, &member, true),
        Ok(vec![member.clone()])
    );
    assert_eq!(read_numbers(&mut fixture.founder, "garden"), Ok(vec![1, 4]));
    assert_eq!(newest(&mut fixture.founder, 2), [1, 4], "a full page");
    assert_eq!(
        read_numbers(&mut fixture.member, "garden"),
        Ok(vec![1, 2, 3, 4]),
        "the other computer reads as before"
    );
    assert!(blocked(&mut fixture.member, &network).is_empty());

    assert_eq!(
        block(&mut fixture.member, &network, &home, true),
        Ok(vec![home.clone()])
    );
    assert_eq!(read_numbers(&mut fixture.member, "garden"), Ok(vec![2, 3]));
    assert_eq!(read_numbers(&mut fixture.founder, "garden"), Ok(vec![1, 4]));

    for (server, key) in [
        (&mut fixture.founder, &member),
        (&mut fixture.member, &home),
    ] {
        assert_eq!(block(server, &network, key, false), Ok(vec![]));
        assert_eq!(read_numbers(server, "garden"), Ok(vec![1, 2, 3, 4]));
    }
}

#[test]
fn a_block_and_a_mute_of_one_participant_leave_out_the_most() {
    let mut fixture = conversation();
    let network = fixture.network.clone();
    let member = fixture.member_key.public().to_string();
    let mute = serde_json::json!({"kind":"mute","room":"garden","computer":member});
    act(&mut fixture.founder, &network, mute).unwrap();
    assert_eq!(member_says(&mut fixture, "a3", "in flight"), 5);
    assert_eq!(
        read_numbers(&mut fixture.founder, "garden"),
        Ok(vec![1, 2, 3, 4])
    );
    block(&mut fixture.founder, &network, &member, true).unwrap();
    assert_eq!(read_numbers(&mut fixture.founder, "garden"), Ok(vec![1, 4]));
    block(&mut fixture.founder, &network, &member, false).unwrap();
    assert_eq!(
        read_numbers(&mut fixture.founder, "garden"),
        Ok(vec![1, 2, 3, 4])
    );
}

#[test]
fn a_blocked_participant_goes_on_writing_and_reading_and_no_record_is_made() {
    let mut fixture = conversation();
    let network = fixture.network.clone();
    let member = fixture.member_key.public().to_string();
    let home = fixture.founder_key.public().to_string();
    let fleet = |server: &Server| {
        let (db, _) = server.network_store_and_key(&network).unwrap();
        (db.fleet().unwrap(), db.computers().unwrap().len())
    };
    let before = [fleet(&fixture.founder), fleet(&fixture.member)];
    block(&mut fixture.founder, &network, &member, true).unwrap();
    block(&mut fixture.member, &network, &home, true).unwrap();

    let pusher = fixture
        .member
        .network_links_for_test()
        .node_for_test(&network)
        .unwrap()
        .room_pusher();
    let mut post = member_room_post();
    post.author_kind = "helper".into();
    assert_eq!(
        post_to_home(&pusher, fixture.founder_key.public(), &post),
        Ok(5),
        "the home of a blocked participant still numbers what they write"
    );
    say(&mut fixture.founder, "garden", "after the block");
    copy_holds(&fixture, 6);
    assert_eq!(
        read_numbers(&mut fixture.founder, "garden"),
        Ok(vec![1, 4, 6])
    );
    assert_eq!(
        read_numbers(&mut fixture.member, "garden"),
        Ok(vec![2, 3, 5])
    );
    assert_eq!([fleet(&fixture.founder), fleet(&fixture.member)], before);
    for server in [&fixture.founder, &fixture.member] {
        assert!(kept(server, &network).is_empty());
    }
}

#[test]
fn a_blocked_moderators_records_still_count() {
    let mut fixture = conversation();
    let network = fixture.network.clone();
    let home = fixture.founder_key.public().to_string();
    block(&mut fixture.member, &network, &home, true).unwrap();
    let hide = serde_json::json!({"kind":"hide","room":"garden","seq":2});
    act(&mut fixture.founder, &network, hide).unwrap();
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 1);
    let answer = read_answer(&mut fixture.member, "garden");
    let messages = answer["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["seq"], 2);
    assert_eq!(messages[0]["hidden"], true);
}

/// The home's line `home` and the member's line `member`, on both computers.
pub(super) fn status_conversation() -> RecordPushFixture {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let at = now().unwrap();
    let wren = Author::member("helper", "wren");
    let host = fixture.founder.host.clone();
    fixture
        .founder
        .store
        .set_status("garden", "home", "ready", &host, &wren, None, at)
        .unwrap();
    // The same kind, name and words, so nothing but the key tells the two apart.
    fixture
        .founder
        .store
        .status_from_participant(
            "garden",
            &network,
            &host,
            &fixture.member_key.public().to_string(),
            &"b1".repeat(16),
            "birch",
            &wren,
            radio_rooms::StatusEdit::Set {
                key: "member".into(),
                line: "ready".into(),
                expires_at: None,
            },
            at + 0.001,
            &fixture.founder_key.public().to_string(),
            RATE,
            false,
        )
        .unwrap();
    fixture.founder.network_links_for_test().wake_rooms();
    fixture.wait_for(|| {
        let lines = fixture.member.store.status("garden", now().unwrap());
        lines.unwrap().len() == 2
    });
    fixture
}

#[test]
fn a_block_leaves_out_the_status_lines_a_participant_set() {
    let mut fixture = status_conversation();
    let network = fixture.network.clone();
    let member = fixture.member_key.public().to_string();
    let home = fixture.founder_key.public().to_string();
    for server in [&mut fixture.founder, &mut fixture.member] {
        assert_eq!(status_keys(server), ["home", "member"]);
    }
    block(&mut fixture.founder, &network, &member, true).unwrap();
    assert_eq!(status_keys(&mut fixture.founder), ["home"]);
    assert_eq!(status_keys(&mut fixture.member), ["home", "member"]);
    block(&mut fixture.member, &network, &home, true).unwrap();
    assert_eq!(status_keys(&mut fixture.member), ["member"]);
    block(&mut fixture.founder, &network, &member, false).unwrap();
    block(&mut fixture.member, &network, &home, false).unwrap();
    for server in [&mut fixture.founder, &mut fixture.member] {
        assert_eq!(status_keys(server), ["home", "member"]);
    }
}

#[test]
fn a_copy_that_cannot_tell_who_set_a_line_leaves_it_out_only_while_someone_there_is_blocked() {
    let mut fixture = status_conversation();
    let network = fixture.network.clone();
    let home = fixture.founder_key.public().to_string();
    let conn = rusqlite::Connection::open(&fixture.member.rooms_db_path).unwrap();
    conn.execute("DELETE FROM messages WHERE body LIKE 'home: %'", [])
        .unwrap();
    // The home told whose each line is, so the message that set it is not needed.
    block(&mut fixture.member, &network, &home, true).unwrap();
    assert_eq!(status_keys(&mut fixture.member), ["member"]);
    block(&mut fixture.member, &network, &home, false).unwrap();
    let member = fixture.member_key.public().to_string();
    block(&mut fixture.member, &network, &member, true).unwrap();
    assert_eq!(status_keys(&mut fixture.member), ["home"]);
    block(&mut fixture.member, &network, &member, false).unwrap();
    // As a home on an older Radio leaves it.
    conn.execute("UPDATE room_status SET set_by_key = NULL", [])
        .unwrap();
    assert_eq!(status_keys(&mut fixture.member), ["home", "member"]);
    let stranger = radio_link::SecretKey::generate().public().to_string();
    block(&mut fixture.member, &network, &stranger, true).unwrap();
    assert_eq!(
        status_keys(&mut fixture.member),
        ["home", "member"],
        "someone who was never in the room set none of its lines"
    );
    block(&mut fixture.member, &network, &home, true).unwrap();
    assert_eq!(status_keys(&mut fixture.member), ["member"]);

    // Two messages that could have set the line: one of them by the blocked participant is enough.
    let copied = conn
        .execute(
            "INSERT INTO messages (room, seq, kind, author_host, author_kind, author, body, sent_at, delivered_at, author_key)
            SELECT room, seq + 1, kind, author_host, author_kind, author, body, sent_at, delivered_at, ?1
            FROM messages WHERE body LIKE 'member: %'",
            [&home],
        )
        .unwrap();
    assert_eq!(copied, 1);
    assert!(status_keys(&mut fixture.member).is_empty());
    block(&mut fixture.member, &network, &home, false).unwrap();
    assert_eq!(status_keys(&mut fixture.member), ["home", "member"]);
}

#[test]
fn a_blocked_participants_line_stays_out_when_a_hide_of_it_is_undone() {
    let mut fixture = status_conversation();
    let network = fixture.network.clone();
    let home = fixture.founder_key.public().to_string();
    let hides = [2, 3].map(|seq| serde_json::json!({"kind":"hide","room":"garden","seq":seq}));
    for hide in &hides {
        act(&mut fixture.founder, &network, hide.clone()).unwrap();
    }
    // A push replaces the copy's lines with their stand-ins.
    say(&mut fixture.founder, "garden", "after the hides");
    copy_holds(&fixture, 4);
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 2);
    let lines = fixture.member.store.status("garden", now().unwrap());
    let lines: Vec<_> = lines.unwrap().into_iter().map(|line| line.key).collect();
    assert_eq!(lines, ["hidden-2", "hidden-3"]);
    block(&mut fixture.member, &network, &home, true).unwrap();
    assert!(status_keys(&mut fixture.member).is_empty());

    for hide in hides {
        undo(&mut fixture.founder, &network, hide).unwrap();
    }
    fixture.wait_for(|| kept(&fixture.member, &network).len() == 4);
    assert_eq!(status_keys(&mut fixture.member), ["member"]);
    block(&mut fixture.member, &network, &home, false).unwrap();
    assert_eq!(status_keys(&mut fixture.member), ["home", "member"]);
}

#[test]
fn a_block_that_names_nothing_it_can_block_is_refused() {
    let mut fixture = shared_room();
    let network = fixture.network.clone();
    let home = fixture.founder_key.public().to_string();
    let member = fixture.member_key.public().to_string();
    assert_eq!(
        block(&mut fixture.founder, &network, &home, true),
        Err("this computer can't block itself".into())
    );
    for computer in ["birch", "", &member.to_uppercase(), &"0".repeat(63)] {
        assert_eq!(
            block(&mut fixture.founder, &network, computer, true),
            Err("not a computer key".into()),
            "{computer}"
        );
    }
    assert_eq!(
        block(&mut fixture.founder, &"ab".repeat(32), &member, true),
        Err("no such network".into())
    );
    for half in [
        serde_json::json!({"computer":member}),
        serde_json::json!({"on":true}),
    ] {
        let mut request =
            serde_json::json!({"v":1,"op":"network_participant_block","network":network});
        request
            .as_object_mut()
            .unwrap()
            .extend(half.as_object().unwrap().clone());
        assert_eq!(
            fixture.founder.dispatch(request).unwrap_err(),
            "a block needs a computer and whether it is on, or neither"
        );
    }
    assert!(blocked(&mut fixture.founder, &network).is_empty());
}

#[test]
fn a_block_stands_and_can_change_after_the_network_was_left() {
    let mut fixture = conversation();
    let network = fixture.network.clone();
    let home = fixture.founder_key.public().to_string();
    block(&mut fixture.member, &network, &home, true).unwrap();
    leave_room_network(&mut fixture);
    assert_eq!(read_numbers(&mut fixture.member, "garden"), Ok(vec![2, 3]));
    assert_eq!(
        block(&mut fixture.member, &network, &home, false),
        Ok(vec![])
    );
    assert_eq!(
        read_numbers(&mut fixture.member, "garden"),
        Ok(vec![1, 2, 3, 4])
    );
}

#[test]
fn a_read_and_a_status_fail_when_the_blocks_cannot_be_read() {
    let mut fixture = status_conversation();
    let path = fixture.member.network_store_file(&fixture.network).unwrap();
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute_batch("ALTER TABLE blocked_participants RENAME COLUMN key TO other;")
        .unwrap();
    for op in ["read", "status"] {
        let ask = serde_json::json!({"v":1,"op":op,"room":"garden","networks":true});
        assert_eq!(
            fixture.member.dispatch(ask).unwrap_err(),
            "fleet.db could not be read",
            "{op}"
        );
    }
}

#[test]
fn the_personal_network_has_no_blocks() {
    let (_fixture, mut server, _) = relay_fixture();
    server
        .dispatch(serde_json::json!({"v":1,"op":"fleet_init","name":"orchard"}))
        .unwrap();
    let personal = server
        .fleet_db()
        .unwrap()
        .personal_network()
        .unwrap()
        .unwrap()
        .id;
    let stranger = radio_link::SecretKey::generate().public().to_string();
    assert_eq!(
        block(&mut server, &personal, &stranger, true),
        Err("nobody is blocked in the personal network's rooms".into())
    );
}
