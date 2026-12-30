use super::*;
use crate::store::space::tests::BEFORE_SIZES;
use crate::store::tests::{RATE, Store};

/// The first second of a clock minute and of a clock day.
pub(in crate::store) const DAWN: f64 = 40.0 * DAY;
pub(in crate::store) const NOW: f64 = DAWN + 12.0 * 3600.0;
const MINUTE: f64 = 60.0;
pub(in crate::store) const DAY: f64 = 86_400.0;

pub(in crate::store) fn key(letter: char) -> String {
    letter.to_string().repeat(64)
}
pub(in crate::store) fn network() -> String {
    key('e')
}
pub(in crate::store) fn helper() -> Author {
    Author::member("helper", "juniper")
}
/// A home named `maple` (key `a`) with the rooms `garden` and `orchard`, both joined by `b` and `c`.
pub(in crate::store) fn home(fixture: &Store) -> RoomStore {
    let mut store = fixture.open();
    for room in ["garden", "orchard"] {
        store
            .create_room(room, "maple", "A room", DAWN, &network())
            .unwrap();
        for member in ['b', 'c'] {
            store
                .add_participant(room, &network(), "maple", &key('a'), &key(member))
                .unwrap();
        }
    }
    store
}
pub(in crate::store) fn post_as(
    store: &mut RoomStore,
    room: &str,
    sender: char,
    id: u32,
    sent: f64,
    at: f64,
) -> Result<u64, String> {
    post_at_rate(store, room, sender, id, sent, at, RATE)
}
#[allow(clippy::too_many_arguments)]
fn post_at_rate(
    store: &mut RoomStore,
    room: &str,
    sender: char,
    id: u32,
    sent: f64,
    at: f64,
    rate: Rate,
) -> Result<u64, String> {
    store.post_from_participant(
        room,
        &network(),
        "maple",
        &key(sender),
        &format!("{id:032x}"),
        "birch",
        &helper(),
        "from afar",
        sent,
        at,
        &key('a'),
        rate,
        false,
    )
}
fn post(store: &mut RoomStore, id: u32, at: f64) -> Result<u64, String> {
    post_as(store, "garden", 'b', id, at, at)
}
fn edit(
    store: &mut RoomStore,
    sender: char,
    id: u32,
    line: Option<&str>,
    at: f64,
) -> Result<Option<u64>, String> {
    edit_at_rate(store, sender, id, line, at, RATE)
}
fn edit_at_rate(
    store: &mut RoomStore,
    sender: char,
    id: u32,
    line: Option<&str>,
    at: f64,
    rate: Rate,
) -> Result<Option<u64>, String> {
    let key_of = "plan".to_owned();
    store.status_from_participant(
        "garden",
        &network(),
        "maple",
        &key(sender),
        &format!("{id:032x}"),
        "birch",
        &helper(),
        match line {
            Some(line) => StatusEdit::Set {
                key: key_of,
                line: line.into(),
                expires_at: None,
            },
            None => StatusEdit::Clear { key: key_of },
        },
        at,
        &key('a'),
        rate,
        false,
    )
}
fn refused<T: std::fmt::Debug + PartialEq>(answer: Result<T, String>) {
    assert_eq!(answer, Err(RATE_REACHED.to_owned()));
}

#[test]
fn a_participants_twenty_first_post_in_a_minute_waits() {
    let fixture = Store::new("rate-minute");
    let mut store = home(&fixture);
    for id in 0..20 {
        // Every room the home keeps in the network counts.
        let room = ["garden", "orchard"][id as usize % 2];
        post_as(&mut store, room, 'b', id, NOW, NOW + f64::from(id)).unwrap();
    }
    let last = NOW + 19.0;
    refused(post(&mut store, 20, last));
    refused(post_as(&mut store, "orchard", 'b', 20, last, last));
    assert_eq!(post(&mut store, 18, last), Ok(10), "a retry is no new post");
    assert!(
        post_as(&mut store, "garden", 'c', 21, last, last).is_ok(),
        "another participant has a rate of its own"
    );
    refused(post(&mut store, 20, NOW + 59.9));
    assert!(
        post(&mut store, 20, NOW + MINUTE).is_ok(),
        "the first one is a minute old"
    );
    refused(post(&mut store, 22, NOW + MINUTE));
}

#[test]
fn a_participants_six_hundred_and_first_post_in_a_day_waits() {
    let fixture = Store::new("rate-day");
    let mut store = home(&fixture);
    for id in 0..600 {
        post(&mut store, id, NOW + f64::from(id) * 10.0).unwrap();
    }
    refused(post(&mut store, 600, NOW + 6_100.0));
    refused(post(&mut store, 600, NOW + DAY - 1.0));
    assert!(post(&mut store, 600, NOW + DAY).is_ok());
}

#[test]
fn a_refused_post_never_waits_for_the_write_lock() {
    let fixture = Store::new("rate-lock");
    let mut store = home(&fixture);
    for id in 0..20 {
        post(&mut store, id, NOW).unwrap();
        edit(&mut store, 'b', id, Some("x"), NOW).unwrap();
    }
    let blocker = Connection::open(fixture.path()).unwrap();
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    refused(post(&mut store, 20, NOW));
    refused(edit(&mut store, 'b', 20, Some("x"), NOW));
    assert_eq!(post(&mut store, 19, NOW), Ok(39), "nor does a retry");
}

#[test]
fn a_post_from_a_clock_ahead_counts_where_a_receiver_counts_it() {
    let fixture = Store::new("rate-ahead");
    let mut store = home(&fixture);
    // The sender's clock runs 100 seconds ahead: each post counts at the time it says.
    for id in 0..20 {
        post_as(&mut store, "garden", 'b', id, NOW + 100.0, NOW).unwrap();
    }
    refused(post_as(&mut store, "garden", 'b', 20, NOW + 100.0, NOW));
    refused(post_as(&mut store, "garden", 'b', 20, NOW, NOW + MINUTE));
    assert!(post_as(&mut store, "garden", 'b', 20, NOW, NOW + 160.0).is_ok());
}

#[test]
fn a_clock_that_was_wrong_once_does_not_silence_anyone() {
    let fixture = Store::new("rate-clock");
    let mut store = home(&fixture);
    for id in 0..20 {
        post(&mut store, id, NOW + 30.0 * DAY).unwrap();
    }
    assert!(post(&mut store, 20, NOW).is_ok());
}

#[test]
fn a_home_whose_clock_is_set_back_still_keeps_to_a_receivers_day() {
    let fixture = Store::new("rate-set-back");
    let mut store = home(&fixture);
    for id in 0..600 {
        post(&mut store, id, NOW + f64::from(id) * 10.0).unwrap();
    }
    refused(post(&mut store, 600, NOW - 3.0 * 3600.0));
    assert!(post(&mut store, 600, NOW - DAY).is_ok(), "another day");
}

#[test]
fn a_clock_that_ran_days_ahead_and_back_gives_no_second_rate_of_edits() {
    let fixture = Store::new("rate-edits-jump");
    let mut store = home(&fixture);
    for id in 0..20 {
        edit(&mut store, 'b', id, Some("on it"), NOW).unwrap();
    }
    // Far enough ahead that the edits remembered for retries are dropped.
    edit(&mut store, 'b', 20, Some("on it"), NOW + 3.0 * DAY).unwrap();
    refused(edit(&mut store, 'b', 21, Some("on it"), NOW));
}

#[test]
fn a_post_dated_past_the_clock_skew_is_refused_for_good() {
    let fixture = Store::new("rate-dated-ahead");
    let mut store = home(&fixture);
    assert_eq!(
        post_as(&mut store, "garden", 'b', 0, NOW + 301.0, NOW),
        Err("not a time".into())
    );
    assert!(post_as(&mut store, "garden", 'b', 0, NOW + 300.0, NOW).is_ok());
}

#[test]
fn status_edits_have_a_rate_of_their_own_and_empty_clears_count() {
    let fixture = Store::new("rate-status");
    let mut store = home(&fixture);
    for id in 0..20 {
        post(&mut store, id, NOW).unwrap();
        let line = (id % 2 == 0).then_some("on it");
        edit(&mut store, 'b', id, line, NOW).unwrap();
        if id == 18 {
            edit(&mut store, 'c', 100, None, NOW).unwrap_err();
        }
    }
    refused(edit(&mut store, 'b', 20, Some("more"), NOW));
    refused(edit(&mut store, 'b', 20, None, NOW));
    assert_eq!(edit(&mut store, 'b', 19, None, NOW).unwrap(), Some(40));
    // A clear that finds no line leaves no message, but is remembered all the same.
    assert_eq!(edit(&mut store, 'c', 21, None, NOW), Ok(None));
    for id in 22..41 {
        assert_eq!(edit(&mut store, 'c', id, None, NOW), Ok(None));
    }
    refused(edit(&mut store, 'c', 41, None, NOW));
    assert!(edit(&mut store, 'b', 20, Some("more"), NOW + MINUTE).is_ok());
}

#[test]
fn this_computers_own_writes_are_counted_by_network() {
    let fixture = Store::new("rate-own");
    let mut store = home(&fixture);
    store
        .create_room("elsewhere", "maple", "A room", DAWN, &key('f'))
        .unwrap();
    store
        .create_room("mine", "maple", "A room", DAWN, "local")
        .unwrap();
    let wren = Author::member("helper", "wren");
    for id in 0..19 {
        let room = ["garden", "orchard"][id % 2];
        store.post(room, "maple", &wren, "hello", NOW).unwrap();
        store.post("mine", "maple", &wren, "hello", NOW).unwrap();
        post(&mut store, id as u32, NOW).unwrap();
    }
    let own = |store: &RoomStore, network: &str, counted| {
        store.require_own_rate(network, false, counted, 5, RATE, NOW)
    };
    assert_eq!(own(&store, &network(), Counted::Post), Ok(()));
    store.post("garden", "maple", &wren, "hello", NOW).unwrap();
    refused(own(&store, &network(), Counted::Post));
    assert_eq!(own(&store, &key('f'), Counted::Post), Ok(()));
    assert_eq!(own(&store, &network(), Counted::Status), Ok(()));
    for _ in 0..10 {
        let by = Author::human("maple");
        store
            .set_status("garden", "plan", "on it", "maple", &by, None, NOW)
            .unwrap();
        store
            .clear_status("garden", "plan", "maple", &by, NOW)
            .unwrap();
    }
    refused(own(&store, &network(), Counted::Status));
    assert_eq!(
        store.require_own_rate(&network(), false, Counted::Status, 5, RATE, NOW + MINUTE),
        Ok(())
    );
}

/// A push of `room` from the home whose key is `home`, as the participant `b` is sent it.
pub(in crate::store) fn push(
    room: &str,
    home: char,
    after: u64,
    messages: Vec<Message>,
) -> ParticipantPush {
    ParticipantPush {
        batch: Batch {
            room: room.into(),
            title: "A room".into(),
            created: DAWN,
            after,
            from_start: after == 0,
            messages,
            status: vec![],
            quotes: HashMap::new(),
        },
        after: if after == 0 { 0 } else { 3 },
        keys: if after == 0 {
            vec![key(home), key('b'), key('c')]
        } else {
            vec![]
        },
        shared: None,
    }
}
pub(in crate::store) fn message(
    seq: u64,
    kind: MessageKind,
    sent_at: f64,
    delivered_at: Option<f64>,
) -> Message {
    Message {
        seq,
        kind,
        author_host: key('c'),
        author: helper(),
        body: format!("{seq}"),
        sent_at,
        delivered_at,
    }
}
pub(in crate::store) fn apply(
    store: &mut RoomStore,
    home: char,
    push: &ParticipantPush,
) -> Positions {
    apply_at_rate(store, home, push, RATE)
}
fn apply_at_rate(
    store: &mut RoomStore,
    home: char,
    push: &ParticipantPush,
    rate: Rate,
) -> Positions {
    store
        .cache_participant_push(
            &network(),
            &key('b'),
            "oak",
            &key(home),
            push,
            |_| None,
            rate,
            NOW,
        )
        .unwrap()
}
/// Pushes one message for each time, 32 to a push, answering the sequence numbers kept.
fn receive(
    store: &mut RoomStore,
    room: &str,
    home: char,
    messages: impl Iterator<Item = (MessageKind, f64, Option<f64>)>,
) -> Vec<u64> {
    let all: Vec<Message> = messages
        .enumerate()
        .map(|(index, (kind, sent, delivered))| message(index as u64 + 1, kind, sent, delivered))
        .collect();
    let mut after = 0;
    for chunk in all.chunks(32) {
        let held = apply(store, home, &push(room, home, after, chunk.to_vec()));
        after += chunk.len() as u64;
        assert_eq!(held.through, after, "the room never stops at one left out");
    }
    let mut kept = Vec::new();
    while let Ok(page) = store.since(room, kept.last().copied().unwrap_or(0), 500) {
        if page.is_empty() {
            break;
        }
        kept.extend(page.iter().map(|message| message.seq));
    }
    kept
}

#[test]
fn a_receiver_leaves_out_what_a_home_let_past_the_minute() {
    let fixture = Store::new("rate-receive-minute");
    let mut store = fixture.open();
    let posts = |count| (0..count).map(|_| (MessageKind::Post, NOW, None));
    // Counted across pushes, and across the rooms of one home.
    assert_eq!(receive(&mut store, "garden", 'd', posts(15)).len(), 15);
    assert_eq!(
        receive(&mut store, "orchard", 'd', posts(40)),
        (1..=5).collect::<Vec<u64>>()
    );
    assert_eq!(
        receive(&mut store, "meadow", 'a', posts(20)).len(),
        20,
        "one home can't use up what an author may post at another"
    );
    let edits = (0..25).map(|_| (MessageKind::StatusSet, NOW, None));
    assert_eq!(receive(&mut store, "yard", 'd', edits).len(), 20);
}

#[test]
fn a_receiver_leaves_out_what_a_home_let_past_the_day() {
    let fixture = Store::new("rate-receive-day");
    let mut store = fixture.open();
    let posts = (0..620).map(|n| (MessageKind::Post, DAWN + f64::from(n) * 10.0, None));
    assert_eq!(
        receive(&mut store, "garden", 'd', posts),
        (1..=600).collect::<Vec<u64>>()
    );
}

#[test]
fn a_home_cannot_hide_a_flood_behind_times_it_makes_up() {
    let fixture = Store::new("rate-made-up");
    let mut store = fixture.open();
    // Sent now, numbered on another day each; and each a little older than the one before.
    let numbered = (0..40).map(|n| (MessageKind::Post, NOW, Some(NOW - f64::from(n) * DAY)));
    assert_eq!(receive(&mut store, "garden", 'd', numbered).len(), 20);
    let backwards = (0..40).map(|n| (MessageKind::Post, NOW + 59.0 - f64::from(n), None));
    assert_eq!(receive(&mut store, "orchard", 'a', backwards).len(), 20);
}

#[test]
fn a_receiver_keeps_everything_an_honest_home_numbered() {
    let fixture = Store::new("rate-honest-home");
    let mut store = home(&fixture);
    let (mut id, mut at) = (0, DAWN - 45.0);
    // A participant that posts as fast as it may, its clock now and then ahead or its post old.
    while at < DAWN + 400.0 {
        for room in ["garden", "orchard"] {
            let sent = at + f64::from([0, 90, -4_000][id as usize % 3]);
            if post_as(&mut store, room, 'c', id, sent, at).is_ok() {
                id += 1;
            }
        }
        at += 1.5;
    }
    assert!(id > 100, "{id} posts were numbered");
    let now = DAWN + 400.0;
    // Whatever the order the rooms come in.
    for order in [["", "garden"], ["garden", ""]] {
        let cached = Store::new("rate-honest-cache");
        let mut cache = cached.open();
        for before in order {
            let room = if before.is_empty() {
                "garden"
            } else {
                "orchard"
            };
            while let Some(push) = store
                .participant_batch(&key('b'), &network(), "maple", now, 32, before)
                .unwrap()
                .filter(|push| push.batch.room == room)
            {
                let held = cache
                    .cache_participant_push(
                        &network(),
                        &key('b'),
                        "maple",
                        &key('a'),
                        &push,
                        |_| None,
                        RATE,
                        now,
                    )
                    .unwrap();
                store.participant_pushed(&key('b'), room, held).unwrap();
            }
            let count = |store: &RoomStore| store.since(room, 0, 500).unwrap().len();
            assert_eq!(count(&cache), count(&store), "{room}");
        }
        for room in ["garden", "orchard"] {
            let none = Positions {
                through: 0,
                participants: 0,
            };
            store.participant_pushed(&key('b'), room, none).unwrap();
        }
    }
}

#[test]
fn personal_rooms_have_no_rate() {
    let fixture = Store::new("rate-personal");
    let mut store = fixture.open();
    store
        .create_room("garden", "maple", "A room", DAWN, &network())
        .unwrap();
    for id in 0..30 {
        store
            .post_from_member(
                "garden",
                &network(),
                "maple",
                &key('b'),
                &format!("{id:032x}"),
                "birch",
                &helper(),
                "from afar",
                NOW,
                NOW,
            )
            .unwrap();
    }
    let mut push = push("orchard", 'd', 0, vec![]).batch;
    push.messages = (1..=30)
        .map(|seq| message(seq, MessageKind::Post, NOW, None))
        .collect();
    store
        .cache_push(&network(), "oak", &key('d'), &push, NOW)
        .unwrap();
    assert_eq!(store.since("orchard", 0, 500).unwrap().len(), 30);
}

#[test]
fn a_store_from_before_the_rates_counts_what_it_holds() {
    let fixture = Store::new("rate-upgrade");
    let mut store = home(&fixture);
    for id in 0..20 {
        post(&mut store, id, NOW).unwrap();
    }
    store
        .conn
        .execute_batch(&format!(
            "{BEFORE_SIZES} ALTER TABLE room_participants DROP COLUMN removed;
             DROP INDEX messages_counted;
             DELETE FROM schema_version; INSERT INTO schema_version VALUES ({});",
            MIGRATIONS.len() - 11
        ))
        .unwrap();
    drop(store);
    let mut store = fixture.open();
    assert_eq!(schema_version(&store.conn), Ok(MIGRATIONS.len()));
    refused(post(&mut store, 20, NOW));
}

#[test]
fn counting_reads_only_an_authors_recent_messages() {
    let fixture = Store::new("rate-plan");
    let store = home(&fixture);
    for sql in [SENT_HERE, SENT_BY_HOME] {
        let plan: Vec<String> = store
            .conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .raw_query()
            .mapped(|row| row.get(3))
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(
            plan[0].contains("messages_counted (author_key=? AND <expr>>? AND <expr><?)"),
            "{plan:?}"
        );
    }
}

/// [`post_as`] in `garden` by `b`, with a text of `bytes` bytes.
fn post_text(
    store: &mut RoomStore,
    room: &str,
    id: u32,
    bytes: usize,
    at: f64,
) -> Result<u64, String> {
    post_text_at_rate(store, room, id, bytes, at, RATE)
}
fn post_text_at_rate(
    store: &mut RoomStore,
    room: &str,
    id: u32,
    bytes: usize,
    at: f64,
    rate: Rate,
) -> Result<u64, String> {
    store.post_from_participant(
        room,
        &network(),
        "maple",
        &key('b'),
        &format!("{id:032x}"),
        "birch",
        &helper(),
        &"x".repeat(bytes),
        at,
        at,
        &key('a'),
        rate,
        false,
    )
}

#[test]
fn a_participants_posts_hold_a_megabyte_a_day() {
    let fixture = Store::new("rate-text");
    let mut store = home(&fixture);
    for id in 0..255 {
        let room = ["garden", "orchard"][id as usize % 2];
        post_text(
            &mut store,
            room,
            id,
            BODY_MAX_BYTES,
            NOW + f64::from(id) * 10.0,
        )
        .unwrap();
    }
    let last = NOW + 2_600.0;
    post_text(&mut store, "garden", 255, BODY_MAX_BYTES - 1, last).unwrap();
    refused(post_text(&mut store, "garden", 256, 2, last));
    assert!(
        post_text(&mut store, "garden", 256, 1, last).is_ok(),
        "the last byte fits"
    );
    refused(post_text(&mut store, "orchard", 257, 1, last));
    assert!(post_as(&mut store, "garden", 'c', 1, last, last).is_ok());
    assert!(
        edit(&mut store, 'b', 1, Some("on it"), last).is_ok(),
        "status messages are counted apart"
    );
    assert!(post_text(&mut store, "garden", 257, 1, NOW + DAY).is_ok());
}

#[test]
fn a_participants_status_messages_hold_a_megabyte_a_day() {
    let fixture = Store::new("rate-text-status");
    let mut store = home(&fixture);
    edit(&mut store, 'b', 0, Some("on it"), NOW).unwrap();
    // No rate lets anyone near it today, so one message stands for them all.
    let grow = |store: &RoomStore, bytes: i64| {
        store
            .conn
            .execute(
                "UPDATE messages SET body = CAST(zeroblob(?1) AS TEXT) WHERE seq = 1",
                [bytes],
            )
            .unwrap();
    };
    // The message says `plan: done`.
    grow(&store, TEXT - 9);
    refused(edit(&mut store, 'b', 1, Some("done"), NOW));
    grow(&store, TEXT - 10);
    assert!(edit(&mut store, 'b', 1, Some("done"), NOW).is_ok());
    refused(edit(&mut store, 'b', 2, None, NOW));
    grow(&store, TEXT - 14);
    assert!(edit(&mut store, 'b', 2, None, NOW).is_ok());
}

#[test]
fn this_computers_own_text_is_counted_by_network() {
    let fixture = Store::new("rate-text-own");
    let mut store = home(&fixture);
    let wren = Author::member("helper", "wren");
    for _ in 0..255 {
        let text = "x".repeat(BODY_MAX_BYTES);
        store
            .post("garden", "maple", &wren, &text, NOW - 3_600.0)
            .unwrap();
    }
    let own = |text| store.require_own_rate(&network(), false, Counted::Post, text, RATE, NOW);
    // The day's 600 is not reached, nor this minute's 20.
    assert_eq!(own(BODY_MAX_BYTES), Ok(()));
    refused(own(BODY_MAX_BYTES + 1));
    assert_eq!(
        store.require_own_rate(
            &network(),
            false,
            Counted::Status,
            BODY_MAX_BYTES + 1,
            RATE,
            NOW
        ),
        Ok(())
    );
}

#[test]
fn a_receiver_leaves_out_what_a_home_let_past_the_days_text() {
    let fixture = Store::new("rate-text-receive");
    let mut store = fixture.open();
    let at = |seq: u64| DAWN + seq as f64 * 10.0;
    let mut all: Vec<Message> = (1..=260)
        .map(|seq| Message {
            body: "x".repeat(BODY_MAX_BYTES),
            ..message(seq, MessageKind::Post, at(seq), None)
        })
        .collect();
    all[9].body = "x".repeat(BODY_MAX_BYTES - 4);
    all.push(Message {
        body: "xxxx".into(),
        ..message(261, MessageKind::Post, at(261), None)
    });
    all.push(message(262, MessageKind::StatusSet, at(262), None));
    let mut after = 0;
    for chunk in all.chunks(32) {
        let held = apply(&mut store, 'd', &push("garden", 'd', after, chunk.to_vec()));
        after += chunk.len() as u64;
        assert_eq!(held.through, after);
    }
    let kept: Vec<u64> = store
        .since("garden", 0, 500)
        .unwrap()
        .iter()
        .map(|it| it.seq)
        .collect();
    let expected: Vec<u64> = (1..=256).chain([261, 262]).collect();
    assert_eq!(kept, expected, "one that still fits is kept");
}

#[test]
fn a_receiver_keeps_every_text_an_honest_home_let_through_in_any_order() {
    let fixture = Store::new("rate-text-honest");
    let mut store = home(&fixture);
    for id in 0..500 {
        // Of many sizes, so the home's last megabyte is filled by whatever still fits.
        let room = ["garden", "orchard"][id as usize % 2];
        let bytes = [4096, 17, 3000, 2048, 4000][id as usize % 5];
        let _ = post_text(&mut store, room, id, bytes, DAWN + f64::from(id) * 10.0);
    }
    let cached = Store::new("rate-text-honest-cache");
    let mut cache = cached.open();
    for (room, before) in [("orchard", "garden"), ("garden", "")] {
        while let Some(push) = store
            .participant_batch(&key('c'), &network(), "maple", NOW, 32, before)
            .unwrap()
            .filter(|push| push.batch.room == room)
        {
            let held = cache
                .cache_participant_push(
                    &network(),
                    &key('c'),
                    "maple",
                    &key('a'),
                    &push,
                    |_| None,
                    RATE,
                    NOW,
                )
                .unwrap();
            store.participant_pushed(&key('c'), room, held).unwrap();
        }
    }
    let text = |store: &RoomStore| -> i64 {
        store
            .conn
            .query_row("SELECT SUM(octet_length(body)) FROM messages", [], |row| {
                row.get(0)
            })
            .unwrap()
    };
    assert!(text(&store) > TEXT - 2_048, "the day is full");
    assert_eq!(text(&cache), text(&store));
}

#[test]
fn a_room_stays_when_a_push_leaves_no_message_in_it() {
    let fixture = Store::new("rates-empty-room");
    let mut store = fixture.open();
    let minute = (1..=20)
        .map(|seq| message(seq, MessageKind::Post, NOW, None))
        .collect();
    apply(&mut store, 'd', &push("garden", 'd', 0, minute));
    // All of its messages are past the rate; then one that brings only participants.
    let past = vec![message(1, MessageKind::Post, NOW, None)];
    let held = apply(&mut store, 'd', &push("orchard", 'd', 0, past));
    assert_eq!(held.through, 1);
    apply(&mut store, 'd', &push("meadow", 'd', 0, Vec::new()));
    for room in ["orchard", "meadow"] {
        assert!(store.tail(room, 32).unwrap().is_empty());
        assert!(store.room(room).unwrap().is_some(), "{room}");
    }
}

#[test]
fn the_rate_given_bounds_the_home_and_this_computer() {
    let fixture = Store::new("rate-set");
    let mut store = home(&fixture);
    let slow = Rate { minute: 2, day: 3 };
    let quick = Rate {
        minute: 30,
        day: 600,
    };
    let at_rate = |store: &mut RoomStore, sender, id, at, rate| {
        post_at_rate(store, "garden", sender, id, at, at, rate)
    };
    for id in 0..2 {
        at_rate(&mut store, 'b', id, NOW, slow).unwrap();
    }
    refused(at_rate(&mut store, 'b', 2, NOW, slow));
    at_rate(&mut store, 'b', 2, NOW + MINUTE, slow).unwrap();
    refused(at_rate(&mut store, 'b', 3, NOW + 2.0 * MINUTE, slow));
    for id in 0..30 {
        at_rate(&mut store, 'c', id, NOW, quick).unwrap();
    }
    refused(at_rate(&mut store, 'c', 30, NOW, quick));
    for _ in 0..2 {
        let wren = Author::member("helper", "wren");
        store.post("garden", "maple", &wren, "hello", NOW).unwrap();
    }
    refused(store.require_own_rate(&network(), false, Counted::Post, 5, slow, NOW));
    let own = store.require_own_rate(&network(), false, Counted::Post, 5, quick, NOW);
    assert_eq!(own, Ok(()));
}

#[test]
fn status_edits_follow_the_rate_given() {
    let fixture = Store::new("rate-set-edits");
    let mut store = home(&fixture);
    let slow = Rate { minute: 2, day: 3 };
    for id in 0..2 {
        edit_at_rate(&mut store, 'b', id, Some("on it"), NOW, slow).unwrap();
    }
    refused(edit_at_rate(&mut store, 'b', 2, Some("on it"), NOW, slow));
    edit(&mut store, 'b', 2, Some("on it"), NOW).unwrap();
}

#[test]
fn a_receiver_keeps_what_the_rate_given_allows() {
    let messages = || {
        (1..=30)
            .map(|seq| message(seq, MessageKind::Post, NOW, None))
            .collect()
    };
    for (most, kept) in [(2, 2), (25, 25), (30, 30), (100, 30)] {
        let fixture = Store::new("rate-set-receiver");
        let mut store = fixture.open();
        let rate = Rate {
            minute: most,
            day: 600,
        };
        let push = push("garden", 'd', 0, messages());
        let held = apply_at_rate(&mut store, 'd', &push, rate);
        assert_eq!(held.through, 30);
        assert_eq!(store.since("garden", 0, 500).unwrap().len(), kept, "{most}");
    }
}

#[test]
fn a_higher_rate_does_not_raise_the_days_text() {
    let fixture = Store::new("rate-set-text");
    let mut store = home(&fixture);
    let quick = Rate {
        minute: 100,
        day: 3_000,
    };
    for id in 0..256 {
        let at = DAWN + f64::from(id);
        post_text_at_rate(&mut store, "garden", id, BODY_MAX_BYTES, at, quick).unwrap();
    }
    let last = DAWN + 600.0;
    refused(post_text_at_rate(&mut store, "garden", 256, 1, last, quick));
    let cached = Store::new("rate-set-text-cache");
    let mut cache = cached.open();
    let mut all: Vec<Message> = (1..=257)
        .map(|seq| Message {
            body: "x".repeat(BODY_MAX_BYTES),
            ..message(seq, MessageKind::Post, DAWN + seq as f64, None)
        })
        .collect();
    all[256].body = "x".into();
    for (n, chunk) in all.chunks(32).enumerate() {
        let push = push("garden", 'd', n as u64 * 32, chunk.to_vec());
        apply_at_rate(&mut cache, 'd', &push, quick);
    }
    assert_eq!(cache.since("garden", 0, 500).unwrap().len(), 256);
}

#[test]
fn last_number_includes_the_final_message_left_out_by_the_rate() {
    let fixture = Store::new("last-number-rate");
    let mut store = fixture.open();
    let posts = (0..25).map(|_| (MessageKind::Post, NOW, None));
    assert_eq!(
        receive(&mut store, "garden", 'd', posts),
        (1..=20).collect::<Vec<_>>()
    );
    assert_eq!(store.last_number("garden"), Ok(25));
}
