use super::*;
use crate::fleet::{self, FleetBody};
use std::sync::LazyLock;

const MEMBERS: usize = 60_000;
static KEYS: LazyLock<Vec<iroh::PublicKey>> = LazyLock::new(|| {
    (0..MEMBERS as u64)
        .map(|i| {
            let seed: [u8; 32] = Sha256::digest(i.to_be_bytes()).into();
            iroh::SecretKey::from_bytes(&seed).public()
        })
        .collect()
});
fn body() -> FleetBody {
    let node = iroh::SecretKey::from_bytes(&[1; 32]);
    let mut body = fleet::found_network(&node, &"ab".repeat(32), "garden")
        .unwrap()
        .0
        .body;
    body.relays = [
        "https://a.example",
        "https://b.example",
        "https://c.example",
    ]
    .map(String::from)
    .to_vec();
    body.relay_weights = vec![1, 2, 3];
    body
}
fn share(count: usize, weight: usize, total: usize) {
    let expected = MEMBERS * weight / total;
    assert!(
        count.abs_diff(expected) * 100 <= expected * 5,
        "share {count}, expected {expected} within 5%"
    );
}
#[test]
fn spread_matches_relay_weights() {
    let body = body();
    let mut counts = [0; 3];
    for key in KEYS.iter() {
        let chosen = home_relays(key, &body).unwrap();
        counts[body.relays.iter().position(|u| u == chosen.home).unwrap()] += 1;
    }
    for (i, count) in counts.into_iter().enumerate() {
        share(count, i + 1, 6);
    }
}
#[test]
fn adding_moves_only_to_the_added_relay() {
    let old = body();
    let mut new = old.clone();
    new.relays.push("https://d.example".into());
    new.relay_weights.push(2);
    let mut count = 0;
    for key in KEYS.iter() {
        let before = home_relays(key, &old).unwrap().home;
        let after = home_relays(key, &new).unwrap().home;
        assert!(before == after || after == "https://d.example");
        count += usize::from(after == "https://d.example");
    }
    share(count, 2, 8);
}
#[test]
fn removing_moves_only_the_removed_relays_members() {
    let old = body();
    let mut new = old.clone();
    new.relays.remove(1);
    new.relay_weights.remove(1);
    for key in KEYS.iter() {
        let before = home_relays(key, &old).unwrap().home;
        if before != "https://b.example" {
            assert_eq!(home_relays(key, &new).unwrap().home, before);
        }
    }
}
#[test]
fn raising_a_weight_moves_only_to_that_relay() {
    let old = body();
    let mut new = old.clone();
    new.relay_weights[0] = 4;
    let mut moved = 0;
    for key in KEYS.iter() {
        let before = home_relays(key, &old).unwrap().home;
        let after = home_relays(key, &new).unwrap().home;
        assert!(before == after || after == "https://a.example");
        moved += usize::from(before != after);
    }
    assert!(moved > 0);
}
#[test]
fn order_changes_neither_home_nor_fallback() {
    let old = body();
    let mut new = old.clone();
    new.relays.swap(0, 2);
    new.relay_weights.swap(0, 2);
    for key in KEYS.iter() {
        let before = home_relays(key, &old).unwrap();
        let after = home_relays(key, &new).unwrap();
        assert_eq!((before.home, before.fallback), (after.home, after.fallback));
    }
}
#[test]
fn fallback_is_distinct_and_all_relays_appear() {
    let mut body = body();
    let mut counts = [0; 3];
    for key in KEYS.iter() {
        let chosen = home_relays(key, &body).unwrap();
        assert!(chosen.fallback.is_some());
        assert_ne!(Some(chosen.home), chosen.fallback);
        counts[body
            .relays
            .iter()
            .position(|u| Some(u.as_str()) == chosen.fallback)
            .unwrap()] += 1;
    }
    assert!(counts.into_iter().all(|n| n > 0));
    body.relays.truncate(1);
    body.relay_weights.clear();
    let chosen = home_relays(&KEYS[0], &body).unwrap();
    assert_eq!(chosen.home, "https://a.example");
    assert_eq!(chosen.fallback, None);
    body.relays.clear();
    assert!(home_relays(&KEYS[0], &body).is_none());
}

#[test]
fn pinned_home_and_fallback_vectors() {
    let body = body();
    let vectors: Vec<_> = [1, 2, 3]
        .into_iter()
        .map(|seed| {
            let key = iroh::SecretKey::from_bytes(&[seed; 32]).public();
            let chosen = home_relays(&key, &body).unwrap();
            (chosen.home, chosen.fallback)
        })
        .collect();
    // Changing these changes every member's home on every computer, so they change only with HOME_DOMAIN.
    assert_eq!(
        vectors,
        vec![
            ("https://c.example", Some("https://b.example")),
            ("https://c.example", Some("https://a.example")),
            ("https://c.example", Some("https://b.example")),
        ]
    );
}

#[test]
fn short_weights_do_not_panic() {
    let mut body = body();
    body.relay_weights.truncate(1);
    let chosen = home_relays(&KEYS[0], &body).unwrap();
    assert_ne!(Some(chosen.home), chosen.fallback);
}

#[test]
fn rank_breaks_ties_by_url_after_score() {
    for (a, b) in [("https://a", "https://b"), ("https://b", "https://a")] {
        let mut scored = [(5, a), (5, b), (6, "https://z")];
        rank(&mut scored);
        assert_eq!(
            scored,
            [(6, "https://z"), (5, "https://a"), (5, "https://b")]
        );
    }
}

#[test]
fn relay_lists_agree_with_records_and_default_missing_weights() {
    let body = body();
    for seed in [1, 2, 3] {
        let key = iroh::SecretKey::from_bytes(&[seed; 32]).public();
        let record = home_relays(&key, &body).unwrap();
        let list = home_relays_of(&key, &body.relays, &body.relay_weights).unwrap();
        assert_eq!((list.home, list.fallback), (record.home, record.fallback));
        for weights in [vec![], vec![2]] {
            let mut complete = weights.clone();
            complete.resize(body.relays.len(), 1);
            let short = home_relays_of(&key, &body.relays, &weights).unwrap();
            let full = home_relays_of(&key, &body.relays, &complete).unwrap();
            assert_eq!((short.home, short.fallback), (full.home, full.fallback));
        }
    }
    assert!(home_relays_of(&KEYS[0], &[], &[]).is_none());
}
