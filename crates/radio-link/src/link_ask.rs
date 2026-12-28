//! What passes between two networks that link: one founder's ask to link, and the copy of a network's
//! record that its members show the other network. This is their form and signatures; what is kept is
//! the store's (`FleetDb::take_link_ask`, `FleetDb::apply_linked`).
use crate::{
    fleet::{FleetRecord, Signer},
    participant::{signature, signed},
};
use serde::{Deserialize, Serialize};

/// Separates an ask to link from all other signed messages.
pub const ASK_DOMAIN: &[u8] = b"radio network link ask 1\n";
const NOT_AN_ASK: &str = "not an ask to link two networks";
const NOT_A_COPY: &str = "not a copy of a network's record";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkAskBody {
    /// The asker's key in the network it asks, so no other member can hand the ask over as its own.
    pub from: String,
    /// The `FleetBody::link_entry` of the network it asks.
    pub to: String,
    /// The asking network's record.
    pub record: FleetRecord,
}

/// The founder of one network asks another to link with it, over the other network's own link.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkAsk {
    pub body: LinkAskBody,
    /// The asking network's founder key over the body: any member of that network has its record.
    pub signature: String,
}

pub fn sign_ask(body: LinkAskBody, founder: &iroh::SecretKey) -> LinkAsk {
    LinkAsk {
        signature: signature(ASK_DOMAIN, &body, founder),
        body,
    }
}

impl LinkAsk {
    /// Checks the form and both signatures, not who handed it over or which network it asks.
    pub fn verify(&self) -> Result<(), &'static str> {
        let body = &self.body;
        (crate::fleet::public_key(&body.from).is_some()
            && crate::wire::hex64(&body.to)
            && body.record.signer == Signer::Founder
            && body.record.verify().is_ok()
            && signed(ASK_DOMAIN, body, &body.record.body.founder, &self.signature))
        .then_some(())
        .ok_or(NOT_AN_ASK)
    }
}

/// A network's record as the networks linked with it keep it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkedCopy {
    /// The newest record signed by the founder the link's entry names.
    pub record: FleetRecord,
    /// The record with which the recovery key replaced that founder, which ends the link. It goes
    /// along with the other, since a computer that has only one the replaced founder signed can't
    /// tell that the key may have been stolen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<FleetRecord>,
}

/// How new a copy is: the epoch and version of the newest record in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    pub epoch: u64,
    pub version: u64,
}

impl LinkedCopy {
    /// Checks both signatures, and that the second record is the same network's under a new founder.
    /// Whether a network links with this one is the store's to say.
    pub fn verify(&self) -> Result<(), &'static str> {
        let body = &self.record.body;
        (self.record.signer == Signer::Founder
            && self.record.verify().is_ok()
            && self.ended.as_ref().is_none_or(|ended| {
                ended.signer == Signer::Recovery
                    && ended.body.id == body.id
                    && ended.body.recovery == body.recovery
                    && ended.body.epoch > body.epoch
                    && ended.verify().is_ok()
            }))
        .then_some(())
        .ok_or(NOT_A_COPY)
    }

    /// The entry of the link this is a copy for.
    pub fn entry(&self) -> String {
        self.record.body.link_entry()
    }

    pub fn newest(&self) -> &FleetRecord {
        self.ended.as_ref().unwrap_or(&self.record)
    }

    pub fn place(&self) -> Place {
        let body = &self.newest().body;
        Place {
            epoch: body.epoch,
            version: body.version,
        }
    }
}

#[cfg(test)]
#[path = "link_ask_tests.rs"]
mod tests;
