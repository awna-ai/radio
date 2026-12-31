pub mod admit;
pub mod catch_up;
mod catch_up_link;
pub mod code;
pub mod computer_record;
pub mod delivery;
pub mod endpoint;
pub mod fleet;
pub mod fleet_db;
mod fleet_topic;
pub mod frame;
pub mod handler;
pub mod home_relay;
mod home_watch;
pub mod join;
pub mod key;
pub mod link;
pub mod link_ask;
pub mod linked_link;
pub mod member_card;
pub mod membership;
pub mod moderation;
pub mod moderation_link;
pub mod network_rule;
pub mod node;
pub mod participant;
pub mod participant_link;
mod peers;
pub mod relay_client;
pub mod relay_gate;
mod relay_notice;
pub mod relay_out;
pub mod relay_push;
pub use peers::{KeptPeer, KeptState};
pub mod room;
pub mod room_check;
pub mod sim;
pub mod status;
pub mod topic;
mod topic_rate;
pub mod wire;
pub mod work_together;
pub use iroh::{EndpointId, RelayUrl, SecretKey};

#[cfg(feature = "relay")]
pub mod relay;

#[cfg(feature = "relay")]
pub(crate) mod relay_ws;

#[cfg(feature = "relay")]
pub(crate) mod relay_caps;
#[cfg(feature = "relay")]
pub(crate) mod relay_http;
#[cfg(feature = "relay")]
pub(crate) mod relay_tls;

#[cfg(test)]
mod relay_test_support;
