//! Socket and authenticated-endpoint slots, released with their owning streams.
use std::{
    collections::HashMap,
    hash::Hash,
    net::{IpAddr, Ipv4Addr},
    sync::{Arc, Mutex},
};

pub(crate) struct Slot<K: Eq + Hash + Copy> {
    counts: Arc<Mutex<HashMap<K, usize>>>,
    key: K,
}
impl<K: Eq + Hash + Copy> Slot<K> {
    pub(crate) fn take(
        counts: &Arc<Mutex<HashMap<K, usize>>>,
        key: K,
        maximum: usize,
    ) -> Option<Self> {
        let mut map = counts.lock().ok()?;
        let count = map.entry(key).or_default();
        if *count >= maximum {
            return None;
        }
        *count += 1;
        Some(Self {
            counts: counts.clone(),
            key,
        })
    }
}
impl<K: Eq + Hash + Copy> Drop for Slot<K> {
    fn drop(&mut self) {
        let Ok(mut map) = self.counts.lock() else {
            return;
        };
        if let Some(count) = map.get_mut(&self.key) {
            *count -= 1;
            if *count == 0 {
                map.remove(&self.key);
            }
        }
    }
}
pub(crate) type EndpointSlot = Slot<iroh::EndpointId>;
pub(crate) type IpSlot = Slot<IpKey>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum IpKey {
    V4(Ipv4Addr),
    V6([u8; 8]),
}
pub(crate) fn ip_key(ip: IpAddr) -> IpKey {
    match ip {
        IpAddr::V4(ip) => IpKey::V4(ip),
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(ip) => IpKey::V4(ip),
            None => {
                let mut prefix = [0; 8];
                prefix.copy_from_slice(&ip.octets()[..8]);
                IpKey::V6(prefix)
            }
        },
    }
}
