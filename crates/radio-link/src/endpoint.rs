use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
};

use iroh::{address_lookup::memory::MemoryLookup, endpoint::QuicTransportConfig};

use crate::admit::{Gate, Hooks};

pub const ALPN: &[u8] = b"radio/1";
pub const GOSSIP_ALPN: &[u8] = b"radio-gossip/1";
pub const JOIN_ALPN: &[u8] = b"radio-join/1";
pub const NET_ALPN: &[u8] = b"radio-net/1";
pub const NET_JOIN_ALPN: &[u8] = b"radio-net-join/1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alpns {
    pub main: &'static [u8],
    pub join: &'static [u8],
    pub gossip: Option<&'static [u8]>,
}

impl Alpns {
    pub const PERSONAL: Self = Self {
        main: ALPN,
        join: JOIN_ALPN,
        gossip: Some(GOSSIP_ALPN),
    };
    pub const NETWORK: Self = Self {
        main: NET_ALPN,
        join: NET_JOIN_ALPN,
        gossip: None,
    };
}

#[derive(Clone, Debug)]
pub enum Reach {
    Personal(Vec<SocketAddr>),
    Network {
        relays: Vec<iroh::RelayUrl>,
        direct: Option<Vec<SocketAddr>>,
    },
}

impl Reach {
    pub(crate) fn alpns(&self) -> Alpns {
        match self {
            Self::Personal(_) => Alpns::PERSONAL,
            Self::Network { .. } => Alpns::NETWORK,
        }
    }

    pub(crate) fn relay_only(&self) -> bool {
        matches!(self, Self::Network { direct: None, .. })
    }

    pub(crate) fn peer_addrs(&self, addrs: &[SocketAddr]) -> Result<Vec<SocketAddr>, &'static str> {
        if self.relay_only() {
            return Ok(Vec::new());
        }
        if addrs.is_empty() {
            return match self {
                Self::Personal(_) => Err(NO_ADDRESS),
                Self::Network { .. } => Ok(Vec::new()),
            };
        }
        usable(addrs)
    }

    pub(crate) fn peer_addr(
        &self,
        peer: iroh::EndpointId,
        addrs: &[SocketAddr],
    ) -> Result<iroh::EndpointAddr, &'static str> {
        let mut transports: Vec<_> = self
            .peer_addrs(addrs)?
            .into_iter()
            .map(iroh::TransportAddr::Ip)
            .collect();
        if let Self::Network { relays, .. } = self {
            transports.extend(relays.iter().cloned().map(iroh::TransportAddr::Relay));
        }
        Ok(iroh::EndpointAddr::from_parts(peer, transports))
    }
}

pub const NO_RELAY: &str = "the network names no relay";
pub const TOO_MANY_RELAYS: &str = "a network names at most 8 relays";
pub const NETWORK_PORT: &str = "a network's link port must not be the personal link port";
pub const PORT: u16 = 7341;
pub const NO_OWN_ADDRESS: &str = "this computer has no link address";
pub const NO_ADDRESS: &str = "no address is known for that computer";
pub const STREAMS: u32 = 16;
const ADDRESS: &str = "the link address is not usable";

pub(crate) fn usable(addrs: &[SocketAddr]) -> Result<Vec<SocketAddr>, &'static str> {
    let mut canonical = Vec::with_capacity(addrs.len());
    let mut ipv4 = false;
    let mut ipv6 = false;
    let Some(first) = addrs.first() else {
        return Err(NO_OWN_ADDRESS);
    };
    for addr in addrs {
        let ip = addr.ip().to_canonical();
        let family = if ip.is_ipv4() { &mut ipv4 } else { &mut ipv6 };
        if *family || addr.port() != first.port() || !usable_ip(&ip) {
            return Err(ADDRESS);
        }
        *family = true;
        let mut addr = *addr;
        addr.set_ip(ip);
        canonical.push(addr);
    }
    Ok(canonical)
}

pub(crate) fn usable_ip(ip: &IpAddr) -> bool {
    let ip = ip.to_canonical();
    !ip.is_unspecified() && !ip.is_multicast() && !matches!(ip, IpAddr::V4(ip) if ip.is_broadcast())
}

pub fn link_ip(ip: &IpAddr) -> bool {
    let ip = ip.to_canonical();
    usable_ip(&ip) && !matches!(ip, IpAddr::V6(ip) if ip.segments()[0] & 0xffc0 == 0xfe80)
}

pub async fn bind(
    key: iroh::SecretKey,
    addrs: &[SocketAddr],
    gate: Arc<Gate>,
) -> Result<iroh::Endpoint, &'static str> {
    bind_with_lookup(
        key,
        &Reach::Personal(addrs.to_vec()),
        gate,
        MemoryLookup::new(),
    )
    .await
}

pub async fn bind_network(
    key: iroh::SecretKey,
    relays: &[iroh::RelayUrl],
    direct: Option<Vec<SocketAddr>>,
    gate: Arc<Gate>,
) -> Result<iroh::Endpoint, &'static str> {
    bind_with_lookup(
        key,
        &Reach::Network {
            relays: relays.to_vec(),
            direct,
        },
        gate,
        MemoryLookup::new(),
    )
    .await
}

pub(crate) async fn bind_with_lookup(
    key: iroh::SecretKey,
    reach: &Reach,
    gate: Arc<Gate>,
    lookup: MemoryLookup,
) -> Result<iroh::Endpoint, &'static str> {
    let (canonical, relay_mode) = match reach {
        Reach::Personal(addrs) => (usable(addrs)?, iroh::RelayMode::Disabled),
        Reach::Network { relays, direct } => {
            if relays.is_empty() {
                return Err(NO_RELAY);
            }
            if relays.len() > crate::fleet::RELAYS_MAX {
                return Err(TOO_MANY_RELAYS);
            }
            let addrs = match direct {
                None => Vec::new(),
                Some(addrs) => {
                    if addrs.iter().any(|addr| addr.port() == PORT) {
                        return Err(NETWORK_PORT);
                    }
                    usable(addrs)?
                }
            };
            (
                addrs,
                iroh::RelayMode::Custom(iroh::RelayMap::from_iter(
                    relays
                        .iter()
                        .cloned()
                        .map(|url| iroh::RelayConfig::new(url, None)),
                )),
            )
        }
    };
    let alpns = reach.alpns();
    // The builder and handshake hook must always enforce the same protocol set.
    let gate = if gate.alpns == alpns {
        gate
    } else {
        Arc::new(
            Arc::try_unwrap(gate)
                .map_err(|_| "the link's protocols do not match")?
                .with_alpns(alpns),
        )
    };
    let mut builder = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .secret_key(key)
        .alpns(
            [alpns.main, alpns.join]
                .into_iter()
                .chain(alpns.gossip)
                .map(<[u8]>::to_vec)
                .collect(),
        )
        .address_lookup(lookup)
        .transport_config(
            QuicTransportConfig::builder()
                .max_concurrent_bidi_streams(STREAMS.into())
                // Gossip opens one unidirectional stream per topic; this link has one topic.
                .max_concurrent_uni_streams(1u32.into())
                .datagram_receive_buffer_size(None)
                .build(),
        )
        .hooks(Hooks(gate))
        .relay_mode(relay_mode)
        .portmapper_config(iroh::endpoint::PortmapperConfig::Disabled)
        .max_tls_tickets(0)
        .clear_ip_transports();
    if matches!(reach, Reach::Network { .. }) {
        let mut report = iroh::endpoint::NetReportConfig::default();
        report.captive_portal_check = false;
        report.https_probes = true;
        builder = builder.net_report_config(report);
    }
    for addr in canonical {
        builder = builder.bind_addr(addr).map_err(|_| ADDRESS)?;
    }
    builder
        .bind()
        .await
        .map_err(|_| "the link port could not be bound")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_addresses_follow_the_links_reach() {
        let key = iroh::SecretKey::generate().public();
        let relays: Vec<iroh::RelayUrl> = ["http://relay.example", "http://fallback.example"]
            .into_iter()
            .map(|url| url.parse().unwrap())
            .collect();
        let ips = ["127.0.0.1:9000".parse().unwrap()];
        let relay_only = Reach::Network {
            relays: relays.clone(),
            direct: None,
        };
        let addr = relay_only
            .peer_addr(key, &["0.0.0.0:0".parse().unwrap()])
            .unwrap();
        assert_eq!(
            addr.relay_urls()
                .cloned()
                .collect::<std::collections::BTreeSet<_>>(),
            relays.iter().cloned().collect()
        );
        assert_eq!(addr.ip_addrs().count(), 0);
        assert!(relay_only.peer_addr(key, &[]).is_ok());
        let direct = Reach::Network {
            relays,
            direct: Some(ips.to_vec()),
        };
        let addr = direct.peer_addr(key, &ips).unwrap();
        assert_eq!(addr.ip_addrs().copied().collect::<Vec<_>>(), ips);
        assert_eq!(addr.relay_urls().count(), 2);
        assert!(direct.peer_addr(key, &[]).is_ok());
        assert!(
            direct
                .peer_addr(key, &["0.0.0.0:0".parse().unwrap()])
                .is_err()
        );
        assert_eq!(
            Reach::Personal(ips.to_vec())
                .peer_addr(key, &[])
                .unwrap_err(),
            NO_ADDRESS
        );
    }

    #[test]
    fn link_addresses_need_no_interface_scope() {
        for address in [
            "127.0.0.1",
            "10.0.0.2",
            "100.64.0.7",
            "::1",
            "fd00::2",
            "fec0::1",
            "fe7f::1",
            "::ffff:10.0.0.2",
        ] {
            assert!(link_ip(&address.parse().unwrap()), "{address}");
        }
        for address in [
            "0.0.0.0",
            "::",
            "224.0.0.1",
            "255.255.255.255",
            "ff02::1",
            "fe80::1",
            "febf::1",
        ] {
            assert!(!link_ip(&address.parse().unwrap()), "{address}");
        }
    }
}
