use crate::{
    fleet_db::{FleetDb, RelayBackoff},
    membership::{RecordBody, SignedRecord},
    relay_client::{self, Fail, PushOutcome, PutAnswer, RecordAnswer, RelayTransport},
};

pub struct PushPass {
    pub unregistered: usize,
    pub held: usize,
}

/// Pushes to marked relays for a recovery founder; `index` is always the index store (`fleet.db`).
#[allow(clippy::too_many_arguments)]
pub fn push_marked(
    store: &mut FleetDb,
    index: &FleetDb,
    network: &str,
    transport: &dyn RelayTransport,
    now: f64,
    hold_until: f64,
    jitter: &mut dyn FnMut() -> f64,
    backoff: RelayBackoff,
) -> Result<PushPass, &'static str> {
    pass(
        store,
        Some((index, hold_until)),
        network,
        transport,
        now,
        jitter,
        backoff,
    )
}

/// Without an index, never pushes a recovery founder's store to any relay.
pub fn push_once(
    store: &mut FleetDb,
    network: &str,
    transport: &dyn RelayTransport,
    now: f64,
    jitter: &mut dyn FnMut() -> f64,
    backoff: RelayBackoff,
) -> Result<usize, &'static str> {
    Ok(pass(store, None, network, transport, now, jitter, backoff)?.unregistered)
}

/// Sends the current lists after membership records, with the same recovery gate.
#[allow(clippy::too_many_arguments)]
pub fn push_out_marked(
    store: &mut FleetDb,
    index: &FleetDb,
    network: &str,
    key: &iroh::SecretKey,
    transport: &dyn RelayTransport,
    now: f64,
    hold_until: f64,
    jitter: &mut dyn FnMut() -> f64,
    backoff: RelayBackoff,
) -> Result<PushPass, &'static str> {
    let recovery = store.recovery_founder()?;
    let mut result = PushPass {
        unregistered: 0,
        held: 0,
    };
    for sent in store.relay_out_due(now)? {
        if recovery && index.relay_gate(std::slice::from_ref(&sent.relay)).is_err() {
            store.relay_out_hold(&sent.relay, hold_until.max(now + 1.0))?;
            result.held += 1;
            continue;
        }
        let list = crate::relay_out::sign(
            network,
            &sent.relay,
            sent.version,
            sent.out.clone(),
            sent.epoch,
            sent.record,
            key,
        );
        store.relay_out_sending(&sent.relay)?;
        let outcome = relay_client::put_out(transport, &sent.relay, &list);
        if matches!(outcome, Ok(relay_client::OutAnswer::NotRegistered)) {
            result.unregistered += 1;
        }
        store.relay_out_done(&sent, &outcome, now, jitter(), backoff)?;
    }
    Ok(result)
}

fn pass(
    store: &mut FleetDb,
    gate: Option<(&FleetDb, f64)>,
    network: &str,
    transport: &dyn RelayTransport,
    now: f64,
    jitter: &mut dyn FnMut() -> f64,
    backoff: RelayBackoff,
) -> Result<PushPass, &'static str> {
    let recovery = store.recovery_founder()?;
    let mut result = PushPass {
        unregistered: 0,
        held: 0,
    };
    for mut sent in store.relay_push_due(now)? {
        if recovery
            && gate.is_none_or(|(index, _)| {
                index.relay_gate(std::slice::from_ref(&sent.relay)).is_err()
            })
        {
            if let Some((_, until)) = gate {
                store.relay_push_hold(&sent.relay, until.max(now + 1.0))?;
            }
            result.held += 1;
            continue;
        }
        let mut outcome = PushOutcome::default();
        if let Some(record) = &sent.record {
            let recovery = store.recovery_before(record)?;
            outcome.put = Some(relay_client::put_record(
                transport,
                &sent.relay,
                record,
                recovery.as_ref(),
            ));
        }
        // A newcomer in the batch would take the place that a removal in it frees for the founder.
        let removes = |record: &SignedRecord| matches!(record.body, RecordBody::Removal { .. });
        if matches!(outcome.put, Some(Ok(PutAnswer::Full)))
            && sent.records.iter().any(|(_, record)| removes(record))
        {
            sent.records.retain(|(_, record)| removes(record));
        }
        if !sent.records.is_empty() && !matches!(outcome.put, Some(Err(Fail::Unreachable))) {
            let records: Vec<_> = sent
                .records
                .iter()
                .map(|(_, record)| record.clone())
                .collect();
            let post = || relay_client::post_records(transport, &sent.relay, network, &records);
            let mut answer = post();
            // A removal may have freed a place for an introduction ahead of it, which the relay
            // takes only until it goes by the new founder.
            if sent.earlier
                && answer.as_ref().is_ok_and(|answers| {
                    answers.contains(&RecordAnswer::Applied)
                        && answers.contains(&RecordAnswer::Refused)
                })
            {
                answer = post();
            }
            outcome.post = Some(answer);
        }
        if store.relay_push_done(&sent.relay, &sent, &outcome, now, jitter(), backoff)? {
            result.unregistered += 1;
        }
    }
    Ok(result)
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

#[cfg(all(test, feature = "relay"))]
#[path = "relay_push_registry_tests.rs"]
mod registry_tests;
