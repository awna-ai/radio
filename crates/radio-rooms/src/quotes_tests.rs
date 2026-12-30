use super::*;
use crate::store::{
    rates::tests::{NOW, helper, home, key, network, push},
    tests::{RATE, Store},
};

fn person() -> Author {
    Author::human("ash")
}

#[test]
fn a_quote_is_kept_beside_a_message_that_does_not_carry_its_text() {
    let fixture = Store::new("quotes");
    let mut store = fixture.open();
    let network = "a".repeat(64);
    store
        .create_room("hearth", "maple", "Hearth", 1.0, "local")
        .unwrap();
    store
        .create_room("garden", "maple", "Garden", 1.0, &network)
        .unwrap();
    store
        .post("hearth", "maple", &person(), "First", 2.0)
        .unwrap();
    let quote = "{\"text\":\"Sorrel\"}";
    let posted = store.post_visible("hearth", "maple", &person(), Text::Quote(quote), 3.0, false);
    assert_eq!(posted, Ok(2));

    let message = &store.tail("hearth", 1).unwrap()[0];
    assert_eq!((message.seq, message.kind), (2, MessageKind::Post));
    assert_eq!(message.body, QUOTE_BODY);
    let kept = HashMap::from([(2, quote.to_owned())]);
    assert_eq!(store.quotes("hearth", 1, 2), Ok(kept.clone()));
    assert_eq!(store.quotes("hearth", 1, 1), Ok(HashMap::new()));
    assert_eq!(store.quotes("hearth", 3, u64::MAX), Ok(HashMap::new()));

    // A caller that did not opt in to networks still finds no room of one.
    for room in ["garden", "nowhere"] {
        assert_eq!(
            store.post_visible(room, "maple", &person(), Text::Quote(quote), 3.0, false),
            Err("no such room".into())
        );
    }
    assert!(store.tail("garden", 1).unwrap().is_empty());

    drop(store);
    let store = fixture.open();
    assert_eq!(store.quotes("hearth", 1, 2), Ok(kept));
    // It goes with its message.
    store
        .conn
        .execute("DELETE FROM messages WHERE room = 'hearth' AND seq = 2", [])
        .unwrap();
    assert_eq!(store.quotes("hearth", 1, 2), Ok(HashMap::new()));
}

#[test]
fn a_rooms_posts_are_numbered_only_when_there_are_few() {
    let fixture = Store::new("quote-numbers");
    let mut store = fixture.open();
    store
        .create_room("hearth", "maple", "Hearth", 1.0, "local")
        .unwrap();
    for body in ["one", "two", "three"] {
        store.post("hearth", "maple", &person(), body, 2.0).unwrap();
    }
    store
        .set_status("hearth", "goal", "greens", "maple", &person(), None, 3.0)
        .unwrap();
    store
        .post("hearth", "maple", &person(), "five", 4.0)
        .unwrap();
    let numbers =
        |store: &RoomStore, posts, messages| store.post_numbers("hearth", posts, messages).unwrap();
    assert_eq!(numbers(&store, 4, 5), Some(vec![1, 2, 3, 5]));
    assert_eq!(numbers(&store, 3, 5), None);
    assert_eq!(numbers(&store, 4, 4), None);
    assert_eq!(store.status_changes_between("hearth", 1, 5), Ok(1));
    assert_eq!(store.status_changes_between("hearth", 1, 3), Ok(0));
    assert_eq!(store.status_changes_between("hearth", 5, u64::MAX), Ok(0));

    let picked = |store: &RoomStore, seqs: &[u64]| -> Vec<u64> {
        let (messages, _) = store.messages_numbered("hearth", seqs, &[]).unwrap();
        messages.iter().map(|message| message.seq).collect()
    };
    assert_eq!(picked(&store, &[5, 1, 0, 9, 4, u64::MAX]), [1, 4, 5]);
    assert!(picked(&store, &[]).is_empty());
}

#[test]
fn authors_are_answered_by_number_in_order() {
    let fixture = Store::new("quote-authors");
    let mut store = fixture.open();
    for room in ["hearth", "porch"] {
        store
            .create_room(room, "maple", "Hearth", 1.0, "local")
            .unwrap();
    }
    let wren = Author::member("helper", "wren");
    for author in [&person(), &wren, &person()] {
        store.post("hearth", "maple", author, "Hello", 2.0).unwrap();
    }
    store.post("porch", "maple", &wren, "Hello", 2.0).unwrap();
    // A number nothing is held under has no author.
    assert_eq!(
        store.authors_numbered("hearth", &[3, 2, 9]),
        Ok(vec![(2, wren.clone()), (3, person())])
    );
    assert_eq!(
        store.authors_numbered("porch", &[1, 2]),
        Ok(vec![(1, wren)])
    );
    assert_eq!(store.authors_numbered("hearth", &[]), Ok(Vec::new()));
}

const QUOTE: &str = "{\"text\":\"Sorrel\"}";

/// `garden`'s next post, by the participant `b`.
fn brings_in(store: &mut RoomStore, id: u32, quote: &str) -> Result<u64, String> {
    store.post_from_participant(
        "garden",
        &network(),
        "maple",
        &key('b'),
        &format!("{id:032x}"),
        "birch",
        &Author::member(PERSON, "ash"),
        Text::Quote(quote),
        NOW,
        NOW,
        &key('a'),
        RATE,
        false,
    )
}

/// What the participant `c` keeps of `garden` once the home sent it `push`.
fn sent(copy: &mut RoomStore, push: &ParticipantPush) {
    copy.cache_participant_push(
        &network(),
        &key('c'),
        "maple",
        &key('a'),
        push,
        |_| None,
        RATE,
        NOW,
    )
    .unwrap();
}

#[test]
fn a_participants_quote_reaches_every_copy_of_the_room() {
    let (at_home, away) = (Store::new("quote-home"), Store::new("quote-copy"));
    let mut store = home(&at_home);
    assert_eq!(brings_in(&mut store, 1, QUOTE), Ok(1));
    assert_eq!(brings_in(&mut store, 1, QUOTE), Ok(1), "a retry");
    let after = store.post("garden", "maple", &helper(), "Said", NOW);
    assert_eq!(after, Ok(2));
    let kept = HashMap::from([(1, QUOTE.to_owned())]);
    assert_eq!(store.quotes("garden", 1, 9), Ok(kept.clone()));

    let batch = |member: &str, most| {
        let owed = store.participant_batch(member, &network(), "maple", NOW, most, "");
        owed.unwrap().unwrap()
    };
    let mut push = batch(&key('c'), 32);
    assert_eq!(push.batch.quotes, kept);
    assert_eq!(push.batch.messages[0].body, QUOTE_BODY);
    // A home that says something else beside a quote is not repeated.
    push.batch.messages[0].body = "Sorrel".into();
    let mut copy = away.open();
    sent(&mut copy, &push);
    assert_eq!(copy.quotes("garden", 1, 9), Ok(kept));
    let messages = copy.tail("garden", 9).unwrap();
    let bodies: Vec<_> = messages.iter().map(|one| one.body.as_str()).collect();
    assert_eq!(bodies, [QUOTE_BODY, "Said"]);
}

#[test]
fn a_status_change_brings_no_quote_in() {
    let fixture = Store::new("quote-status");
    let mut copy = fixture.open();
    let change = Message {
        seq: 1,
        kind: MessageKind::StatusSet,
        author_host: key('b'),
        author: helper(),
        body: "goal: greens".into(),
        sent_at: NOW,
        delivered_at: None,
    };
    let mut push = push("garden", 'a', 0, vec![change]);
    push.batch.quotes.insert(1, QUOTE.into());
    sent(&mut copy, &push);
    assert_eq!(copy.quotes("garden", 1, 9), Ok(HashMap::new()));
    assert_eq!(copy.tail("garden", 9).unwrap()[0].body, "goal: greens");
}

#[test]
fn a_quote_waits_in_the_outbox_for_the_rooms_home() {
    let (at_home, away) = (Store::new("quote-queue-home"), Store::new("quote-queue"));
    let personal = "b".repeat(64);
    let mut store = at_home.open();
    store
        .create_room("garden", "maple", "Garden", NOW, &personal)
        .unwrap();
    store
        .post("garden", "maple", &person(), "First", NOW)
        .unwrap();
    let owed = |store: &RoomStore| {
        let owed = store.push_batch(&key('c'), &personal, "maple", NOW, 32, "");
        owed.unwrap().unwrap()
    };
    let mut copy = away.open();
    let send = |copy: &mut RoomStore, push: &CachedPush| {
        let held = copy.cache_push(&personal, "maple", &key('a'), push, NOW);
        held.unwrap()
    };
    assert_eq!(send(&mut copy, &owed(&store)), 1);
    store.pushed(&key('c'), "garden", 1).unwrap();

    let id = "1".repeat(32);
    copy.queue_post("garden", "birch", &person(), Text::Quote(QUOTE), &id, NOW)
        .unwrap();
    let waiting = copy.waiting(&personal, 9).unwrap().remove(0);
    assert_eq!(
        copy.outbox("garden").unwrap(),
        std::slice::from_ref(&waiting)
    );
    assert_eq!(waiting.body, QUOTE_BODY);
    assert_eq!(waiting.quote.as_deref(), Some(QUOTE));
    let posted = store.post_from_member(
        "garden",
        &personal,
        "maple",
        &key('c'),
        &id,
        "birch",
        &waiting.author,
        Text::Quote(waiting.quote.as_deref().unwrap()),
        NOW,
        NOW,
    );
    assert_eq!(posted, Ok(2));
    copy.delivered(&id, 2, NOW).unwrap();
    assert_eq!(send(&mut copy, &owed(&store)), 2);
    let kept = HashMap::from([(2, QUOTE.to_owned())]);
    assert_eq!(copy.quotes("garden", 1, 9), Ok(kept));
    assert!(copy.outbox("garden").unwrap().is_empty());
}

#[test]
fn a_waiting_quote_is_given_up_once_its_room_is_open_to_strangers() {
    let fixture = Store::new("quote-external");
    let mut copy = fixture.open();
    let first = Message {
        seq: 1,
        kind: MessageKind::Post,
        author_host: key('b'),
        author: helper(),
        body: "First".into(),
        sent_at: NOW,
        delivered_at: None,
    };
    sent(&mut copy, &push("garden", 'a', 0, vec![first]));
    let (quoted, said) = ("1".repeat(32), "2".repeat(32));
    copy.queue_post(
        "garden",
        "birch",
        &person(),
        Text::Quote(QUOTE),
        &quoted,
        NOW,
    )
    .unwrap();
    copy.queue_post("garden", "birch", &person(), "Said", &said, NOW)
        .unwrap();
    assert_eq!(copy.hold_queued(&key('f'), NOW), Ok(0), "another network");
    assert_eq!(copy.is_waiting(&quoted), Ok(true));
    assert_eq!(copy.hold_queued(&network(), NOW), Ok(0));
    assert_eq!(copy.is_waiting(&quoted), Ok(false));
    assert!(copy.outbox("garden").unwrap()[0].failed_at.is_some());
    assert_eq!(copy.is_waiting(&said), Ok(true));
}

#[test]
fn a_quote_counts_toward_the_days_text() {
    let fixture = Store::new("quote-rate");
    let mut store = home(&fixture);
    // Eight of these fill the megabyte but for one sentence, their messages' own included.
    let large = "q".repeat(128 * 1024 - QUOTE_BODY.len());
    for id in 1..=7 {
        assert_eq!(brings_in(&mut store, id, &large), Ok(u64::from(id)));
    }
    let last = &large[QUOTE_BODY.len()..];
    assert_eq!(brings_in(&mut store, 8, last), Ok(8));
    assert_eq!(brings_in(&mut store, 9, "q"), Err(RATE_REACHED.into()));
    let own = |bytes| store.require_own_rate(&network(), false, Counted::Post, bytes, RATE, NOW);
    assert_eq!(own(1 << 20), Ok(()), "this computer's day is its own");

    // A receiver counts the same, so it keeps all of these and none more.
    let away = Store::new("quote-rate-copy");
    let mut copy = away.open();
    let owed = store.participant_batch(&key('c'), &network(), "maple", NOW, 32, "");
    let mut push = owed.unwrap().unwrap();
    let more = Message {
        seq: 9,
        ..push.batch.messages[7].clone()
    };
    push.batch.messages.push(more);
    push.batch.quotes.insert(9, "q".into());
    sent(&mut copy, &push);
    assert_eq!(copy.quotes("garden", 1, 9).unwrap().len(), 8);
    assert_eq!(copy.tail("garden", 9).unwrap().len(), 8);
}

/// The size kept for `garden`, and for its network.
fn sizes(store: &RoomStore) -> (i64, i64) {
    let sizes = "SELECT r.size, s.size FROM rooms r JOIN network_space s ON s.network = r.network
        WHERE r.id = 'garden'";
    let read = |row: &Row<'_>| Ok((row.get(0)?, row.get(1)?));
    store.conn.query_row(sizes, [], read).unwrap()
}

#[test]
fn a_quote_takes_the_space_it_fills() {
    let fixture = Store::new("quote-space");
    let mut store = home(&fixture);
    let empty = sizes(&store);
    let grown = |by: i64| (empty.0 + by, empty.1 + by);
    let quote = "q".repeat(12 * 1024);
    brings_in(&mut store, 1, &quote).unwrap();
    assert_eq!(sizes(&store), grown(1_024 + 16_384));
    brings_in(&mut store, 2, "q").unwrap();
    assert_eq!(sizes(&store), grown(2 * 1_024 + 16_384 + 4_096));

    // A store from before counted none of it.
    store
        .conn
        .execute_batch(&format!(
            "DROP TRIGGER quote_added; DROP TRIGGER quote_removed;
             UPDATE rooms SET size = size - 20480 WHERE id = 'garden';
             DROP TABLE room_acts; DROP TRIGGER room_theirs_immutable; ALTER TABLE rooms DROP COLUMN theirs; DROP TRIGGER room_share_immutable; ALTER TABLE rooms DROP COLUMN shared_with; ALTER TABLE held DROP COLUMN shared_with; ALTER TABLE outbox DROP COLUMN quote;
             UPDATE schema_version SET version = {};",
            MIGRATIONS.len() - 4
        ))
        .unwrap();
    drop(store);
    let mut store = fixture.open();
    assert_eq!(sizes(&store), grown(2 * 1_024 + 16_384 + 4_096));

    store
        .conn
        .execute("DELETE FROM messages WHERE room = 'garden'", [])
        .unwrap();
    assert_eq!(sizes(&store), empty);
    brings_in(&mut store, 3, &quote).unwrap();
    store.delete_network_rooms(&network()).unwrap();
    let left: i64 = store
        .conn
        .query_row("SELECT SUM(size) FROM network_space", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn a_quote_comes_back_with_the_message_a_moderator_shows_again() {
    let (at_home, away) = (Store::new("quote-lift-home"), Store::new("quote-lift"));
    let mut store = home(&at_home);
    brings_in(&mut store, 1, QUOTE).unwrap();
    let owed = store.participant_batch(&key('c'), &network(), "maple", NOW, 32, "");
    let mut push = owed.unwrap().unwrap();
    let hidden = Author::member(HIDDEN, "Hidden");
    push.batch.messages[0].author = hidden.clone();
    push.batch.messages[0].body = "Hidden".into();
    push.batch.quotes.clear();
    let mut copy = away.open();
    sent(&mut copy, &push);
    let lift = |copy: &mut RoomStore| {
        copy.replace_stand_in(
            &network(),
            &key('a'),
            "garden",
            1,
            &Author::member(PERSON, "ash"),
            Text::Quote(QUOTE),
            |held| held.author == hidden,
            RATE,
            NOW,
        )
    };
    assert_eq!(copy.quotes("garden", 1, 1), Ok(HashMap::new()));
    assert_eq!(lift(&mut copy), Ok(()));
    let kept = HashMap::from([(1, QUOTE.to_owned())]);
    assert_eq!(copy.quotes("garden", 1, 1), Ok(kept));
    assert_eq!(copy.tail("garden", 1).unwrap()[0].body, QUOTE_BODY);
    assert_eq!(lift(&mut copy), Ok(()), "sent twice");
}
