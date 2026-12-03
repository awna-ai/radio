use crate::endpoint::HOME_STABLE;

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
    let mut strikes = 0;
    let mut last_return = None;
    loop {
        tokio::select! {
            _ = endpoint.closed() => break,
            _ = interval.tick() => {
                let now = Instant::now();
                if on_home {
                    if status.get().iter().any(|relay| relay.url() == &home && relay.is_connected()) {
                        last_up = now;
                    }
                    if last_return.is_some_and(|returned| now.duration_since(returned) >= HOME_STABLE) {
                        strikes = 0;
                    }
                    if now.duration_since(last_up) >= lost_after {
                        strikes = failover_strikes(strikes, last_return.map(|returned| now.duration_since(returned)));
                        endpoint.insert_relay(fallback.clone(), Arc::new(RelayConfig::new(fallback.clone(), None))).await;
                        endpoint.remove_relay(&home).await;
                        current.send_replace(fallback.clone());
                        on_home = false;
                        last_probe = Instant::now();
                    }
                } else if now.duration_since(last_probe) >= probe_wait(probe_every, strikes) {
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
                        last_return = Some(last_up);
                    }
                }
            }
        }
    }
}

pub(crate) fn probe_wait(probe_every: Duration, strikes: u32) -> Duration {
    probe_every * (1 << strikes)
}

fn failover_strikes(strikes: u32, since_return: Option<Duration>) -> u32 {
    match since_return {
        Some(elapsed) if elapsed < HOME_STABLE => (strikes + 1).min(4),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_wait_doubles_with_each_strike() {
        let every = Duration::from_secs(30);
        assert_eq!(probe_wait(every, 0), every);
        assert_eq!(probe_wait(every, 1), Duration::from_secs(60));
        assert_eq!(probe_wait(every, 4), Duration::from_secs(480));
    }

    #[test]
    fn repeated_early_failovers_cap_the_probe_strikes() {
        let mut strikes = 0;
        for expected in [1, 2, 3, 4, 4, 4] {
            strikes = failover_strikes(strikes, Some(Duration::from_secs(1)));
            assert_eq!(strikes, expected);
            assert!(strikes <= 4);
            assert!(probe_wait(Duration::from_secs(30), strikes) <= Duration::from_secs(480));
        }
    }

    #[test]
    fn initial_loss_does_not_strike_and_stable_home_resets_strikes() {
        assert_eq!(failover_strikes(0, None), 0);
        assert_eq!(
            failover_strikes(3, Some(HOME_STABLE - Duration::from_nanos(1))),
            4
        );
        assert_eq!(failover_strikes(4, Some(HOME_STABLE)), 0);
        assert_eq!(
            failover_strikes(4, Some(HOME_STABLE + Duration::from_secs(1))),
            0
        );
    }
}
