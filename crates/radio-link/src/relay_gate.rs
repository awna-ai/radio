//! Every path that joins a network, or dials a relay a received record or code names,
//! must call this gate first, before every dial and again for each newer record.
//! The gate reads only the index store's marks.
//! The founder's own `network_relay_add` is not gated because she typed the relay
//! and holds its token.
//! A founder made by a recovery record inherits relays she neither chose nor holds
//! a token for. Such a founder's store still queues pushes to inherited relays, and
//! the daemon's pusher (`relay_push::push_marked`) sends only to the ones marked here.

use std::collections::BTreeSet;

/// Flipping this to `true` is the outside review's own change, recorded in
/// `.ai/SECURITY.md` and `CONTRACT.md` when it lands; nothing else flips it.
pub const OUTSIDE_REVIEW_PASSED: bool = false;
pub const REFUSED: &str = "a relay this network uses is not marked as yours";

pub fn canonical_relay(url: &str) -> String {
    if url
        .strip_prefix("https://")
        .is_some_and(|rest| !rest.contains('/'))
    {
        format!("{url}/")
    } else {
        url.into()
    }
}

pub(crate) fn unmarked<'a>(relays: &'a [String], marked: &BTreeSet<String>) -> Vec<&'a str> {
    unmarked_as(relays, marked, OUTSIDE_REVIEW_PASSED)
}

fn unmarked_as<'a>(
    relays: &'a [String],
    marked: &BTreeSet<String>,
    review_passed: bool,
) -> Vec<&'a str> {
    if review_passed {
        return Vec::new();
    }
    relays
        .iter()
        .filter(|url| !marked.contains(&canonical_relay(url)))
        .map(String::as_str)
        .collect()
}

#[cfg(test)]
#[path = "relay_gate_tests.rs"]
mod tests;
