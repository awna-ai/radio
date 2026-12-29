//! A room shared with a linked network: what its home owes over either network's link, and the copy
//! that comes in through one of them.
use super::*;
use crate::store::tests::{RATE, Store};

const NOW: f64 = 4_000_000.0;

fn key(letter: char) -> String {
    letter.to_string().repeat(64)
}
/// The network the room belongs to.
fn garden() -> String {
    key('e')
}
/// The linked one.
fn library() -> String {
    key('f')
}
fn shared(theirs: bool) -> SharedRoom {
    SharedRoom {
        network: if theirs { garden() } else { library() },
        theirs,
        ended: vec![],
    }
}

/// A home named `maple`, known to the garden as `a`, with `porch` shared with the library. `b` is in it
/// from the garden and `c` from the library; the home and `c` each wrote there.
fn porch(fixture: &Store) -> RoomStore {
    let mut store = fixture.open();
    let belongs = Belongs {
        network: &garden(),
        shared_with: Some(&library()),
    };
    store
        .create_room("porch", "maple", "Porch", NOW, belongs)
        .unwrap();
    for member in ['b', 'c'] {
        store
            .add_participant("porch", &garden(), "maple", &key('a'), &key(member))
            .unwrap();
    }
    let wren = Author::member("helper", "wren");
    store.post("porch", "maple", &wren, "hello", NOW).unwrap();
    store
        .set_status("porch", "work", "Ready", "maple", &wren, None, NOW)
        .unwrap();
    store
}

fn both() -> [String; 2] {
    [garden(), library()]
}

/// `network`'s link, while its links with `links` count.
fn over<'a>(network: &'a str, links: &'a [String]) -> Over<'a> {
    Over { network, links }
}

fn owed(store: &RoomStore, member: char, network: &str) -> Option<ParticipantPush> {
    store
        .participant_batch(&key(member), over(network, &both()), "maple", NOW, 32, "")
        .unwrap()
}

/// Takes in what comes from the home `from` through `network`, as the computer `own`.
fn takes(
    store: &mut RoomStore,
    network: &str,
    from: char,
    own: char,
    push: &ParticipantPush,
) -> Result<Positions, String> {
    let nobody = |_: &str| None;
    store.cache_participant_push(
        network,
        &key(own),
        "maple",
        &key(from),
        push,
        nobody,
        RATE,
        NOW,
    )
}

/// The push for `c`, as the home sends it over the library's link, where it is `d`.
fn over_the_library(store: &RoomStore) -> ParticipantPush {
    let mut push = owed(store, 'c', &library()).unwrap();
    push.from_home(&key('a'), &key('d'));
    push
}

#[test]
fn a_shared_room_is_owed_over_either_network_and_says_which_it_belongs_to() {
    let fixture = Store::new("shared-owed");
    let store = porch(&fixture);
    let owes =
        |network: &str| store.owed_participants(over(network, &both()), "maple", &key('a'), NOW);
    for (network, theirs) in [(garden(), false), (library(), true)] {
        assert_eq!(owes(&network).unwrap(), [key('b'), key('c')]);
        let push = owed(&store, 'c', &network).unwrap();
        assert_eq!(push.shared, Some(shared(theirs)));
        assert_eq!(push.keys, [key('a'), key('b'), key('c')]);
    }
    assert_eq!(owes(&key('9')).unwrap(), Vec::<String>::new());
    assert_eq!(owed(&store, 'c', &key('9')), None);
    let another = [key('9')];
    for network in both() {
        for links in [&[], &another[..]] {
            let over = over(&network, links);
            let owes = store.owed_participants(over, "maple", &key('a'), NOW);
            assert_eq!(owes, Ok(vec![]), "not while that very link doesn't count");
            let push = store.participant_batch(&key('c'), over, "maple", NOW, 32, "");
            assert_eq!(push, Ok(None));
        }
    }
    let other = |network: &str| store.shared_room(network, "porch").unwrap();
    assert_eq!(other(&garden()), Some(library()));
    assert_eq!(other(&library()), Some(garden()));
    assert_eq!(other(&key('9')), None);
    assert_eq!(store.opener("porch"), Ok(Some(key('a'))));
}

#[test]
fn a_room_of_one_network_alone_is_shared_with_none() {
    let fixture = Store::new("shared-not");
    let mut store = fixture.open();
    store
        .create_room("shed", "maple", "Shed", NOW, &garden())
        .unwrap();
    assert_eq!(store.opener("shed"), Ok(None));
    store
        .add_participant("shed", &garden(), "maple", &key('a'), &key('b'))
        .unwrap();
    assert_eq!(owed(&store, 'b', &garden()).unwrap().shared, None);
    assert_eq!(owed(&store, 'b', &library()), None);
    assert_eq!(store.shared_room(&garden(), "shed"), Ok(None));
}

#[test]
fn the_persons_own_computers_are_sent_no_shared_room() {
    let fixture = Store::new("shared-personal");
    let store = porch(&fixture);
    for network in [garden(), library()] {
        let push = store.push_batch(&key('b'), &network, "maple", NOW, 32, "");
        assert_eq!(push, Ok(None));
    }
}

#[test]
fn the_home_is_named_by_the_key_it_has_where_the_push_goes() {
    let fixture = Store::new("shared-home-key");
    let store = porch(&fixture);
    let push = over_the_library(&store);
    assert_eq!(push.keys, [key('d'), key('b'), key('c')]);
    assert_eq!(push.batch.messages[0].author_host, key('d'));
    assert_eq!(push.batch.status[0].set_by_key, Some(key('d')));
    let named: Vec<_> = push.named().into_iter().collect();
    assert_eq!(named, [key('b'), key('c'), key('d')], "nobody twice");
}

#[test]
fn a_copy_keeps_the_network_it_came_through_and_the_one_the_room_belongs_to() {
    let (home, garden_side, library_side) = (
        Store::new("shared-home"),
        Store::new("shared-b"),
        Store::new("shared-c"),
    );
    let store = porch(&home);
    let over_garden = owed(&store, 'b', &garden()).unwrap();
    let over_library = over_the_library(&store);
    for (fixture, network, other, from, own, push) in [
        (&garden_side, garden(), library(), 'a', 'b', &over_garden),
        (&library_side, library(), garden(), 'd', 'c', &over_library),
    ] {
        let mut copy = fixture.open();
        let held = takes(&mut copy, &network, from, own, push).unwrap();
        assert_eq!((held.through, held.participants), (2, 3));
        let row = copy.room("porch").unwrap().unwrap();
        assert_eq!((row.network, row.shared_with), (network, Some(other)));
        assert_eq!(copy.tail("porch", 10).unwrap()[0].body, "hello");
    }
}

#[test]
fn a_copy_never_changes_whose_room_it_is() {
    let (home, copies) = (Store::new("shared-fixed-home"), Store::new("shared-fixed"));
    let store = porch(&home);
    let push = over_the_library(&store);
    let mut copy = copies.open();
    takes(&mut copy, &library(), 'd', 'c', &push).unwrap();
    let changed = |share: Option<SharedRoom>| ParticipantPush {
        shared: share,
        ..push.clone()
    };
    let another = SharedRoom {
        network: key('9'),
        ..shared(true)
    };
    let ours = SharedRoom {
        theirs: false,
        ..shared(true)
    };
    for share in [None, Some(another), Some(ours)] {
        let taken = takes(&mut copy, &library(), 'd', 'c', &changed(share));
        assert_eq!(taken, Err(ROOM_HELD.into()));
    }
    // Nor through its other network, under the key the home has there.
    let over_garden = owed(&store, 'c', &garden()).unwrap();
    let taken = takes(&mut copy, &garden(), 'a', 'c', &over_garden);
    assert_eq!(taken, Err(ROOM_HELD.into()));
    assert!(takes(&mut copy, &library(), 'd', 'c', &push).is_ok());

    let conn = &copy.conn;
    let changes = conn.execute("UPDATE rooms SET theirs = 0 WHERE id = 'porch'", []);
    let fixed = "the network a room belongs to cannot change";
    assert!(changes.unwrap_err().to_string().contains(fixed));
}

#[test]
fn what_someone_neither_network_shows_any_more_wrote_is_left_out_of_a_copy() {
    let (home, copies) = (Store::new("shared-ended-home"), Store::new("shared-ended"));
    let mut store = porch(&home);
    store
        .post_from_participant(
            "porch",
            &garden(),
            "maple",
            &key('b'),
            &"1".repeat(32),
            "birch",
            &Author::member("helper", "juniper"),
            "from birch",
            NOW,
            NOW,
            &key('a'),
            RATE,
            false,
        )
        .unwrap_err();
    // Nothing comes in over a link yet, so the row is made as one that did.
    store
        .conn
        .execute(
            "INSERT INTO messages (room, seq, kind, author_host, author_kind, author, body, sent_at, author_key)
             SELECT room, 3, kind, author_host, author_kind, author, 'from birch', sent_at, ?1
             FROM messages WHERE room = 'porch' AND seq = 1",
            [key('b')],
        )
        .unwrap();
    let mut push = over_the_library(&store);
    assert_eq!(push.batch.messages[2].author_host, key('b'));
    push.shared.as_mut().unwrap().ended = vec![key('b')];
    let mut copy = copies.open();
    let held = takes(&mut copy, &library(), 'd', 'c', &push).unwrap();
    assert_eq!(
        (held.through, held.participants),
        (3, 3),
        "their place is kept"
    );
    let bodies: Vec<_> = copy.tail("porch", 10).unwrap();
    assert_eq!(bodies.len(), 2, "what the home wrote, and its status line");
    assert_eq!(bodies[0].body, "hello");
}

#[test]
fn a_shared_rooms_secret_and_stand_ins_are_owed_over_either_network() {
    let fixture = Store::new("shared-secret");
    let mut store = porch(&fixture);
    let secret = store.room_secret(&garden(), "porch").unwrap().unwrap();
    let positions = Positions {
        through: 1,
        participants: 3,
    };
    for network in [garden(), library(), key('9')] {
        let owes = |store: &RoomStore, over: Over| {
            (
                store.owed_secrets(over, "maple", &key('a')).unwrap(),
                store.secret_owed(&key('c'), over, "maple", "").unwrap(),
                store.stand_ins(over, "maple", None, 10).unwrap(),
            )
        };
        store
            .participant_pushed(&key('c'), "porch", positions)
            .unwrap();
        store.stand_ins_sending(&key('c'), "porch", &[1]).unwrap();
        let both = both();
        let counts = over(&network, &both);
        let (owed, next, stand_ins) = owes(&store, network.as_str().into());
        assert!(owed.is_empty() && next.is_none() && stand_ins.is_empty());
        let (owed, next, stand_ins) = owes(&store, counts);
        if network == key('9') {
            assert!(owed.is_empty() && next.is_none() && stand_ins.is_empty());
            continue;
        }
        assert_eq!(owed, [key('c')]);
        assert_eq!(next.unwrap().secret, secret, "one secret for the room");
        assert_eq!(stand_ins, [("porch".to_owned(), 1)]);

        store.secret_held(&key('c'), "porch", &[]).unwrap();
        assert_eq!(owes(&store, counts).0, Vec::<String>::new());
        store.forget_sent_secrets(&network).unwrap();
        assert_eq!(
            owes(&store, counts).0,
            [key('c')],
            "asked for again after a start"
        );
    }
}

#[test]
fn a_store_from_before_copies_of_shared_rooms_keeps_whose_each_room_is() {
    let fixture = Store::new("shared-before-copies");
    let store = porch(&fixture);
    store
        .conn
        .execute_batch(&format!(
            "DROP TRIGGER room_theirs_immutable; ALTER TABLE rooms DROP COLUMN theirs;
             UPDATE schema_version SET version = {};",
            MIGRATIONS.len() - 1
        ))
        .unwrap();
    drop(store);
    let store = fixture.open();
    assert_eq!(schema_version(&store.conn), Ok(MIGRATIONS.len()));
    let row = store.room("porch").unwrap().unwrap();
    assert_eq!((row.network, row.shared_with), (garden(), Some(library())));
    assert_eq!(
        owed(&store, 'b', &garden()).unwrap().shared,
        Some(shared(false))
    );
}
