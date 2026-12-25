use serde::{Deserialize, Serialize};

pub const RELAY_OUT_DOMAIN: &[u8] = b"radio relay out list 1\n";
pub const RELAY_OUT_MAX: usize = 8_192;
const INVALID: &str = "not a list of removed computers";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutBody {
    pub network: String,
    pub relay: String,
    pub version: u64,
    pub out: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutList {
    pub body: OutBody,
    pub signature: String,
}

fn signed_bytes(body: &OutBody) -> Vec<u8> {
    let mut bytes = RELAY_OUT_DOMAIN.to_vec();
    bytes.extend(serde_json::to_vec(body).expect("text and numbers serialize"));
    bytes
}

pub fn sign(body: OutBody, key: &iroh::SecretKey) -> OutList {
    OutList {
        signature: data_encoding::HEXLOWER.encode(&key.sign(&signed_bytes(&body)).to_bytes()),
        body,
    }
}

impl OutList {
    pub fn verify(&self, founder: &str) -> Result<(), &'static str> {
        self.verify_form()?;
        self.verify_signature(founder)?;
        if self
            .body
            .out
            .iter()
            .any(|key| crate::fleet::public_key(key).is_none())
        {
            return Err(INVALID);
        }
        Ok(())
    }

    pub(crate) fn verify_form(&self) -> Result<(), &'static str> {
        let body = &self.body;
        if !crate::wire::hex64(&body.network)
            || !(1..=i64::MAX as u64).contains(&body.version)
            || body.out.len() > RELAY_OUT_MAX
            || body.out.windows(2).any(|keys| keys[0] >= keys[1])
            || self.signature.len() != 128
            || !self
                .signature
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(INVALID);
        }
        Ok(())
    }

    pub(crate) fn verify_signature(&self, founder: &str) -> Result<(), &'static str> {
        let founder = crate::fleet::public_key(founder).ok_or(INVALID)?;
        if self.signature.len() != 128 {
            return Err(INVALID);
        }
        let bytes: [u8; 64] = data_encoding::HEXLOWER
            .decode(self.signature.as_bytes())
            .map_err(|_| INVALID)?
            .try_into()
            .map_err(|_| INVALID)?;
        founder
            .verify(
                &signed_bytes(&self.body),
                &iroh::Signature::from_bytes(&bytes),
            )
            .map_err(|_| INVALID)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body() -> OutBody {
        OutBody {
            network: "ab".repeat(32),
            relay: "https://relay.example".into(),
            version: 1,
            out: vec![],
        }
    }

    #[test]
    fn out_list_signature_uses_its_domain_and_json_body() {
        let founder = iroh::SecretKey::generate();
        let list = sign(body(), &founder);
        let mut bytes = b"radio relay out list 1\n".to_vec();
        bytes.extend(serde_json::to_vec(&list.body).unwrap());
        let signature: [u8; 64] = data_encoding::HEXLOWER
            .decode(list.signature.as_bytes())
            .unwrap()
            .try_into()
            .unwrap();
        assert!(
            founder
                .public()
                .verify(&bytes, &iroh::Signature::from_bytes(&signature))
                .is_ok()
        );
    }

    #[test]
    fn out_list_checks_form_signature_and_keys() {
        let founder = iroh::SecretKey::generate();
        let key = founder.public().to_string();
        assert_eq!(sign(body(), &founder).verify(&key), Ok(()));
        let mut invalid = vec![];
        let mut b = body();
        b.network = "wrong".into();
        invalid.push(b);
        let mut b = body();
        b.version = 0;
        invalid.push(b);
        let mut b = body();
        b.version = i64::MAX as u64 + 1;
        invalid.push(b);
        let mut b = body();
        b.out = vec!["wrong".into()];
        invalid.push(b);
        let mut b = body();
        b.out = vec![key.clone(), key.clone()];
        invalid.push(b);
        let mut b = body();
        b.out = vec![key.clone(); RELAY_OUT_MAX + 1];
        invalid.push(b);
        let mut b = body();
        b.out = vec![
            key.clone(),
            iroh::SecretKey::generate().public().to_string(),
        ];
        b.out.sort();
        b.out.reverse();
        invalid.push(b);
        for b in invalid {
            assert_eq!(sign(b, &founder).verify(&key), Err(INVALID));
        }
        let list = sign(body(), &founder);
        assert_eq!(
            list.verify(&iroh::SecretKey::generate().public().to_string()),
            Err(INVALID)
        );
        for signature in [
            "00".repeat(64),
            list.signature.to_uppercase(),
            String::new(),
        ] {
            let mut list = list.clone();
            list.signature = signature;
            assert_eq!(list.verify(&key), Err(INVALID));
        }
        let mut list = list;
        list.body.relay.push('/');
        assert_eq!(list.verify(&key), Err(INVALID));
        let mut b = body();
        b.version = i64::MAX as u64;
        b.out = vec![key.clone()];
        assert_eq!(sign(b, &founder).verify(&key), Ok(()));
    }

    #[test]
    fn out_list_accepts_the_maximum_and_rejects_one_more() {
        let founder = iroh::SecretKey::generate();
        let mut out: Vec<_> = (0..=RELAY_OUT_MAX)
            .map(|number| {
                let mut bytes = [0; 32];
                bytes[..8].copy_from_slice(&(number as u64).to_le_bytes());
                iroh::SecretKey::from_bytes(&bytes).public().to_string()
            })
            .collect();
        out.sort();
        let mut body = body();
        body.out = out;
        assert_eq!(
            sign(body.clone(), &founder).verify(&founder.public().to_string()),
            Err(INVALID)
        );
        body.out.pop();
        assert_eq!(
            sign(body, &founder).verify(&founder.public().to_string()),
            Ok(())
        );
    }

    #[test]
    fn out_list_denies_unknown_fields() {
        let founder = iroh::SecretKey::generate();
        let list = sign(body(), &founder);
        for inside in [true, false] {
            let mut value = serde_json::to_value(&list).unwrap();
            let target = if inside {
                &mut value["body"]
            } else {
                &mut value
            };
            target["extra"] = true.into();
            assert!(serde_json::from_value::<OutList>(value).is_err());
        }
    }
}
