use crate::wire::Proof;

/// A comparison tied to its room and both participants.
pub fn proof(secret: &str, network: &str, home: &str, room: &str, by: &str, to: &str) -> Proof {
    Proof(crate::moderation::hash(
        b"radio room check 1\n",
        &(secret, network, home, room, by, to),
    ))
}

#[cfg(test)]
mod tests {
    use super::proof;

    #[test]
    fn every_input_and_the_direction_bind_the_proof() {
        let inputs = ["secret", "network", "home", "garden-1", "maple", "birch"];
        let make = |v: [&str; 6]| proof(v[0], v[1], v[2], v[3], v[4], v[5]);
        let expected = make(inputs);
        assert!(expected.0.len() == 64);
        assert!(
            expected
                .0
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        assert!(make(inputs) == expected);
        for index in 0..inputs.len() {
            let mut changed = inputs;
            changed[index] = "changed";
            assert!(make(changed) != expected);
        }
        let mut swapped = inputs;
        swapped.swap(4, 5);
        assert!(make(swapped) != expected);
    }
}
