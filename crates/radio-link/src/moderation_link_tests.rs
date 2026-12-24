use super::*;

fn key() -> EndpointId {
    crate::SecretKey::generate().public()
}

#[test]
fn each_member_has_its_own_allowance_in_each_window() {
    let (window, start) = (Duration::from_secs(60), Instant::now());
    let (birch, cedar, allowance) = (key(), key(), Allowance::default());
    let take = |key, seconds| allowance.take(key, start + Duration::from_secs(seconds), window, 2);
    assert!(take(birch, 0) && take(birch, 30));
    assert!(!take(birch, 30), "a third in one window");
    assert!(take(cedar, 30), "another member's own");
    // A refused one opens no later window: the first counted one did.
    assert!(!take(birch, 59));
    assert!(take(birch, 60) && take(birch, 61));
    assert!(!take(birch, 119));
}

#[test]
fn a_change_of_who_may_sign_reads_every_list_again() {
    let (from, reading) = (key(), Reading::default());
    let signers = |standing| vec![("birch".to_owned(), true), ("cedar".to_owned(), standing)];
    let through = || reading.lock().through.get(&from).copied();
    reading.begin(signers(false));
    reading.lock().through.insert(from, 7);
    reading.begin(signers(false));
    assert_eq!(through(), Some(7));
    reading.begin(signers(true));
    assert_eq!(through(), None);
}
