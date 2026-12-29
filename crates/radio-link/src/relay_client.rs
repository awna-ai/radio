use crate::{
    fleet::FleetRecord,
    membership::SignedRecord,
    network_rule::{HistoryEntry, RelayHistory},
};
use std::{sync::Arc, time::Duration};

pub const RELAY_ANSWER_MAX: usize = 65_536;
pub const REQUEST_BYTES_MAX: usize = 1_048_576;
pub const RELAY_HISTORY_MAX: usize = 4096;
const UNREACHABLE: &str = "the relay could not be reached";
const NOT_UNDERSTOOD: &str = "the relay's answer is not understood";
const HISTORY_TOO_LARGE: &str = "the network's history is too large for a relay";

/// Whether a relay admit token has the shared wire shape.
pub fn relay_token(token: &str) -> bool {
    token.strip_prefix("rt1.").is_some_and(crate::wire::hex64)
}

#[derive(Clone, Copy)]
pub enum RelayMethod {
    Post,
    Put,
}

pub trait RelayTransport: Send + Sync {
    /// One request; answers the status and at most RELAY_ANSWER_MAX bytes of body.
    fn send(
        &self,
        method: RelayMethod,
        url: &str,
        body: Vec<u8>,
    ) -> Result<(u16, Vec<u8>), &'static str>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PutAnswer {
    Taken,
    NotNewer,
    NotRegistered,
    /// Refused, as by a relay with no place for a new founder: a removal may free one.
    Full,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutAnswer {
    Taken(u64),
    NotNewer(u64),
    NotRegistered,
    NotUnderstood,
}

pub fn put_out(
    transport: &dyn RelayTransport,
    url: &str,
    list: &crate::relay_out::OutList,
) -> Result<OutAnswer, Fail> {
    #[derive(serde::Deserialize)]
    struct Version {
        version: u64,
    }
    if !crate::wire::hex64(&list.body.network) {
        return Err(Fail::Unreachable);
    }
    let request = serde_json::to_vec(list).map_err(|_| Fail::Unreachable)?;
    if request.len() > REQUEST_BYTES_MAX {
        return Err(Fail::Unreachable);
    }
    let endpoint = format!(
        "{}/radio/v1/networks/{}/out",
        url.strip_suffix('/').unwrap_or(url),
        list.body.network
    );
    let (status, body) = transport
        .send(RelayMethod::Put, &endpoint, request)
        .map_err(|_| Fail::Unreachable)?;
    if body.len() > RELAY_ANSWER_MAX {
        return Err(Fail::Unreachable);
    }
    match status {
        404 => Ok(if body == b"the network is not registered here" {
            OutAnswer::NotRegistered
        } else {
            OutAnswer::NotUnderstood
        }),
        200 | 409 => {
            let answer: Version = serde_json::from_slice(&body).map_err(|_| Fail::Unreachable)?;
            if answer.version == 0 || answer.version >= i64::MAX as u64 {
                return Err(Fail::Unreachable);
            }
            Ok(if status == 200 {
                OutAnswer::Taken(answer.version)
            } else {
                OutAnswer::NotNewer(answer.version)
            })
        }
        _ => Err(Fail::Unreachable),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecordAnswer {
    Applied,
    Already,
    Refused,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fail {
    Unreachable,
    NotRegistered,
}

#[derive(Default, Debug)]
pub struct PushOutcome {
    pub put: Option<Result<PutAnswer, Fail>>,
    pub post: Option<Result<Vec<RecordAnswer>, Fail>>,
}

pub fn post_records(
    transport: &dyn RelayTransport,
    url: &str,
    network: &str,
    records: &[SignedRecord],
) -> Result<Vec<RecordAnswer>, Fail> {
    debug_assert!(records.len() <= 256, "too many records");
    if records.len() > 256 || !crate::wire::hex64(network) {
        return Err(Fail::Unreachable);
    }
    #[derive(serde::Serialize)]
    struct Records<'a> {
        records: &'a [SignedRecord],
    }
    #[derive(serde::Deserialize)]
    struct Answers {
        results: Vec<String>,
    }
    let request = serde_json::to_vec(&Records { records }).map_err(|_| Fail::Unreachable)?;
    if request.len() > REQUEST_BYTES_MAX {
        return Err(Fail::Unreachable);
    }
    let endpoint = format!(
        "{}/radio/v1/networks/{network}/records",
        url.strip_suffix('/').unwrap_or(url)
    );
    let (status, body) = transport
        .send(RelayMethod::Post, &endpoint, request)
        .map_err(|_| Fail::Unreachable)?;
    if status == 404 {
        return Err(Fail::NotRegistered);
    }
    // A relay that can't read these, or has no room for them, must not hold a recovery up.
    if matches!(status, 400 | 413) {
        return Ok(vec![RecordAnswer::Refused; records.len()]);
    }
    if status != 200 || body.len() > RELAY_ANSWER_MAX {
        return Err(Fail::Unreachable);
    }
    let answers: Answers = serde_json::from_slice(&body).map_err(|_| Fail::Unreachable)?;
    if answers.results.len() != records.len() {
        return Err(Fail::Unreachable);
    }
    answers
        .results
        .iter()
        .map(|answer| match answer.as_str() {
            "applied" => Ok(RecordAnswer::Applied),
            "already" => Ok(RecordAnswer::Already),
            phrase if phrase.starts_with("refused: ") => Ok(RecordAnswer::Refused),
            _ => Err(Fail::Unreachable),
        })
        .collect()
}

/// Sends the network's record, after the `recovery` it follows when the relay missed that one.
pub fn put_record(
    transport: &dyn RelayTransport,
    url: &str,
    record: &FleetRecord,
    recovery: Option<&FleetRecord>,
) -> Result<PutAnswer, Fail> {
    let (status, body) =
        update_request(transport, url, record, recovery).map_err(|_| Fail::Unreachable)?;
    match status {
        400 => Ok(PutAnswer::NotNewer),
        403 => Ok(PutAnswer::Full),
        404 => Ok(PutAnswer::NotRegistered),
        200 if body.len() <= RELAY_ANSWER_MAX => {
            let answer: Registration =
                serde_json::from_slice(&body).map_err(|_| Fail::Unreachable)?;
            Ok(if answer.registered {
                PutAnswer::Taken
            } else {
                PutAnswer::NotRegistered
            })
        }
        _ => Err(Fail::Unreachable),
    }
}

pub struct HttpsTransport;
impl RelayTransport for HttpsTransport {
    fn send(
        &self,
        method: RelayMethod,
        url: &str,
        body: Vec<u8>,
    ) -> Result<(u16, Vec<u8>), &'static str> {
        if !url.starts_with("https://") {
            return Err("not a relay address");
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| UNREACHABLE)?;
        let result = runtime.block_on(send_http(method, url, body));
        runtime.shutdown_timeout(Duration::from_secs(1));
        result
    }
}

fn http_client() -> Result<reqwest::Client, &'static str> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|_| UNREACHABLE)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(
            rustls_platform_verifier::Verifier::new(provider).map_err(|_| UNREACHABLE)?,
        ))
        .with_no_client_auth();
    reqwest::Client::builder()
        .no_proxy()
        .tls_backend_preconfigured(tls)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| UNREACHABLE)
}

const PROBE_PATH: &str = "/ping";

pub(crate) async fn probe_relay(url: &iroh::RelayUrl) -> bool {
    tokio::time::timeout(Duration::from_secs(5), async {
        let url = url.join(PROBE_PATH).ok()?;
        let response = http_client().ok()?.get(url).send().await.ok()?;
        Some(response.status() == reqwest::StatusCode::OK)
    })
    .await
    .ok()
    .flatten()
    .unwrap_or(false)
}

pub(crate) async fn send_http(
    method: RelayMethod,
    url: &str,
    body: Vec<u8>,
) -> Result<(u16, Vec<u8>), &'static str> {
    let client = http_client()?;
    let request = match method {
        RelayMethod::Post => client.post(url),
        RelayMethod::Put => client.put(url),
    };
    let answer = request
        .header("Content-Type", "application/json")
        .body(body)
        .send()
        .await
        .map_err(|_| UNREACHABLE)?;
    let status = answer.status().as_u16();
    Ok((status, read_capped(answer).await?))
}

async fn read_capped(mut answer: reqwest::Response) -> Result<Vec<u8>, &'static str> {
    let mut body = Vec::new();
    while let Some(chunk) = answer.chunk().await.map_err(|_| UNREACHABLE)? {
        if chunk.len() > RELAY_ANSWER_MAX - body.len() {
            return Err("the relay's answer is too large");
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn serialized_registration(
    token: &str,
    record: &FleetRecord,
    history: &RelayHistory,
    proof: &str,
) -> Result<Vec<u8>, &'static str> {
    let mut records = history.records.clone();
    if records.last() != Some(record) {
        records.push(record.clone());
    }
    if history.history.len() > RELAY_HISTORY_MAX
        || records.len() > crate::network_rule::FLEET_RECORDS_MAX
    {
        return Err(HISTORY_TOO_LARGE);
    }
    #[derive(serde::Serialize)]
    struct Registration<'a> {
        proof: &'a str,
        token: &'a str,
        record: &'a FleetRecord,
        records: &'a [FleetRecord],
        history: &'a [HistoryEntry],
    }
    let body = serde_json::to_vec(&Registration {
        proof,
        token,
        record,
        records: &records,
        history: &history.history,
    })
    .map_err(|_| HISTORY_TOO_LARGE)?;
    if body.len() > REQUEST_BYTES_MAX {
        return Err(HISTORY_TOO_LARGE);
    }
    Ok(body)
}

/// Checks the relay's registration limits before handing the request to a worker.
pub fn check_registration(
    token: &str,
    record: &FleetRecord,
    history: &RelayHistory,
    proof: &str,
) -> Result<(), &'static str> {
    serialized_registration(token, record, history, proof).map(drop)
}

pub fn register(
    transport: &dyn RelayTransport,
    url: &str,
    token: &str,
    record: &FleetRecord,
    history: &RelayHistory,
    proof: &str,
) -> Result<(), &'static str> {
    let body = serialized_registration(token, record, history, proof)?;
    let endpoint = format!("{}/radio/v1/networks", url.strip_suffix('/').unwrap_or(url));
    let (status, body) = transport.send(RelayMethod::Post, &endpoint, body)?;
    if status == 201 {
        return Ok(());
    }
    Err(match status {
        403 if body == b"not a live token" => "the relay did not take the token",
        409 => "the network is already on that relay",
        _ => "the relay refused the network",
    })
}

#[derive(serde::Deserialize)]
struct Registration {
    registered: bool,
}

/// A relay that missed the `recovery` takes no record after that one, so one that refuses `record`
/// is sent the recovery first. Answers what the relay said last.
fn update_request(
    transport: &dyn RelayTransport,
    url: &str,
    record: &FleetRecord,
    recovery: Option<&FleetRecord>,
) -> Result<(u16, Vec<u8>), &'static str> {
    let answer = send_record(transport, url, record)?;
    let (400, Some(recovery)) = (answer.0, recovery) else {
        return Ok(answer);
    };
    let (status, body) = send_record(transport, url, recovery)?;
    let taken = status == 200
        && serde_json::from_slice(&body).is_ok_and(|answer: Registration| answer.registered);
    if !taken {
        return Ok((status, body));
    }
    send_record(transport, url, record)
}

fn send_record(
    transport: &dyn RelayTransport,
    url: &str,
    record: &FleetRecord,
) -> Result<(u16, Vec<u8>), &'static str> {
    let body = serde_json::to_vec(record).map_err(|_| "the relay refused the record")?;
    let endpoint = format!(
        "{}/radio/v1/networks/{}",
        url.strip_suffix('/').unwrap_or(url),
        record.body.id
    );
    transport.send(RelayMethod::Put, &endpoint, body)
}

/// Whether the relay still holds the network after `record`, sent as `put_record` sends it.
pub fn update(
    transport: &dyn RelayTransport,
    url: &str,
    record: &FleetRecord,
    recovery: Option<&FleetRecord>,
) -> Result<bool, &'static str> {
    let (status, body) = update_request(transport, url, record, recovery)?;
    if status == 404 {
        return Ok(false);
    }
    if (200..300).contains(&status) {
        let answer: Registration = serde_json::from_slice(&body).map_err(|_| NOT_UNDERSTOOD)?;
        if status == 200 {
            return Ok(answer.registered);
        }
    }
    Err("the relay refused the record")
}

#[cfg(test)]
#[path = "relay_client_tests.rs"]
mod tests;
