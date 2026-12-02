use crate::relay_client::{RelayMethod, RelayTransport};
use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf};

pub(crate) struct LoopbackTransport {
    pub(crate) addr: std::net::SocketAddr,
}
impl RelayTransport for LoopbackTransport {
    fn send(
        &self,
        method: RelayMethod,
        url: &str,
        body: Vec<u8>,
    ) -> Result<(u16, Vec<u8>), &'static str> {
        let url = url.replacen("https://relay.example", &format!("http://{}", self.addr), 1);
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(crate::relay_client::send_http(method, &url, body))
    }
}

pub(crate) const URL: &str = "https://relay.example";
pub(crate) struct Temp(pub(crate) PathBuf);
impl Temp {
    pub(crate) fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "radio-http-{}",
            crate::fleet::new_network_id().unwrap()
        ));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
    #[cfg(feature = "relay")]
    pub(crate) fn registry(&self) -> crate::relay::Registry {
        crate::relay::Registry::open(&self.0).unwrap()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(feature = "relay")]
pub(crate) mod network {
    pub(crate) use super::{Temp, URL};
    use crate::{fleet, membership, relay};
    use iroh_relay::client::ClientBuilder;
    use std::{net::SocketAddr, sync::Arc, time::Duration};
    pub(crate) fn network(founder: &iroh::SecretKey) -> fleet::FleetRecord {
        let (record, _) =
            fleet::found_network(founder, &fleet::new_network_id().unwrap(), "test-network")
                .unwrap();
        let mut body = record.body;
        body.relays = vec![URL.into()];
        fleet::sign(body, fleet::Signer::Founder, founder)
    }
    pub(crate) fn introduction(
        record: &fleet::FleetRecord,
        inviter: &iroh::SecretKey,
        newcomer: &iroh::SecretKey,
        counter: u64,
    ) -> membership::SignedRecord {
        let inviter_id = inviter.public().to_string();
        membership::sign(
            membership::RecordBody::Introduction {
                fleet: record.body.id.clone(),
                inviter: inviter_id.clone(),
                counter,
                newcomer: newcomer.public().to_string(),
                name: "test-computer".into(),
                addrs: vec![],
                consent: membership::consent(
                    newcomer,
                    &record.body.id,
                    &inviter_id,
                    "test-computer",
                    &[],
                ),
            },
            inviter,
        )
    }
    pub(crate) fn removal(
        record: &fleet::FleetRecord,
        signer: &iroh::SecretKey,
        subject: &iroh::SecretKey,
        counter: u64,
    ) -> membership::SignedRecord {
        membership::sign(
            membership::RecordBody::Removal {
                fleet: record.body.id.clone(),
                signer: signer.public().to_string(),
                counter,
                subject: subject.public().to_string(),
            },
            signer,
        )
    }
    pub(crate) async fn server(
        registry: relay::Registry,
        url: Option<String>,
    ) -> relay::RelayServer {
        relay::serve(
            relay::RelayOptions {
                per_ip: crate::relay::PER_IP_DEFAULT,
                url,
                http: "127.0.0.1:0".parse().unwrap(),
                tls: None,
            },
            registry,
        )
        .await
        .unwrap()
    }
    pub(crate) async fn connect(
        addr: SocketAddr,
        key: iroh::SecretKey,
    ) -> Result<iroh_relay::client::Client, iroh_relay::client::ConnectError> {
        ClientBuilder::new(
            format!("http://{addr}").parse::<iroh::RelayUrl>().unwrap(),
            key,
            iroh::dns::DnsResolver::new(),
        )
        .tls_client_config(
            iroh_relay::tls::CaTlsConfig::default()
                .client_config(Arc::new(rustls::crypto::ring::default_provider()))
                .unwrap(),
        )
        .connect()
        .await
    }
    pub(crate) async fn assert_closed(client: &mut iroh_relay::client::Client) {
        use futures_lite::StreamExt;
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match client.next().await {
                    None | Some(Err(_)) => break,
                    Some(Ok(_)) => {}
                }
            }
        })
        .await
        .expect("the removed member must disconnect");
    }
}

#[cfg(feature = "relay")]
pub(crate) fn registration_history(
    history: &crate::network_rule::RelayHistory,
    record: &crate::fleet::FleetRecord,
) -> crate::network_rule::RelayHistory {
    let mut history = history.clone();
    if history.records.last() != Some(record) {
        history.records.push(record.clone());
    }
    history
}

pub(crate) fn single_history(
    record: &crate::fleet::FleetRecord,
    history: &[crate::membership::SignedRecord],
) -> crate::network_rule::RelayHistory {
    crate::network_rule::RelayHistory {
        records: vec![record.clone()],
        history: history
            .iter()
            .map(|record| crate::network_rule::HistoryEntry {
                under: 0,
                record: record.clone(),
            })
            .collect(),
    }
}
