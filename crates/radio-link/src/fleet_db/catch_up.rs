//! The store's side of the personal network's catch-up: see `crate::catch_up`.
use super::*;
use crate::catch_up::{CaughtUp, Digest, Entry, Reply, Wanted};

impl FleetDb {
    pub fn catch_up_entries(&self, own: &iroh::EndpointId) -> Result<Vec<Entry>, &'static str> {
        let _ = own;
        Ok(vec![])
    }

    pub fn catch_up_digest(&self, own: &iroh::EndpointId) -> Result<Digest, &'static str> {
        Ok(Digest::of(&self.catch_up_entries(own)?))
    }

    pub fn catch_up_wanted(
        &self,
        own: &iroh::EndpointId,
        theirs: &[Entry],
        now: f64,
    ) -> Result<Vec<Wanted>, &'static str> {
        let _ = (own, theirs, now);
        Ok(vec![])
    }

    pub fn catch_up_reply(
        &self,
        own: &iroh::EndpointId,
        wanted: &[Wanted],
    ) -> Result<Reply, &'static str> {
        let _ = (own, wanted);
        Ok(Reply::default())
    }

    pub fn apply_catch_up(
        &mut self,
        node: &iroh::EndpointId,
        own_name: &str,
        reply: &Reply,
        now: f64,
    ) -> Result<CaughtUp, &'static str> {
        let _ = (node, own_name, reply, now);
        Ok(CaughtUp::default())
    }
}
