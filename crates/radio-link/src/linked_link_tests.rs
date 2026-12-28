use super::*;
use crate::{
    admit::Standing,
    fleet::found_network,
    link_ask::{LinkAsk, LinkAskBody, sign_ask},
};

/// Keeps nothing, and has no copy of anything.
struct Refuses;

impl Admission for Refuses {
    fn standing(&self, _key: &EndpointId) -> Standing {
        Standing::Accepted
    }
    fn join_open(&self) -> bool {
        false
    }
    fn fleet(&self) -> Option<String> {
        None
    }
    fn linked(&self, _entry: &str, _place: Option<Place>) -> Option<Held> {
        Some(Held::Same)
    }
}

fn ask() -> LinkAsk {
    let founder = crate::SecretKey::generate();
    let (record, _) = found_network(&founder, &"a".repeat(64), "garden").unwrap();
    let body = LinkAskBody {
        from: founder.public().to_string(),
        to: "b".repeat(64),
        record,
    };
    sign_ask(body, &founder)
}

#[test]
fn each_member_asks_and_hands_over_only_so_often_with_each_request_counted_apart() {
    let catch_up = Duration::from_secs(600);
    let (allowances, ask) = (Allowances::default(), ask());
    let [cedar, maple] = [(); 2].map(|()| crate::SecretKey::generate().public());
    let id = "a".repeat(64);
    let copy = Box::new(LinkedCopy {
        record: ask.body.record.clone(),
        ended: None,
    });
    let requests = [
        (Request::LinkAsk { ask: Box::new(ask) }, ASKS),
        (
            Request::LinkAskBack {
                network: id.clone(),
            },
            ASKS,
        ),
        (Request::LinkedCopy { copy }, COPIES),
        (
            Request::Linked {
                entry: id,
                place: None,
            },
            READS,
        ),
    ];
    let refused = |reason: &str| {
        Some(Answer::Refused {
            reason: reason.into(),
        })
    };
    for (request, most) in requests {
        let sent = |from| answer(&Refuses, &allowances, &from, catch_up, request.clone());
        let counted = match request {
            Request::Linked { .. } => Some(Answer::Ok),
            // What the store refused counts too, and the answer says no more than that.
            _ => refused(wire::NOT_KEPT),
        };
        for at in 0..most {
            assert_eq!(sent(cedar), counted, "{at} of {request:?}");
        }
        assert_eq!(sent(cedar), refused(wire::BUSY), "{request:?}");
        assert_eq!(sent(maple), counted, "maple's own");
    }
}

#[test]
fn a_malformed_request_is_not_answered_and_spends_nothing() {
    let catch_up = Duration::from_secs(600);
    let (allowances, from) = (Allowances::default(), crate::SecretKey::generate().public());
    let sent = |request| answer(&Refuses, &allowances, &from, catch_up, request);
    let network = |id: &str| Request::LinkAskBack { network: id.into() };
    let linked = |id: &str| Request::Linked {
        entry: id.into(),
        place: None,
    };
    for _ in 0..=READS.max(ASKS) {
        assert_eq!(sent(network("garden")), None);
        assert_eq!(sent(linked(&"A".repeat(64))), None);
    }
    assert_eq!(sent(Request::Heartbeat {}), None);
    assert!(sent(network(&"a".repeat(64))).is_some_and(|answer| {
        answer
            == Answer::Refused {
                reason: wire::NOT_KEPT.into(),
            }
    }));
    assert_eq!(sent(linked(&"a".repeat(64))), Some(Answer::Ok));
}
