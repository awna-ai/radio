use super::*;

#[test]
fn canonical_form_adds_a_slash_only_without_a_path() {
    assert_eq!(
        canonical_relay("https://relay.example"),
        "https://relay.example/"
    );
    for url in [
        "https://relay.example/",
        "https://relay.example/path",
        "https://relay.example:443/path/",
        "https://relay.example:443/",
    ] {
        assert_eq!(canonical_relay(url), url);
    }
    assert_eq!(
        canonical_relay("https://relay.example:443"),
        "https://relay.example:443/"
    );
}

#[test]
fn unmarked_relays_keep_order_and_honor_marks_and_review() {
    let relays = [
        "https://b.example",
        "https://a.example/",
        "https://c.example/path",
    ]
    .map(String::from);
    let marked = BTreeSet::from(["https://a.example/".into()]);
    assert_eq!(
        unmarked_as(&relays, &marked, false),
        vec!["https://b.example", "https://c.example/path"]
    );
    assert!(unmarked_as(&[], &marked, false).is_empty());
    assert!(unmarked_as(&relays, &BTreeSet::new(), true).is_empty());
    assert!(unmarked_as(&["https://a.example".into()], &marked, false).is_empty());
}

#[test]
fn marks_cover_only_exact_spelling_after_the_root_slash_rule() {
    let marked = BTreeSet::from(["https://a.example/".into()]);
    let relays = [
        "https://a.example:443/",
        "https://a.example/x",
        "https://a.example/x/",
        "https://a.example/%78",
        "https://a.example.evil.example/",
    ]
    .map(String::from);
    assert_eq!(
        unmarked_as(&relays, &marked, false),
        relays.iter().map(String::as_str).collect::<Vec<_>>()
    );
    let marked = BTreeSet::from(["https://a.example/x".into()]);
    let relays = ["https://a.example/x/".into()];
    assert_eq!(
        unmarked_as(&relays, &marked, false),
        vec!["https://a.example/x/"]
    );
}
