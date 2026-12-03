use iroh::{Endpoint, RelayConfig, RelayUrl, Watcher};
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::watch,
    time::{Instant, MissedTickBehavior},
};

pub(crate) async fn run(
    endpoint: Endpoint,
    home: RelayUrl,
    fallback: RelayUrl,
    lost_after: Duration,
    probe_every: Duration,
    current: watch::Sender<RelayUrl>,
) {
    let mut interval = tokio::time::interval(Duration::from_millis(250));
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut status = endpoint.home_relay_status();
    let mut last_up = Instant::now();
    let mut last_probe = last_up;
    let mut on_home = true;
    loop {
        tokio::select! {
            _ = endpoint.closed() => break,
            _ = interval.tick() => {
                let now = Instant::now();
                if on_home {
                    if status.get().iter().any(|relay| relay.url() == &home && relay.is_connected()) {
                        last_up = now;
                    }
                    if now.duration_since(last_up) >= lost_after {
                        endpoint.insert_relay(fallback.clone(), Arc::new(RelayConfig::new(fallback.clone(), None))).await;
                        endpoint.remove_relay(&home).await;
                        current.send_replace(fallback.clone());
                        on_home = false;
                        last_probe = Instant::now();
                    }
                } else if now.duration_since(last_probe) >= probe_every {
                    last_probe = now;
                    let answered = tokio::select! {
                        _ = endpoint.closed() => break,
                        answered = crate::relay_client::probe_relay(&home) => answered,
                    };
                    if answered {
                        endpoint.insert_relay(home.clone(), Arc::new(RelayConfig::new(home.clone(), None))).await;
                        endpoint.remove_relay(&fallback).await;
                        current.send_replace(home.clone());
                        on_home = true;
                        last_up = Instant::now();
                    }
                }
            }
        }
    }
}
