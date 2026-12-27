use super::*;

fn key() -> EndpointId {
    crate::SecretKey::generate().public()
}

fn keys(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// Where the next read of `from` starts, and the place it would go back to.
fn place(reading: &Reading, from: EndpointId) -> Option<(u64, Option<u64>)> {
    let progress = reading.lock();
    let list = progress.from.get(&from)?;
    Some((list.through, list.refused))
}

fn read_to(reading: &Reading, from: EndpointId, through: u64, refused: Option<u64>) {
    let list = List {
        through,
        refused,
        ..List::default()
    };
    reading.lock().from.insert(from, list);
}

#[test]
fn a_change_of_who_may_vouch_reads_every_list_again() {
    let (from, reading) = (key(), Reading::default());
    let members = || keys(&["birch", "cedar"]);
    reading.begin((0, 1), keys(&["birch"]), members());
    read_to(&reading, from, 7, None);
    reading.begin((0, 1), keys(&["birch"]), members());
    assert_eq!(place(&reading, from), Some((7, None)));
    reading.begin((0, 1), keys(&["birch", "cedar"]), members());
    assert_eq!(place(&reading, from), None);
}

#[test]
fn a_new_member_reads_again_only_from_what_was_refused() {
    let (whole, partly, reading) = (key(), key(), Reading::default());
    let begin = |members| reading.begin((0, 1), keys(&["birch"]), keys(members));
    begin(&["birch", "cedar"]);
    read_to(&reading, whole, 9, None);
    read_to(&reading, partly, 9, Some(4));
    begin(&["birch", "cedar"]);
    assert_eq!(place(&reading, partly), Some((9, Some(4))));
    begin(&["birch", "cedar", "maple"]);
    assert_eq!(place(&reading, whole), Some((9, None)), "none was refused");
    assert_eq!(place(&reading, partly), Some((4, None)));
}

#[test]
fn a_new_network_record_reads_again_only_from_what_was_refused() {
    let (whole, partly, reading) = (key(), key(), Reading::default());
    let begin = |record| reading.begin(record, keys(&["birch"]), keys(&["birch", "cedar"]));
    for (before, after) in [((0, 1), (0, 2)), ((0, 2), (1, 2))] {
        begin(before);
        read_to(&reading, whole, 9, None);
        read_to(&reading, partly, 9, Some(4));
        begin(after);
        assert_eq!(place(&reading, whole), Some((9, None)), "none was refused");
        assert_eq!(place(&reading, partly), Some((4, None)));
    }
}

#[test]
fn a_member_that_left_and_came_back_is_read_again_from_the_start() {
    let (from, reading) = (key(), Reading::default());
    let begin = |members| reading.begin((0, 1), keys(&["birch"]), keys(members));
    begin(&["birch", "cedar"]);
    read_to(&reading, from, 9, Some(4));
    begin(&["birch"]);
    assert_eq!(place(&reading, from), Some((9, Some(0))), "its rows went");
    begin(&["birch", "cedar"]);
    assert_eq!(place(&reading, from), Some((0, None)));
}

#[test]
fn a_page_with_an_unknown_key_is_read_again_from_where_it_began() {
    let (from, reading) = (key(), Reading::default());
    let page = |through| Page {
        through,
        ..Page::default()
    };
    reading.took(from, 0, &page(4), false, &[]);
    assert_eq!(place(&reading, from), Some((4, None)));
    reading.took(from, 4, &page(8), true, &[]);
    reading.took(from, 8, &page(9), true, &[]);
    assert_eq!(place(&reading, from), Some((9, Some(4))), "the first one");
    // That computer's store was put back, so its list was read from the start.
    reading.took(from, 9, &page(3), true, &[]);
    assert_eq!(place(&reading, from), Some((3, Some(0))));
}

#[test]
fn a_list_that_was_put_back_is_handed_again_what_it_lost() {
    let (from, reading) = (key(), Reading::default());
    let [kept, lost] = [7, 8].map(|byte| {
        let key = crate::SecretKey::from_bytes(&[byte; 32]);
        let body = crate::participant::NameBody {
            network: "ab".repeat(32),
            key: key.public().to_string(),
            version: 1,
            name: "Wren".into(),
        };
        Record::Name(crate::participant::sign_name(body, &key))
    });
    let own = [kept.clone(), lost.clone()];
    let page = |records: &[&Record], through| Page {
        records: records.iter().copied().cloned().collect(),
        through,
        more: false,
    };
    reading.took(from, 0, &page(&[&kept], 4), false, &own);
    reading.handed(from, &lost);
    reading.took(from, 4, &page(&[], 4), false, &own);
    assert!(reading.holds(from, &kept) && reading.holds(from, &lost));
    reading.took(from, 4, &page(&[&kept], 1), false, &own);
    assert!(reading.holds(from, &kept) && !reading.holds(from, &lost));
}

#[test]
fn the_founder_goes_on_after_the_one_it_was_done_with_last() {
    let reading = Reading::default();
    let [first, second, third, gone] = [key(), key(), key(), key()].map(|key| (key, Vec::new()));
    let listed = [first.clone(), second.clone(), third.clone()];
    for (last, expected) in [
        (None, [&first, &second, &third]),
        (Some(&first), [&second, &third, &first]),
        (Some(&third), [&first, &second, &third]),
        (Some(&gone), [&first, &second, &third]),
    ] {
        reading.lock().last = last.map(|(key, _)| *key);
        let mut order = listed.clone();
        reading.turns(&mut order);
        assert_eq!(order.each_ref(), expected);
    }
}
