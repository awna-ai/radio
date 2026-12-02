use crate::{fleet::FleetRecord, membership::SignedRecord};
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

async fn send_http(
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
    history: &[SignedRecord],
    proof: &str,
) -> Result<Vec<u8>, &'static str> {
    if history.len() > RELAY_HISTORY_MAX {
        return Err(HISTORY_TOO_LARGE);
    }
    #[derive(serde::Serialize)]
    struct Registration<'a> {
        proof: &'a str,
        token: &'a str,
        record: &'a FleetRecord,
        history: &'a [SignedRecord],
    }
    let body = serde_json::to_vec(&Registration {
        proof,
        token,
        record,
        history,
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
    history: &[SignedRecord],
    proof: &str,
) -> Result<(), &'static str> {
    serialized_registration(token, record, history, proof).map(drop)
}

pub fn register(
    transport: &dyn RelayTransport,
    url: &str,
    token: &str,
    record: &FleetRecord,
    history: &[SignedRecord],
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

pub fn update(
    transport: &dyn RelayTransport,
    url: &str,
    record: &FleetRecord,
) -> Result<bool, &'static str> {
    #[derive(serde::Deserialize)]
    struct Registration {
        registered: bool,
    }
    let body = serde_json::to_vec(record).map_err(|_| "the relay refused the record")?;
    let endpoint = format!(
        "{}/radio/v1/networks/{}",
        url.strip_suffix('/').unwrap_or(url),
        record.body.id
    );
    let (status, body) = transport.send(RelayMethod::Put, &endpoint, body)?;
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
