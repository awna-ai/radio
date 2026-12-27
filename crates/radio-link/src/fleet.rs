use serde::{Deserialize, Serialize};
pub const RELAY_WEIGHT_MAX: u16 = 100;
pub const RELAYS_MAX: usize = 8;
pub const RECORD_DOMAIN: &[u8] = b"radio fleet record 1\n";
const LINK_DOMAIN: &[u8] = b"radio network link 1\n";

/// How often one participant may write into a network's rooms: posts, and as many status edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rate {
    pub minute: u32,
    pub day: u32,
}

impl Rate {
    /// The rate of a network whose founder set none.
    pub const DEFAULT: Self = Self {
        minute: 20,
        day: 600,
    };
    /// The most this computer lets anyone write, whatever a network's record says.
    pub const CEILING: Self = Self {
        minute: 100,
        day: 3000,
    };

    fn valid(self) -> bool {
        (1..=self.day).contains(&self.minute)
    }

    fn covers(self, other: Self) -> bool {
        self.minute >= other.minute && self.day >= other.day
    }

    fn or_more(self, other: Self) -> Self {
        Self {
            minute: self.minute.max(other.minute),
            day: self.day.max(other.day),
        }
    }

    /// This rate held to the ceiling.
    fn held(self) -> Self {
        Self {
            minute: self.minute.min(Self::CEILING.minute),
            day: self.day.min(Self::CEILING.day),
        }
    }

    /// Whether a founder may set it.
    pub fn may_be_set(self) -> bool {
        self.valid() && Self::CEILING.covers(self)
    }
}

/// The rate a founder set, and the highest the network has had. Rooms keep thirty days, so what an
/// earlier, higher rate allowed is still sent to computers that never saw that record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedRate {
    pub now: Rate,
    pub highest: Rate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FleetBody {
    pub id: String,
    pub name: String,
    pub version: u64,
    pub epoch: u64,
    pub founder: String,
    pub recovery: String,
    pub release_key: Option<String>,
    pub relays: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relay_weights: Vec<u16>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub admitters: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moderators: Vec<String>,
    /// The `link_entry` of each network this one links with.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    /// None while the rate is the default and never was higher.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<SignedRate>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Signer {
    Founder,
    Recovery,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FleetRecord {
    pub body: FleetBody,
    pub signer: Signer,
    pub signature: String,
}
fn signed_bytes(body: &FleetBody) -> Vec<u8> {
    let mut bytes = RECORD_DOMAIN.to_vec();
    bytes.extend(serde_json::to_vec(body).expect("fleet body serializes"));
    bytes
}

pub fn sign(body: FleetBody, signer: Signer, key: &iroh::SecretKey) -> FleetRecord {
    let signature = data_encoding::HEXLOWER.encode(&key.sign(&signed_bytes(&body)).to_bytes());
    FleetRecord {
        body,
        signer,
        signature,
    }
}

pub(crate) fn public_key(hex: &str) -> Option<iroh::PublicKey> {
    if !crate::wire::hex64(hex) {
        return None;
    }
    let bytes: [u8; 32] = data_encoding::HEXLOWER
        .decode(hex.as_bytes())
        .ok()?
        .try_into()
        .ok()?;
    iroh::PublicKey::from_bytes(&bytes).ok()
}

fn valid_list(values: &[String], limit: usize, valid: impl Fn(&str) -> bool) -> bool {
    values.len() <= limit
        && values
            .iter()
            .enumerate()
            .all(|(index, value)| valid(value) && !values[..index].contains(value))
}

impl FleetBody {
    /// What another network's founder signs into `links` to link with this one. It pins the founder
    /// and the recovery key, so a record someone else signs under this id is not this network's, and
    /// the epoch, so an entry signed for a founder this network replaced is not one for its new founder.
    pub fn link_entry(&self) -> String {
        crate::moderation::hash(
            LINK_DOMAIN,
            &(&self.id, self.epoch, &self.founder, &self.recovery),
        )
    }

    /// Returns a relay's weight; meaningful only on a verified record.
    pub fn relay_weight(&self, index: usize) -> u16 {
        self.relay_weights.get(index).copied().unwrap_or(1)
    }

    /// The rate a room's home holds each participant to.
    pub fn rate(&self) -> Rate {
        self.rate.map_or(Rate::DEFAULT, |rate| rate.now.held())
    }

    /// The rate a receiver counts by: never less than any home was allowed.
    pub fn highest_rate(&self) -> Rate {
        self.rate.map_or(Rate::DEFAULT, |rate| rate.highest.held())
    }

    /// Sets the rate, keeping the highest there was.
    pub(crate) fn set_rate(&mut self, now: Rate) {
        let before = self.rate.map_or(Rate::DEFAULT, |rate| rate.highest);
        let highest = before.or_more(now);
        self.rate = (now != Rate::DEFAULT || highest != Rate::DEFAULT)
            .then_some(SignedRate { now, highest });
    }

    /// Any value above the ceiling is still a record, so a later version may raise the ceiling.
    fn valid_rate(&self) -> bool {
        self.rate.is_none_or(|SignedRate { now, highest }| {
            now.valid()
                && highest.valid()
                && highest.covers(now)
                && highest.covers(Rate::DEFAULT)
                && (now != Rate::DEFAULT || highest != Rate::DEFAULT)
        })
    }

    fn valid_weights(&self) -> bool {
        self.relay_weights.is_empty()
            || (self.relay_weights.len() == self.relays.len()
                && self
                    .relay_weights
                    .iter()
                    .all(|w| (1..=RELAY_WEIGHT_MAX).contains(w))
                && self.relay_weights.iter().any(|w| *w != 1))
    }
}

impl FleetRecord {
    pub fn verify(&self) -> Result<(), &'static str> {
        const INVALID: &str = "not a fleet record";
        let body = &self.body;
        let founder = public_key(&body.founder).ok_or(INVALID)?;
        let recovery = public_key(&body.recovery).ok_or(INVALID)?;
        if !crate::wire::hex64(&body.id)
            || !crate::wire::member_name(&body.name)
            || body.version == 0
            || founder == recovery
            || !(crate::code::NetworkHints {
                relays: body.relays.clone(),
            })
            .valid()
            || !body.valid_weights()
            || !body.valid_rate()
            || !valid_list(&body.admitters, 64, |key| {
                key != body.recovery && public_key(key).is_some()
            })
            || !valid_list(&body.moderators, 64, |key| {
                key != body.recovery && public_key(key).is_some()
            })
            || !valid_list(&body.links, 8, |id| crate::wire::hex64(id) && id != body.id)
            || body
                .release_key
                .as_ref()
                .is_some_and(|key| public_key(key).is_none())
            || self.signature.len() != 128
        {
            return Err(INVALID);
        }
        let bytes: [u8; 64] = data_encoding::HEXLOWER
            .decode(self.signature.as_bytes())
            .map_err(|_| INVALID)?
            .try_into()
            .map_err(|_| INVALID)?;
        let key = match self.signer {
            Signer::Founder => founder,
            Signer::Recovery => recovery,
        };
        key.verify(&signed_bytes(body), &iroh::Signature::from_bytes(&bytes))
            .map_err(|_| "the fleet record's signature does not verify")
    }
}

pub fn accept(current: Option<&FleetRecord>, new: &FleetRecord) -> Result<(), &'static str> {
    new.verify()?;
    let Some(current) = current else {
        return Ok(());
    };
    if new.body.id != current.body.id {
        return Err("the fleet record is for another fleet");
    }
    if new.body.recovery != current.body.recovery {
        return Err("the fleet record changes its recovery key");
    }
    match new.signer {
        Signer::Founder => {
            if new.body.epoch != current.body.epoch {
                return Err("only the recovery key starts a new epoch");
            }
            if new.body.version <= current.body.version {
                return Err("the fleet record is not newer");
            }
            if new.body.founder != current.body.founder {
                return Err("only the recovery key names a new founding member");
            }
        }
        Signer::Recovery => {
            if new.body.epoch <= current.body.epoch {
                return Err("the fleet record is not newer");
            }
            if new.body.name != current.body.name
                || new.body.relays != current.body.relays
                || new.body.relay_weights != current.body.relay_weights
                || new.body.admitters != current.body.admitters
                || new.body.moderators != current.body.moderators
                || new.body.links != current.body.links
                || new.body.rate != current.body.rate
            {
                return Err(
                    "the recovery key changes only the founding member and the release key",
                );
            }
        }
    }
    Ok(())
}

pub fn found(
    node: &iroh::SecretKey,
    name: &str,
) -> Result<(FleetRecord, iroh::SecretKey), &'static str> {
    if !crate::wire::member_name(name) {
        return Err("not a fleet name");
    }
    found_network(node, &new_network_id()?, name)
}

/// Makes a random network id without creating an identity key.
pub fn new_network_id() -> Result<String, &'static str> {
    let mut id = [0; 32];
    getrandom::fill(&mut id).map_err(|_| "the fleet could not be made")?;
    Ok(data_encoding::HEXLOWER.encode(&id))
}

pub fn found_network(
    node: &iroh::SecretKey,
    id: &str,
    name: &str,
) -> Result<(FleetRecord, iroh::SecretKey), &'static str> {
    if !crate::wire::member_name(name) {
        return Err("not a fleet name");
    }
    if !crate::wire::hex64(id) {
        return Err("not a fleet record");
    }
    let recovery = loop {
        let key = iroh::SecretKey::generate();
        if key.public() != node.public() {
            break key;
        }
    };
    let body = FleetBody {
        id: id.into(),
        name: name.into(),
        version: 1,
        epoch: 0,
        founder: node.public().to_string(),
        recovery: recovery.public().to_string(),
        release_key: None,
        relays: vec![],
        relay_weights: vec![],
        admitters: vec![],
        moderators: vec![],
        links: vec![],
        rate: None,
    };
    Ok((sign(body, Signer::Founder, node), recovery))
}

#[cfg(test)]
#[path = "fleet_tests.rs"]
mod tests;
