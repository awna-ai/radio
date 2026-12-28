use super::linked_tests::Side;
use super::moderation_tests::{Garden, public};
use super::*;
use crate::link_ask::{LinkAsk, LinkAskBody, sign_ask};

const FOUNDER_ONLY: &str = "only the founder changes the network's record";
const NOT_A_MEMBER: &str = "not a member";
const NOT_ASKED: &str = "that network didn't ask to link";
const TOO_MANY: &str = "too many asks to link are waiting";

impl Garden {
    fn fleet(&self) -> FleetRecord {
        self.db.fleet().unwrap().unwrap()
    }

    /// Cedar, a member here, founded `side` and asks for it.
    fn asked(&mut self, side: &mut Side) -> LinkAsk {
        let ask = side
            .db
            .ask_to_link(&side.founder, &self.cedar.public(), &self.fleet())
            .unwrap();
        assert_eq!(self.db.take_link_ask(&ask, &self.cedar.public()), Ok(true));
        ask
    }

    fn agrees(&mut self, ask: &LinkAsk) -> Result<FleetRecord, &'static str> {
        let entry = ask.body.record.body.link_entry();
        self.db.agree_to_link(&self.founder, &ask.body.from, &entry)
    }

    /// The recovery key names cedar the founder, on cedar's own computer.
    fn recovers(&mut self) -> FleetRecord {
        let record = self.recovered(&self.cedar);
        self.db.store_record(&record).unwrap();
        self.db
            .conn
            .execute("UPDATE local SET own_key = ?1", [public(&self.cedar)])
            .unwrap();
        record
    }
}

fn open(side: &Side) -> Vec<LinkAsk> {
    let asks = side.db.open_link_asks().unwrap();
    asks.into_iter().map(|(_, ask)| ask).collect()
}

#[test]
fn an_ask_waits_until_it_is_agreed_to_and_then_both_founders_have_signed() {
    let (mut garden, mut orchard) = (Garden::new(), Side::new('b', "orchard"));
    let before = garden.fleet();
    let ask = garden.asked(&mut orchard);
    assert_eq!(ask.body.record, orchard.record());
    assert_eq!(garden.db.link_asks(), Ok(vec![ask.clone()]));
    let network = garden.fleet().body.id;
    assert_eq!(orchard.db.open_link_asks(), Ok(vec![(network, ask.clone())]));
    // Asking signs nothing on either side.
    assert_eq!(garden.fleet(), before);
    assert!(orchard.record().body.links.is_empty());
    assert_eq!(
        orchard.db.settle_link_ask(&orchard.founder, &before),
        Ok(None)
    );
    assert_eq!(open(&orchard), std::slice::from_ref(&ask));

    let agreed = garden.agrees(&ask).unwrap();
    assert_eq!(agreed, garden.fleet());
    assert_eq!(agreed.body.links, [orchard.record().body.link_entry()]);
    assert_eq!(garden.db.link_asks(), Ok(vec![]));
    assert_eq!(garden.agrees(&ask), Err(NOT_ASKED));

    let signed = orchard.db.settle_link_ask(&orchard.founder, &agreed);
    let signed = signed.unwrap().unwrap();
    assert_eq!(signed, orchard.record());
    assert_eq!(signed.body.links, [agreed.body.link_entry()]);
    assert!(orchard.only().agreed);
    assert!(open(&orchard).is_empty());
    assert_eq!(
        orchard.db.settle_link_ask(&orchard.founder, &agreed),
        Ok(None)
    );
    // And the garden counts it once the orchard's new record is brought there.
    assert!(!garden.db.linked_networks().unwrap()[0].agreed);
    let other = garden.db.other_side().unwrap();
    let copy = orchard.db.copy_for(&other).unwrap().unwrap();
    assert_eq!(garden.db.apply_linked(&copy), Ok(true));
    assert!(garden.db.linked_networks().unwrap()[0].agreed);
}

#[test]
fn declining_and_taking_back_leave_both_networks_apart() {
    let (mut garden, mut orchard) = (Garden::new(), Side::new('b', "orchard"));
    let (birch, cedar, maple) = (
        garden.founder.clone(),
        garden.cedar.clone(),
        garden.maple.public(),
    );
    let id = orchard.record().body.id;
    let ask = garden.asked(&mut orchard);
    let before = (garden.fleet(), orchard.record());
    garden
        .db
        .decline_link_ask(&birch, &public(&cedar), &id)
        .unwrap();
    assert_eq!(garden.db.link_asks(), Ok(vec![]));
    assert_eq!(
        garden.db.decline_link_ask(&birch, &public(&cedar), &id),
        Err(NOT_ASKED)
    );
    assert_eq!(garden.agrees(&ask), Err(NOT_ASKED));

    assert_eq!(garden.db.take_link_ask(&ask, &cedar.public()), Ok(true));
    // Only the member that asked takes it back.
    assert_eq!(garden.db.take_back_link_ask(&maple, &id), Ok(false));
    assert_eq!(garden.db.link_asks(), Ok(vec![ask.clone()]));
    assert_eq!(
        garden.db.take_back_link_ask(&cedar.public(), &id),
        Ok(true)
    );
    assert_eq!(garden.db.link_asks(), Ok(vec![]));
    assert_eq!((garden.fleet(), orchard.record()), before);

    // Taken back here and not heard there: agreeing links nothing.
    assert_eq!(garden.db.take_link_ask(&ask, &cedar.public()), Ok(true));
    let network = garden.fleet().body.id;
    let founder = orchard.founder.clone();
    assert_eq!(orchard.db.close_link_ask(&founder, &network), Ok(true));
    assert_eq!(orchard.db.close_link_ask(&founder, &network), Ok(false));
    let agreed = garden.agrees(&ask).unwrap();
    assert_eq!(orchard.db.settle_link_ask(&founder, &agreed), Ok(None));
    assert_eq!(orchard.record(), before.1);
}

#[test]
fn no_key_but_a_founders_makes_or_answers_an_ask() {
    let (mut garden, mut orchard) = (Garden::new(), Side::new('b', "orchard"));
    let (cedar, network) = (garden.cedar.clone(), garden.fleet());
    let id = orchard.record().body.id;
    let entry = orchard.record().body.link_entry();
    for key in [&cedar, &garden.founder] {
        assert_eq!(
            orchard.db.ask_to_link(key, &cedar.public(), &network),
            Err(FOUNDER_ONLY)
        );
    }
    let ask = garden.asked(&mut orchard);
    for key in [cedar.clone(), orchard.founder.clone()] {
        let (from, db) = (public(&cedar), &mut garden.db);
        assert_eq!(db.agree_to_link(&key, &from, &entry), Err(FOUNDER_ONLY));
        assert_eq!(db.decline_link_ask(&key, &from, &id), Err(FOUNDER_ONLY));
    }
    assert_eq!(garden.db.link_asks(), Ok(vec![ask.clone()]));
    let agreed = garden.agrees(&ask).unwrap();
    assert_eq!(
        orchard.db.settle_link_ask(&cedar, &agreed),
        Err(FOUNDER_ONLY)
    );
    assert_eq!(
        orchard.db.close_link_ask(&cedar, &network.body.id),
        Err(FOUNDER_ONLY)
    );
    assert_eq!(open(&orchard), [ask]);
}

#[test]
fn an_ask_is_taken_only_by_the_founder_it_was_made_to_and_from_the_member_that_made_it() {
    let (mut garden, mut orchard) = (Garden::new(), Side::new('b', "orchard"));
    let (cedar, maple) = (garden.cedar.clone(), garden.maple.clone());
    let fleet = garden.fleet();
    let sound = orchard
        .db
        .ask_to_link(&orchard.founder, &cedar.public(), &fleet)
        .unwrap();
    // Maple may see the ask, but can't hand it over as its own, nor cedar's under its own key.
    assert_eq!(
        garden.db.take_link_ask(&sound, &maple.public()),
        Err(NOT_A_MEMBER)
    );
    let stranger = iroh::SecretKey::generate();
    let by = |member: &iroh::SecretKey, change: fn(&mut LinkAskBody)| {
        let mut body = sound.body.clone();
        body.from = public(member);
        change(&mut body);
        sign_ask(body, &orchard.founder)
    };
    assert_eq!(
        garden
            .db
            .take_link_ask(&by(&stranger, |_| ()), &stranger.public()),
        Err(NOT_A_MEMBER)
    );
    let elsewhere = by(&cedar, |body| body.to = "c".repeat(64));
    assert_eq!(
        garden.db.take_link_ask(&elsewhere, &cedar.public()),
        Err("not an ask to link with this network")
    );
    let own = LinkAskBody {
        from: public(&cedar),
        to: fleet.body.link_entry(),
        record: fleet,
    };
    let own = sign_ask(own, &garden.founder);
    assert_eq!(
        garden.db.take_link_ask(&own, &cedar.public()),
        Err("not an ask to link with this network")
    );
    // Cedar has the orchard's record as any of its members does, and not its founder's key.
    let forged = sign_ask(sound.body.clone(), &cedar);
    assert_eq!(
        garden.db.take_link_ask(&forged, &cedar.public()),
        Err("not an ask to link two networks")
    );
    let (_temp, mut member) = garden.member_store();
    assert_eq!(
        member.take_link_ask(&sound, &cedar.public()),
        Err("only the network's founder is asked to link")
    );
    assert_eq!(garden.db.link_asks(), Ok(vec![]));
    assert_eq!(garden.db.take_link_ask(&sound, &cedar.public()), Ok(true));
    assert_eq!(garden.db.take_link_ask(&sound, &cedar.public()), Ok(false));
}

#[test]
fn one_member_has_few_asks_waiting_and_a_network_has_a_limit() {
    let mut garden = Garden::new();
    let cedar = garden.cedar.clone();
    let fleet = garden.fleet();
    let ask = |member: &iroh::SecretKey, id: &str, version: u64| {
        let founder = iroh::SecretKey::generate();
        let (record, _) = fleet::found_network(&founder, id, "orchard").unwrap();
        let mut body = record.body;
        body.version = version;
        let body = LinkAskBody {
            from: public(member),
            to: fleet.body.link_entry(),
            record: fleet::sign(body, fleet::Signer::Founder, &founder),
        };
        sign_ask(body, &founder)
    };
    let id = |n: usize| format!("{n:064x}");
    let mut asks: Vec<_> = (0..LINK_ASKS_PER_MEMBER)
        .map(|n| ask(&cedar, &id(n), 1))
        .collect();
    for ask in &asks {
        assert_eq!(garden.db.take_link_ask(ask, &cedar.public()), Ok(true));
    }
    let more = ask(&cedar, &id(99), 1);
    assert_eq!(
        garden.db.take_link_ask(&more, &cedar.public()),
        Err(TOO_MANY)
    );
    // Asking again for the same network takes the earlier ask's place.
    asks.remove(0);
    asks.push(ask(&cedar, &id(0), 2));
    assert_eq!(
        garden.db.take_link_ask(&asks[3], &cedar.public()),
        Ok(true)
    );
    assert_eq!(garden.db.link_asks(), Ok(asks.clone()));

    // Asks from more members than this test lets in, up to the network's limit.
    let text = serde_json::to_string(&asks[0]).unwrap();
    garden
        .db
        .conn
        .execute(
            "INSERT INTO link_asks (member, network, entry, ask)
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
             SELECT ?2, printf('%064d', 1000 + i), ?3, ?4 FROM n",
            params![
                (LINK_ASKS_MAX - LINK_ASKS_PER_MEMBER) as i64,
                public(&cedar),
                fleet.body.link_entry(),
                text
            ],
        )
        .unwrap();
    let maple = garden.maple.clone();
    let from_maple = ask(&maple, &id(5), 1);
    assert_eq!(
        garden.db.take_link_ask(&from_maple, &maple.public()),
        Err(TOO_MANY)
    );
    garden
        .db
        .take_back_link_ask(&cedar.public(), &id(1))
        .unwrap();
    assert_eq!(
        garden.db.take_link_ask(&from_maple, &maple.public()),
        Ok(true)
    );
}

#[test]
fn a_founder_has_as_many_asks_open_as_a_network_has_links() {
    let mut orchard = Side::new('f', "orchard");
    let (founder, member) = (orchard.founder.clone(), iroh::SecretKey::generate());
    let others: Vec<_> = "012345678"
        .chars()
        .map(|id| Side::new(id, "library").record())
        .collect();
    let mut ask = |other| {
        orchard
            .db
            .ask_to_link(&founder, &member.public(), other)
            .map(drop)
    };
    for other in &others[..OPEN_LINK_ASKS_MAX] {
        assert_eq!(ask(other), Ok(()));
    }
    let full = Err("too many asks to link are open; at most 8");
    assert_eq!(ask(&others[8]), full);
    assert_eq!(ask(&others[0]), Ok(()), "the same network again");
    let own = orchard.record();
    assert_eq!(
        orchard
            .db
            .ask_to_link(&founder, &member.public(), &own)
            .map(drop),
        Err("a network can't be linked with itself")
    );
}

#[test]
fn a_new_founder_signs_its_own_record_before_it_asks_or_agrees() {
    let (mut garden, mut orchard) = (Garden::new(), Side::new('b', "orchard"));
    let recovered = orchard.recover(&iroh::SecretKey::generate());
    let ask = garden.asked(&mut orchard);
    assert_eq!(ask.body.record, orchard.record());
    assert_eq!(ask.body.record.signer, fleet::Signer::Founder);
    assert_eq!(ask.body.record.body.version, recovered.body.version + 1);
    let agreed = garden.agrees(&ask).unwrap();
    assert_eq!(agreed.signer, fleet::Signer::Founder);

    // The garden's own founder is replaced after agreeing, and before the orchard signs.
    let named = garden.recovers();
    let founder = orchard.founder.clone();
    assert_eq!(orchard.db.settle_link_ask(&founder, &named), Ok(None));
    // Nor for what the new founder signs, which still names the orchard: it was never asked.
    let mut body = named.body;
    body.version += 1;
    let signed = fleet::sign(body, fleet::Signer::Founder, &garden.cedar);
    assert_eq!(orchard.db.settle_link_ask(&founder, &signed), Ok(None));
    assert!(orchard.record().body.links.is_empty());
}

#[test]
fn a_new_founder_is_answerable_for_no_ask_made_by_or_to_the_one_before() {
    let (mut garden, mut orchard) = (Garden::new(), Side::new('b', "orchard"));
    let ask = garden.asked(&mut orchard);
    let agreed = garden.agrees(&ask).unwrap();
    // The orchard's founder is replaced while its ask is open.
    orchard.recover(&iroh::SecretKey::generate());
    assert!(open(&orchard).is_empty());
    let founder = orchard.founder.clone();
    assert_eq!(orchard.db.settle_link_ask(&founder, &agreed), Ok(None));

    let mut library = Side::new('c', "library");
    garden.asked(&mut library);
    garden.recovers();
    assert_eq!(garden.db.link_asks(), Ok(vec![]));
}

#[test]
fn an_ask_from_a_founder_known_here_to_be_replaced_is_not_taken() {
    let (mut garden, mut orchard) = (Garden::new(), Side::new('b', "orchard"));
    let ask = garden.asked(&mut orchard);
    garden.agrees(&ask).unwrap();
    let recovered = orchard.recover(&iroh::SecretKey::generate());
    assert_eq!(garden.db.apply_linked_record(&recovered), Ok(true));
    let (birch, cedar) = (garden.founder.clone(), garden.cedar.public());
    let newer = "that network has a newer founder than the one who signed this";
    assert_eq!(garden.db.take_link_ask(&ask, &cedar), Err(newer));
    let linked = garden.db.link_network(&birch, &ask.body.record);
    assert_eq!(linked, Err(newer));
    // The new founder's is, and takes the old entry's place.
    let ask = garden.asked(&mut orchard);
    let agreed = garden.agrees(&ask).unwrap();
    assert_eq!(agreed.body.links, [orchard.record().body.link_entry()]);
}

#[test]
fn a_founder_agrees_only_to_the_ask_it_was_shown() {
    let (mut garden, orchard) = (Garden::new(), Side::new('b', "orchard"));
    let mut other = Side::new('b', "orchard");
    let entry = orchard.record().body.link_entry();
    let ask = garden.asked(&mut other);
    let (birch, cedar) = (garden.founder.clone(), public(&garden.cedar));
    assert_eq!(
        garden.db.agree_to_link(&birch, &cedar, &entry),
        Err(NOT_ASKED)
    );
    assert_eq!(garden.db.link_asks(), Ok(vec![ask]));
}

#[test]
fn a_link_that_was_ended_is_not_made_again_by_an_ask_left_open() {
    let (mut garden, mut orchard) = (Garden::new(), Side::new('b', "orchard"));
    let founder = orchard.founder.clone();
    let cedar = garden.cedar.public();
    let ask = garden.asked(&mut orchard);
    let agreed = garden.agrees(&ask).unwrap();
    // The orchard signed without waiting for the answer, which closes its ask.
    orchard.link(&agreed).unwrap();
    assert!(open(&orchard).is_empty());

    // It asks once more, and then ends the link before the answer is in.
    orchard.db.ask_to_link(&founder, &cedar, &agreed).unwrap();
    let entry = agreed.body.link_entry();
    orchard.db.unlink_network(&founder, &entry).unwrap();
    assert!(open(&orchard).is_empty());
    assert_eq!(orchard.db.settle_link_ask(&founder, &agreed), Ok(None));

    // Nor by one it made to a newer founder than the entry it ends is for.
    let old = orchard.link(&agreed).unwrap().body.links[0].clone();
    let recovered = garden.recovers();
    assert_eq!(orchard.db.apply_linked_record(&recovered), Ok(true));
    let mut body = recovered.body;
    body.version += 1;
    let newer = fleet::sign(body, fleet::Signer::Founder, &garden.cedar);
    orchard.db.ask_to_link(&founder, &cedar, &newer).unwrap();
    assert_eq!(open(&orchard).len(), 1);
    orchard.db.unlink_network(&founder, &old).unwrap();
    assert!(open(&orchard).is_empty());
}

#[test]
fn a_computer_that_is_no_longer_a_member_has_no_ask_waiting() {
    let (mut garden, mut orchard) = (Garden::new(), Side::new('b', "orchard"));
    let (birch, cedar) = (garden.founder.clone(), garden.cedar.clone());
    let ask = garden.asked(&mut orchard);
    let hidden = "UPDATE computers SET state = 'blocked' WHERE key = ?1";
    assert_eq!(garden.db.conn.execute(hidden, [public(&cedar)]), Ok(1));
    assert_eq!(garden.db.link_asks(), Ok(vec![]));
    assert_eq!(garden.agrees(&ask), Err(NOT_ASKED));
    garden.db.remove(&birch, &public(&cedar), 20.0).unwrap();
    let left: i64 = garden
        .db
        .conn
        .query_row("SELECT count(*) FROM link_asks", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn a_store_from_before_asks_keeps_its_links_and_forgetting_drops_the_asks() {
    let (mut garden, mut orchard) = (Garden::new(), Side::new('b', "orchard"));
    let ask = garden.asked(&mut orchard);
    garden.agrees(&ask).unwrap();
    let agreed = garden.fleet();
    orchard
        .db
        .settle_link_ask(&orchard.founder, &agreed)
        .unwrap();
    let kept = orchard.only();
    // An earlier version kept a recovery's record alone, and may have it for another network.
    let mut library = Side::new('c', "library");
    orchard.link(&library.record()).unwrap();
    let recovered = library.recover(&iroh::SecretKey::generate());
    assert_eq!(orchard.db.apply_linked_record(&recovered), Ok(true));
    orchard
        .db
        .conn
        .execute_batch(
            "UPDATE linked_networks SET record = ended WHERE ended IS NOT NULL;
             DROP TABLE link_asks; DROP TABLE open_link_asks;
             ALTER TABLE linked_networks DROP COLUMN ended; PRAGMA user_version = 34;",
        )
        .unwrap();
    let path = orchard.temp.path();
    orchard.db = FleetDb::open(&path).unwrap();
    assert_eq!(stored_version(&path).unwrap(), SCHEMA_VERSION);
    let linked = orchard.db.linked_networks().unwrap();
    assert_eq!((linked.len(), &linked[0]), (2, &kept));
    assert_eq!((&linked[1].record, linked[1].agreed), (&None, false));
    let founder = orchard.founder.clone();
    orchard
        .db
        .unlink_network(&founder, &linked[1].entry)
        .unwrap();
    let member = garden.cedar.public();
    orchard
        .db
        .ask_to_link(&founder, &member, &library.record())
        .unwrap();
    assert_eq!(open(&orchard).len(), 1);
    let conn = &orchard.db.conn;
    conn.execute(
        "INSERT INTO link_asks (member, network, entry, ask)
         SELECT ?1, network, entry, ask FROM open_link_asks",
        [public(&garden.cedar)],
    )
    .unwrap();
    orchard.db.forget().unwrap();
    assert!(open(&orchard).is_empty());
    let left = "SELECT count(*) FROM link_asks";
    let left: i64 = orchard
        .db
        .conn
        .query_row(left, [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0);
}
