//! What a copy that came through the linked network keeps of the records its home handed it.
use super::*;
use crate::store::tests::{RATE, Store};

const NOW: f64 = 4_000_000.0;

fn key(letter: char) -> String {
    letter.to_string().repeat(64)
}

/// A copy of `room`, one of the garden's (`e`) that came from `a` through the library (`f`).
fn copy(store: &mut RoomStore, room: &str) {
    copy_from(store, room, 'a');
}

fn copy_from(store: &mut RoomStore, room: &str, home: char) {
    let push = ParticipantPush {
        batch: Batch {
            room: room.into(),
            title: "Porch".into(),
            created: NOW,
            after: 0,
            from_start: true,
            messages: vec![],
            status: vec![],
            quotes: Default::default(),
        },
        after: 0,
        keys: vec![key(home), key('c')],
        shared: Some(SharedRoom {
            network: key('e'),
            theirs: true,
            ended: vec![],
        }),
    };
    let (library, own, home) = (key('f'), key('c'), key(home));
    store
        .cache_participant_push(&library, &own, "maple", &home, &push, |_| None, RATE, NOW)
        .unwrap();
}

fn hide(id: String, signer: char, seq: u64) -> Handed {
    Handed {
        id,
        signer: key(signer),
        act: HandedAct::Hide {
            seq,
            message: key('9'),
        },
    }
}

fn mute(id: char, subject: char, after: u64) -> Handed {
    Handed {
        id: key(id),
        signer: key('d'),
        act: HandedAct::Mute {
            subject: key(subject),
            after,
        },
    }
}

#[test]
fn a_copy_keeps_what_was_handed_over_until_it_is_undone_and_never_takes_it_back() {
    let fixture = Store::new("handed-over");
    let mut store = fixture.open();
    copy(&mut store, "porch");
    assert_eq!(store.handed_name("porch"), Ok(None));
    let acts = [hide(key('1'), 'd', 4), mute('2', 'b', 7)];
    let keep = |store: &mut RoomStore, undone: &[String]| {
        store
            .keep_handed("porch", &key('8'), &acts, undone)
            .unwrap();
    };
    keep(&mut store, &[]);
    assert_eq!(store.handed_name("porch"), Ok(Some(key('8'))));
    assert_eq!(store.handed_numbers("porch", None), Ok(vec![4]));
    assert_eq!(store.handed_numbers("porch", Some(&[3, 5])), Ok(vec![]));
    assert_eq!(store.handed_hides("porch", 4, &key('9')), Ok(true));
    assert_eq!(store.handed_hides("porch", 4, &key('7')), Ok(false));
    let stands = HandedMute {
        subject: key('b'),
        signer: key('d'),
        after: 7,
    };
    assert_eq!(store.handed_mutes("porch"), Ok(vec![stands]));
    let knows = |store: &RoomStore, id: char| store.knows_handed("porch", &key(id)).unwrap();
    assert_eq!(
        ['1', '2', '3'].map(|id| knows(&store, id)),
        [true, true, false]
    );

    keep(&mut store, &[key('1'), key('2')]);
    for _ in 0..2 {
        assert_eq!(store.handed_numbers("porch", None), Ok(vec![]));
        assert_eq!(store.handed_hides("porch", 4, &key('9')), Ok(false));
        assert_eq!(store.handed_mutes("porch"), Ok(vec![]));
        assert!(knows(&store, '1'));
        keep(&mut store, &[]);
    }
}

#[test]
fn only_a_copy_of_another_networks_room_takes_records_and_only_from_its_home() {
    let fixture = Store::new("handed-to-whom");
    let mut store = fixture.open();
    copy(&mut store, "porch");
    let belongs = Belongs {
        network: &key('f'),
        shared_with: Some(&key('e')),
    };
    store
        .create_room("shed", "maple", "Shed", NOW, belongs)
        .unwrap();
    let takes = |network: char, home: char, room: &str| {
        store.takes_handed(&key(network), &key(home), room).unwrap()
    };
    assert!(takes('f', 'a', "porch"));
    assert!(!takes('f', 'c', "porch"), "not its home");
    assert!(!takes('e', 'a', "porch"), "not the network it came through");
    assert!(!takes('f', 'a', "shed"), "homed here");
    assert!(!takes('f', 'a', "attic"), "not here");
}

#[test]
fn a_signers_acts_are_bounded_and_go_with_the_copy() {
    let fixture = Store::new("handed-bounds");
    let mut store = fixture.open();
    copy(&mut store, "porch");
    copy(&mut store, "attic");
    let id = |n: u64| format!("{n:064x}");
    let past = HANDED_PER_SIGNER as u64 + 1;
    let many: Vec<_> = (1..=past).map(|n| hide(id(n), 'd', n)).collect();
    store.keep_handed("porch", &key('8'), &many, &[]).unwrap();
    let numbers = store.handed_numbers("porch", None).unwrap();
    assert_eq!(numbers.len() as i64, HANDED_PER_SIGNER);
    assert!(!numbers.contains(&past));
    // The bound is over all rooms, and one of its own for each signer and for mutes.
    let more = [hide(id(1), 'd', 1), hide(id(2), 'b', 2), mute('3', 'b', 0)];
    store.keep_handed("attic", &key('7'), &more, &[]).unwrap();
    assert_eq!(store.handed_numbers("attic", None), Ok(vec![2]));
    assert_eq!(store.handed_mutes("attic").unwrap().len(), 1);
    // What is undone still counts, so one signer can't fill the store by undoing.
    store
        .keep_handed("porch", &key('8'), &many, &[id(1)])
        .unwrap();
    assert!(!store.handed_numbers("porch", None).unwrap().contains(&past));

    store
        .conn
        .execute("DELETE FROM rooms WHERE id = 'porch'", [])
        .unwrap();
    assert_eq!(store.handed_numbers("porch", None), Ok(vec![]));
    assert_eq!(store.handed_name("porch"), Ok(None));
}

#[test]
fn the_records_of_one_homes_rooms_are_bounded_together() {
    let fixture = Store::new("handed-total");
    let mut store = fixture.open();
    copy(&mut store, "porch");
    copy(&mut store, "attic");
    store
        .conn
        .execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
            INSERT INTO room_acts (room, id, name, signer, seq, message)
            SELECT 'porch', printf('%064x', i), ?2, printf('%064x', i), 1, ?2 FROM n",
            params![HANDED_MAX - 1, key('8')],
        )
        .unwrap();
    let two = [hide(key('1'), 'd', 1), hide(key('2'), 'd', 2)];
    store.keep_handed("attic", &key('7'), &two, &[]).unwrap();
    assert_eq!(store.handed_numbers("attic", None), Ok(vec![1]));
}

/// A home can hand the same records over for room after room of its own.
#[test]
fn what_one_home_hands_over_takes_no_place_from_anothers() {
    let fixture = Store::new("handed-homes");
    let mut store = fixture.open();
    copy(&mut store, "porch");
    copy_from(&mut store, "shed", 'b');
    let filled = |signer: &str, rows: i64| {
        store
            .conn
            .execute(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
                INSERT INTO room_acts (room, id, name, signer, seq, message)
                SELECT 'porch', printf('%064x', i + (SELECT count(*) FROM room_acts)), ?2, ?3, 1, ?2
                FROM n",
                params![rows, key('8'), signer],
            )
            .unwrap()
    };
    filled(&key('d'), HANDED_PER_SIGNER);
    filled(&key('e'), HANDED_MAX);
    let act = [hide(key('1'), 'd', 4)];
    store.keep_handed("shed", &key('7'), &act, &[]).unwrap();
    assert_eq!(store.handed_numbers("shed", None), Ok(vec![4]));
}

#[test]
fn what_changes_nothing_waits_for_nobody_who_writes() {
    let fixture = Store::new("handed-no-news");
    let mut store = fixture.open();
    copy(&mut store, "porch");
    let act = [hide(key('1'), 'd', 4)];
    let undone = [key('1')];
    store
        .keep_handed("porch", &key('8'), &act, &undone)
        .unwrap();
    let writer = fixture.open();
    writer.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    let undone = [key('1'), key('2')];
    let kept = store.keep_handed("porch", &key('8'), &act, &undone);
    assert_eq!(kept, Ok(()), "an undo of what isn't here is no news");
}

#[test]
fn a_store_from_before_records_were_handed_over_takes_them() {
    let fixture = Store::new("handed-migrates");
    let mut store = fixture.open();
    copy(&mut store, "porch");
    store
        .conn
        .execute_batch(&format!(
            "DROP TABLE room_acts; UPDATE schema_version SET version = {};",
            MIGRATIONS.len() - 1
        ))
        .unwrap();
    drop(store);
    let mut store = fixture.open();
    assert_eq!(schema_version(&store.conn), Ok(MIGRATIONS.len()));
    let act = [hide(key('1'), 'd', 4)];
    store.keep_handed("porch", &key('8'), &act, &[]).unwrap();
    assert_eq!(store.handed_numbers("porch", None), Ok(vec![4]));
}
