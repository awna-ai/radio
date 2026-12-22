use super::*;
use crate::catch_up::{self, CaughtUp, Entry, Membership, RECORDS_MAX, Reply, Wanted, bucket};

struct Member {
    _temp: Temp,
    db: FleetDb,
    node: iroh::SecretKey,
    name: &'static str,
}
impl Member {
    fn key(&self) -> iroh::EndpointId {
        self.node.public()
    }
    fn entries(&self) -> Vec<Entry> {
        self.db.catch_up_entries(&self.key()).unwrap()
    }
    fn differing(&self, other: &Self) -> Vec<usize> {
        self.db
            .catch_up_digest(&self.key())
            .unwrap()
            .differing(&other.db.catch_up_digest(&other.key()).unwrap())
    }
    /// What this member asks of `other`, from the entries of the buckets that differ.
    fn wanted(&self, other: &Self, now: f64) -> Vec<Wanted> {
        let differing = self.differing(other);
        let theirs: Vec<_> = other
            .entries()
            .into_iter()
            .filter(|entry| differing.contains(&bucket(&entry.key).unwrap()))
            .collect();
        self.db
            .catch_up_wanted(&self.key(), &theirs, now)
            .unwrap()
    }
    fn pull(&mut self, other: &Self, now: f64) -> CaughtUp {
        let reply = other
            .db
            .catch_up_reply(&other.key(), &self.wanted(other, now))
            .unwrap();
        self.take(&reply, now)
    }
    fn take(&mut self, reply: &Reply, now: f64) -> CaughtUp {
        let own = self.key();
        self.db.apply_catch_up(&own, self.name, reply, now).unwrap()
    }
    fn apply(&mut self, record: &SignedRecord, now: f64) -> Result<Applied, &'static str> {
        let own = self.key();
        self.db.apply(&own, self.name, record, now)
    }
    fn record(&self, key: &iroh::SecretKey, name: &str, version: u64) -> ComputerRecord {
        computer_record(&self.db, key, name, version)
    }
}

fn founder() -> Member {
    let temp = Temp::new();
    let (db, node) = temp.found();
    Member {
        _temp: temp,
        db,
        node,
        name: "lantern",
    }
}
/// A computer that joined through `inviter`, and trusts it.
fn joined(inviter: &mut Member, name: &'static str, now: f64) -> (Member, SignedRecord) {
    let node = iroh::SecretKey::generate();
    let (code, _) = mint(&mut inviter.db, &inviter.node, now);
    let consent = membership::consent(
        &node,
        &code.fleet,
        &inviter.key().to_string(),
        name,
        &addr(),
    );
    let (answer, introduction) = inviter
        .db
        .admit(
            &inviter.node,
            inviter.name,
            &addr(),
            &code,
            &node.public(),
            name,
            &addr(),
            &consent,
            now,
        )
        .unwrap();
    let temp = Temp::new();
    let mut db = temp.open();
    db.joined(&node.public(), &code, &answer, now).unwrap();
    db.trust(inviter.name).unwrap();
    (
        Member {
            _temp: temp,
            db,
            node,
            name,
        },
        introduction.unwrap(),
    )
}
/// A key whose bucket is not in `taken`; the bucket is added to it.
fn key_outside(taken: &mut Vec<usize>) -> iroh::SecretKey {
    loop {
        let key = iroh::SecretKey::generate();
        let at = bucket(&key.public().to_string()).unwrap();
        if !taken.contains(&at) {
            taken.push(at);
            return key;
        }
    }
}
fn entry<'a>(entries: &'a [Entry], key: &iroh::EndpointId) -> Option<&'a Entry> {
    entries.iter().find(|entry| entry.key == key.to_string())
}
fn introduced(signer: &iroh::EndpointId, counter: u64) -> Option<Membership> {
    Some(Membership::Introduced {
        signer: signer.to_string(),
        counter,
    })
}
fn removed(signer: &iroh::EndpointId, counter: u64) -> Option<Membership> {
    Some(Membership::Removed {
        signer: signer.to_string(),
        counter,
    })
}

#[test]
fn a_personal_store_keeps_the_signed_records_it_signs_and_applies() {
    let mut a = founder();
    let (mut b, _) = joined(&mut a, "orchard", 10.0);
    let peer = iroh::SecretKey::generate();
    let introduction = admit_new(&mut a.db, &a.node, &peer, "meadow", 11.0).1.unwrap();
    b.apply(&introduction, 12.0).unwrap();
    for member in [&a, &b] {
        assert_eq!(
            entry(&member.entries(), &peer.public()).unwrap().membership,
            introduced(&a.key(), 2),
            "{}",
            member.name
        );
    }
    let (removal, _) = a.db.remove(&a.node, "meadow", 13.0).unwrap();
    b.apply(&removal, 14.0).unwrap();
    for member in [&a, &b] {
        assert_eq!(
            entry(&member.entries(), &peer.public()).unwrap().membership,
            removed(&a.key(), 3),
            "{}",
            member.name
        );
        assert_eq!(count(&member.db, "relay_outbox"), 0);
        assert_eq!(count(&member.db, "relay_push"), 0);
        assert!(member.db.relay_history().unwrap().history.is_empty());
    }
}

#[test]
fn a_removal_that_waited_for_its_introduction_stays_kept() {
    let mut a = founder();
    let inviter = iroh::SecretKey::generate();
    let peer = iroh::SecretKey::generate();
    computer(&a.db, &inviter.public(), "orchard", State::Accepted, None, &addr());
    let leave = removal(&a.db, &peer, &peer.public(), 1);
    let introduction = intro(&a.db, &inviter, &peer, "meadow", 1);
    assert_eq!(a.apply(&leave, 10.0), Ok(Applied::Held));
    assert_eq!(entry(&a.entries(), &peer.public()), None);
    assert_eq!(
        a.apply(&introduction, 11.0),
        Ok(Applied::Removed(peer.public()))
    );
    assert_eq!(
        entry(&a.entries(), &peer.public()).unwrap().membership,
        removed(&peer.public(), 1)
    );
}

#[test]
fn members_and_removals_without_a_signed_record_stay_out_of_the_digest() {
    let a = founder();
    let old = iroh::SecretKey::generate();
    let gone = iroh::SecretKey::generate();
    computer(&a.db, &old.public(), "orchard", State::Accepted, Some(&a.key()), &addr());
    tombstone(&a.db, &gone.public(), &a.key());
    assert!(a.entries().is_empty());
    store_computer_record(&a.db.conn, &a.record(&old, "orchard", 4)).unwrap();
    assert_eq!(
        a.entries(),
        [Entry {
            key: old.public().to_string(),
            membership: None,
            version: 4,
        }]
    );
}

#[test]
fn a_digest_covers_only_records_this_computer_would_serve() {
    for (state, name, listed) in [
        (State::Accepted, "orchard", true),
        (State::Pending, "orchard", false),
        (State::Blocked, "orchard", false),
        (State::Accepted, "meadow", false),
    ] {
        let a = founder();
        let peer = iroh::SecretKey::generate();
        computer(&a.db, &peer.public(), "orchard", state, None, &[]);
        store_computer_record(&a.db.conn, &a.record(&peer, name, 1)).unwrap();
        assert_eq!(a.entries().len(), usize::from(listed), "{state:?} {name}");
        let wanted = [Wanted {
            key: peer.public().to_string(),
            introduction: false,
            removal: false,
            record: true,
        }];
        let reply = a.db.catch_up_reply(&a.key(), &wanted).unwrap();
        assert_eq!(reply.computers.len(), usize::from(listed), "{state:?} {name}");
    }
}

#[test]
fn stores_that_differ_match_after_one_exchange() {
    let mut a = founder();
    let (mut b, joining) = joined(&mut a, "orchard", 10.0);
    let mut taken = vec![
        bucket(&a.key().to_string()).unwrap(),
        bucket(&b.key().to_string()).unwrap(),
    ];
    let [stays, leaves, news] = [(); 3].map(|()| key_outside(&mut taken));
    // Both computers know two members and hold the same record of one.
    for (key, name, now) in [(&leaves, "harbor", 11.0), (&news, "meadow", 12.0)] {
        let introduction = admit_new(&mut a.db, &a.node, key, name, now).1.unwrap();
        b.apply(&introduction, now).unwrap();
    }
    for member in [&mut a, &mut b] {
        let own = member.key();
        let record = member.record(&news, "meadow", 1);
        member.db.apply_computer(&own, &record).unwrap();
    }
    // The joiner keeps its own signed introduction once it is offered one.
    assert_eq!(b.pull(&a, 13.0).kept, 1);
    assert!(a.differing(&b).is_empty());
    assert_eq!(
        entry(&b.entries(), &b.key()).unwrap().membership,
        introduced(&a.key(), joining.counter())
    );

    // While b sleeps, a hears of one introduction, one removal and one newer record.
    let later = 13.0 + DAY;
    admit_new(&mut a.db, &a.node, &stays, "juniper", later);
    a.db.remove(&a.node, "harbor", later).unwrap();
    let own = a.key();
    let newer = a.record(&news, "meadow", 2);
    a.db.apply_computer(&own, &newer).unwrap();

    let mut changed = taken[2..].to_vec();
    changed.sort();
    assert_eq!(a.differing(&b), changed);
    assert_eq!(b.differing(&a), changed);

    let caught = b.pull(&a, later);
    assert_eq!(
        caught,
        CaughtUp {
            applied: vec![
                Applied::Added { pending: false },
                Applied::Removed(leaves.public())
            ],
            kept: 0,
            computers: vec![news.public().to_string()],
            dropped: vec![],
        }
    );
    assert!(a.differing(&b).is_empty());
    assert_eq!(b.db.standing(&stays.public()), Ok(Standing::Accepted));
    assert_eq!(b.db.standing(&leaves.public()), Ok(Standing::Refused));
    assert_eq!(b.db.computer_record(&news.public()), Ok(Some(newer)));
    assert!(b.wanted(&a, later).is_empty());
}

#[test]
fn bad_records_in_a_reply_are_dropped_and_the_rest_apply() {
    let mut a = founder();
    let (mut b, _) = joined(&mut a, "orchard", 10.0);
    let known = iroh::SecretKey::generate();
    let good = iroh::SecretKey::generate();
    let introduction = admit_new(&mut a.db, &a.node, &known, "harbor", 11.0).1.unwrap();
    b.apply(&introduction, 11.0).unwrap();
    let stranger = iroh::SecretKey::generate();
    let other = founder();

    let mut forged = intro(&a.db, &a.node, &iroh::SecretKey::generate(), "cedar", 50);
    forged.signature = "0".repeat(128);
    let elsewhere = intro(&other.db, &a.node, &iroh::SecretKey::generate(), "maple", 51);
    let unknown = intro(&a.db, &stranger, &iroh::SecretKey::generate(), "willow", 1);
    let grab = removal(&a.db, &stranger, &known.public(), 2);
    let wanted_introduction = admit_new(&mut a.db, &a.node, &good, "juniper", 12.0)
        .1
        .unwrap();

    let mut bent = a.record(&known, "harbor", 9);
    bent.body.version = 10;
    let abroad = other.record(&known, "harbor", 9);
    let nobody = a.record(&stranger, "willow", 1);
    let fresh = a.record(&known, "harbor", 2);

    let caught = b.take(
        &Reply {
            membership: vec![forged, elsewhere, unknown, grab, wanted_introduction],
            computers: vec![bent, abroad, nobody, fresh.clone()],
        },
        13.0,
    );
    assert_eq!(caught.applied, [Applied::Added { pending: false }]);
    assert_eq!(caught.kept, 0);
    assert_eq!(caught.computers, [known.public().to_string()]);
    assert_eq!(
        caught.dropped,
        [
            "the membership record's signature does not verify",
            "the record is for another fleet",
            "the inviter is not accepted here",
            "the signer is not accepted here",
            "the computer record's signature does not verify",
            "the record is for another fleet",
            "the computer is not accepted",
        ]
    );
    assert_eq!(b.db.standing(&good.public()), Ok(Standing::Accepted));
    assert_eq!(b.db.standing(&known.public()), Ok(Standing::Accepted));
    assert_eq!(b.db.computer_record(&known.public()), Ok(Some(fresh)));
    assert_eq!(b.db.computer_record(&stranger.public()), Ok(None));
}

#[test]
fn a_caught_up_record_needs_no_announcement_but_an_accepted_computer() {
    for (state, applied) in [
        (State::Accepted, true),
        (State::Pending, false),
        (State::Blocked, false),
    ] {
        let mut a = founder();
        let peer = iroh::SecretKey::generate();
        computer(&a.db, &peer.public(), "orchard", state, None, &addr());
        let record = a.record(&peer, "orchard", 3);
        let entry = Entry {
            key: peer.public().to_string(),
            membership: None,
            version: 3,
        };
        assert_eq!(
            a.db.catch_up_wanted(&a.key(), &[entry], 10.0).unwrap().len(),
            usize::from(applied),
            "{state:?}"
        );
        let reply = Reply {
            membership: vec![],
            computers: vec![record.clone(), record],
        };
        let caught = a.take(&reply, 10.0);
        assert_eq!(caught.computers.len(), usize::from(applied), "{state:?}");
        assert_eq!(
            caught.dropped.last(),
            Some(&if applied {
                "the computer record is not newer"
            } else {
                "the computer is not accepted"
            })
        );
    }
}

#[test]
fn a_known_change_keeps_only_a_signature_that_had_the_right() {
    let a_key = iroh::SecretKey::generate();
    let other = iroh::SecretKey::generate();
    let peer = iroh::SecretKey::generate();
    let gone = iroh::SecretKey::generate();
    let start = || {
        let member = founder();
        computer(&member.db, &a_key.public(), "orchard", State::Accepted, None, &addr());
        computer(&member.db, &other.public(), "meadow", State::Accepted, None, &addr());
        computer(
            &member.db,
            &peer.public(),
            "harbor",
            State::Accepted,
            Some(&a_key.public()),
            &addr(),
        );
        tombstone(&member.db, &gone.public(), &a_key.public());
        member
    };
    for (right, signer) in [(true, &a_key), (false, &other)] {
        let mut member = start();
        let reply = Reply {
            membership: vec![
                intro(&member.db, signer, &peer, "harbor", 1),
                removal(&member.db, signer, &gone.public(), 2),
            ],
            computers: vec![],
        };
        let theirs = [
            Entry {
                key: peer.public().to_string(),
                membership: introduced(&signer.public(), 1),
                version: 0,
            },
            Entry {
                key: gone.public().to_string(),
                membership: removed(&signer.public(), 2),
                version: 0,
            },
        ];
        let wanted = member
            .db
            .catch_up_wanted(&member.key(), &theirs, 10.0)
            .unwrap();
        assert_eq!(wanted.len(), if right { 2 } else { 0 });
        let caught = member.take(&reply, 10.0);
        assert_eq!(caught.kept, if right { 2 } else { 0 });
        assert!(caught.applied.is_empty());
        assert_eq!(member.entries().len(), if right { 2 } else { 0 });
        // Keeping a signature is not a new introduction: it uses up none of the day's three.
        assert_eq!(count(&member.db, "records"), 0);
        // A second copy adds nothing.
        assert_eq!(member.take(&reply, 11.0).kept, 0);
        // A signature is still checked before it is kept.
        let mut member = start();
        let mut forged = reply.clone();
        for record in &mut forged.membership {
            record.signature = "0".repeat(128);
        }
        assert_eq!(member.take(&forged, 10.0).kept, 0);
        assert!(member.entries().is_empty());
    }
    // The founder and the computer itself can always have removed it.
    for leaving in [false, true] {
        let mut member = start();
        let founding = member.node.clone();
        let signer = if leaving { &gone } else { &founding };
        let record = removal(&member.db, signer, &gone.public(), 9);
        let reply = Reply {
            membership: vec![record],
            computers: vec![],
        };
        assert_eq!(member.take(&reply, 10.0).kept, 1, "{leaving}");
    }
}

#[test]
fn a_missed_removal_brings_the_introduction_its_signer_needs() {
    let mut a = founder();
    let (mut b, joining) = joined(&mut a, "orchard", 10.0);
    let (mut c, _) = joined(&mut a, "harbor", 11.0);
    c.db.trust("orchard").unwrap();
    assert_eq!(joining.counter(), 1);
    // b invites and removes a computer while c sleeps; neither b nor its peer is the founder.
    let peer = iroh::SecretKey::generate();
    admit_new(&mut b.db, &b.node, &peer, "meadow", 12.0);
    b.db.remove(&b.node, "meadow", 13.0).unwrap();
    let wanted: Vec<_> = c
        .wanted(&b, 14.0)
        .into_iter()
        .filter(|wanted| wanted.key == peer.public().to_string())
        .collect();
    assert_eq!(
        wanted,
        [Wanted {
            key: peer.public().to_string(),
            introduction: true,
            removal: true,
            record: false,
        }]
    );
    let caught = c.pull(&b, 14.0);
    assert_eq!(
        caught.applied,
        [
            Applied::Added { pending: false },
            Applied::Removed(peer.public())
        ]
    );
    assert_eq!(count(&c.db, "held"), 0);
    assert_eq!(c.db.standing(&peer.public()), Ok(Standing::Refused));
}

#[test]
fn a_computer_removed_while_it_slept_leaves_the_fleet() {
    let mut a = founder();
    let (mut b, _) = joined(&mut a, "orchard", 10.0);
    a.db.remove(&a.node, "orchard", 11.0).unwrap();
    let caught = b.pull(&a, 12.0);
    assert_eq!(caught.applied, [Applied::LeftFleet]);
    assert_eq!(b.db.fleet(), Ok(None));
    for table in ["membership_records", "fleet_records", "computers"] {
        assert_eq!(count(&b.db, table), 0, "{table}");
    }
}

#[test]
fn what_would_be_refused_is_not_asked_for() {
    let mut a = founder();
    let own = a.key();
    let trusted = iroh::SecretKey::generate();
    let blocked = iroh::SecretKey::generate();
    computer(&a.db, &trusted.public(), "orchard", State::Accepted, None, &addr());
    computer(&a.db, &blocked.public(), "meadow", State::Blocked, None, &addr());
    let seen = intro(&a.db, &trusted, &iroh::SecretKey::generate(), "harbor", 1);
    a.apply(&seen, 10.0).unwrap();
    let from = |signer: &iroh::SecretKey, counter| Entry {
        key: iroh::SecretKey::generate().public().to_string(),
        membership: introduced(&signer.public(), counter),
        version: 1,
    };
    // One of three introductions a day is used, so two of these are asked for.
    let mut theirs: Vec<_> = (2..7).map(|counter| from(&trusted, counter)).collect();
    theirs.push(from(&blocked, 1));
    theirs.push(from(&a.node, 90));
    // Seen before, so already refused or applied.
    theirs.push(from(&trusted, 1));
    let wanted = a.db.catch_up_wanted(&own, &theirs, 11.0).unwrap();
    let keys: Vec<_> = wanted.iter().map(|w| w.key.as_str()).collect();
    assert_eq!(keys, [theirs[0].key.as_str(), theirs[1].key.as_str()]);
    assert!(wanted.iter().all(|w| w.introduction && w.record && !w.removal));
    // Nothing is asked for a key that is not one, a counter no store holds, this computer's own
    // record, or a record no newer than the one held.
    let theirs = [
        Entry {
            key: "nope".into(),
            membership: None,
            version: 1,
        },
        Entry {
            membership: removed(&trusted.public(), u64::MAX),
            version: 0,
            ..from(&trusted, 1)
        },
        Entry {
            key: own.to_string(),
            membership: None,
            version: 9,
        },
        Entry {
            key: trusted.public().to_string(),
            membership: None,
            version: 0,
        },
    ];
    assert_eq!(a.db.catch_up_wanted(&own, &theirs, 11.0), Ok(vec![]));
}

#[test]
fn a_request_and_a_reply_are_bounded() {
    let mut a = founder();
    let own = a.key();
    let theirs: Vec<_> = (0..RECORDS_MAX + 5)
        .map(|counter| Entry {
            key: iroh::SecretKey::generate().public().to_string(),
            membership: removed(&own, counter as u64 + 1),
            version: 0,
        })
        .collect();
    let mut b = joined(&mut a, "orchard", 10.0).0;
    let wanted = b.db.catch_up_wanted(&b.key(), &theirs, 11.0).unwrap();
    assert_eq!(wanted.len(), RECORDS_MAX);

    // Records too big for one reply stop at its byte cap, membership first.
    let mut wanted = vec![];
    let mut size = 0;
    for n in 0..24 {
        let key = iroh::SecretKey::generate();
        let name = format!("computer-{n}");
        computer(&a.db, &key.public(), &name, State::Accepted, None, &[]);
        let mut body = a.record(&key, &name, 1).body;
        body.apps = (0..APPS_MAX)
            .map(|app| (format!("app{app}"), "x".repeat(SECTION_MAX)))
            .collect();
        let record = computer_record::sign(body, &key);
        size = serde_json::to_vec(&record).unwrap().len();
        store_computer_record(&a.db.conn, &record).unwrap();
        wanted.push(Wanted {
            key: key.public().to_string(),
            introduction: false,
            removal: false,
            record: true,
        });
    }
    wanted.push(Wanted {
        key: b.key().to_string(),
        introduction: true,
        removal: false,
        record: false,
    });
    let reply = a.db.catch_up_reply(&own, &wanted).unwrap();
    assert_eq!(reply.membership.len(), 1);
    let first = serde_json::to_vec(&reply.membership[0]).unwrap().len();
    assert_eq!(
        reply.computers.len(),
        (catch_up::BYTES_MAX - first) / size
    );
    assert!(reply.computers.len() < 24);
    // Naming a key twice sends its record once.
    let twice = vec![wanted[24].clone(), wanted[24].clone(), wanted[0].clone(), wanted[0].clone()];
    let reply = a.db.catch_up_reply(&own, &twice).unwrap();
    assert_eq!((reply.membership.len(), reply.computers.len()), (1, 1));

    let record = reply.membership[0].clone();
    let own = b.key();
    let too_many = Reply {
        membership: vec![record; RECORDS_MAX + 1],
        computers: vec![],
    };
    assert_eq!(
        b.db.apply_catch_up(&own, "orchard", &too_many, 12.0),
        Err("the catch-up reply is too large")
    );
}

#[test]
fn a_shared_computer_neither_offers_nor_takes_app_sections() {
    let mut a = founder();
    let own = a.key();
    let peer = iroh::SecretKey::generate();
    computer(&a.db, &peer.public(), "orchard", State::Accepted, None, &[]);
    let mut body = a.record(&peer, "orchard", 1).body;
    body.apps.insert("planner".into(), "x".into());
    let record = computer_record::sign(body, &peer);
    let reply = Reply {
        membership: vec![],
        computers: vec![record.clone()],
    };
    a.db.set_shared_computer(true).unwrap();
    assert_eq!(
        a.take(&reply, 10.0).dropped,
        ["a shared computer takes no app sections"]
    );
    store_computer_record(&a.db.conn, &record).unwrap();
    let wanted = [Wanted {
        key: peer.public().to_string(),
        introduction: false,
        removal: false,
        record: true,
    }];
    for shared in [true, false] {
        a.db.set_shared_computer(shared).unwrap();
        let expected = usize::from(!shared);
        assert_eq!(a.entries().len(), expected, "{shared}");
        let reply = a.db.catch_up_reply(&own, &wanted).unwrap();
        assert_eq!(reply.computers.len(), expected, "{shared}");
    }
}

#[test]
fn catch_up_is_only_for_the_personal_network() {
    let temp = Temp::new();
    let mut db = temp.open();
    let node = iroh::SecretKey::generate();
    let own = node.public();
    let check = |db: &mut FleetDb, error| {
        assert_eq!(db.catch_up_entries(&own), Err(error));
        assert_eq!(db.catch_up_digest(&own), Err(error));
        assert_eq!(db.catch_up_wanted(&own, &[], 1.0), Err(error));
        assert_eq!(db.catch_up_reply(&own, &[]), Err(error));
        assert_eq!(
            db.apply_catch_up(&own, "lantern", &Reply::default(), 1.0),
            Err(error)
        );
    };
    check(&mut db, "not in a fleet");
    db.found(&node, "garden", &temp.link()).unwrap();
    db.conn.execute("DELETE FROM networks", []).unwrap();
    check(&mut db, "not a personal fleet");
}
