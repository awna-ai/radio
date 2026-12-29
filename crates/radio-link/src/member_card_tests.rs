use super::*;

const NOW: f64 = 1_900_000_000.0;

fn key(seed: u8) -> iroh::SecretKey {
    iroh::SecretKey::from_bytes(&[seed; 32])
}

fn card() -> MemberCard {
    sign_card("a".repeat(64), key(2).public().to_string(), NOW, &key(1))
}

#[test]
fn a_card_verifies_only_as_it_was_signed() {
    let card = card();
    assert_eq!(card.verify(), Ok(()));
    assert_eq!(card.body.signer, key(1).public().to_string());
    assert_eq!(card.body.at, 1_900_000_000_000);
    let changes: [fn(&mut MemberCard); 5] = [
        |card| card.body.entry = "b".repeat(64),
        |card| card.body.subject = key(3).public().to_string(),
        |card| card.body.signer = key(3).public().to_string(),
        |card| card.body.at += 1,
        |card| card.signature = "0".repeat(128),
    ];
    for change in changes {
        let mut changed = card.clone();
        change(&mut changed);
        assert_eq!(changed.verify(), Err(NOT_A_CARD));
    }
}

#[test]
fn a_card_of_another_form_is_refused_even_when_it_is_signed() {
    let bodies: [fn(&mut CardBody); 6] = [
        |body| body.entry = "A".repeat(64),
        |body| body.entry = "a".repeat(63),
        |body| body.subject = "garden".into(),
        |body| body.subject = body.subject.to_uppercase(),
        |body| body.at = 0,
        |body| body.at = i64::MAX as u64 + 1,
    ];
    for change in bodies {
        let mut body = card().body;
        change(&mut body);
        let card = MemberCard {
            signature: signature(CARD_DOMAIN, &body, &key(1)),
            body,
        };
        assert_eq!(card.verify(), Err(NOT_A_CARD), "{:?}", card.body);
    }
}

#[test]
fn no_other_signed_message_passes_for_a_card() {
    let body = card().body;
    let vouched = MemberCard {
        signature: signature(crate::participant::VOUCH_DOMAIN, &body, &key(1)),
        body,
    };
    assert_eq!(vouched.verify(), Err(NOT_A_CARD));
}

#[test]
fn a_card_counts_for_fourteen_days_and_from_a_clock_that_is_little_ahead() {
    let at = |days: f64| version_at(NOW + days * 86_400.0);
    let times = counting(NOW);
    assert!(times.contains(&at(0.0)));
    assert!(times.contains(&(at(-14.0) + 1)));
    assert!(!times.contains(&at(-14.0)));
    assert!(times.contains(&(at(0.0) + 10 * 60 * 1000)));
    assert!(!times.contains(&(at(0.0) + 10 * 60 * 1000 + 1)));
}

#[test]
fn as_many_cards_as_one_message_holds_fit_its_frame() {
    let mut card = card();
    card.body.at = i64::MAX as u64;
    let cards = vec![card; CARDS_MAX];
    let handed = crate::wire::Request::MemberCards {
        cards: cards.clone(),
    };
    let answered = crate::wire::Answer::MemberCards { cards };
    let asked = crate::wire::Request::MemberCardsFor {
        keys: vec!["a".repeat(64); CARDS_MAX],
    };
    for frame in [
        serde_json::to_vec(&handed),
        serde_json::to_vec(&answered),
        serde_json::to_vec(&asked),
    ] {
        assert!(frame.unwrap().len() <= crate::frame::CONTROL_CAP);
    }
}
