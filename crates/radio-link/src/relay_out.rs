use serde::{Deserialize, Serialize};

pub const RELAY_OUT_DOMAIN: &[u8] = b"radio relay out list 1\n";
pub const RELAY_OUT_MAX: usize = 5_000;
const INVALID: &str = "not a list of removed computers";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutBody {
    pub network: String,
    pub relay: String,
    pub version: u64,
    pub out: Vec<String>,
    pub epoch: u64,
    pub record: u64,
    pub notices: Vec<String>,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notice {
    pub network: String,
    pub epoch: u64,
    pub record: u64,
    pub signature: String,
}

#[derive(Serialize)]
struct NoticeBody<'a> {
    network: &'a str,
    key: &'a str,
    epoch: u64,
    record: u64,
}

impl Notice {
    fn signed_bytes(&self, key: &str) -> Vec<u8> {
        let mut bytes = b"radio relay out notice 1\n".to_vec();
        bytes.extend(
            serde_json::to_vec(&NoticeBody {
                network: &self.network,
                key,
                epoch: self.epoch,
                record: self.record,
            })
            .expect("text and numbers serialize"),
        );
        bytes
    }

    pub fn verify(&self, key: &str, founder: &str) -> Result<(), &'static str> {
        if !crate::wire::hex64(&self.network)
            || crate::fleet::public_key(key).is_none()
            || self.epoch > i64::MAX as u64
            || !(1..=i64::MAX as u64).contains(&self.record)
        {
            return Err(INVALID);
        }
        verify_signature(&self.signature, &self.signed_bytes(key), founder)
    }
}

pub fn sign(
    network: &str,
    relay: &str,
    version: u64,
    out: Vec<String>,
    epoch: u64,
    record: u64,
    key: &iroh::SecretKey,
) -> OutList {
    let notice = Notice {
        network: network.into(),
        epoch,
        record,
        signature: String::new(),
    };
    let notices = out
        .iter()
        .map(|subject| {
            data_encoding::HEXLOWER.encode(&key.sign(&notice.signed_bytes(subject)).to_bytes())
        })
        .collect();
    let body = OutBody {
        network: network.into(),
        relay: relay.into(),
        version,
        out,
        epoch,
        record,
        notices,
    };
    OutList {
        signature: data_encoding::HEXLOWER.encode(&key.sign(&signed_bytes(&body)).to_bytes()),
        body,
    }
}

pub(crate) fn signature_form(signature: &str) -> bool {
    signature.len() == 128
        && signature
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn verify_signature(signature: &str, message: &[u8], founder: &str) -> Result<(), &'static str> {
    let founder = crate::fleet::public_key(founder).ok_or(INVALID)?;
    if !signature_form(signature) {
        return Err(INVALID);
    }
    let bytes: [u8; 64] = data_encoding::HEXLOWER
        .decode(signature.as_bytes())
        .map_err(|_| INVALID)?
        .try_into()
        .map_err(|_| INVALID)?;
    founder
        .verify(message, &iroh::Signature::from_bytes(&bytes))
        .map_err(|_| INVALID)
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
            || body.epoch > i64::MAX as u64
            || !(1..=i64::MAX as u64).contains(&body.record)
            || body.notices.len() != body.out.len()
            || body.notices.iter().any(|notice| !signature_form(notice))
            || !signature_form(&self.signature)
        {
            return Err(INVALID);
        }
        Ok(())
    }

    pub(crate) fn verify_signature(&self, founder: &str) -> Result<(), &'static str> {
        verify_signature(&self.signature, &signed_bytes(&self.body), founder)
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
            epoch: 0,
            record: 1,
            notices: vec![],
        }
    }

    fn sign(body: OutBody, key: &iroh::SecretKey) -> OutList {
        super::sign(
            &body.network,
            &body.relay,
            body.version,
            body.out,
            body.epoch,
            body.record,
            key,
        )
    }

    #[test]
    fn notices_verify_only_for_their_subject_and_record() {
        let founder = iroh::SecretKey::generate();
        let mut body = body();
        body.epoch = 3;
        body.record = 8;
        body.out = (0..3)
            .map(|_| iroh::SecretKey::generate().public().to_string())
            .collect();
        body.out.sort();
        let list = sign(body, &founder);
        for (key, signature) in list.body.out.iter().zip(&list.body.notices) {
            let notice = Notice {
                network: list.body.network.clone(),
                epoch: 3,
                record: 8,
                signature: signature.clone(),
            };
            let mut bytes = b"radio relay out notice 1\n".to_vec();
            bytes.extend(
                format!(
                    r#"{{"network":"{}","key":"{key}","epoch":3,"record":8}}"#,
                    notice.network
                )
                .bytes(),
            );
            let raw_signature: [u8; 64] = data_encoding::HEXLOWER
                .decode(signature.as_bytes())
                .unwrap()
                .try_into()
                .unwrap();
            assert!(
                founder
                    .public()
                    .verify(&bytes, &iroh::Signature::from_bytes(&raw_signature))
                    .is_ok()
            );
            let founder_key = founder.public().to_string();
            assert_eq!(notice.verify(key, &founder_key), Ok(()));
            assert!(
                notice
                    .verify(
                        &iroh::SecretKey::generate().public().to_string(),
                        &founder_key
                    )
                    .is_err()
            );
            assert!(
                notice
                    .verify(key, &iroh::SecretKey::generate().public().to_string())
                    .is_err()
            );
            for bad in [
                Notice {
                    network: "cd".repeat(32),
                    ..notice.clone()
                },
                Notice {
                    epoch: 4,
                    ..notice.clone()
                },
                Notice {
                    record: 9,
                    ..notice.clone()
                },
                Notice {
                    signature: list.signature.clone(),
                    ..notice.clone()
                },
                Notice {
                    signature: signature.to_uppercase(),
                    ..notice.clone()
                },
                Notice {
                    signature: "zz".repeat(64),
                    ..notice.clone()
                },
                Notice {
                    signature: "00".repeat(64),
                    ..notice.clone()
                },
                Notice {
                    signature: signature[..126].into(),
                    ..notice.clone()
                },
            ] {
                assert!(bad.verify(key, &founder_key).is_err(), "{bad:?}");
            }
            let mut value = serde_json::to_value(&notice).unwrap();
            value["extra"] = true.into();
            assert!(serde_json::from_value::<Notice>(value).is_err());
        }
    }

    #[test]
    fn out_list_checks_notice_count_form_and_record_bounds() {
        let founder = iroh::SecretKey::generate();
        let mut body = body();
        body.out = vec![founder.public().to_string()];
        let list = sign(body, &founder);
        assert_eq!(list.verify_form(), Ok(()));
        for (epoch, record) in [(i64::MAX as u64 + 1, 1), (0, 0), (0, i64::MAX as u64 + 1)] {
            let mut bad = list.clone();
            bad.body.epoch = epoch;
            bad.body.record = record;
            assert!(bad.verify_form().is_err());
        }
        for notices in [
            vec![],
            vec![list.body.notices[0].clone(); 2],
            vec!["00".repeat(63)],
            vec!["zz".repeat(64)],
            vec![list.body.notices[0].to_uppercase()],
        ] {
            let mut bad = list.clone();
            bad.body.notices = notices;
            assert!(bad.verify_form().is_err());
        }
        let mut valid = list;
        valid.body.epoch = i64::MAX as u64;
        valid.body.record = i64::MAX as u64;
        assert_eq!(valid.verify_form(), Ok(()));
    }

    #[test]
    fn full_list_fits_one_request_with_the_longest_relay_and_largest_numbers() {
        let founder = iroh::SecretKey::generate();
        let mut body = body();
        body.relay = format!("https://{}.example", "a".repeat(240));
        assert_eq!(body.relay.len(), 256);
        assert!(crate::code::relay_name(&body.relay));
        body.version = i64::MAX as u64;
        body.epoch = i64::MAX as u64;
        body.record = i64::MAX as u64;
        body.out = (0..RELAY_OUT_MAX)
            .map(|number| {
                let mut bytes = [0; 32];
                bytes[..8].copy_from_slice(&(number as u64).to_le_bytes());
                iroh::SecretKey::from_bytes(&bytes).public().to_string()
            })
            .collect();
        body.out.sort();
        let list = sign(body, &founder);
        assert_eq!(list.verify(&founder.public().to_string()), Ok(()));
        assert!(serde_json::to_vec(&list).unwrap().len() <= crate::relay_client::REQUEST_BYTES_MAX);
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
