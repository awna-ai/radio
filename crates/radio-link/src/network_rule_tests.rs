use super::*;
use crate::{
    fleet,
    membership::{self, RecordBody},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct View {
    members: BTreeMap<String, Option<String>>,
    removed: BTreeSet<String>,
    blocked: BTreeSet<String>,
    seen: BTreeSet<(String, u64)>,
    admissions: u64,
    held: BTreeMap<String, String>,
    held_from: u64,
    held_total: u64,
}
impl NetworkView for View {
    fn seen(&self, signer: &str, counter: u64) -> Result<bool, &'static str> {
        Ok(self.seen.contains(&(signer.into(), counter)))
    }
    fn removed(&self, key: &str) -> Result<bool, &'static str> {
        Ok(self.removed.contains(key))
    }
    fn member(&self, key: &str) -> Result<Option<Option<String>>, &'static str> {
        Ok(self.members.get(key).cloned())
    }
    fn blocked(&self, key: &str) -> Result<bool, &'static str> {
        Ok(self.blocked.contains(key))
    }
    fn admissions_last_hour(&self, _: &str) -> Result<u64, &'static str> {
        Ok(self.admissions)
    }
    fn held_for(&self, subject: &str, inviter: &str) -> Result<Option<String>, &'static str> {
        Ok(self
            .held
            .get(subject)
            .filter(|s| s.as_str() == subject || s.as_str() == inviter)
            .cloned())
    }
    fn held_from(&self, _: &str) -> Result<u64, &'static str> {
        Ok(self.held_from)
    }
    fn held_total(&self) -> Result<u64, &'static str> {
        Ok(self.held_total)
    }
}
fn intro(
    fleet: &FleetRecord,
    inviter: &iroh::SecretKey,
    newcomer: &iroh::SecretKey,
    addrs: Vec<std::net::SocketAddr>,
) -> SignedRecord {
    membership::sign(
        RecordBody::Introduction {
            fleet: fleet.body.id.clone(),
            inviter: inviter.public().to_string(),
            counter: 1,
            newcomer: newcomer.public().to_string(),
            name: "cedar".into(),
            consent: membership::consent(
                newcomer,
                &fleet.body.id,
                &inviter.public().to_string(),
                "cedar",
                &addrs,
            ),
            addrs,
        },
        inviter,
    )
}
fn removal(
    fleet: &FleetRecord,
    signer: &iroh::SecretKey,
    subject: &iroh::SecretKey,
) -> SignedRecord {
    membership::sign(
        RecordBody::Removal {
            fleet: fleet.body.id.clone(),
            signer: signer.public().to_string(),
            counter: 1,
            subject: subject.public().to_string(),
        },
        signer,
    )
}
#[test]
fn founder_introduces_an_accepted_member() {
    let founder = iroh::SecretKey::generate();
    let newcomer = iroh::SecretKey::generate();
    let (fleet, _) = fleet::found_network(&founder, &"a".repeat(64), "garden").unwrap();
    let mut view = View::default();
    view.members.insert(founder.public().to_string(), None);
    assert_eq!(
        check(&fleet, &intro(&fleet, &founder, &newcomer, vec![]), &view),
        Ok(Verdict::Add {
            newcomer: newcomer.public().to_string(),
            inviter: founder.public().to_string()
        })
    );
}

#[test]
fn introductions_refuse_each_invalid_boundary_in_order() {
    let founder = iroh::SecretKey::generate();
    let newcomer = iroh::SecretKey::generate();
    let outsider = iroh::SecretKey::generate();
    let (fleet, _) = fleet::found_network(&founder, &"a".repeat(64), "garden").unwrap();
    for case in 0..10 {
        let mut view = View::default();
        view.members.insert(founder.public().to_string(), None);
        let signer = if case == 3 || case == 4 {
            &outsider
        } else {
            &founder
        };
        let mut record = intro(
            &fleet,
            signer,
            &newcomer,
            if case == 7 {
                vec!["127.0.0.1:7000".parse().unwrap()]
            } else {
                vec![]
            },
        );
        let expected = match case {
            0 => {
                record.signature.clear();
                "not a membership record"
            }
            1 => {
                record.signature = "0".repeat(128);
                "the membership record's signature does not verify"
            }
            2 => {
                let mut other = fleet.clone();
                other.body.id = "b".repeat(64);
                record = intro(&other, signer, &newcomer, vec![]);
                "the record is for another fleet"
            }
            3 => {
                view.seen.insert((signer.public().to_string(), 1));
                view.members.clear();
                "the record was already seen"
            }
            4 => "only the founder or an admitter introduces a computer to a network",
            5 => {
                view.members.clear();
                "the inviter is not accepted here"
            }
            6 => {
                view.admissions = ADMISSIONS_PER_HOUR;
                "too many admissions from that computer this hour"
            }
            7 => "a network join carries no address",
            8 => {
                view.removed.insert(newcomer.public().to_string());
                "the computer is already known"
            }
            _ => {
                view.members.insert(newcomer.public().to_string(), None);
                "the computer is already known"
            }
        };
        assert_eq!(check(&fleet, &record, &view), Err(expected), "case {case}");
    }
}

#[test]
fn held_removal_wins_an_introduction_only_for_its_inviter_or_subject() {
    let founder = iroh::SecretKey::generate();
    let newcomer = iroh::SecretKey::generate();
    let stranger = iroh::SecretKey::generate();
    let (fleet, _) = fleet::found_network(&founder, &"a".repeat(64), "garden").unwrap();
    let introduction = intro(&fleet, &founder, &newcomer, vec![]);
    for signer in [&founder, &newcomer, &stranger] {
        let mut view = View::default();
        view.members.insert(founder.public().to_string(), None);
        view.held
            .insert(newcomer.public().to_string(), signer.public().to_string());
        assert_eq!(
            check(&fleet, &introduction, &view),
            Ok(if signer.public() == stranger.public() {
                Verdict::Add {
                    newcomer: newcomer.public().to_string(),
                    inviter: founder.public().to_string(),
                }
            } else {
                Verdict::HeldRemoval {
                    newcomer: newcomer.public().to_string(),
                    signer: signer.public().to_string(),
                }
            })
        );
    }
}

#[test]
fn removals_return_each_verdict_and_refuse_each_boundary() {
    let founder = iroh::SecretKey::generate();
    let admitter = iroh::SecretKey::generate();
    let stranger = iroh::SecretKey::generate();
    let subject = iroh::SecretKey::generate();
    let (mut fleet, _) = fleet::found_network(&founder, &"a".repeat(64), "garden").unwrap();
    fleet.body.admitters.push(admitter.public().to_string());
    fleet = fleet::sign(fleet.body, fleet::Signer::Founder, &founder);
    for case in 0..15 {
        let mut view = View::default();
        view.members.insert(founder.public().to_string(), None);
        view.members.insert(
            admitter.public().to_string(),
            Some(founder.public().to_string()),
        );
        let signer = match case {
            1 => &stranger,
            4 | 5 | 12 => &founder,
            9 | 14 => &subject,
            _ => &admitter,
        };
        let expected = match case {
            0 => {
                view.removed.insert(subject.public().to_string());
                Err("the computer was already removed")
            }
            1 => Err(REMOVE_AUTH),
            2 => {
                view.removed.insert(admitter.public().to_string());
                Err(REMOVE_AUTH)
            }
            3 => {
                view.members.remove(&admitter.public().to_string());
                Err(REMOVE_AUTH)
            }
            4 => {
                view.members.remove(&founder.public().to_string());
                view.blocked.insert(founder.public().to_string());
                Err("the signer is not accepted here")
            }
            5 => Ok(Verdict::Tombstone {
                subject: subject.public().to_string(),
                signer: founder.public().to_string(),
            }),
            6 => {
                view.members.insert(
                    subject.public().to_string(),
                    Some(founder.public().to_string()),
                );
                Err(REMOVE_AUTH)
            }
            7 => {
                view.members.insert(
                    subject.public().to_string(),
                    Some(admitter.public().to_string()),
                );
                Ok(Verdict::Remove {
                    subject: subject.public().to_string(),
                    signer: admitter.public().to_string(),
                })
            }
            8 => Ok(Verdict::Hold {
                subject: subject.public().to_string(),
                signer: admitter.public().to_string(),
            }),
            9 => Ok(Verdict::Hold {
                subject: subject.public().to_string(),
                signer: subject.public().to_string(),
            }),
            10 => {
                view.held_from = HELD_PER_SIGNER;
                Err("too many held removals from that computer")
            }
            11 => {
                view.held_total = HELD_MAX;
                Err("too many held removals")
            }
            12 => {
                view.members.insert(
                    subject.public().to_string(),
                    Some(stranger.public().to_string()),
                );
                Ok(Verdict::Remove {
                    subject: subject.public().to_string(),
                    signer: founder.public().to_string(),
                })
            }
            13 => {
                view.seen.insert((admitter.public().to_string(), 1));
                view.members.clear();
                Err("the record was already seen")
            }
            _ => {
                view.members.insert(
                    subject.public().to_string(),
                    Some(stranger.public().to_string()),
                );
                Ok(Verdict::Remove {
                    subject: subject.public().to_string(),
                    signer: subject.public().to_string(),
                })
            }
        };
        assert_eq!(
            check(&fleet, &removal(&fleet, signer, &subject), &view),
            expected,
            "case {case}"
        );
    }
}

#[test]
fn replay_refuses_a_strangers_hold_and_reports_members() {
    let founder = iroh::SecretKey::generate();
    let member = iroh::SecretKey::generate();
    let stranger = iroh::SecretKey::generate();
    let (record, _) = fleet::found_network(&founder, &"a".repeat(64), "garden").unwrap();
    let introduction = intro(&record, &founder, &member, vec![]);
    let good = replay(
        std::slice::from_ref(&record),
        &crate::relay_test_support::single_history(&record, std::slice::from_ref(&introduction))
            .history,
    )
    .unwrap();
    assert_eq!(
        good.members,
        BTreeSet::from([founder.public().to_string(), member.public().to_string()])
    );
    let leave = removal(&record, &stranger, &stranger);
    assert_eq!(
        replay(
            std::slice::from_ref(&record),
            &crate::relay_test_support::single_history(&record, &[introduction, leave]).history
        )
        .err(),
        Some("the signer is not accepted here")
    );
}
