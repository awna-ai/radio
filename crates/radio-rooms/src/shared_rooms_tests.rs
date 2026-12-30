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
            "DROP TABLE room_acts; DROP TRIGGER room_theirs_immutable; ALTER TABLE rooms DROP COLUMN theirs;
             UPDATE schema_version SET version = {};",
            MIGRATIONS.len() - 2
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

/// A post of `from`'s into the home's `porch`, over the link of `network`, where the home is `home`.
fn posts(
    store: &mut RoomStore,
    network: &str,
    (home, from): (char, char),
    id: u32,
    rate: Rate,
) -> Result<u64, String> {
    store.post_from_participant(
        "porch",
        network,
        "maple",
        &key(from),
        &format!("{id:032x}"),
        "elsewhere",
        &Author::member("helper", "juniper"),
        "from afar",
        NOW,
        NOW,
        &key(home),
        rate,
        false,
    )
}

/// The same for a status line; no line clears it.
fn sets(
    store: &mut RoomStore,
    network: &str,
    (home, from): (char, char),
    id: u32,
    line: Option<&str>,
) -> Result<Option<u64>, String> {
    let key_of = |line: &str| (line.to_owned(), "mood".to_owned());
    let edit = match line.map(key_of) {
        Some((line, key)) => StatusEdit::Set {
            key,
            line,
            expires_at: None,
        },
        None => StatusEdit::Clear { key: "mood".into() },
    };
    store.status_from_participant(
        "porch",
        network,
        "maple",
        &key(from),
        &format!("{id:032x}"),
        "elsewhere",
        &Author::member("helper", "juniper"),
        edit,
        NOW,
        &key(home),
        RATE,
        false,
    )
}

#[test]
fn a_shared_room_takes_writes_over_either_networks_link_from_those_in_it() {
    let fixture = Store::new("shared-writes");
    let mut store = porch(&fixture);
    let missing = || Err("no such room".to_owned());
    for (network, who, id) in [(garden(), ('a', 'b'), 1), (library(), ('d', 'c'), 2)] {
        let seq = posts(&mut store, &network, who, id, RATE).unwrap();
        assert_eq!(posts(&mut store, &network, who, id, RATE), Ok(seq), "once");
        let seq = sets(&mut store, &network, who, id, Some("Busy")).unwrap();
        assert!(seq.is_some());
        let line = &store.status("porch", NOW).unwrap()[0];
        assert_eq!((line.key.as_str(), line.line.as_str()), ("mood", "Busy"));
        let cleared = sets(&mut store, &network, who, id + 10, None).unwrap();
        assert!(cleared.is_some());

        let stranger = (who.0, '9');
        assert_eq!(posts(&mut store, &network, stranger, 9, RATE), missing());
        let set = sets(&mut store, &network, stranger, 9, Some("Busy"));
        assert_eq!(set, Err("no such room".into()));
    }
    let messages = store.tail("porch", 20).unwrap();
    let authors = store.author_keys("porch", &messages).unwrap();
    let wrote = |key: String| authors.values().filter(|author| **author == key).count();
    assert_eq!((wrote(key('b')), wrote(key('c'))), (3, 3));

    // A third network's link, and somebody taken out of the room.
    assert_eq!(posts(&mut store, &key('8'), ('d', 'c'), 5, RATE), missing());
    let set = sets(&mut store, &key('8'), ('d', 'c'), 5, Some("Busy"));
    assert_eq!(set, Err("no such room".into()));
    store
        .remove_participant("porch", &garden(), "maple", &key('a'), &key('c'))
        .unwrap();
    assert_eq!(
        posts(&mut store, &library(), ('d', 'c'), 6, RATE),
        missing()
    );
}

/// The personal network's writes go by no list of who is in a room, and no room of it is shared.
#[test]
fn the_persons_own_computers_write_into_no_shared_room() {
    let fixture = Store::new("shared-personal-writes");
    let mut store = porch(&fixture);
    let (id, by) = ("1".repeat(32), Author::member("helper", "juniper"));
    for network in [garden(), library()] {
        let (home, from) = ("maple", key('b'));
        let post = store.post_from_member(
            "porch",
            &network,
            home,
            &from,
            &id,
            "elsewhere",
            &by,
            "from afar",
            NOW,
            NOW,
        );
        assert_eq!(post, Err("no such room".into()));
        let line = StatusEdit::Set {
            key: "work".into(),
            line: "Digging".into(),
            expires_at: None,
        };
        let edit = store.status_from_member(
            "porch",
            &network,
            home,
            &from,
            &id,
            "elsewhere",
            &by,
            line,
            NOW,
        );
        assert_eq!(edit, Err("no such room".into()));
    }
}

#[test]
fn a_linked_members_writes_count_in_its_own_network_and_take_the_rooms_space() {
    let fixture = Store::new("shared-rate");
    let mut store = porch(&fixture);
    let once = Rate { minute: 2, day: 2 };
    store
        .create_room("shed", "maple", "Shed", NOW, &library())
        .unwrap();
    store
        .add_participant("shed", &library(), "maple", &key('d'), &key('c'))
        .unwrap();
    let over = |store: &mut RoomStore, id| posts(store, &library(), ('d', 'c'), id, once);
    over(&mut store, 1).unwrap();
    let shed = |store: &mut RoomStore, id: u32| {
        store.post_from_participant(
            "shed",
            &library(),
            "maple",
            &key('c'),
            &format!("{id:032x}"),
            "elsewhere",
            &Author::member("helper", "juniper"),
            "from afar",
            NOW,
            NOW,
            &key('d'),
            once,
            false,
        )
    };
    shed(&mut store, 2).unwrap();
    assert_eq!(over(&mut store, 3), Err(RATE_REACHED.into()));
    assert_eq!(shed(&mut store, 4), Err(RATE_REACHED.into()));
    // Another's are their own.
    posts(&mut store, &garden(), ('a', 'b'), 5, once).unwrap();

    let fills = |store: &RoomStore, network: String, size: i64| {
        let sql = "UPDATE network_space SET size = ?2 WHERE network = ?1";
        store.conn.execute(sql, params![network, size]).unwrap();
    };
    fills(&store, library(), 1 << 40);
    posts(&mut store, &library(), ('d', 'c'), 6, RATE).unwrap();
    fills(&store, library(), 0);
    fills(&store, garden(), 1 << 40);
    let full = Err(ROOMS_FULL.to_owned());
    assert_eq!(posts(&mut store, &library(), ('d', 'c'), 7, RATE), full);
    let set = sets(&mut store, &library(), ('d', 'c'), 7, Some("Busy"));
    assert_eq!(set, Err(ROOMS_FULL.into()));
}

/// The copy `c` has of `porch`, through the library.
fn library_copy(fixture: &Store, home: &RoomStore) -> RoomStore {
    let mut copy = fixture.open();
    let push = over_the_library(home);
    takes(&mut copy, &library(), 'd', 'c', &push).unwrap();
    copy
}

#[test]
fn what_waits_for_a_shared_room_goes_only_while_the_link_counts_and_holds_up_no_other() {
    let (home, away) = (Store::new("shared-out"), Store::new("shared-out-c"));
    let mut store = porch(&home);
    store
        .create_room("shed", "maple", "Shed", NOW, &library())
        .unwrap();
    store
        .add_participant("shed", &library(), "maple", &key('d'), &key('c'))
        .unwrap();
    let mut copy = library_copy(&away, &store);
    let shed = store
        .participant_batch(&key('c'), over(&library(), &[]), "maple", NOW, 32, "")
        .unwrap()
        .unwrap();
    assert_eq!(shed.batch.room, "shed");
    takes(&mut copy, &library(), 'd', 'c', &shed).unwrap();
    let wren = Author::member("helper", "wren");
    for (id, room) in [(1, "porch"), (2, "porch"), (3, "shed")] {
        copy.queue_post(room, "birch", &wren, "A post", &format!("{id:032x}"), NOW)
            .unwrap();
    }
    let goes = |links: &[String], most: usize| {
        let rows = copy.waiting(over(&library(), links), most).unwrap();
        let row = |row: Queued| (row.room, row.home_key, row.shared_with);
        rows.into_iter().map(row).collect::<Vec<_>>()
    };
    let porch = || ("porch".to_owned(), key('d'), Some(garden()));
    let shed = || ("shed".to_owned(), key('d'), None);
    assert_eq!(goes(&[garden()], 9), [porch(), porch(), shed()]);
    assert_eq!(goes(&[], 9), [shed()]);
    assert_eq!(goes(&[key('8')], 1), [shed()], "none of the others' places");
    let shown = copy.outbox("porch").unwrap();
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[0].shared_with, Some(garden()));
}

/// N5, on a computer in both networks: the garden's room, kept on another computer.
#[test]
fn a_member_bound_to_either_network_keeps_its_queued_writes_in_a_shared_room() {
    let (home, away) = (Store::new("shared-held"), Store::new("shared-held-b"));
    let store = porch(&home);
    let mut copy = away.open();
    let push = owed(&store, 'b', &garden()).unwrap();
    takes(&mut copy, &garden(), 'a', 'b', &push).unwrap();
    let helper = |name: &str| Author::member("helper", name);
    let bound = |name: &str, network: Option<String>| (helper(name), network);
    let members = [
        bound("wren", None),
        bound("maple", Some(garden())),
        bound("juniper", Some(library())),
        bound("ash", Some(key('8'))),
        bound("rowan", Some(garden())),
    ];
    copy.register_bound("lantern", "1.0", &members, NOW)
        .unwrap();
    let twice = [
        bound("rowan", Some(library())),
        bound("juniper", Some(library())),
    ];
    copy.register_bound("kettle", "1.0", &twice, NOW).unwrap();
    for (id, name) in ["wren", "maple", "juniper", "ash", "rowan"]
        .iter()
        .enumerate()
    {
        let id = format!("{id:032x}");
        copy.queue_post("porch", "birch", &helper(name), "A post", &id, NOW)
            .unwrap();
    }
    assert_eq!(copy.hold_queued(&garden(), NOW), Ok(3));
    let names = |rows: Vec<Author>| rows.into_iter().map(|it| it.name).collect::<Vec<_>>();
    let held = copy.held_list(None).unwrap();
    let held = names(held.into_iter().map(|row| row.author).collect());
    assert_eq!(held, ["wren", "ash", "rowan"]);
    let left = copy.waiting(over(&garden(), &both()), 9).unwrap();
    let left = names(left.into_iter().map(|row| row.author).collect());
    assert_eq!(left, ["maple", "juniper"]);
}

#[test]
fn every_members_queued_writes_are_held_once_a_rooms_link_stopped() {
    let (home, away) = (Store::new("shared-stop"), Store::new("shared-stop-c"));
    let mut store = porch(&home);
    store
        .create_room("shed", "maple", "Shed", NOW, &library())
        .unwrap();
    store
        .add_participant("shed", &library(), "maple", &key('d'), &key('c'))
        .unwrap();
    let mut copy = library_copy(&away, &store);
    let shed = store
        .participant_batch(&key('c'), over(&library(), &[]), "maple", NOW, 32, "")
        .unwrap()
        .unwrap();
    takes(&mut copy, &library(), 'd', 'c', &shed).unwrap();
    let helper = |name: &str| Author::member("helper", name);
    let members = [
        (helper("wren"), None),
        (helper("juniper"), Some(library())),
        (helper("maple"), Some(garden())),
    ];
    copy.register_bound("lantern", "1.0", &members, NOW)
        .unwrap();
    let id = |n: usize| format!("{n:032x}");
    let person = Author::human("birch");
    copy.queue_post("porch", "birch", &person, "Mine", &id(9), NOW)
        .unwrap();
    assert_eq!(copy.waiting_links(&library()), Ok(vec![]), "never held");
    for (n, (room, author)) in [
        ("porch", helper("wren")),
        ("porch", helper("juniper")),
        ("porch", helper("maple")),
        ("porch", person.clone()),
        ("shed", helper("wren")),
    ]
    .iter()
    .enumerate()
    {
        copy.queue_post(room, "birch", author, "A post", &id(n), NOW)
            .unwrap();
    }
    copy.queue_status_set(
        "porch",
        "birch",
        &helper("juniper"),
        "door",
        "Open",
        None,
        &id(5),
        NOW,
    )
    .unwrap();
    let quote = Text::Quote("{\"text\":\"Sorrel\"}");
    copy.queue_post("porch", "birch", &person, quote, &id(8), NOW)
        .unwrap();
    // The room shows a line under `work` and none under `door`.
    for (n, line) in [(6, "work"), (7, "door")] {
        copy.queue_status_clear("porch", "birch", &helper("juniper"), line, &id(n), NOW)
            .unwrap();
    }
    assert_eq!(copy.waiting_links(&library()), Ok(vec![garden()]));
    assert_eq!(copy.waiting_links(&garden()), Ok(vec![]));
    let sorted = |mut ids: Vec<String>| {
        ids.sort();
        ids
    };
    let held = |copy: &RoomStore| {
        let rows = copy.held_list(None).unwrap();
        sorted(rows.into_iter().map(|row| row.id).collect())
    };
    assert_eq!(copy.hold_stopped(&library(), &key('8'), NOW), Ok(0));
    assert_eq!(copy.hold_stopped(&garden(), &library(), NOW), Ok(0));
    assert!(held(&copy).is_empty());
    assert_eq!(copy.hold_stopped(&library(), &garden(), NOW), Ok(4));
    assert_eq!(held(&copy), [id(0), id(1), id(2), id(5)]);
    let left = copy.waiting(over(&library(), &both()), 9).unwrap();
    let left = sorted(left.into_iter().map(|row| row.post_id).collect());
    assert_eq!(left, [id(3), id(4), id(6), id(8), id(9)]);
    // Neither sent nor told as given up: each is where the person can see it.
    let shown = copy.outbox("porch").unwrap();
    assert!(shown.iter().all(|row| row.failed_at.is_none()));
}

#[test]
fn what_a_stopped_link_leaves_past_the_networks_cap_is_given_up() {
    let (home, away) = (Store::new("shared-cap"), Store::new("shared-cap-c"));
    let store = porch(&home);
    let mut copy = library_copy(&away, &store);
    let wren = Author::member("helper", "wren");
    let id = |n: usize| format!("{n:032x}");
    for n in 0..HELD_MAX + 2 {
        copy.queue_post("porch", "birch", &wren, "A post", &id(n), NOW)
            .unwrap();
    }
    assert_eq!(
        copy.hold_stopped(&library(), &garden(), NOW + 1.0),
        Ok(HELD_MAX)
    );
    let left = copy.outbox("porch").unwrap();
    let left: Vec<_> = left
        .into_iter()
        .map(|row| (row.post_id, row.failed_at))
        .collect();
    let given_up = |n: usize| (id(n), Some(NOW + 1.0));
    assert_eq!(left, [given_up(HELD_MAX), given_up(HELD_MAX + 1)]);
}

/// The room check works for a copy that came through the linked network, among its members there.
#[test]
fn members_of_the_linked_network_compare_a_shared_rooms_secret() {
    let (home, away) = (Store::new("shared-check"), Store::new("shared-check-c"));
    let mut store = porch(&home);
    store
        .add_participant("porch", &garden(), "maple", &key('a'), &key('9'))
        .unwrap();
    let mut copy = library_copy(&away, &store);
    let secret = key('5');
    copy.keep_secret(&library(), &key('d'), "porch", &secret)
        .unwrap();
    let there = [key('9')].into_iter().collect();
    let members = copy.unchecked_members(&library(), &key('c'), &there);
    assert_eq!(members, Ok(vec![key('9')]));
    let next = copy.next_unchecked(&key('9'), &library(), "").unwrap();
    let next = next.expect("one to compare");
    assert_eq!((next.home, next.secret), (key('d'), secret.clone()));
    let asked = |network: &str, home: char, member: char| {
        copy.check_secret(network, &key(home), "porch", &key(member))
            .unwrap()
    };
    assert_eq!(asked(&library(), 'd', '9'), Some(secret));
    assert_eq!(asked(&garden(), 'd', '9'), None);
    assert_eq!(asked(&library(), 'a', '9'), None);
    assert_eq!(asked(&library(), 'd', '8'), None);
}
