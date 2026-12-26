use super::*;
use crate::store::tests::{RATE, Store};

const NOW: f64 = 4_000_000.0;

fn key(letter: char) -> String {
    letter.to_string().repeat(64)
}
fn network() -> String {
    key('e')
}
fn home(fixture: &Store) -> RoomStore {
    let mut store = fixture.open();
    store
        .create_room("garden", "maple", "Garden", NOW, &network())
        .unwrap();
    for member in ['b', 'c', 'd'] {
        store
            .add_participant("garden", &network(), "maple", &key('a'), &key(member))
            .unwrap();
    }
    store
}
fn deliver(home: &mut RoomStore, copy: &mut RoomStore) {
    let push = home
        .participant_batch(&key('b'), &network(), "maple", NOW, 32, "")
        .unwrap()
        .unwrap();
    let held = copy
        .cache_participant_push(
            &network(),
            &key('b'),
            "maple",
            &key('a'),
            &push,
            |member| (member == key('c')).then(|| "birch".into()),
            RATE,
            NOW,
        )
        .unwrap();
    home.participant_pushed(&key('b'), "garden", held).unwrap();
}
fn copy(fixture: &Store) -> RoomStore {
    let source = Store::new("removed-source");
    let mut home = home(&source);
    let mut copy = fixture.open();
    deliver(&mut home, &mut copy);
    copy
}
fn keep(copy: &mut RoomStore, removed: &[u64]) -> Result<(), String> {
    copy.keep_removed(&network(), &key('a'), &key('b'), "garden", removed)
}
fn active(copy: &RoomStore) -> Vec<String> {
    participants(&copy.conn, "garden").unwrap()
}

#[test]
fn a_copys_removed_places_are_exactly_the_homes_list_in_both_directions() {
    let fixture = Store::new("removed-exact");
    let mut copy = copy(&fixture);
    assert_eq!(keep(&mut copy, &[2, 3]), Ok(()));
    assert_eq!(active(&copy), vec![key('a'), key('b')]);
    assert_eq!(
        copy.everyone("garden"),
        Ok(vec![key('a'), key('b'), key('c'), key('d')])
    );
    assert_eq!(keep(&mut copy, &[3]), Ok(()));
    assert_eq!(active(&copy), vec![key('a'), key('b'), key('c')]);
    assert_eq!(keep(&mut copy, &[]), Ok(()));
    assert_eq!(active(&copy), vec![key('a'), key('b'), key('c'), key('d')]);
}

#[test]
fn invalid_removed_places_leave_every_mark_unchanged() {
    let fixture = Store::new("removed-invalid");
    let mut copy = copy(&fixture);
    keep(&mut copy, &[2]).unwrap();
    for removed in [
        vec![0],
        vec![1],
        vec![4],
        vec![2, 2],
        vec![3, 2],
        vec![u64::MAX],
    ] {
        assert_eq!(
            keep(&mut copy, &removed),
            Err(MESSAGE_INVALID.into()),
            "{removed:?}"
        );
        assert_eq!(active(&copy), vec![key('a'), key('b'), key('d')]);
        assert_eq!(copy.everyone("garden").unwrap().len(), 4);
    }
}

#[test]
fn removed_places_require_a_copy_on_the_network_from_its_home() {
    let fixture = Store::new("removed-scoped");
    let mut copy = copy(&fixture);
    keep(&mut copy, &[2]).unwrap();
    for (network, sender, room) in [
        (key('f'), key('a'), "garden"),
        ("local".into(), key('a'), "garden"),
        (network(), key('c'), "garden"),
        (network(), key('a'), "birch"),
    ] {
        assert_eq!(
            copy.keep_removed(&network, &sender, &key('b'), room, &[]),
            Err("no such room".into())
        );
        assert_eq!(active(&copy), vec![key('a'), key('b'), key('d')]);
    }
    copy.conn.execute_batch("INSERT INTO rooms (id, home, title, created, network)
        SELECT 'maple', home, title, created, 'local' FROM rooms WHERE id = 'garden';
        INSERT INTO room_cache (room, home_key, through, cached_at)
        SELECT 'maple', home_key, through, cached_at FROM room_cache WHERE room = 'garden';
        INSERT INTO room_participants SELECT 'maple', key, position, removed FROM room_participants WHERE room = 'garden';").unwrap();
    assert_eq!(
        copy.keep_removed("local", &key('a'), &key('b'), "maple", &[]),
        Err("no such room".into())
    );
    assert_eq!(
        participants(&copy.conn, "maple").unwrap(),
        vec![key('a'), key('b'), key('d')]
    );
    let source = Store::new("removed-not-copy");
    let mut home = home(&source);
    assert_eq!(keep(&mut home, &[2]), Err("no such room".into()));
    assert_eq!(active(&home), vec![key('a'), key('b'), key('c'), key('d')]);
}

#[test]
fn unchanged_or_refused_removed_places_take_no_write_lock() {
    let fixture = Store::new("removed-no-write");
    let mut copy = copy(&fixture);
    keep(&mut copy, &[2]).unwrap();
    copy.conn.busy_timeout(std::time::Duration::ZERO).unwrap();
    let writer = fixture.open();
    writer.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert_eq!(keep(&mut copy, &[2]), Ok(()));
    for removed in [
        vec![0],
        vec![1],
        vec![4],
        vec![2, 2],
        vec![3, 2],
        vec![u64::MAX],
    ] {
        assert_eq!(keep(&mut copy, &removed), Err(MESSAGE_INVALID.into()));
    }
    assert_eq!(
        copy.keep_removed(&network(), &key('c'), &key('b'), "garden", &[]),
        Err("no such room".into())
    );
    assert_eq!(keep(&mut copy, &[]), Err(UNWRITABLE.into()));
    assert_eq!(active(&copy), vec![key('a'), key('b'), key('d')]);
}

fn post(home: &mut RoomStore, id: char, body: &str, at: f64) {
    home.post_from_participant(
        "garden",
        &network(),
        "maple",
        &key('c'),
        &id.to_string().repeat(32),
        "birch",
        &Author::member("helper", "wren"),
        body,
        at,
        NOW,
        &key('a'),
        RATE,
        false,
    )
    .unwrap();
}

#[test]
fn removal_keeps_an_earlier_author_and_accepts_their_older_messages() {
    let (source, fixture) = (
        Store::new("removed-message-home"),
        Store::new("removed-message-copy"),
    );
    let mut home = home(&source);
    let mut copy = fixture.open();
    post(&mut home, '1', "first", NOW - 20.0);
    deliver(&mut home, &mut copy);
    let earlier = copy.tail("garden", 10).unwrap().remove(0);
    post(&mut home, '2', "second", NOW - 10.0);
    home.remove_participant("garden", &network(), "maple", &key('a'), &key('c'))
        .unwrap();
    keep(&mut copy, &[2]).unwrap();
    assert_eq!(copy.tail("garden", 10).unwrap(), vec![earlier.clone()]);
    deliver(&mut home, &mut copy);
    let messages = copy.tail("garden", 10).unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0], earlier);
    assert_eq!(messages[1].author_host, "birch");
    assert_eq!(messages[1].author, Author::member("helper", "wren"));
    assert_eq!(messages[1].body, "second");
    assert_eq!(copy.is_participant("garden", &key('c')), Ok(false));
}

#[test]
fn removal_stops_asks_and_answers_and_readmission_restores_them() {
    let fixture = Store::new("removed-check-discovery");
    let mut copy = copy(&fixture);
    copy.keep_secret(&network(), &key('a'), "garden", &key('1'))
        .unwrap();
    let accepted = [key('c'), key('d')].into();
    keep(&mut copy, &[2]).unwrap();
    assert_eq!(
        copy.unchecked_members(&network(), &key('b'), &accepted),
        Ok(vec![key('d')])
    );
    assert!(
        copy.next_unchecked(&key('c'), &network(), "")
            .unwrap()
            .is_none()
    );
    assert_eq!(
        copy.check_secret(&network(), &key('a'), "garden", &key('c')),
        Ok(None)
    );
    keep(&mut copy, &[]).unwrap();
    assert_eq!(
        copy.unchecked_members(&network(), &key('b'), &accepted),
        Ok(vec![key('c'), key('d')])
    );
    assert_eq!(
        copy.next_unchecked(&key('c'), &network(), "")
            .unwrap()
            .unwrap()
            .room,
        "garden"
    );
    assert_eq!(
        copy.check_secret(&network(), &key('a'), "garden", &key('c')),
        Ok(Some(key('1')))
    );
}

#[test]
fn removal_hides_stored_and_late_differences_until_readmission() {
    let fixture = Store::new("removed-check-outcomes");
    let mut copy = copy(&fixture);
    copy.checked("garden", &key('c'), true).unwrap();
    keep(&mut copy, &[2, 3]).unwrap();
    assert_eq!(copy.differing_members("garden"), Ok(vec![]));
    copy.checked("garden", &key('d'), true).unwrap();
    assert_eq!(copy.differing_members("garden"), Ok(vec![]));
    keep(&mut copy, &[3]).unwrap();
    assert_eq!(copy.differing_members("garden"), Ok(vec![key('c')]));
    keep(&mut copy, &[]).unwrap();
    assert_eq!(
        copy.differing_members("garden"),
        Ok(vec![key('c'), key('d')])
    );
}

#[test]
fn an_empty_unchanged_list_takes_no_write_lock() {
    let fixture = Store::new("removed-empty-no-write");
    let mut copy = copy(&fixture);
    copy.conn.busy_timeout(std::time::Duration::ZERO).unwrap();
    let writer = fixture.open();
    writer.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert_eq!(keep(&mut copy, &[]), Ok(()));
    assert_eq!(keep(&mut copy, &[2]), Err(UNWRITABLE.into()));
    assert_eq!(active(&copy), vec![key('a'), key('b'), key('c'), key('d')]);
}

#[test]
fn the_own_place_is_refused_wherever_it_is_in_the_list() {
    let fixture = Store::new("removed-own-position");
    let mut copy = copy(&fixture);
    for (own, position) in [(key('c'), 2), (key('d'), 3)] {
        assert_eq!(
            copy.keep_removed(&network(), &key('a'), &own, "garden", &[position]),
            Err(MESSAGE_INVALID.into())
        );
        assert_eq!(active(&copy), vec![key('a'), key('b'), key('c'), key('d')]);
    }
    assert_eq!(
        copy.keep_removed(&network(), &key('a'), &key('d'), "garden", &[1, 2]),
        Ok(())
    );
    assert_eq!(active(&copy), vec![key('a'), key('d')]);
}
