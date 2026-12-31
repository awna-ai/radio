use super::*;
use crate::store::space::tests::BEFORE_SIZES;
use crate::store::tests::{RATE, Store};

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
            RATE,
            false,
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
/// Starts the computer under `name`, as the daemon does.
fn named(store: &mut RoomStore, name: &str) {
    store.ensure_room(name, name, "Room", NOW).unwrap();
    store.rename_home(name).unwrap();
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
        RATE,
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
    // Two who are out again, one in each batch, keep their places.
    for i in [5, 150] {
        remove(&mut store, &format!("{i:064x}")).unwrap();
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
                    set_by_key: None,
                })
            }),
        ),
        (
            "a first participant other than the home",
            changed(&|p| p.keys.reverse()),
        ),
        (
            "a stranger as status owner",
            changed(&|p| {
                p.batch.status.push(StatusLine {
                    key: "work".into(),
                    line: "Ready".into(),
                    set_by: Author::member("helper", "wren"),
                    set_at: NOW,
                    expires_at: None,
                    set_by_key: Some(key('c')),
                })
            }),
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
            quotes: HashMap::new(),
        },
        after: 0,
        keys: vec![home_key()],
        shared: None,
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
        cache.cache_participant_push(
            &network(),
            &key('b'),
            "oak",
            &key('c'),
            &other,
            names,
            RATE,
            NOW
        ),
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
            RATE,
            NOW
        ),
        Err(ROOM_HELD.into())
    );
    assert_eq!(
        store.cache_participant_push(
            &network(),
            &key('b'),
            "oak",
            &key('c'),
            &other,
            names,
            RATE,
            NOW
        ),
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
            "{BEFORE_SIZES} ALTER TABLE room_participants DROP COLUMN removed;
             DROP INDEX messages_counted;
             ALTER TABLE room_status DROP COLUMN set_by_key;
             ALTER TABLE messages DROP COLUMN author_key;
             ALTER TABLE room_pushes DROP COLUMN participants;
             DELETE FROM schema_version; INSERT INTO schema_version VALUES ({});",
            MIGRATIONS.len() - 14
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
fn a_renamed_home_still_sends_and_takes_posts_and_sends_none_of_its_names() {
    const NAMES: [&str; 3] = ["maple", "heron", "crane"];
    let fixture = Store::new("participants-renamed");
    let mut store = home(&fixture);
    let secret = store.room_secret(&network(), "garden").unwrap().unwrap();
    let mut last = 0;
    for name in NAMES {
        named(&mut store, name);
        assert_eq!(store.room("garden").unwrap().unwrap().home, name);
        let unnamed = Author::human(name);
        store
            .set_status("garden", name, "Ready", name, &unnamed, None, NOW)
            .unwrap();
        // An app may still say the person by the name of the first day, as a seat of a deliberation.
        for author in [unnamed, Author::human("maple")] {
            last = store.post("garden", name, &author, "hello", NOW).unwrap();
        }
        let owed = store.owed_participants(&network(), name, &home_key(), NOW);
        assert_eq!(owed.unwrap(), [key('b')], "as {name}");
    }
    // A room an app opened under a word is no name of the computer.
    store
        .create_room("ash", "crane", "Ash", NOW, "local")
        .unwrap();
    let ash = Author::human("ash");
    store
        .set_status("garden", "ash", "Soon", "crane", &ash, None, NOW)
        .unwrap();
    last += 1;
    let push = store
        .participant_batch(&key('b'), &network(), "crane", NOW, 32, "")
        .unwrap()
        .expect("the room is owed under its home's new name");
    assert_eq!(push.batch.messages.len() as u64, last);
    let authors = push.batch.messages.iter().map(|message| &message.author);
    let setters = push.batch.status.iter().map(|line| &line.set_by);
    for author in authors.chain(setters) {
        assert!(
            [PERSON, "ash"].contains(&author.name.as_str()),
            "{author:?} says a name of the computer"
        );
    }
    assert_eq!(push.batch.status[0].set_by, Author::member(PERSON, "ash"));

    store.stand_ins_sending(&key('b'), "garden", &[2]).unwrap();
    store
        .participant_pushed(&key('b'), "garden", held(last, 2))
        .unwrap();
    assert_eq!(
        store.stand_ins(&network(), "crane", None, 128),
        Ok(vec![("garden".to_owned(), 2)])
    );
    let lifted = store
        .lifted_message(&key('b'), &network(), "crane", "garden", 2)
        .unwrap()
        .unwrap();
    assert_eq!(lifted.author, Author::member(PERSON, PERSON));
    let owed = store.secret_owed(&key('b'), &network(), "crane", "");
    assert_eq!(owed.unwrap().unwrap().secret, secret);
    let numbered = store.post_from_participant(
        "garden",
        &network(),
        "crane",
        &key('b'),
        &"1".repeat(32),
        "birch",
        &Author::member("helper", "juniper"),
        "from afar",
        NOW,
        NOW,
        &home_key(),
        RATE,
        false,
    );
    assert_eq!(numbered, Ok(last + 1));
}

#[test]
fn only_the_rooms_of_a_network_kept_here_follow_a_rename() {
    let (home_dir, dir) = (Store::new("renamed-home"), Store::new("renamed-copy"));
    let mut there = home(&home_dir);
    say(&mut there, "hello", NOW);
    let mut store = dir.open();
    assert_eq!(deliver(&mut there, &mut store, &key('b')), 1);
    for (room, network) in [("porch", network()), ("shed", "local".into())] {
        store
            .create_room(room, "maple", "Room", NOW, &network)
            .unwrap();
    }
    named(&mut store, "heron");
    let homes = ["garden", "porch", "shed"].map(|room| store.room(room).unwrap().unwrap().home);
    assert_eq!(
        homes,
        ["maple", "heron", "maple"],
        "another computer's copy and a room of no network keep theirs"
    );
    // Another computer picks the ids of its rooms, its own name among them.
    let same = "UPDATE rooms SET home = id WHERE id = 'garden'";
    assert_eq!(store.conn.execute(same, []), Ok(1));
    assert_eq!(store.own_names(), Ok(["heron".to_owned()].into()));
}

#[test]
fn a_name_that_did_not_change_needs_no_write_lock() {
    let fixture = Store::new("not-renamed");
    let mut store = home(&fixture);
    let other = fixture.open();
    store.conn.busy_timeout(std::time::Duration::ZERO).unwrap();
    other.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert_eq!(store.rename_home("maple"), Ok(()));
    assert_eq!(store.rename_home("heron"), Err(UNWRITABLE.into()));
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
            RATE,
            NOW
        ),
        Err(MESSAGE_INVALID.into())
    );
    assert_eq!(cache.room("garden"), Ok(None));
}

fn remove(store: &mut RoomStore, member: &str) -> Result<Vec<String>, String> {
    store.remove_participant("garden", &network(), "maple", &home_key(), member)
}
fn try_post(store: &mut RoomStore, sender: &str, id: char) -> Result<u64, String> {
    store.post_from_participant(
        "garden",
        &network(),
        "maple",
        sender,
        &id.to_string().repeat(32),
        "birch",
        &Author::member("helper", "juniper"),
        "from afar",
        NOW,
        NOW,
        &home_key(),
        RATE,
        false,
    )
}
fn try_line(store: &mut RoomStore, sender: &str, id: char) -> Result<Option<u64>, String> {
    store.status_from_participant(
        "garden",
        &network(),
        "maple",
        sender,
        &id.to_string().repeat(32),
        "birch",
        &Author::member("helper", "juniper"),
        StatusEdit::Set {
            key: "work".into(),
            line: "Digging".into(),
            expires_at: None,
        },
        NOW,
        &home_key(),
        RATE,
        false,
    )
}

#[test]
fn a_removed_participant_is_sent_nothing_more_and_may_write_nothing() {
    let fixture = Store::new("participants-removed");
    let mut store = home(&fixture);
    invite(&mut store, &key('c'));
    say(&mut store, "to all three", NOW);
    assert_eq!(post_from(&mut store, &key('b'), '1', NOW), 2);
    try_line(&mut store, &key('b'), '3').unwrap();
    assert_eq!(owed(&store), [key('b'), key('c')]);

    assert_eq!(
        remove(&mut store, &key('b')),
        Ok(vec![home_key(), key('c')])
    );
    assert_eq!(store.is_participant("garden", &key('b')), Ok(false));
    assert_eq!(
        store.everyone("garden"),
        Ok(vec![home_key(), key('b'), key('c')])
    );
    assert_eq!(owed(&store), [key('c')], "even what it was owed before");
    assert_eq!(batch(&store, &key('b')), None);
    let gone = Err("no such room".to_owned());
    assert_eq!(try_post(&mut store, &key('b'), '2'), gone);
    assert_eq!(
        try_post(&mut store, &key('b'), '1'),
        gone,
        "nor is a retry of a write already taken answered"
    );
    for id in ['3', '5'] {
        assert_eq!(
            try_line(&mut store, &key('b'), id),
            Err("no such room".into()),
            "a retry or a new edit"
        );
    }
    assert_eq!(try_post(&mut store, &key('c'), '4'), Ok(4));
}

#[test]
fn a_removed_participants_messages_stay_and_reach_the_others() {
    let homes = Store::new("participants-removed-home");
    let caches = Store::new("participants-removed-cache");
    let mut store = home(&homes);
    invite(&mut store, &key('c'));
    post_from(&mut store, &key('b'), '1', NOW);
    remove(&mut store, &key('b')).unwrap();
    invite(&mut store, &key('d'));
    say(&mut store, "after it left", NOW);
    let mut cache = caches.open();
    let push = batch(&store, &key('c')).unwrap();
    assert_eq!(
        push.keys,
        [home_key(), key('b'), key('c'), key('d')],
        "its place in the list stays, so its messages keep their author"
    );
    assert_eq!(
        cache.cache_participant_push(
            &network(),
            &key('c'),
            "maple",
            &home_key(),
            &push,
            names,
            RATE,
            NOW
        ),
        Ok(held(2, 4))
    );
    let authors: Vec<_> = cache
        .tail("garden", 10)
        .unwrap()
        .into_iter()
        .map(|message| message.author_host)
        .collect();
    assert_eq!(authors, ["birch", "maple"]);
}

#[test]
fn an_invitation_lets_a_removed_participant_back_in_where_it_was() {
    let homes = Store::new("participants-back-home");
    let caches = Store::new("participants-back-cache");
    let mut store = home(&homes);
    let mut cache = caches.open();
    say(&mut store, "before", NOW);
    deliver(&mut store, &mut cache, &key('b'));
    remove(&mut store, &key('b')).unwrap();
    say(&mut store, "meanwhile", NOW);
    assert_eq!(deliver(&mut store, &mut cache, &key('b')), 0);
    invite(&mut store, &key('b'));
    assert_eq!(
        store.add_participant("garden", &network(), "maple", &home_key(), &key('b')),
        Ok(vec![home_key(), key('b')]),
        "once, in its old place"
    );
    assert_eq!(deliver(&mut store, &mut cache, &key('b')), 1);
    let bodies: Vec<_> = cache
        .tail("garden", 10)
        .unwrap()
        .into_iter()
        .map(|message| message.body)
        .collect();
    assert_eq!(bodies, ["before", "meanwhile"]);
    assert_eq!(try_post(&mut store, &key('b'), '1'), Ok(3));
}

#[test]
fn a_participant_let_back_in_keeps_only_the_last_thirty_days() {
    let later = NOW + 40.0 * DAY;
    // Its Radio was off all along, so its copy stands where it stopped; or ran, and let the copy go.
    for ran in [false, true] {
        let homes = Store::new(&format!("participants-late-home-{ran}"));
        let caches = Store::new(&format!("participants-late-cache-{ran}"));
        let mut store = home(&homes);
        let mut cache = caches.open();
        say(&mut store, "before", NOW);
        deliver(&mut store, &mut cache, &key('b'));
        remove(&mut store, &key('b')).unwrap();
        say(&mut store, "meanwhile", NOW + 2.0 * DAY);
        say(&mut store, "lately", NOW + 39.0 * DAY);
        if ran {
            assert_eq!(cache.prune_cache(later), Ok(1));
        }
        invite(&mut store, &key('b'));
        let mut sent = Vec::new();
        while let Some(push) = store
            .participant_batch(&key('b'), &network(), "maple", later, 32, "")
            .unwrap()
        {
            sent.push(push.batch.messages.len());
            assert!(sent.len() < 9, "the pushes must end");
            let positions = cache
                .cache_participant_push(
                    &network(),
                    &key('b'),
                    "maple",
                    &home_key(),
                    &push,
                    names,
                    RATE,
                    later,
                )
                .unwrap();
            store
                .participant_pushed(&key('b'), "garden", positions)
                .unwrap();
        }
        // The home goes on from where the copy stood, whatever the age; a copy let go starts again.
        assert_eq!(sent, if ran { vec![2, 1] } else { vec![2] });
        let bodies = |cache: &RoomStore| -> Vec<String> {
            cache
                .tail("garden", 10)
                .unwrap()
                .into_iter()
                .map(|message| message.body)
                .collect()
        };
        // A push stores nothing past thirty days; what the copy already held leaves at the hourly prune.
        let held = if ran {
            vec!["lately"]
        } else {
            vec!["before", "lately"]
        };
        assert_eq!(bodies(&cache), held, "ran: {ran}");
        // The room stays, so the prune removes no room, only the message past thirty days.
        assert_eq!(cache.prune_cache(later), Ok(0));
        assert_eq!(bodies(&cache), ["lately"], "ran: {ran}");
    }
}

#[test]
fn a_room_quiet_for_a_month_comes_empty_to_whoever_is_invited_and_once() {
    /// Sends what is owed when the home's clock says `at` and the member's a minute more.
    fn send(store: &mut RoomStore, cache: &mut RoomStore, at: f64) -> Vec<usize> {
        let mut sent = Vec::new();
        while let Some(push) = store
            .participant_batch(&key('b'), &network(), "maple", at, 32, "")
            .unwrap()
        {
            sent.push(push.batch.messages.len());
            assert!(sent.len() < 9, "the pushes must end");
            let (own, home) = (key('b'), home_key());
            let held = cache
                .cache_participant_push(
                    &network(),
                    &own,
                    "maple",
                    &home,
                    &push,
                    names,
                    RATE,
                    at + 60.0,
                )
                .unwrap();
            store.participant_pushed(&own, "garden", held).unwrap();
        }
        sent
    }
    // Quiet for longer than a copy keeps; or not quite, by the home's clock, and longer by the member's.
    for (quiet, first) in [(40.0 * DAY, 0), (30.0 * DAY - 30.0, 1)] {
        let homes = Store::new(&format!("participants-quiet-home-{first}"));
        let caches = Store::new(&format!("participants-quiet-cache-{first}"));
        let mut store = home(&homes);
        let mut cache = caches.open();
        say(&mut store, "long ago", NOW);
        let invited = NOW + quiet;
        assert_eq!(send(&mut store, &mut cache, invited), [first]);
        for days in [0.0, 1.0, 29.0] {
            let at = invited + days * DAY;
            assert_eq!(cache.prune_cache(at + 60.0), Ok(0));
            let room = cache.room("garden").unwrap().expect("the room is shown");
            assert_eq!((room.title.as_str(), room.last_seq), ("Garden", 0));
            assert_eq!(send(&mut store, &mut cache, at), [], "after {days} days");
        }
        let gone = invited + 31.0 * DAY;
        assert_eq!(cache.prune_cache(gone + 60.0), Ok(1));
        assert_eq!(send(&mut store, &mut cache, gone), []);
        // The room is back with its next message, and with nothing older.
        say(&mut store, "again", gone);
        assert_eq!(send(&mut store, &mut cache, gone).last(), Some(&1));
        let held = cache.tail("garden", 10).unwrap();
        assert_eq!(held.len(), 1);
        assert_eq!((held[0].seq, held[0].body.as_str()), (2, "again"));
    }
}

#[test]
fn a_removed_place_still_counts_for_those_who_come_after_it() {
    let homes = Store::new("participants-places-home");
    let caches = Store::new("participants-places-cache");
    let mut store = home(&homes);
    let mut cache = caches.open();
    invite(&mut store, &key('c'));
    assert_eq!(deliver(&mut store, &mut cache, &key('b')), 1);
    remove(&mut store, &key('c')).unwrap();
    assert_eq!(batch(&store, &key('b')), None, "nobody is told");
    invite(&mut store, &key('d'));
    let push = batch(&store, &key('b')).unwrap();
    assert_eq!((push.after, push.keys.clone()), (3, vec![key('d')]));
    assert_eq!(apply(&mut cache, &push), Ok(held(0, 4)));

    let tx = store.conn.transaction().unwrap();
    for position in 4..PARTICIPANTS_MAX {
        insert_participant(&tx, "garden", &format!("{position:064x}"), position).unwrap();
    }
    tx.commit().unwrap();
    let mut add = |member: &str| {
        store
            .add_participant("garden", &network(), "maple", &home_key(), member)
            .map(|left| left.len())
    };
    assert_eq!(
        add(&"9".repeat(64)),
        Err(TOO_MANY_PARTICIPANTS.into()),
        "the removed place is not free"
    );
    assert_eq!(add(&key('c')), Ok(PARTICIPANTS_MAX as usize));
}

/// Asks for each letter's computer at once, as the home of `garden`.
fn invite_all(store: &mut RoomStore, members: &[String]) -> Result<Vec<String>, String> {
    store.add_participants("garden", &network(), "maple", &home_key(), members)
}

#[test]
fn several_come_in_together_in_the_order_given() {
    let fixture = Store::new("participants-several");
    let mut store = home(&fixture);
    remove(&mut store, &key('b')).unwrap();
    let asked = [key('d'), key('b'), key('c')];
    assert_eq!(store.newcomers("garden", &asked), Ok(asked.to_vec()));
    assert_eq!(
        invite_all(&mut store, &asked),
        Ok(vec![home_key(), key('b'), key('d'), key('c')]),
        "one taken out before is back in its old place"
    );
    assert_eq!(
        store.participants("garden"),
        Ok(vec![home_key(), key('b'), key('d'), key('c')])
    );
    assert_eq!(store.newcomers("garden", &asked), Ok(vec![]));
    assert_eq!(
        store.newcomers("garden", &[key('c'), key('9'), home_key()]),
        Ok(vec![key('9')])
    );
}

#[test]
fn all_come_in_or_nobody() {
    let fixture = Store::new("participants-all-or-none");
    let mut store = home(&fixture);
    let tx = store.conn.transaction().unwrap();
    for position in 2..PARTICIPANTS_MAX - 1 {
        insert_participant(&tx, "garden", &format!("{position:064x}"), position).unwrap();
    }
    tx.commit().unwrap();
    remove(&mut store, &key('b')).unwrap();
    let two = [key('c'), key('d')];
    let full = Err(TOO_MANY_PARTICIPANTS.to_owned());
    assert_eq!(store.newcomers("garden", &two), full);
    assert_eq!(invite_all(&mut store, &two), full);
    assert!(!store.is_participant("garden", &key('c')).unwrap());
    // One has the last place; the other had one already.
    let both = [key('c'), key('b')];
    assert_eq!(store.newcomers("garden", &both), Ok(both.to_vec()));
    assert_eq!(
        invite_all(&mut store, &both).map(|all| all.len()),
        Ok(PARTICIPANTS_MAX as usize)
    );
    // A room nobody was let into yet counts its home, which takes the first place.
    store
        .create_room("shed", "maple", "Shed", NOW, &network())
        .unwrap();
    let many: Vec<String> = (0..PARTICIPANTS_MAX).map(|n| format!("{n:064x}")).collect();
    assert_eq!(store.newcomers("shed", &many), full);
    assert_eq!(
        store.newcomers("shed", &many[1..]).map(|new| new.len()),
        Ok(many.len() - 1)
    );
    assert_eq!(store.participants("shed"), Ok(vec![]));
}

#[test]
fn a_removed_participant_waits_like_anyone_while_a_write_awaits_approval() {
    let fixture = Store::new("participants-back-held");
    let mut store = home(&fixture);
    store
        .conn
        .execute(
            "INSERT INTO held (id, room, author_host, author_kind, author, body, kind, leak_check, held_at)
             VALUES (?1, 'garden', 'maple', 'helper', 'wren', 'not yet', 'post', 'not_run', 1.0)",
            ["1".repeat(32)],
        )
        .unwrap();
    assert_eq!(
        remove(&mut store, &key('b')),
        Ok(vec![home_key()]),
        "a removal need not wait"
    );
    assert_eq!(
        store.add_participant("garden", &network(), "maple", &home_key(), &key('b')),
        Err(ROOM_AWAITS_APPROVAL.into())
    );
    assert_eq!(
        store.newcomers("garden", &[key('b')]),
        Err(ROOM_AWAITS_APPROVAL.into())
    );
    assert_eq!(
        store.newcomers("garden", &[home_key()]),
        Ok(vec![]),
        "nobody new"
    );
    assert_eq!(owed(&store), Vec::<String>::new());
}

#[test]
fn only_a_participant_other_than_the_home_is_removed() {
    let fixture = Store::new("participants-remove-refused");
    let mut store = home(&fixture);
    store
        .create_room("fresh", "maple", "Fresh", NOW, &network())
        .unwrap();
    for room in ["garden", "fresh"] {
        assert_eq!(
            store.remove_participant(room, &network(), "maple", &home_key(), &home_key()),
            Err(HOME_STAYS.into()),
            "{room}"
        );
        assert_eq!(
            store.remove_participant(room, &network(), "maple", &home_key(), &key('c')),
            Err(NOT_PARTICIPANT.into()),
            "{room}"
        );
    }
    for (room, network, home) in [
        ("garden", key('f'), "maple"),
        ("garden", network(), "oak"),
        ("absent", network(), "maple"),
    ] {
        assert_eq!(
            store.remove_participant(room, &network, home, &home_key(), &key('b')),
            Err("no such room".into())
        );
    }
    assert_eq!(store.is_participant("garden", &key('b')), Ok(true));
    assert_eq!(remove(&mut store, &key('b')), Ok(vec![home_key()]));
    assert_eq!(
        remove(&mut store, &key('b')),
        Ok(vec![home_key()]),
        "a repeat changes nothing"
    );
    store
        .conn
        .execute(
            "INSERT INTO room_cache VALUES ('garden', ?1, 0, 1.0)",
            [home_key()],
        )
        .unwrap();
    assert_eq!(
        remove(&mut store, &key('b')),
        Err(HOMED_ELSEWHERE.into()),
        "only a room's own home removes anyone"
    );
}

#[test]
fn a_removal_made_while_a_write_waits_for_the_lock_refuses_that_write() {
    let fixture = Store::new("participants-remove-race");
    let store = home(&fixture);
    let mut writer = fixture.open();
    store.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    std::thread::scope(|scope| {
        let write = scope.spawn(|| try_post(&mut writer, &key('b'), '1'));
        // Long enough for the write to pass its first look and wait for the lock.
        std::thread::sleep(std::time::Duration::from_millis(400));
        store
            .conn
            .execute_batch("UPDATE room_participants SET removed = 1 WHERE position = 1; COMMIT")
            .unwrap();
        assert_eq!(write.join().unwrap(), Err("no such room".into()));
    });
    assert!(store.tail("garden", 10).unwrap().is_empty());
}

#[test]
fn a_store_from_before_removals_keeps_every_participant() {
    let fixture = Store::new("participants-pre-removed");
    let store = home(&fixture);
    store
        .conn
        .execute_batch(&format!(
            "{BEFORE_SIZES} ALTER TABLE room_participants DROP COLUMN removed;
             DELETE FROM schema_version; INSERT INTO schema_version VALUES ({});",
            MIGRATIONS.len() - 11
        ))
        .unwrap();
    drop(store);
    let mut store = fixture.open();
    assert_eq!(schema_version(&store.conn), Ok(MIGRATIONS.len()));
    assert_eq!(store.is_participant("garden", &key('b')), Ok(true));
    assert_eq!(remove(&mut store, &key('b')), Ok(vec![home_key()]));
}

/// Message `seq` of `garden`, as `own`'s computer has it.
fn numbered(store: &RoomStore, own: &str, seq: u64) -> Option<Numbered> {
    store.numbered(&network(), own, "garden", seq).unwrap()
}

#[test]
fn a_message_is_the_same_at_its_home_and_in_a_copy() {
    let (home_dir, member_dir) = (Store::new("same-home"), Store::new("same-member"));
    let mut store = home(&home_dir);
    let wren = Author::human("wren");
    say(&mut store, "  a\u{200b}b\tc  ", NOW - 3.000_4);
    post_from(&mut store, &key('b'), '1', NOW - 2.000_7);
    store
        .set_status(
            "garden",
            "maple",
            "goal",
            " two\nlines ",
            &wren,
            None,
            NOW - 1.5,
        )
        .unwrap();
    store
        .clear_status("garden", "maple", "goal", &wren, NOW - 1.000_3)
        .unwrap();
    let mut cache = member_dir.open();
    // Over the link a time is whole milliseconds, which the copy keeps as seconds.
    while let Some(mut push) = batch(&store, &key('b')) {
        for message in &mut push.batch.messages {
            message.sent_at = millis(message.sent_at) as f64 / 1000.0;
        }
        let held = apply(&mut cache, &push).unwrap();
        store.participant_pushed(&key('b'), "garden", held).unwrap();
    }
    let read = |seq| {
        let (home, copy) = (
            numbered(&store, &home_key(), seq),
            numbered(&cache, &key('b'), seq),
        );
        assert_eq!(home, copy, "{seq}");
        home
    };
    let expected = |author: &str, kind, sent_at, body: &str| {
        Some(Numbered {
            home: home_key(),
            author: author.into(),
            kind,
            sent_at,
            body: body.into(),
        })
    };
    let post = expected(&home_key(), "post", 3_999_996_999, "a b\tc");
    assert_eq!(read(1), post);
    let post = expected(&key('b'), "post", 3_999_997_999, "from afar");
    assert_eq!(read(2), post);
    for (seq, kind) in [(3, "status_set"), (4, "status_clear")] {
        assert_eq!(read(seq).unwrap().kind, kind);
    }
    for seq in [0, 5, u64::MAX] {
        assert_eq!(read(seq), None);
    }
}

/// A home sends whole milliseconds, which a copy keeps as seconds, so neither may lose one.
#[test]
fn a_copy_reads_back_every_millisecond_its_home_sent() {
    let (home_dir, member_dir) = (Store::new("times-home"), Store::new("times-member"));
    let mut store = home(&home_dir);
    say(&mut store, "hello", NOW);
    let mut cache = member_dir.open();
    deliver(&mut store, &mut cache, &key('b'));
    let sent = |store: &RoomStore, own: &str, at: f64| {
        let sql = "UPDATE messages SET sent_at = ?1";
        store.conn.execute(sql, [at]).unwrap();
        numbered(store, own, 1).unwrap().sent_at
    };
    // Divided and multiplied again, a quarter of the times in 2038 come out just below what was sent,
    // and none of today's do.
    for start in [1_798_000_000.0, 2_150_000_000.0] {
        for step in 0..500 {
            let at = start + f64::from(step) * 0.000_737;
            let pushed = millis(at);
            assert_eq!(sent(&store, &home_key(), at), pushed);
            assert_eq!(sent(&cache, &key('b'), pushed as f64 / 1000.0), pushed);
        }
    }
}

#[test]
fn a_room_and_its_messages_are_found_on_their_own_network_only() {
    let (home_dir, member_dir) = (Store::new("found-home"), Store::new("found-member"));
    let mut store = home(&home_dir);
    say(&mut store, "hello", NOW);
    let mut cache = member_dir.open();
    deliver(&mut store, &mut cache, &key('b'));
    for (store, own) in [(&store, home_key()), (&cache, key('b'))] {
        let home = |network: &str, room| store.room_home(network, &own, room).unwrap();
        assert_eq!(home(&network(), "garden"), Some(home_key()));
        assert_eq!(home(&network(), "orchard"), None);
        for other in [key('f'), "local".into()] {
            assert_eq!(home(&other, "garden"), None);
            assert_eq!(store.numbered(&other, &own, "garden", 1), Ok(None));
        }
    }
    // A copy leaves out a message past its author's rate, and the next is not taken for it.
    say(&mut store, "again", NOW);
    deliver(&mut store, &mut cache, &key('b'));
    let sql = "DELETE FROM messages WHERE seq = 1";
    cache.conn.execute(sql, []).unwrap();
    assert_eq!(numbered(&cache, &key('b'), 1), None);
    assert_eq!(numbered(&cache, &key('b'), 2).unwrap().body, "again");
    // A copy from a Radio that kept no author keys can't say whose message it is.
    let sql = "UPDATE messages SET author_key = NULL";
    cache.conn.execute(sql, []).unwrap();
    assert_eq!(numbered(&cache, &key('b'), 2), None);
}

#[test]
fn a_muted_participant_can_only_retry_a_numbered_post() {
    let fixture = Store::new("muted-post");
    let mut store = home(&fixture);
    let old = post_from(&mut store, &key('b'), '1', NOW);
    let mut send = |sender: &str, id: char| {
        store.post_from_participant(
            "garden",
            &network(),
            "maple",
            sender,
            &id.to_string().repeat(32),
            "birch",
            &Author::member("helper", "wren"),
            "hello",
            NOW + 1000.0,
            NOW,
            &home_key(),
            RATE,
            true,
        )
    };
    assert_eq!(send(&key('b'), '1'), Ok(old));
    assert_eq!(send(&key('c'), '2'), Err("no such room".into()));
    assert_eq!(send(&key('b'), '2'), Err(MUTED.into()));
}

#[test]
fn a_line_goes_with_the_key_of_who_set_it_once_the_participant_holds_them() {
    let (home_dir, member_dir) = (Store::new("line-home"), Store::new("line-member"));
    let mut store = home(&home_dir);
    let wren = Author::member("helper", "wren");
    store
        .set_status("garden", "home", "Ready", "maple", &wren, None, NOW)
        .unwrap();
    for i in 0..PARTICIPANTS_BATCH {
        invite(&mut store, &format!("{i:064x}"));
    }
    let last = format!("{:064x}", PARTICIPANTS_BATCH - 1);
    try_line(&mut store, &last, '1').unwrap().unwrap();
    let setters = |lines: Vec<StatusLine>| -> Vec<Option<String>> {
        lines.into_iter().map(|line| line.set_by_key).collect()
    };
    assert_eq!(
        setters(store.status("garden", NOW).unwrap()),
        [None, Some(last.clone())],
        "a line this home set keeps no key"
    );
    let first = batch(&store, &key('b')).unwrap();
    assert!(!first.keys.contains(&last));
    assert_eq!(
        setters(first.batch.status.clone()),
        [Some(home_key()), None]
    );
    let mut cache = member_dir.open();
    let held = apply(&mut cache, &first).unwrap();
    store.participant_pushed(&key('b'), "garden", held).unwrap();
    assert_eq!(
        setters(cache.status("garden", NOW).unwrap()),
        [Some(home_key()), None]
    );
    deliver(&mut store, &mut cache, &key('b'));
    assert_eq!(
        setters(cache.status("garden", NOW).unwrap()),
        [Some(home_key()), Some(last)]
    );
}

#[test]
fn only_the_computer_that_set_a_copys_line_may_change_it_from_here() {
    let (home_dir, member_dir) = (Store::new("own-home"), Store::new("own-member"));
    let mut store = home(&home_dir);
    let wren = Author::member("helper", "wren");
    store
        .set_status("garden", "home", "Ready", "maple", &wren, None, NOW)
        .unwrap();
    try_line(&mut store, &key('b'), '1').unwrap().unwrap();
    let mut cache = member_dir.open();
    deliver(&mut store, &mut cache, &key('b'));
    let lines = cache.status("garden", NOW).unwrap();
    let theirs = lines.iter().find(|line| line.key != "home").unwrap();
    let own = key('b');
    let may = |cache: &RoomStore, line: &str, by: &Author| {
        cache.require_status_owner("garden", line, by, Some(&own), NOW)
    };
    let person = Author::human("sam");
    assert_eq!(may(&cache, &theirs.key, &theirs.set_by), Ok(()));
    assert_eq!(
        may(&cache, &theirs.key, &person),
        Ok(()),
        "from this computer"
    );
    assert_eq!(may(&cache, "none", &wren), Ok(()));
    for by in [&wren, &person] {
        assert_eq!(may(&cache, "home", by), Err(OWNED.into()), "{by:?}");
    }
    let another = Author::member("helper", "sam");
    assert_eq!(may(&cache, &theirs.key, &another), Err(OWNED.into()));

    // A home that did not say whose a line is: only the member's kind and name can tell.
    cache
        .conn
        .execute("UPDATE room_status SET set_by_key = NULL", [])
        .unwrap();
    assert_eq!(may(&cache, "home", &wren), Ok(()));
    assert_eq!(may(&cache, "home", &person), Ok(()));
    assert_eq!(may(&cache, "home", &another), Err(OWNED.into()));
}

#[test]
fn a_home_lists_who_is_in_the_rooms_it_shares() {
    let fixture = Store::new("participants-shared");
    let mut store = fixture.open();
    let other = "cd".repeat(32);
    for (room, home, shared_with) in [
        ("porch", "maple", Some(other.as_str())),
        ("step", "maple", Some(other.as_str())),
        ("shed", "maple", None),
        ("yard", "birch", Some(other.as_str())),
    ] {
        let belongs = Belongs {
            network: &network(),
            shared_with,
        };
        store.create_room(room, home, "Room", NOW, belongs).unwrap();
        for member in ['b', 'd'] {
            store
                .add_participant(room, &network(), home, &home_key(), &key(member))
                .unwrap();
        }
    }
    store
        .add_participant("shed", &network(), "maple", &home_key(), &key('e'))
        .unwrap();
    for room in ["porch", "step"] {
        store
            .remove_participant(room, &network(), "maple", &home_key(), &key('d'))
            .unwrap();
    }
    // A copy of another home's room, whose name is this home's too.
    store
        .create_room(
            "copy",
            "maple",
            "Copy",
            NOW,
            Belongs {
                network: &other,
                shared_with: Some(&network()),
            },
        )
        .unwrap();
    store
        .add_participant("copy", &other, "maple", &home_key(), &key('b'))
        .unwrap();
    store
        .conn
        .execute("INSERT INTO room_cache (room, home_key, through, cached_at) VALUES ('copy', ?1, 1, ?2)", params![key('a'), NOW])
        .unwrap();
    // Who was taken out keeps the place that later ones are told of.
    let mut inside = [home_key(), key('b'), key('d')];
    inside.sort();
    assert_eq!(
        store.shared_participants("maple").unwrap(),
        inside.map(|key| (network(), other.clone(), key))
    );
}
