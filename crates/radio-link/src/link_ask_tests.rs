use super::*;
use crate::fleet::{FleetBody, found_network, sign};

struct Network {
    founder: iroh::SecretKey,
    recovery: iroh::SecretKey,
    record: FleetRecord,
}

fn network(id: char) -> Network {
    let founder = iroh::SecretKey::generate();
    let (record, recovery) = found_network(&founder, &id.to_string().repeat(64), "garden").unwrap();
    Network {
        founder,
        recovery,
        record,
    }
}

impl Network {
    fn body(&self, change: impl FnOnce(&mut FleetBody)) -> FleetBody {
        let mut body = self.record.body.clone();
        change(&mut body);
        body
    }
}

fn ask(network: &Network, founder: &iroh::SecretKey) -> LinkAsk {
    let body = LinkAskBody {
        from: iroh::SecretKey::generate().public().to_string(),
        to: "b".repeat(64),
        record: network.record.clone(),
    };
    sign_ask(body, founder)
}

#[test]
fn an_ask_is_signed_by_the_founder_of_the_network_it_is_for() {
    let garden = network('a');
    let sound = ask(&garden, &garden.founder);
    assert_eq!(sound.verify(), Ok(()));
    // Every member of the garden holds its record, and none of them can ask with it.
    let member = iroh::SecretKey::generate();
    assert_eq!(ask(&garden, &member).verify(), Err(NOT_AN_ASK));
    assert_eq!(ask(&garden, &garden.recovery).verify(), Err(NOT_AN_ASK));

    let changed = |change: fn(&mut LinkAsk)| {
        let mut ask = sound.clone();
        change(&mut ask);
        ask.verify()
    };
    let other =
        |ask: &mut LinkAsk| ask.body.from = iroh::SecretKey::generate().public().to_string();
    assert_eq!(changed(other), Err(NOT_AN_ASK));
    assert_eq!(changed(|ask| ask.body.to = "c".repeat(64)), Err(NOT_AN_ASK));
    assert_eq!(changed(|ask| ask.signature.clear()), Err(NOT_AN_ASK));
}

#[test]
fn an_ask_carries_a_record_the_founder_signed() {
    let mut garden = network('a');
    garden.record = sign(garden.body(|_| ()), Signer::Recovery, &garden.recovery);
    assert_eq!(garden.record.verify(), Ok(()));
    assert_eq!(ask(&garden, &garden.founder).verify(), Err(NOT_AN_ASK));
    garden.record = sign(garden.body(|_| ()), Signer::Founder, &garden.recovery);
    assert_eq!(ask(&garden, &garden.founder).verify(), Err(NOT_AN_ASK));
}

#[test]
fn a_copy_holds_the_founders_record_and_the_recovery_that_replaced_that_founder() {
    let garden = network('a');
    let recover = |change: fn(&mut FleetBody)| {
        let body = garden.body(|body| {
            body.founder = iroh::SecretKey::generate().public().to_string();
            body.epoch += 1;
            change(body);
        });
        sign(body, Signer::Recovery, &garden.recovery)
    };
    let copy = |ended: Option<FleetRecord>| LinkedCopy {
        record: garden.record.clone(),
        ended,
    };
    assert_eq!(copy(None).verify(), Ok(()));
    assert_eq!(copy(None).place().epoch, 0);
    let ended = recover(|_| ());
    let both = copy(Some(ended.clone()));
    assert_eq!(both.verify(), Ok(()));
    assert_eq!(both.newest(), &ended);
    assert_eq!(both.entry(), garden.record.body.link_entry());
    assert!(both.place() > copy(None).place());

    for (why, ended) in [
        ("another network", recover(|body| body.id = "c".repeat(64))),
        ("no new epoch", recover(|body| body.epoch = 0)),
        ("signed by a founder", {
            let founder = iroh::SecretKey::generate();
            let body = garden.body(|body| {
                body.founder = founder.public().to_string();
                body.epoch += 1;
            });
            sign(body, Signer::Founder, &founder)
        }),
        ("another recovery key", {
            let recovery = iroh::SecretKey::generate();
            let body = garden.body(|body| {
                body.recovery = recovery.public().to_string();
                body.epoch += 1;
            });
            sign(body, Signer::Recovery, &recovery)
        }),
    ] {
        assert_eq!(ended.verify(), Ok(()), "{why}");
        assert_eq!(copy(Some(ended)).verify(), Err(NOT_A_COPY), "{why}");
    }
    let mut unsigned = ended.clone();
    unsigned.signature = garden.record.signature.clone();
    assert_eq!(copy(Some(unsigned)).verify(), Err(NOT_A_COPY));
    let recovery_first = LinkedCopy {
        record: ended,
        ended: None,
    };
    assert_eq!(recovery_first.verify(), Err(NOT_A_COPY));
}
