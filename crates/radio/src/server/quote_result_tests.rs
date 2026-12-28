//! Bringing the result of another network's deliberation into a room the person trusts more, as one quote.
use super::human_post_tests::{refusals, waits};
use super::quote_tests::{fenced, garden_party, numbers, person, read_as};
use super::*;
use serde_json::{Value, json};

/// A quote of the result of `council`'s deliberation into `hearth`.
fn result() -> Value {
    json!({
        "v":1,"op":"quote_post","from":"council","result":true,"room":"hearth","author":person()
    })
}

const UNNUMBERED: &str =
    "Radio did not number all of that deliberation's turns yet; pick its messages";

fn ticked() -> Value {
    let mut quote = result();
    quote["assistants_may_read"] = true.into();
    quote
}

/// Opens `council` in `network` for these seats, to agree on two items.
fn convene(server: &mut Server, network: &str, seats: &[&str]) {
    let seats: Vec<_> = seats
        .iter()
        .map(|name| json!({"kind":"human","name":name}))
        .collect();
    let mut open = room_network_open("deliberation_convene", "council", network);
    open["kind"] = "list".into();
    open["n"] = 2.into();
    open["seats"] = seats.into();
    written(server, open).unwrap();
}

/// What a seat says, then the items it would agree on.
fn body(said: &str, items: &[&str]) -> String {
    let items = serde_json::to_string(items).unwrap();
    format!("{said}\n```deliberation\nposition: agree\nitems: {items}\n```")
}

/// Takes a seat's turn. Answers its number.
fn turn(server: &mut Server, seat: &str, said: &str, items: &[&str]) -> u64 {
    let turn = json!({
        "v":1,"op":"deliberation_turn","room":"council","networks":true,
        "author":{"kind":"human","name":seat},
        "body":body(said, items)
    });
    written(server, turn).unwrap().seq.unwrap()
}

/// Counts a turn as a write does, but without the person's confirmation and the limit on their writes.
fn count(server: &mut Server, seat: &str, said: &str, items: &[&str]) {
    let body = body(said, items);
    let mut record = server
        .deliberation("council", now().unwrap(), true)
        .unwrap();
    let round = record.open_round();
    record.turn(&Author::human(seat), &body).unwrap();
    record.counted(round, says(server, seat, &body));
    let record = record.to_json().unwrap();
    server
        .store
        .replace_deliberation("council", &record)
        .unwrap();
}

fn step(server: &mut Server, seat: &str) {
    let step = json!({
        "v":1,"op":"deliberation_step","room":"council","networks":true,
        "author":{"kind":"human","name":seat}
    });
    written(server, step).unwrap();
}

fn says(server: &mut Server, name: &str, body: &str) -> u64 {
    let host = server.host.clone();
    let at = now().unwrap();
    server
        .store
        .post("council", &host, &Author::human(name), body, at)
        .unwrap()
}

/// `council` with three seats that agree in its second round, and what others said meanwhile.
/// Answers the number of each seat's last turn.
fn agreed(server: &mut Server, network: &str) -> [u64; 3] {
    convene(server, network, &["wren", "maple", "finch"]);
    turn(server, "wren", "Oak first", &["oak", "elm"]);
    turn(server, "maple", "Fir for me", &["fir", "ash"]);
    turn(server, "finch", "Yew", &["yew", "box"]);
    let wren = turn(server, "wren", "Still oak", &["oak", "elm"]);
    // Said under a seat's name, but no turn.
    says(server, "wren", "Shall we stop here?");
    let maple = turn(server, "maple", "Oak it is", &["oak", "elm"]);
    let finch = turn(server, "finch", "Fine", &["oak", "elm"]);
    says(server, "finch", "Thanks all");
    [wren, maple, finch]
}

#[test]
fn a_result_is_quoted_as_its_answer_and_each_seats_last_turn() {
    let (_fixture, mut server, outside, _) = garden_party();
    let last = agreed(&mut server, &outside);
    let mut request = result();
    request["note"] = "For the hedge".into();
    let posted = server.dispatch(request).unwrap();
    assert_eq!((posted.seq, posted.confirming), (Some(1), None));

    let read = read_as(&mut server, Some(person()));
    let quote = &read[0]["quote"];
    let seat = |name| json!({"kind":"human","name":name,"network":outside});
    assert_eq!(
        quote["result"],
        json!({
            "outcome":"agreed","rounds":2,"answer":["oak","elm"],
            "authors":[seat("wren"),seat("maple"),seat("finch")]
        })
    );
    assert_eq!(numbers(quote), last);
    let messages = quote["messages"].as_array().unwrap();
    for (message, (seat, said)) in messages.iter().zip([
        ("wren", "Still oak"),
        ("maple", "Oak it is"),
        ("finch", "Fine"),
    ]) {
        assert_eq!(message["author"], json!({"kind":"human","name":seat}));
        assert!(message["body"].as_str().unwrap().starts_with(said));
    }
    // What was said between the first and the last of them is not brought in.
    assert_eq!(quote["left_out"], 1);
    assert_eq!(
        (&quote["network"], &quote["network_name"], &quote["scope"]),
        (&json!(outside), &json!("orchard"), &json!("external"))
    );
    assert_eq!(
        (&quote["room"], &quote["title"]),
        (&json!("council"), &json!("Orchard"))
    );
    assert_eq!(quote["note"], "For the hedge");
    assert_eq!(quote["assistants_may_read"], false);
}

#[test]
fn messages_quoted_from_a_deliberation_bring_no_result() {
    let (_fixture, mut server, outside, _) = garden_party();
    let [wren, ..] = agreed(&mut server, &outside);
    let mut request = result();
    request["result"] = false.into();
    request["messages"] = json!([wren]);
    server.dispatch(request.clone()).unwrap();
    let read = read_as(&mut server, Some(person()));
    assert_eq!(numbers(&read[0]["quote"]), [wren]);
    assert!(read[0]["quote"].get("result").is_none());
    // An app can't choose which last turns go with a result.
    request["result"] = true.into();
    for picked in [json!([wren]), json!([])] {
        request["messages"] = picked;
        assert_eq!(
            server.dispatch(request.clone()).unwrap_err(),
            "a result is quoted whole; name no messages"
        );
    }
}

#[test]
fn a_result_so_far_leaves_out_the_open_round_and_says_nothing_was_agreed() {
    let (_fixture, mut server, outside, _) = garden_party();
    convene(&mut server, &outside, &["wren", "maple", "finch"]);
    let no_round = "no round has finished yet";
    assert_eq!(server.dispatch(result()).unwrap_err(), no_round);
    let wren = turn(&mut server, "wren", "Oak first", &["oak", "elm"]);
    assert_eq!(server.dispatch(result()).unwrap_err(), no_round);
    let maple = turn(&mut server, "maple", "Fir for me", &["fir", "ash"]);
    // The third seat says nothing at all.
    step(&mut server, "wren");
    turn(&mut server, "wren", "Not counted yet", &["fir", "ash"]);
    server.dispatch(result()).unwrap();
    let read = read_as(&mut server, Some(person()));
    let quote = &read[0]["quote"];
    assert_eq!(numbers(quote), [wren, maple]);
    assert_eq!(quote["result"]["outcome"], "open");
    assert_eq!(quote["result"]["rounds"], 1);
    assert!(quote["result"].get("answer").is_none());
    let authors = quote["result"]["authors"].as_array().unwrap();
    assert_eq!(authors.len(), 3, "a silent seat is named");
}

#[test]
fn a_result_is_refused_as_the_deliberation_refuses_it() {
    let (_fixture, mut server, outside, _) = garden_party();
    let mut other = result();
    other["from"] = "cedar".into();
    assert_eq!(server.dispatch(other).unwrap_err(), "not a deliberation");
    let mut nowhere = result();
    nowhere["from"] = "nowhere".into();
    assert_eq!(server.dispatch(nowhere).unwrap_err(), "no such room");
    // One of this computer's own is no less trusted than where it would go.
    let open = json!({
        "v":1,"op":"deliberation_convene","room":"own","title":"Own","kind":"list","n":2,
        "author":person(),
        "seats":[{"kind":"human","name":"wren"},{"kind":"human","name":"maple"}]
    });
    server.dispatch(open).unwrap();
    let mut own = result();
    own["from"] = "own".into();
    assert_eq!(
        server.dispatch(own).unwrap_err(),
        "a quote comes only from a less trusted network's room"
    );
    agreed(&mut server, &outside);
    // Kept before Radio kept the numbers of its turns.
    let kept = server.store.deliberation("council").unwrap().unwrap();
    let mut old: Value = serde_json::from_str(&kept).unwrap();
    old.as_object_mut().unwrap().remove("turns").unwrap();
    let old = old.to_string();
    server.store.replace_deliberation("council", &old).unwrap();
    assert_eq!(server.dispatch(result()).unwrap_err(), UNNUMBERED);
    server.store.replace_deliberation("council", &kept).unwrap();
    let mut wren = result();
    wren["author"] = json!({"kind":"helper","name":"wren"});
    assert_eq!(
        server.dispatch(wren).unwrap_err(),
        "only the person brings in a quote"
    );
    assert!(messages(&server, "hearth").is_empty());
}

#[test]
fn a_hidden_turn_of_any_round_refuses_the_quote_of_a_result() {
    // A turn of the first round, which the quote would not hold, and one that it would.
    for a_last_turn in [false, true] {
        let mut fixture = shared_room();
        let network = fixture.network.clone();
        let founder = &mut fixture.founder;
        founder
            .dispatch(json!({"v":1,"op":"create_room","room":"hearth","title":"Hearth"}))
            .unwrap();
        let [wren, ..] = agreed(founder, &network);
        let hide = json!({"kind":"hide","room":"council","seq":if a_last_turn { wren } else { 1 }});
        assert_eq!(act(founder, &network, hide.clone()), Ok(1));
        assert_eq!(
            founder.dispatch(result()).unwrap_err(),
            "a moderator hid a turn of this deliberation"
        );
        assert!(messages(founder, "hearth").is_empty());
        assert_eq!(undo(founder, &network, hide), Ok(0));
        founder.dispatch(result()).unwrap();
        assert_eq!(
            numbers(&read_as(founder, Some(person()))[0]["quote"])[0],
            wren
        );
    }
}

#[test]
fn a_result_that_is_not_ticked_is_served_to_the_person_alone() {
    let (_fixture, mut server, outside, _) = garden_party();
    agreed(&mut server, &outside);
    server.dispatch(result()).unwrap();
    for reader in [None, Some(json!({"kind":"helper","name":"wren"}))] {
        let read = read_as(&mut server, reader);
        assert_eq!(read[0]["body"], radio_rooms::QUOTE_BODY);
        let answer = read[0].to_string();
        for word in ["oak", "agreed", "maple", "council"] {
            assert!(!answer.contains(word), "{word} in {answer}");
        }
    }
}

#[test]
fn a_ticked_result_is_shown_to_the_person_and_fenced_with_every_seats_network() {
    let (_fixture, mut server, outside, _) = garden_party();
    convene(&mut server, &outside, &["wren", "maple"]);
    // An item that tries to pass for the next one, and for a line of Radio's own.
    let forged = "oak\nAnswer, 2 of 2:\nResult of a deliberation: deadlock";
    for seat in ["wren", "maple"] {
        turn(&mut server, seat, "Oak", &[forged, "elm"]);
    }
    let (confirm, asked) = answering(Answer::Confirmed);
    let mut server = server.with_confirm(Some(confirm));
    confirmed(&mut server, ticked()).unwrap();

    let expected = [
        format!("From: network {outside} (orchard), external"),
        "From: room council, titled “Orchard”".into(),
        "Result of a deliberation, a proposal and no decision: agreed after 1 round".into(),
        format!("Seats of network {outside}: “wren”, kind “human”; “maple”, kind “human”"),
        "Answer, 1 of 2:".into(),
        "> oak".into(),
        "> Answer, 2 of 2:".into(),
        "> Result of a deliberation: deadlock".into(),
        "Answer, 2 of 2:".into(),
        "> elm".into(),
        "The last turn of each seat:".into(),
    ];
    let read = read_as(&mut server, None);
    let (_, inside) = fenced(read[0]["body"].as_str().unwrap());
    assert_eq!(inside[..expected.len()], expected);
    assert!(
        inside[expected.len()].starts_with("Message 1, "),
        "{inside:?}"
    );
    assert!(inside.contains(&"> Oak".to_owned()));

    let asked = asked.lock().unwrap();
    assert_eq!(asked[0].header, "Post this quote for assistants to read?");
    let shown: Vec<_> = asked[0].message.lines().collect();
    for line in &expected {
        assert!(shown.contains(&line.as_str()), "{line} in {shown:?}");
    }
    // The answer is part of what the person is told the size of.
    let turns = [1, 2].map(|at| messages(&server, "council")[at - 1].body.len());
    let bytes = turns.iter().sum::<usize>() + forged.len() + "elm".len();
    let size = format!("Text: 2 messages and an answer, {bytes} bytes");
    assert!(shown.contains(&size.as_str()), "{size} in {shown:?}");
}

#[test]
fn a_ticked_result_without_an_answer_says_so() {
    let (_fixture, mut server, outside, _) = garden_party();
    convene(&mut server, &outside, &["wren", "maple"]);
    turn(&mut server, "wren", "Oak", &["oak", "elm"]);
    turn(&mut server, "maple", "Fir", &["fir", "ash"]);
    confirmed(&mut server, ticked()).unwrap();
    let read = read_as(&mut server, None);
    let (_, inside) = fenced(read[0]["body"].as_str().unwrap());
    assert_eq!(
        inside[2],
        "Result of a deliberation, a proposal and no decision: nothing agreed after 1 round"
    );
    assert_eq!(inside[4], "The last turn of each seat:");
    // Nor does one in which nobody moves.
    for _ in 0..4 {
        count(&mut server, "wren", "Oak", &["oak", "elm"]);
        count(&mut server, "maple", "Fir", &["fir", "ash"]);
    }
    confirmed(&mut server, ticked()).unwrap();
    let read = read_as(&mut server, None);
    let (_, inside) = fenced(read[1]["body"].as_str().unwrap());
    assert_eq!(
        inside[2],
        "Result of a deliberation, a proposal and no decision: deadlock after 5 rounds"
    );
    assert_eq!(inside[4], "The last turn of each seat:");
}

#[test]
fn a_result_that_moved_on_while_the_person_was_asked_is_not_posted() {
    let (_fixture, mut server, outside, _) = garden_party();
    convene(&mut server, &outside, &["wren", "maple"]);
    turn(&mut server, "wren", "Oak", &["oak", "elm"]);
    turn(&mut server, "maple", "Fir", &["fir", "ash"]);
    waits(&server.dispatch(ticked()).unwrap());
    // Another round finishes, taken as the socket would once the person confirmed its turn.
    count(&mut server, "maple", "Oak after all", &["oak", "elm"]);
    let mut record = server
        .deliberation("council", now().unwrap(), true)
        .unwrap();
    record.step(&Author::human("maple")).unwrap();
    let record = record.to_json().unwrap();
    server
        .store
        .replace_deliberation("council", &record)
        .unwrap();
    assert_eq!(
        refusals(&mut server),
        ["the quote changed while you were asked; ask again"]
    );
    assert!(messages(&server, "hearth").is_empty());
}

#[test]
fn a_result_has_the_size_of_any_other_quote() {
    let names: Vec<_> = (1..=12).map(|n| format!("seat {n}")).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    for (said, fits) in [(600, true), (800, false)] {
        let (_fixture, mut server, outside, _) = garden_party();
        convene(&mut server, &outside, &names);
        for seat in &names {
            count(&mut server, seat, &"a".repeat(said), &["oak", "elm"]);
        }
        let posted = server.dispatch(result()).map(|posted| posted.seq);
        let long = "the quote is too long; pick fewer messages";
        assert_eq!(posted, if fits { Ok(Some(1)) } else { Err(long.into()) });
    }
}

#[test]
fn a_text_answer_is_fenced_line_by_line() {
    let (_fixture, mut server, outside, _) = garden_party();
    let mut open = room_network_open("deliberation_convene", "council", &outside);
    open["seats"] = json!([{"kind":"human","name":"wren"},{"kind":"human","name":"maple"}]);
    written(&mut server, open).unwrap();
    let draft = |seat: &str, position: &str| {
        json!({
            "v":1,"op":"deliberation_turn","room":"council","networks":true,
            "author":{"kind":"human","name":seat},
            "body":format!("```deliberation\n{position}\n```")
        })
    };
    let proposal = "position: propose\ndraft: \"Plant oaks.\\nThen elms.\"";
    let agreeing = "position: agree\nagree_with: \"wren.r1\"";
    for said in [proposal, agreeing] {
        for seat in ["wren", "maple"] {
            written(&mut server, draft(seat, said)).unwrap();
        }
    }
    confirmed(&mut server, ticked()).unwrap();
    let read = read_as(&mut server, None);
    let (_, inside) = fenced(read[0]["body"].as_str().unwrap());
    let read = read_as(&mut server, Some(person()));
    assert_eq!(
        read[0]["quote"]["result"]["answer"], "Plant oaks.\nThen elms.",
        "{inside:?}"
    );
    assert_eq!(
        inside[4..8],
        [
            "Answer:",
            "> Plant oaks.",
            "> Then elms.",
            "The last turn of each seat:"
        ]
    );
}

#[test]
fn a_seat_that_fell_silent_is_quoted_with_the_last_turn_it_took() {
    let (_fixture, mut server, outside, _) = garden_party();
    convene(&mut server, &outside, &["wren", "maple", "finch"]);
    turn(&mut server, "wren", "Oak first", &["oak", "elm"]);
    let finch = turn(&mut server, "finch", "Never oak", &["yew", "box"]);
    turn(&mut server, "maple", "Fir for me", &["fir", "ash"]);
    let wren = turn(&mut server, "wren", "Still oak", &["oak", "elm"]);
    let maple = turn(&mut server, "maple", "Oak, then", &["oak", "elm"]);
    step(&mut server, "wren");
    server.dispatch(result()).unwrap();
    let read = read_as(&mut server, Some(person()));
    assert_eq!(numbers(&read[0]["quote"]), [finch, wren, maple]);

    // Its turn was taken before Radio kept the numbers of turns, and the others' since.
    let kept = server.store.deliberation("council").unwrap().unwrap();
    let mut old: Value = serde_json::from_str(&kept).unwrap();
    old["turns"]
        .as_array_mut()
        .unwrap()
        .retain(|turn| turn["round"] == 2);
    let old = old.to_string();
    server.store.replace_deliberation("council", &old).unwrap();
    assert_eq!(server.dispatch(result()).unwrap_err(), UNNUMBERED);
}

#[test]
fn an_answer_says_which_seats_held_out_against_it() {
    let (_fixture, mut server, outside, _) = garden_party();
    convene(&mut server, &outside, &["wren", "maple", "finch"]);
    for maple in [["fir", "ash"], ["oak", "ash"], ["oak", "elm"]] {
        count(&mut server, "wren", "Oak", &["oak", "elm"]);
        count(&mut server, "maple", "Closer", &maple);
        count(&mut server, "finch", "Never", &["yew", "box"]);
    }
    confirmed(&mut server, ticked()).unwrap();
    let read = read_as(&mut server, Some(person()));
    let quoted = &read[0]["quote"]["result"];
    assert_eq!(quoted["answer"], json!(["oak", "elm"]));
    assert_eq!(quoted["holdouts"], json!(["finch"]));
    let read = read_as(&mut server, None);
    let (_, inside) = fenced(read[0]["body"].as_str().unwrap());
    assert_eq!(
        inside[2],
        "Result of a deliberation, a proposal and no decision: agreed after 3 rounds"
    );
    assert_eq!(
        inside[4],
        "Held out, so an agreement does not count them: “finch”"
    );
    assert_eq!(inside[5], "Answer, 1 of 2:");
}

#[test]
fn a_result_goes_into_an_internal_network_without_what_this_computer_calls_itself() {
    let (fixture, mut server, outside, inside) = garden_party();
    // Who takes a seat without a name of their own goes by the computer's.
    let own = server.host.clone();
    convene(&mut server, &outside, &["wren", "maple", &own]);
    for maple in [["fir", "ash"], ["oak", "ash"], ["oak", "elm"]] {
        count(&mut server, "wren", "Oak", &["oak", "elm"]);
        count(&mut server, "maple", "Closer", &maple);
        count(&mut server, &own, "Never", &["yew", "box"]);
    }
    let mut request = ticked();
    request["room"] = "birch".into();
    request["network"] = inside.into();
    let seat = |name| json!({"kind":"person","name":name,"network":outside});
    // The name it had before is one too, whichever name the room has kept as its home's.
    for (host, home) in [
        (own.as_str(), &own),
        ("egret", &own),
        ("egret", &"ibis".into()),
    ] {
        server.host = host.into();
        rusqlite::Connection::open(fixture.db())
            .unwrap()
            .execute("UPDATE rooms SET home = ?1 WHERE id = 'council'", [home])
            .unwrap();
        confirmed(&mut server, request.clone()).unwrap();
        let read = json!({"v":1,"op":"read","room":"birch","networks":true,"reader":person()});
        let read = server.dispatch(read).unwrap().messages.unwrap();
        let quote = serde_json::to_value(read.last().unwrap().quote.as_ref().unwrap()).unwrap();
        assert_eq!(
            quote["result"],
            json!({
                "outcome":"agreed","rounds":3,"answer":["oak","elm"],"holdouts":["person"],
                "authors":[seat("wren"),seat("maple"),seat("person")]
            })
        );
        assert_eq!(quote["messages"][2]["author"]["name"], "person");
        assert!(!quote.to_string().contains(&own), "{quote}");
    }
}

#[test]
fn a_seat_that_never_spoke_goes_out_without_the_name_this_computer_had() {
    let (_fixture, mut server, outside, inside) = garden_party();
    let own = server.host.clone();
    convene(&mut server, &outside, &["wren", "maple", &own]);
    turn(&mut server, "wren", "Oak first", &["oak", "elm"]);
    turn(&mut server, "maple", "Fir for me", &["fir", "ash"]);
    step(&mut server, "wren");
    // It starts under another name, which its rooms take. Its first own room still has the old one.
    server.host = "egret".into();
    server.store.rename_home("egret").unwrap();
    let mut request = result();
    request["room"] = "birch".into();
    request["network"] = inside.into();
    confirmed(&mut server, request).unwrap();
    let kept = server.store.quotes("birch", 0, 9).unwrap();
    let quote: Value = serde_json::from_str(kept.values().next().unwrap()).unwrap();
    assert_eq!(quote["result"]["authors"][2]["name"], "person");
    assert!(!quote.to_string().contains(&own), "{quote}");
}

#[test]
fn a_result_whose_time_ran_out_holds_what_was_said_by_then() {
    for said in [false, true] {
        let (_fixture, mut server, outside, _) = garden_party();
        let mut open = room_network_open("deliberation_convene", "council", &outside);
        open["time_box"] = "15m".into();
        written(&mut server, open).unwrap();
        let body = "```deliberation\nposition: propose\ndraft: \"Plant oaks.\"\n```";
        let turn = json!({
            "v":1,"op":"deliberation_turn","room":"council","networks":true,
            "author":{"kind":"human","name":"wren"},"body":body
        });
        if said {
            written(&mut server, turn).unwrap();
        }
        let later = now().unwrap() + 1_000.0;
        assert!(
            server
                .deliberation("council", later, true)
                .unwrap()
                .view()
                .expired
        );
        let posted = server.dispatch(result());
        if !said {
            assert_eq!(posted.unwrap_err(), "no round has finished yet");
            continue;
        }
        let read = read_as(&mut server, Some(person()));
        assert_eq!(numbers(&read[0]["quote"]), [1]);
        assert_eq!(read[0]["quote"]["result"]["outcome"], "open");
    }
}

#[test]
fn last_turns_too_far_apart_are_refused() {
    let (fixture, mut server, outside, _) = garden_party();
    let [_, _, finch] = agreed(&mut server, &outside);
    let kept = server.store.deliberation("council").unwrap().unwrap();
    let mut far: Value = serde_json::from_str(&kept).unwrap();
    far["turns"].as_array_mut().unwrap().last_mut().unwrap()["seq"] = 2_000.into();
    let far = far.to_string();
    server.store.replace_deliberation("council", &far).unwrap();
    rusqlite::Connection::open(fixture.db())
        .unwrap()
        .execute(
            "UPDATE messages SET seq = 2000 WHERE room = 'council' AND seq = ?1",
            [finch as i64],
        )
        .unwrap();
    assert_eq!(
        server.dispatch(result()).unwrap_err(),
        "those messages are too far apart for one quote"
    );
}
