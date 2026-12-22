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
