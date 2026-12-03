use crate::{
    fleet_db::{FleetDb, RelayBackoff},
    relay_client::{self, Fail, PushOutcome, RelayTransport},
};

/// Holds unmarked relays using marks from the index store (`fleet.db`), never a network store.
pub fn hold_unmarked(
    store: &mut FleetDb,
    index: &FleetDb,
    now: f64,
    until: f64,
) -> Result<usize, &'static str> {
    if !store.recovery_founder()? {
        return Ok(0);
    }
    let mut held = 0;
    for push in store.relay_push_due(now)? {
        if index.relay_gate(std::slice::from_ref(&push.relay)).is_err() {
            store.relay_push_hold(&push.relay, until)?;
            held += 1;
        }
    }
    Ok(held)
}

pub fn push_once(
    store: &mut FleetDb,
    network: &str,
    transport: &dyn RelayTransport,
    now: f64,
    jitter: &mut dyn FnMut() -> f64,
    backoff: RelayBackoff,
) -> Result<usize, &'static str> {
    let mut unregistered = 0;
    for sent in store.relay_push_due(now)? {
        let mut outcome = PushOutcome::default();
        if let Some(record) = &sent.record {
            outcome.put = Some(relay_client::put_record(transport, &sent.relay, record));
        }
        if !sent.records.is_empty() && !matches!(outcome.put, Some(Err(Fail::Unreachable))) {
            let records: Vec<_> = sent
                .records
                .iter()
                .map(|(_, record)| record.clone())
                .collect();
            outcome.post = Some(relay_client::post_records(
                transport,
                &sent.relay,
                network,
                &records,
            ));
        }
        if store.relay_push_done(&sent.relay, &sent, &outcome, now, jitter(), backoff)? {
            unregistered += 1;
        }
    }
    Ok(unregistered)
}

pub fn jitter() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos() as f64
        / 1_000_000_000.0
}

#[cfg(test)]
#[path = "relay_push_tests.rs"]
mod tests;
