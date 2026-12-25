use std::sync::Arc;

use iroh::{Endpoint, Watcher};
use tokio::sync::Notify;

use crate::admit::Admission;

// Retry each update's denials: the store may have been busy or since learned the founder's record.
pub(crate) async fn run(endpoint: Endpoint, admission: Arc<dyn Admission>, changed: Arc<Notify>) {
    let mut status = endpoint.home_relay_status();
    let mut relays = status.get();
    loop {
        for relay in relays {
            if let Some(reason) = relay.auth_denied_reason()
                && admission.refused_by_relay(reason)
            {
                changed.notify_one();
            }
        }
        relays = tokio::select! {
            _ = endpoint.closed() => break,
            updated = status.updated() => match updated {
                Ok(relays) => relays,
                Err(_) => break,
            },
        };
    }
}
