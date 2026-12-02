use super::*;
use iroh::endpoint::{PortmapperConfig, presets};
use radio_link::endpoint::ALPN;

pub async fn hostile() -> iroh::Endpoint {
    bounded(
        iroh::Endpoint::builder(presets::Minimal)
            .secret_key(SecretKey::generate())
            .alpns(vec![ALPN.to_vec()])
            .relay_mode(iroh::RelayMode::Disabled)
            .portmapper_config(PortmapperConfig::Disabled)
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0".parse::<std::net::SocketAddr>().unwrap())
            .unwrap()
            .bind(),
    )
    .await
    .unwrap()
}
