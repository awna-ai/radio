use super::*;
use crate::store::tests::Store;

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
    let posted = store.post_quote("hearth", "maple", &person(), quote, 3.0);
    assert_eq!(posted, Ok(2));

    let message = &store.tail("hearth", 1).unwrap()[0];
    assert_eq!((message.seq, message.kind), (2, MessageKind::Post));
    assert_eq!(message.body, QUOTE_BODY);
    let kept = HashMap::from([(2, quote.to_owned())]);
    assert_eq!(store.quotes("hearth", 1, 2), Ok(kept.clone()));
    assert_eq!(store.quotes("hearth", 1, 1), Ok(HashMap::new()));
    assert_eq!(store.quotes("hearth", 3, u64::MAX), Ok(HashMap::new()));

    // Never into a network's room, where the person was not asked to share it.
    for room in ["garden", "nowhere"] {
        assert_eq!(
            store.post_quote(room, "maple", &person(), quote, 3.0),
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
