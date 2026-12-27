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
    reading.begin(keys(&["birch"]), members());
    read_to(&reading, from, 7, None);
    reading.begin(keys(&["birch"]), members());
    assert_eq!(place(&reading, from), Some((7, None)));
    reading.begin(keys(&["birch", "cedar"]), members());
    assert_eq!(place(&reading, from), None);
}

#[test]
fn a_new_member_reads_again_only_from_what_was_refused() {
    let (whole, partly, reading) = (key(), key(), Reading::default());
    let begin = |members| reading.begin(keys(&["birch"]), keys(members));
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
fn a_member_that_left_and_came_back_is_read_again_from_the_start() {
    let (from, reading) = (key(), Reading::default());
    let begin = |members| reading.begin(keys(&["birch"]), keys(members));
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
