//! What a network's participants are called: the name each one signs for that network with its
//! membership key, and the vouch its founder or an admitter signs for one. This is the records'
//! form and signature, and how two names compare; what is kept, and which vouch counts, is the
//! store's (`FleetDb::apply_participant`, `FleetDb::participants`), and how they reach the other
//! members is `participant_link`'s.
use icu_normalizer::ComposingNormalizerBorrowed;
use serde::{Deserialize, Serialize};

/// Separates a participant's name from all other signed messages.
pub const NAME_DOMAIN: &[u8] = b"radio participant name 1\n";
/// Separates a vouch from all other signed messages.
pub const VOUCH_DOMAIN: &[u8] = b"radio name vouch 1\n";
/// The most bytes in a participant's name. A room's author name may have as many characters.
pub const NAME_MAX: usize = 64;
pub const NOT_A_NAME: &str = "not a display name";
/// The most records in one `Page`, so it fits a 1 MiB frame.
pub const PAGE_MAX: usize = 1024;
/// The most records in one `Request::LinkedNames`, so the longest fit a control frame.
pub const NAMES_MAX: usize = 64;
/// How many of a key's hex digits its fingerprint shows: 64 bits.
const FINGERPRINT_DIGITS: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NameBody {
    pub network: String,
    pub key: String,
    pub version: u64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NameRecord {
    pub body: NameBody,
    pub signature: String,
}

/// "The key `subject` is `name`", or, without a name, that the signer no longer says so.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VouchBody {
    pub network: String,
    pub signer: String,
    pub subject: String,
    pub version: u64,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VouchRecord {
    pub body: VouchBody,
    pub signature: String,
}

/// Either of the two, as the computers of a network pass them on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Record {
    Name(NameRecord),
    Vouch(VouchRecord),
}

impl Record {
    pub fn network(&self) -> &str {
        match self {
            Self::Name(record) => &record.body.network,
            Self::Vouch(record) => &record.body.network,
        }
    }

    pub fn signer(&self) -> &str {
        match self {
            Self::Name(record) => &record.body.key,
            Self::Vouch(record) => &record.body.signer,
        }
    }

    /// Whom it names; for a name, its signer.
    pub fn subject(&self) -> &str {
        match self {
            Self::Name(record) => &record.body.key,
            Self::Vouch(record) => &record.body.subject,
        }
    }

    /// What decides between two records by one signer about one key: the higher one is kept. Two of
    /// one version are told apart by their signatures, so every computer keeps the same one
    /// whichever came first.
    pub fn rank(&self) -> (u64, &str) {
        match self {
            Self::Name(record) => (record.body.version, &record.signature),
            Self::Vouch(record) => (record.body.version, &record.signature),
        }
    }

    pub fn verify(&self) -> Result<(), &'static str> {
        match self {
            Self::Name(record) => record.verify(),
            Self::Vouch(record) => record.verify(),
        }
    }
}

/// The records one computer took after some place, in the order it took them. The order is that
/// computer's own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub records: Vec<Record>,
    /// What to ask for the next page with: the place of the last record here.
    pub through: u64,
    /// Whether that computer took more after it.
    pub more: bool,
}

impl Page {
    /// Whether an asker takes it: no longer than an honest page, never empty with more to come, and
    /// with one record at most by one signer about one key. A list keeps no more than that, and
    /// taking each of a thousand versions of one name would write a thousand times.
    pub(crate) fn valid(&self) -> bool {
        let mut pairs = std::collections::HashSet::new();
        self.records.len() <= PAGE_MAX
            && !(self.more && self.records.is_empty())
            && (self.records.iter()).all(|record| pairs.insert((record.signer(), record.subject())))
    }
}

/// A participant as this computer's store knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Participant {
    pub key: String,
    /// The key's first 16 hex digits, or all 64 when `same_fingerprint`.
    pub fingerprint: String,
    /// Whether another participant's key starts with the same 16 digits.
    pub same_fingerprint: bool,
    /// The name it signed; none when this computer holds no record of one.
    pub name: Option<String>,
    /// The key of the founder or admitter who vouches for exactly that name.
    pub vouched_by: Option<String>,
    /// Whether another participant's name reads the same: see `compared`.
    pub duplicate_name: bool,
}

/// The bytes a record's signature is over: what kind it is, then its body.
fn signed_bytes(domain: &[u8], body: &impl Serialize) -> Vec<u8> {
    let mut bytes = domain.to_vec();
    bytes.extend(serde_json::to_vec(body).expect("text and numbers serialize"));
    bytes
}

pub(crate) fn signature(domain: &[u8], body: &impl Serialize, key: &iroh::SecretKey) -> String {
    data_encoding::HEXLOWER.encode(&key.sign(&signed_bytes(domain, body)).to_bytes())
}

/// Whether `signature` is `signer`'s over `body`; `signer` in its one lowercase spelling.
pub(crate) fn signed(domain: &[u8], body: &impl Serialize, signer: &str, signature: &str) -> bool {
    let decoded = data_encoding::HEXLOWER.decode(signature.as_bytes()).ok();
    crate::fleet::public_key(signer)
        .zip(decoded.and_then(|bytes| <[u8; 64]>::try_from(bytes).ok()))
        .is_some_and(|(key, bytes)| {
            let signature = iroh::Signature::from_bytes(&bytes);
            key.verify(&signed_bytes(domain, body), &signature).is_ok()
        })
}

fn valid_version(version: u64) -> bool {
    (1..=i64::MAX as u64).contains(&version)
}

pub fn sign_name(body: NameBody, key: &iroh::SecretKey) -> NameRecord {
    NameRecord {
        signature: signature(NAME_DOMAIN, &body, key),
        body,
    }
}

/// `name`, cleaned, as `key` signs it for a network it asks to join. The version is the clock's, so a
/// name the person asks with later is the newer one.
pub fn own_name(
    key: &iroh::SecretKey,
    network: &str,
    name: &str,
    now: f64,
) -> Result<NameRecord, &'static str> {
    let record = sign_name(
        NameBody {
            network: network.to_owned(),
            key: key.public().to_string(),
            version: version_at(now),
            name: clean_name(name)?,
        },
        key,
    );
    record.verify()?;
    Ok(record)
}

/// The first version a computer signs at `now`: while its clock only goes forward, above every one it
/// signed before.
pub(crate) fn version_at(now: f64) -> u64 {
    ((now * 1000.0).floor() as u64).max(1)
}

pub fn sign_vouch(body: VouchBody, key: &iroh::SecretKey) -> VouchRecord {
    VouchRecord {
        signature: signature(VOUCH_DOMAIN, &body, key),
        body,
    }
}

impl NameRecord {
    /// Checks the form and the signature, not whether the key is a member's.
    pub fn verify(&self) -> Result<(), &'static str> {
        let body = &self.body;
        (crate::wire::hex64(&body.network)
            && valid_version(body.version)
            && is_clean(&body.name)
            && signed(NAME_DOMAIN, body, &body.key, &self.signature))
        .then_some(())
        .ok_or("not a name record")
    }
}

impl VouchRecord {
    /// Checks the form and the signature, not whether the signer may vouch.
    pub fn verify(&self) -> Result<(), &'static str> {
        let body = &self.body;
        (crate::wire::hex64(&body.network)
            && crate::fleet::public_key(&body.subject).is_some()
            && body.subject != body.signer
            && valid_version(body.version)
            && body.name.as_deref().is_none_or(is_clean)
            && signed(VOUCH_DOMAIN, body, &body.signer, &self.signature))
        .then_some(())
        .ok_or("not a vouch")
    }
}

/// The one form a name is signed in: single spaces, one Unicode spelling (NFC), 1 to `NAME_MAX`
/// bytes. A tab, a line break or any other blank becomes a space. Text with another control or an
/// invisible character is refused, not repaired: what it would become may not be what was meant.
pub fn clean_name(text: &str) -> Result<String, &'static str> {
    let spaced = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = ComposingNormalizerBorrowed::new_nfc()
        .normalize(&spaced)
        .into_owned();
    if name.is_empty()
        || name.len() > NAME_MAX
        || name.chars().any(|c| c.is_control() || is_invisible(c))
    {
        return Err(NOT_A_NAME);
    }
    Ok(name)
}

fn is_clean(name: &str) -> bool {
    // The length first: a peer's text is not normalized whole when it is too long to be a name.
    name.len() <= NAME_MAX && clean_name(name).is_ok_and(|clean| clean == name)
}

/// The characters a room's text never keeps, and a few more that are drawn as nothing. A test in
/// the daemon fails when a room would change a name taken here.
pub fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}' | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}' | '\u{FFA0}' | '\u{FFF0}'..='\u{FFFB}'
            | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}'
            | '\u{070F}' | '\u{2800}' | '\u{13430}'..='\u{1343F}' | '\u{1D159}'
    )
}

/// What two names that read the same have in common: compatibility spelling (NFKC), case, spaces
/// and common punctuation aside. Look-alike letters stay different.
pub fn compared(name: &str) -> String {
    let nfkc = ComposingNormalizerBorrowed::new_nfkc();
    // Up, then down: it brings together what lowercase alone keeps apart, as a final sigma.
    let folded: String = nfkc
        .normalize(name)
        .chars()
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase)
        .collect();
    let folded = nfkc.normalize(&folded);
    let letters: String = folded.chars().filter(|c| !is_separator(*c)).collect();
    if letters.is_empty() {
        folded.into_owned()
    } else {
        letters
    }
}

fn is_separator(c: char) -> bool {
    c.is_whitespace()
        || c.is_ascii_punctuation()
        || matches!(c, '\u{B7}' | '\u{2BC}' | '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205E}' | '\u{2E00}'..='\u{2E5D}' | '\u{30FB}')
}

/// The start of a key a person can compare, or the whole of a text too short to be one.
pub fn fingerprint(key: &str) -> &str {
    key.get(..FINGERPRINT_DIGITS).unwrap_or(key)
}

#[cfg(test)]
#[path = "participant_tests.rs"]
mod tests;
