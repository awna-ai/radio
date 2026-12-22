use super::*;

fn key(first: char, rest: char) -> String {
    let mut key = first.to_string();
    key.extend(std::iter::repeat_n(rest, 63));
    key
}
fn introduced(key: String, signer: char, counter: u64, version: u64) -> Entry {
    Entry {
        key,
        membership: Some(Membership::Introduced {
            signer: signer.to_string().repeat(64),
            counter,
        }),
        version,
        sections: false,
    }
}

#[test]
fn a_bucket_is_the_keys_first_hex_digit() {
    for (index, digit) in "0123456789abcdef".chars().enumerate() {
        assert_eq!(bucket(&key(digit, '7')), Some(index));
    }
    for refused in ["", "A", "g", "é"] {
        assert_eq!(bucket(refused), None, "{refused}");
    }
}

#[test]
fn a_digest_counts_and_hashes_each_bucket_in_key_order() {
    let a = introduced(key('3', '1'), '5', 1, 4);
    let b = introduced(key('3', '2'), '5', 2, 0);
    let c = introduced(key('f', '1'), '5', 3, 0);
    let digest = Digest::of(&[a.clone(), b.clone(), c.clone()]);
    assert_eq!(digest, Digest::of(&[c, b, a]));
    let counts: Vec<_> = digest.buckets.iter().map(|b| b.count).collect();
    assert_eq!(counts, [0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    assert_eq!(digest.buckets[0], digest.buckets[1]);
    assert_ne!(digest.buckets[3].hash, digest.buckets[15].hash);
}

#[test]
fn any_change_to_an_entry_changes_only_its_bucket() {
    let base = introduced(key('3', '1'), '5', 1, 4);
    let other = introduced(key('a', '1'), '5', 2, 0);
    let digest = Digest::of(&[base.clone(), other.clone()]);
    let removed = |signer: char, counter| Entry {
        membership: Some(Membership::Removed {
            signer: signer.to_string().repeat(64),
            counter,
        }),
        version: 0,
        ..base.clone()
    };
    for changed in [
        introduced(key('3', '2'), '5', 1, 4),
        introduced(key('3', '1'), '6', 1, 4),
        introduced(key('3', '1'), '5', 2, 4),
        introduced(key('3', '1'), '5', 1, 5),
        Entry {
            membership: None,
            ..base.clone()
        },
        removed('5', 1),
    ] {
        let next = Digest::of(&[changed.clone(), other.clone()]);
        assert_eq!(digest.differing(&next), [3], "{changed:?}");
    }
    assert_eq!(digest.differing(&Digest::of(&[other])), [3]);
    assert!(digest.differing(&digest).is_empty());
}

#[test]
fn a_removed_key_reads_the_same_whoever_removed_it() {
    let removed = |signer: char, counter| Entry {
        key: key('3', '1'),
        membership: Some(Membership::Removed {
            signer: signer.to_string().repeat(64),
            counter,
        }),
        version: 0,
        sections: false,
    };
    let digest = Digest::of(&[removed('5', 1)]);
    assert_eq!(digest.buckets[3].count, 1);
    assert_eq!(digest, Digest::of(&[removed('6', 9)]));
}

fn wants(key: &str, introduction: bool, removal: bool, record: bool) -> Wanted {
    Wanted {
        key: key.into(),
        introduction,
        removal,
        record,
    }
}

#[test]
fn a_page_lists_only_the_buckets_asked_for_after_the_last_key() {
    let entries: Vec<_> = [('1', '1'), ('1', '2'), ('3', '1'), ('a', '1')]
        .map(|(first, rest)| introduced(key(first, rest), '5', 1, 0))
        .into();
    let keys = |page: Vec<Entry>| page.into_iter().map(|e| e.key).collect::<Vec<_>>();
    assert_eq!(
        keys(page(entries.clone(), &[1, 10], None)),
        [key('1', '1'), key('1', '2'), key('a', '1')]
    );
    assert_eq!(
        keys(page(entries, &[1, 10], Some(&key('1', '1')))),
        [key('1', '2'), key('a', '1')]
    );
    let many: Vec<_> = (0..ENTRIES_PAGE + 1)
        .map(|i| introduced(format!("{i:064x}"), '5', 1, 0))
        .collect();
    let first = page(many.clone(), &[0], None);
    assert_eq!(first, many[..ENTRIES_PAGE]);
    let last = &first[ENTRIES_PAGE - 1].key;
    assert_eq!(page(many.clone(), &[0], Some(last)), many[ENTRIES_PAGE..]);
}

#[test]
fn a_request_names_buckets_once_and_in_order_and_whole_keys() {
    for ok in [&[0][..], &[15], &[0, 7, 15]] {
        assert!(valid_buckets(ok), "{ok:?}");
    }
    for refused in [&[][..], &[16], &[3, 3], &[4, 3]] {
        assert!(!valid_buckets(refused), "{refused:?}");
    }
    let good = wants(&key('1', '1'), true, false, false);
    assert!(valid_wanted(&vec![good.clone(); WANTED_PAGE]));
    assert!(!valid_wanted(&vec![good.clone(); WANTED_PAGE + 1]));
    assert!(!valid_wanted(&[]));
    assert!(!valid_wanted(&[good, wants("1", true, false, false)]));
}

#[test]
fn an_answer_outside_what_was_asked_is_refused() {
    let differing = |buckets: &[u8]| -> Vec<_> {
        buckets
            .iter()
            .map(|&bucket| Differing { bucket, count: 1 })
            .collect()
    };
    for ok in [&[][..], &[0, 15]] {
        assert!(valid_differing(&differing(ok)), "{ok:?}");
    }
    for refused in [&[16][..], &[2, 2], &[2, 1]] {
        assert!(!valid_differing(&differing(refused)), "{refused:?}");
    }

    let a = introduced(key('1', '1'), '5', 1, 0);
    let b = introduced(key('1', '2'), '5', 1, 0);
    let none = Entry {
        membership: None,
        ..b.clone()
    };
    assert!(valid_page(&[], &[1], None));
    assert!(valid_page(&[a.clone(), none], &[1], None));
    assert!(valid_page(
        &[a.clone(), b.clone()],
        &[1],
        Some(&key('1', '0'))
    ));
    assert!(!valid_page(&[b.clone(), a.clone()], &[1], None), "order");
    assert!(!valid_page(&[a.clone(), a.clone()], &[1], None), "twice");
    assert!(
        !valid_page(std::slice::from_ref(&a), &[2], None),
        "a bucket not asked for"
    );
    assert!(
        !valid_page(std::slice::from_ref(&a), &[1], Some(&a.key)),
        "a key already listed"
    );
    assert!(!valid_page(
        &[introduced("1".into(), '5', 1, 0)],
        &[1],
        None
    ));
    for membership in [
        Membership::Introduced {
            signer: "5".into(),
            counter: 1,
        },
        Membership::Removed {
            signer: "5".into(),
            counter: 1,
        },
    ] {
        let entry = Entry {
            membership: Some(membership),
            ..a.clone()
        };
        assert!(!valid_page(&[entry], &[1], None), "a signer that is no key");
    }
    let many: Vec<_> = (0..ENTRIES_PAGE + 1)
        .map(|i| introduced(format!("{i:064x}"), '5', 1, 0))
        .collect();
    assert!(valid_page(&many[..ENTRIES_PAGE], &[0], None));
    assert!(!valid_page(&many, &[0], None));
}

#[test]
fn the_largest_requests_and_pages_fit_their_frames() {
    use crate::frame::{CONTROL_CAP, RECORD_CAP};
    let digest = Digest {
        buckets: [Bucket {
            count: u32::MAX,
            hash: [255; 32],
        }; BUCKETS],
    };
    let wanted = vec![wants(&key('f', 'f'), true, true, true); WANTED_PAGE];
    let entries = vec![
        Entry {
            sections: true,
            ..introduced(key('f', 'f'), 'f', u64::MAX, u64::MAX)
        };
        ENTRIES_PAGE
    ];
    let size = |bytes: Vec<u8>| bytes.len();
    assert!(
        size(
            serde_json::to_vec(&wire::Request::CatchUp {
                digest: Box::new(digest)
            })
            .unwrap()
        ) <= CONTROL_CAP
    );
    assert!(
        size(serde_json::to_vec(&wire::Request::CatchUpRecords { wanted }).unwrap()) <= CONTROL_CAP
    );
    assert!(
        size(serde_json::to_vec(&wire::Answer::CatchUpEntries { entries }).unwrap()) <= RECORD_CAP
    );
    // A reply's records are at most this many bytes, with a comma between them.
    const { assert!(BYTES_MAX + RECORDS_MAX + 1024 <= RECORD_CAP) };
}

#[test]
fn a_reply_keeps_only_what_was_asked_for() {
    use crate::{SecretKey, computer_record::ComputerBody, membership};
    let [inviter, a, b] = [(); 3].map(|()| SecretKey::generate());
    let introduction = |of: &SecretKey| {
        membership::sign(
            RecordBody::Introduction {
                fleet: "a".repeat(64),
                inviter: inviter.public().to_string(),
                counter: 1,
                newcomer: of.public().to_string(),
                name: "cedar".into(),
                addrs: vec![],
                consent: String::new(),
            },
            &inviter,
        )
    };
    let removal = |of: &SecretKey| {
        membership::sign(
            RecordBody::Removal {
                fleet: "a".repeat(64),
                signer: inviter.public().to_string(),
                counter: 2,
                subject: of.public().to_string(),
            },
            &inviter,
        )
    };
    let record = |of: &SecretKey| {
        crate::computer_record::sign(
            ComputerBody {
                fleet: "a".repeat(64),
                key: of.public().to_string(),
                version: 1,
                name: "cedar".into(),
                roles: vec![],
                addrs: vec![],
                apps: Default::default(),
            },
            of,
        )
    };
    let everything = Reply {
        membership: vec![introduction(&a), removal(&a), introduction(&b), removal(&b)],
        computers: vec![record(&a), record(&b)],
    };
    let only = |a_wants: [bool; 3]| {
        let [introduction, removal, record] = a_wants;
        everything.clone().only(&[wants(
            &a.public().to_string(),
            introduction,
            removal,
            record,
        )])
    };
    // The peer may have learned of the removal after it listed the introduction.
    assert_eq!(
        only([true, false, false]).membership,
        [introduction(&a), removal(&a)]
    );
    assert_eq!(only([false, true, false]).membership, [removal(&a)]);
    assert_eq!(
        only([false, false, true]),
        Reply {
            membership: vec![],
            computers: vec![record(&a)],
        }
    );
    assert!(only([true, true, false]).computers.is_empty());

    let parts: Vec<_> = everything.parts(3).collect();
    let sizes: Vec<_> = parts
        .iter()
        .map(|part| (part.membership.len(), part.computers.len()))
        .collect();
    assert_eq!(sizes, [(4, 0), (0, 2)]);
    let whole = parts.into_iter().fold(Reply::default(), |mut whole, part| {
        whole.membership.extend(part.membership);
        whole.computers.extend(part.computers);
        whole
    });
    assert_eq!(whole, everything);
}

/// `count` keys let in one after another by one signer. The key at `at` is removed again at the
/// end when `at` is within them.
fn let_in(count: usize, at: usize) -> Vec<SignedRecord> {
    use crate::{SecretKey, membership};
    let inviter = SecretKey::generate();
    let signer = inviter.public().to_string();
    let keys: Vec<String> = (0..count)
        .map(|_| SecretKey::generate().public().to_string())
        .collect();
    let mut records: Vec<_> = keys
        .iter()
        .zip(1..)
        .map(|(newcomer, counter)| {
            membership::sign(
                RecordBody::Introduction {
                    fleet: "a".repeat(64),
                    inviter: signer.clone(),
                    counter,
                    newcomer: newcomer.clone(),
                    name: "cedar".into(),
                    addrs: vec![],
                    consent: String::new(),
                },
                &inviter,
            )
        })
        .collect();
    if let Some(subject) = keys.get(at) {
        records.push(membership::sign(
            RecordBody::Removal {
                fleet: "a".repeat(64),
                signer,
                counter: count as u64 + 1,
                subject: subject.clone(),
            },
            &inviter,
        ));
    }
    records
}

#[test]
fn a_part_never_ends_between_a_computers_introduction_and_its_removal() {
    let sizes = |membership: Vec<SignedRecord>| -> Vec<usize> {
        let reply = Reply {
            membership,
            computers: vec![],
        };
        let parts: Vec<Reply> = reply.parts(4).collect();
        let joined: Vec<_> = parts
            .iter()
            .flat_map(|part| part.membership.clone())
            .collect();
        assert_eq!(joined, reply.membership);
        parts.iter().map(|part| part.membership.len()).collect()
    };
    assert_eq!(sizes(let_in(9, 9)), [4, 4, 1]);
    assert_eq!(sizes(let_in(9, 5)), [4, 6]);
    assert_eq!(sizes(let_in(9, 0)), [10]);
}

#[test]
fn a_reply_keeps_one_record_of_a_kind_for_a_key() {
    let mut membership = let_in(1, 0);
    let key = match &membership[0].body {
        RecordBody::Introduction { newcomer, .. } => newcomer.clone(),
        RecordBody::Removal { subject, .. } => subject.clone(),
    };
    let once = membership.clone();
    membership.extend(once.clone());
    let owner = crate::SecretKey::generate();
    let record = |version| {
        crate::computer_record::sign(
            crate::computer_record::ComputerBody {
                fleet: "a".repeat(64),
                key: owner.public().to_string(),
                version,
                name: "cedar".into(),
                roles: vec![],
                addrs: vec![],
                apps: Default::default(),
            },
            &owner,
        )
    };
    let reply = Reply {
        membership,
        computers: vec![record(1), record(2), record(3)],
    };
    let wanted = [
        wants(&key, true, true, false),
        wants(&owner.public().to_string(), false, false, true),
    ];
    let kept = reply.only(&wanted);
    assert_eq!(kept.membership, once);
    assert_eq!(kept.computers, [record(1)]);
}
