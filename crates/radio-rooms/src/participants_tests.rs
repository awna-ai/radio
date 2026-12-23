use super::*;
use crate::store::tests::Store;

const NOW: f64 = 4_000_000.0;
const DAY: f64 = 86_400.0;

fn key(letter: char) -> String {
    letter.to_string().repeat(64)
}
fn network() -> String {
    key('e')
}
fn home_key() -> String {
    key('a')
}
fn held(through: u64, participants: u64) -> Positions {
    Positions {
        through,
        participants,
    }
}

/// A home named `maple` with one room, `garden`, whose participants are the home and `b`.
fn home(fixture: &Store) -> RoomStore {
    let mut store = fixture.open();
    store
        .create_room("garden", "maple", "Garden", NOW, &network())
        .unwrap();
    invite(&mut store, &key('b'));
    store
}
fn invite(store: &mut RoomStore, member: &str) {
    store
        .add_participant("garden", &network(), "maple", &home_key(), member)
        .unwrap();
}
fn say(store: &mut RoomStore, body: &str, at: f64) {
    store
        .post(
            "garden",
            "maple",
            &Author::member("helper", "wren"),
            body,
            at,
        )
        .unwrap();
}
fn post_from(store: &mut RoomStore, sender: &str, id: char, at: f64) -> u64 {
    store
        .post_from_participant(
            "garden",
            &network(),
            "maple",
            sender,
            &id.to_string().repeat(32),
            "birch",
            &Author::member("helper", "juniper"),
            "from afar",
            at,
            at,
            &home_key(),
        )
        .unwrap()
}
fn batch(store: &RoomStore, member: &str) -> Option<ParticipantPush> {
    store
        .participant_batch(member, &network(), "maple", NOW, 32, "")
        .unwrap()
}
fn owed(store: &RoomStore) -> Vec<String> {
    store
        .owed_participants(&network(), "maple", &home_key(), NOW)
        .unwrap()
}
fn names(member: &str) -> Option<String> {
    (member == key('b')).then(|| "birch".into())
}
fn apply(store: &mut RoomStore, push: &ParticipantPush) -> Result<Positions, String> {
    store.cache_participant_push(
        &network(),
        &key('b'),
        "maple",
        &home_key(),
        push,
        names,
        NOW,
    )
}
/// Sends everything owed to `member` into `cache`, answering the number of pushes.
fn deliver(store: &mut RoomStore, cache: &mut RoomStore, member: &str) -> usize {
    let mut pushes = 0;
    while let Some(push) = batch(store, member) {
        let positions = apply(cache, &push).unwrap();
        store
            .participant_pushed(member, &push.batch.room, positions)
            .unwrap();
        pushes += 1;
        assert!(pushes < 50, "the pushes must end");
    }
    pushes
}

#[test]
fn a_room_goes_to_its_participants_and_to_nobody_else() {
    let fixture = Store::new("participants-owed");
    let mut store = home(&fixture);
    say(&mut store, "hello", NOW);
    store
        .create_room("unshared", "maple", "Unshared", NOW, &network())
        .unwrap();
    assert_eq!(owed(&store), [key('b')]);
    let push = batch(&store, &key('b')).expect("an invited member is owed the room");
    assert_eq!((push.after, &push.keys), (0, &vec![home_key(), key('b')]));
    assert_eq!(push.batch.room, "garden");
    assert_eq!(push.batch.messages.len(), 1);
    assert_eq!(
        push.batch.messages[0].author_host,
        home_key(),
        "a message says its author's key, never a computer's name"
    );
    assert_eq!(batch(&store, &key('c')), None, "a stranger is owed nothing");
    for (network, home) in [
        (key('f'), "maple"),
        (network(), "oak"),
        ("local".into(), "maple"),
    ] {
        assert_eq!(
            store.participant_batch(&key('b'), &network, home, NOW, 32, ""),
            Ok(None),
            "{network} {home}"
        );
        assert_eq!(
            store.owed_participants(&network, home, &home_key(), NOW),
            Ok(Vec::new())
        );
    }
    assert_eq!(
        store.participant_batch(&key('b'), &network(), "maple", NOW, 32, "garden"),
        Ok(None),
        "a room already passed over is not taken again"
    );
}

#[test]
fn an_invitation_brings_an_empty_room_into_the_new_participants_cache() {
    let (home_dir, member_dir) = (Store::new("invite-home"), Store::new("invite-member"));
    let mut store = home(&home_dir);
    let mut cache = member_dir.open();
    assert_eq!(deliver(&mut store, &mut cache, &key('b')), 1);
    let room = cache.room("garden").unwrap().expect("the room is cached");
    assert_eq!((room.home.as_str(), room.last_seq), ("maple", 0));
    assert_eq!(room.network, network());
    assert_eq!(cache.is_cached("garden"), Ok(true));
    assert!(owed(&store).is_empty(), "nothing is owed twice");

    say(&mut store, "hello", NOW);
    invite(&mut store, &key('c'));
    assert_eq!(owed(&store), [key('b'), key('c')]);
    let push = batch(&store, &key('b')).unwrap();
    assert_eq!((push.after, &push.keys), (2, &vec![key('c')]));
    deliver(&mut store, &mut cache, &key('b'));
    assert_eq!(cache.tail("garden", 10).unwrap().len(), 1);
}

#[test]
fn a_cache_keeps_the_homes_numbers_and_names_each_author_itself() {
    let (home_dir, member_dir) = (Store::new("authors-home"), Store::new("authors-member"));
    let mut store = home(&home_dir);
    invite(&mut store, &key('c'));
    say(&mut store, "from home", NOW);
    assert_eq!(post_from(&mut store, &key('b'), '1', NOW), 2);
    assert_eq!(post_from(&mut store, &key('c'), '2', NOW), 3);
    let push = batch(&store, &key('b')).unwrap();
    let authors: Vec<_> = push
        .batch
        .messages
        .iter()
        .map(|m| m.author_host.clone())
        .collect();
    assert_eq!(authors, [home_key(), key('b'), key('c')]);
    let mut cache = member_dir.open();
    deliver(&mut store, &mut cache, &key('b'));
    let shown: Vec<_> = cache
        .tail("garden", 10)
        .unwrap()
        .into_iter()
        .map(|m| (m.seq, m.author_host))
        .collect();
    assert_eq!(
        shown,
        [(1, "maple".into()), (2, "birch".into()), (3, key('c'))],
        "a member this computer has no name for goes by its key"
    );
}

#[test]
fn people_go_first_in_batches_and_messages_wait_for_the_last_of_them() {
    let (home_dir, member_dir) = (Store::new("many-home"), Store::new("many-member"));
    let mut store = home(&home_dir);
    for i in 0..200 {
        invite(&mut store, &format!("{i:064x}"));
    }
    say(&mut store, "hello", NOW);
    let first = batch(&store, &key('b')).unwrap();
    assert_eq!(first.keys.len(), PARTICIPANTS_BATCH);
    assert!(first.batch.messages.is_empty(), "people are still owed");
    let mut cache = member_dir.open();
    assert_eq!(deliver(&mut store, &mut cache, &key('b')), 2);
    assert_eq!(cache.tail("garden", 10).unwrap().len(), 1);
    assert_eq!(participants(&cache.conn, "garden").unwrap().len(), 202);
}

#[test]
fn a_person_at_the_home_is_pushed_as_a_person_never_as_human() {
    let fixture = Store::new("participants-human");
    let mut store = home(&fixture);
    store
        .post("garden", "maple", &Author::human("wren"), "hello", NOW)
        .unwrap();
    store
        .set_status(
            "garden",
            "work",
            "Ready",
            "maple",
            &Author::human("wren"),
            None,
            NOW,
        )
        .unwrap();
    let push = batch(&store, &key('b')).unwrap().batch;
    assert_eq!(push.messages.len(), 2);
    assert!(
        push.messages
            .iter()
            .all(|m| m.author == Author::member(PERSON, "wren"))
    );
    assert_eq!(push.status[0].set_by, Author::member(PERSON, "wren"));
}

#[test]
fn a_push_is_refused_whole_when_an_author_or_a_participant_is_not_one() {
    let (home_dir, member_dir) = (Store::new("refuse-home"), Store::new("refuse-member"));
    let mut store = home(&home_dir);
    say(&mut store, "hello", NOW);
    let good = batch(&store, &key('b')).unwrap();
    let mut cache = member_dir.open();
    let changed = |change: &dyn Fn(&mut ParticipantPush)| {
        let mut push = good.clone();
        change(&mut push);
        push
    };
    for (what, push) in [
        (
            "a stranger as author",
            changed(&|p| p.batch.messages[0].author_host = key('c')),
        ),
        (
            "a human author",
            changed(&|p| p.batch.messages[0].author = Author::human("wren")),
        ),
        (
            "a human status owner",
            changed(&|p| {
                p.batch.status.push(StatusLine {
                    key: "work".into(),
                    line: "Ready".into(),
                    set_by: Author::human("wren"),
                    set_at: NOW,
                    expires_at: None,
                })
            }),
        ),
        (
            "a first participant other than the home",
            changed(&|p| p.keys.reverse()),
        ),
        ("a participant twice", changed(&|p| p.keys.push(key('b')))),
        (
            "a key that is not one",
            changed(&|p| p.keys.push("birch".into())),
        ),
        (
            "nothing at all",
            changed(&|p| {
                p.keys.clear();
                p.batch.messages.clear();
            }),
        ),
        (
            "too many at once",
            changed(&|p| {
                p.keys
                    .extend((0..PARTICIPANTS_BATCH).map(|i| format!("{i:064x}")))
            }),
        ),
        ("a gap", changed(&|p| p.batch.messages[0].seq = 2)),
    ] {
        assert_eq!(
            apply(&mut cache, &push),
            Err(MESSAGE_INVALID.into()),
            "{what}"
        );
        assert_eq!(cache.room("garden"), Ok(None), "{what} must store nothing");
    }
    assert_eq!(apply(&mut cache, &good), Ok(held(1, 2)));
    let empty = changed(&|p| {
        p.after = 2;
        p.keys.clear();
        p.batch.after = 1;
        p.batch.from_start = false;
        p.batch.messages.clear();
    });
    assert_eq!(
        apply(&mut cache, &empty),
        Err(MESSAGE_INVALID.into()),
        "nothing at all, for a room already held"
    );
    assert_eq!(cache.tail("garden", 10).unwrap().len(), 1);
    assert_eq!(participants(&cache.conn, "garden").unwrap().len(), 2);
}

#[test]
fn a_cache_refuses_a_room_past_the_participant_cap() {
    let fixture = Store::new("cache-cap");
    let mut cache = fixture.open();
    let mut push = ParticipantPush {
        batch: Batch {
            room: "garden".into(),
            title: "Garden".into(),
            created: NOW,
            after: 0,
            from_start: true,
            messages: Vec::new(),
            status: Vec::new(),
        },
        after: 0,
        keys: vec![home_key()],
    };
    for i in 0..PARTICIPANTS_MAX as u64 - 1 {
        push.keys.push(format!("{i:064x}"));
        if push.keys.len() == PARTICIPANTS_BATCH || i == PARTICIPANTS_MAX as u64 - 2 {
            let end = push.after + push.keys.len() as u64;
            assert_eq!(apply(&mut cache, &push), Ok(held(0, end)));
            push.after = end;
            push.keys.clear();
        }
    }
    assert_eq!(push.after, PARTICIPANTS_MAX as u64);
    push.keys.push(key('b'));
    assert_eq!(apply(&mut cache, &push), Err(MESSAGE_INVALID.into()));
}

#[test]
fn a_push_from_the_wrong_position_applies_nothing_and_answers_what_is_held() {
    let (home_dir, member_dir) = (Store::new("resync-home"), Store::new("resync-member"));
    let mut store = home(&home_dir);
    say(&mut store, "one", NOW);
    let mut cache = member_dir.open();
    deliver(&mut store, &mut cache, &key('b'));
    say(&mut store, "two", NOW);
    invite(&mut store, &key('c'));
    let next = batch(&store, &key('b')).unwrap();
    for change in [
        |p: &mut ParticipantPush| p.after = 1,
        |p: &mut ParticipantPush| p.after = 3,
        |p: &mut ParticipantPush| {
            p.batch.after = 5;
            p.batch.messages[0].seq = 6;
        },
    ] {
        let mut push = next.clone();
        change(&mut push);
        assert_eq!(apply(&mut cache, &push), Ok(held(1, 2)));
        assert_eq!(cache.tail("garden", 10).unwrap().len(), 1);
        assert_eq!(participants(&cache.conn, "garden").unwrap().len(), 2);
    }

    // A member that lost its store answers nothing held, and the home starts the room again.
    let fresh_dir = Store::new("resync-fresh");
    let mut fresh = fresh_dir.open();
    let lost = apply(&mut fresh, &next).unwrap();
    assert_eq!(lost, held(0, 0));
    assert_eq!(fresh.room("garden"), Ok(None));
    store.participant_pushed(&key('b'), "garden", lost).unwrap();
    assert_eq!(deliver(&mut store, &mut fresh, &key('b')), 1);
    assert_eq!(fresh.tail("garden", 10).unwrap().len(), 2);
}

#[test]
fn only_the_same_home_on_the_same_network_fills_a_cached_room() {
    let (home_dir, member_dir) = (Store::new("squat-home"), Store::new("squat-member"));
    let mut store = home(&home_dir);
    say(&mut store, "hello", NOW);
    let push = batch(&store, &key('b')).unwrap();
    let mut cache = member_dir.open();
    apply(&mut cache, &push).unwrap();
    let mut other = push.clone();
    other.keys[0] = key('c');
    other.batch.messages[0].author_host = key('c');
    assert_eq!(
        cache.cache_participant_push(&network(), &key('b'), "oak", &key('c'), &other, names, NOW),
        Err(ROOM_HELD.into())
    );
    assert_eq!(
        cache.cache_participant_push(
            &key('f'),
            &key('b'),
            "maple",
            &home_key(),
            &push,
            names,
            NOW
        ),
        Err(ROOM_HELD.into())
    );
    assert_eq!(
        store.cache_participant_push(&network(), &key('b'), "oak", &key('c'), &other, names, NOW),
        Err(ROOM_HELD.into()),
        "a room homed here is never replaced"
    );
}

#[test]
fn a_member_cannot_claim_more_than_the_home_has() {
    let fixture = Store::new("participants-clamp");
    let mut store = home(&fixture);
    say(&mut store, "one", NOW);
    store
        .participant_pushed(&key('b'), "garden", held(u64::MAX, u64::MAX))
        .unwrap();
    assert!(owed(&store).is_empty());
    say(&mut store, "two", NOW);
    invite(&mut store, &key('c'));
    let push = batch(&store, &key('b')).unwrap();
    assert_eq!((push.batch.after, push.after), (1, 2));
    assert_eq!(
        store.participant_pushed(&key('b'), "absent", held(0, 0)),
        Err("no such room".into())
    );
}

#[test]
fn history_older_than_the_cache_keeps_is_not_owed() {
    let (home_dir, member_dir) = (Store::new("old-home"), Store::new("old-member"));
    let mut store = home(&home_dir);
    say(&mut store, "old", NOW - 40.0 * DAY);
    let mut cache = member_dir.open();
    assert_eq!(deliver(&mut store, &mut cache, &key('b')), 1);
    assert_eq!(cache.room("garden").unwrap().unwrap().last_seq, 0);
    assert!(owed(&store).is_empty());
    say(&mut store, "new", NOW);
    deliver(&mut store, &mut cache, &key('b'));
    let seqs: Vec<_> = cache
        .tail("garden", 10)
        .unwrap()
        .iter()
        .map(|m| m.seq)
        .collect();
    assert_eq!(seqs, [2]);
}

#[test]
fn a_store_from_before_author_keys_takes_them_from_its_record_of_remote_posts() {
    let fixture = Store::new("author-key-pre");
    let mut store = home(&fixture);
    say(&mut store, "from home", NOW);
    post_from(&mut store, &key('b'), '1', NOW);
    // A personal room keeps no author keys, so its remote post must gain none.
    let personal = key('d');
    store
        .create_room("porch", "maple", "Porch", NOW, &personal)
        .unwrap();
    store
        .post_from_member(
            "porch",
            &personal,
            "maple",
            &key('b'),
            &"2".repeat(32),
            "birch",
            &Author::member("helper", "juniper"),
            "from afar",
            NOW,
            NOW,
        )
        .unwrap();
    store
        .conn
        .execute_batch(&format!(
            "DROP INDEX messages_counted;
             ALTER TABLE room_status DROP COLUMN set_by_key;
             ALTER TABLE messages DROP COLUMN author_key;
             ALTER TABLE room_pushes DROP COLUMN participants;
             DELETE FROM schema_version; INSERT INTO schema_version VALUES ({});",
            MIGRATIONS.len() - 3
        ))
        .unwrap();
    drop(store);
    let store = fixture.open();
    assert_eq!(schema_version(&store.conn), Ok(MIGRATIONS.len()));
    let push = batch(&store, &key('b')).unwrap().batch;
    let authors: Vec<_> = push
        .messages
        .iter()
        .map(|m| m.author_host.clone())
        .collect();
    assert_eq!(authors, [home_key(), key('b')]);
    let keyed: i64 = store
        .conn
        .query_row(
            "SELECT count(author_key) FROM messages WHERE room = 'porch'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(keyed, 0);
}

#[test]
fn a_person_stored_under_the_homes_name_leaves_without_it() {
    let fixture = Store::new("participants-host-name");
    let mut store = home(&fixture);
    let unnamed = Author::human("maple");
    store
        .post("garden", "maple", &unnamed, "hello", NOW)
        .unwrap();
    store
        .set_status("garden", "work", "Ready", "maple", &unnamed, None, NOW)
        .unwrap();
    let push = batch(&store, &key('b')).unwrap();
    assert!(!format!("{push:?}").contains("maple"), "{push:?}");
    assert_eq!(push.batch.status[0].set_by, Author::member(PERSON, PERSON));
}

#[test]
fn a_member_cannot_tell_a_room_held_here_from_one_that_is_not() {
    let (home_dir, member_dir) = (Store::new("probe-home"), Store::new("probe-member"));
    let mut store = home(&home_dir);
    say(&mut store, "hello", NOW);
    let good = batch(&store, &key('b')).unwrap();
    let mut here = member_dir.open();
    here.create_room("secret", "birch", "Secret", NOW, "local")
        .unwrap();
    let mut wrong_place = good.clone();
    wrong_place.after = 1;
    let mut past_start = good.clone();
    past_start.batch.after = 4;
    past_start.batch.from_start = false;
    let mut not_its_home = good.clone();
    not_its_home.keys.reverse();
    for push in [wrong_place, past_start, not_its_home] {
        let answers = ["secret", "absent"].map(|room| {
            let mut push = push.clone();
            push.batch.room = room.into();
            apply(&mut here, &push)
        });
        assert_eq!(answers[0], answers[1], "{push:?}");
        assert_eq!(here.room("absent"), Ok(None));
    }
}

#[test]
fn a_refused_push_never_waits_for_the_write_lock() {
    let (home_dir, member_dir) = (Store::new("lock-home"), Store::new("lock-member"));
    let mut store = home(&home_dir);
    say(&mut store, "hello", NOW);
    let mut push = batch(&store, &key('b')).unwrap();
    push.keys.reverse();
    let mut cache = member_dir.open();
    let writer = member_dir.open();
    writer.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert_eq!(apply(&mut cache, &push), Err(MESSAGE_INVALID.into()));
}

#[test]
fn messages_come_only_to_a_participant() {
    let (home_dir, member_dir) = (Store::new("own-home"), Store::new("own-member"));
    let mut store = home(&home_dir);
    say(&mut store, "hello", NOW);
    let push = batch(&store, &key('b')).unwrap();
    let mut cache = member_dir.open();
    assert_eq!(
        cache.cache_participant_push(
            &network(),
            &key('c'),
            "maple",
            &home_key(),
            &push,
            names,
            NOW
        ),
        Err(MESSAGE_INVALID.into())
    );
    assert_eq!(cache.room("garden"), Ok(None));
}
