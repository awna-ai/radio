use crate::{PROTOCOL_MAJOR, RESPONSE_MAX_BYTES, Request, Response};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    path::Path,
    time::Duration,
};

/// The phrase for an unanswered or unreadable response.
pub const NO_ANSWER: &str = "Radio did not answer";
/// The phrase for a missing or stopped daemon.
pub const NOT_RUNNING: &str = "Radio is not running";
const TIMEOUT: Duration = Duration::from_secs(5);

/// Sends one versioned request and reads its answer; transport failures return fixed error phrases.
pub fn request(socket: &Path, request: &Request) -> Result<Response, String> {
    request_line(socket, request).map(|(response, _)| response)
}

/// Sends one request and returns its parsed answer and original line without the newline.
pub fn request_line(socket: &Path, request: &Request) -> Result<(Response, String), String> {
    let mut value = serde_json::to_value(request).map_err(|_| NO_ANSWER)?;
    value
        .as_object_mut()
        .ok_or(NO_ANSWER)?
        .insert("v".into(), PROTOCOL_MAJOR.into());
    let stream = UnixStream::connect(socket).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => {
            NOT_RUNNING.to_owned()
        }
        _ => NO_ANSWER.to_owned(),
    })?;
    exchange(stream, &value, answer_wait(request))
}

/// Parses a host's JSON request for one op into a typed [`Request`] and sends it.
///
/// The op must be one of [`crate::OPS`], the request a JSON object, and any `op` key in it must equal `op`.
/// A field the op does not take is refused, as [`Request`] refuses it, and only the re-serialized typed
/// request is sent, never the caller's JSON. This is not an allowlist: a host that forwards requests for
/// another program decides which ops it forwards before calling this.
pub fn call_json(socket: &Path, op: &str, request: serde_json::Value) -> Result<Response, String> {
    self::request(socket, &typed_request(op, request)?)
}

fn typed_request(op: &str, request: serde_json::Value) -> Result<Request, String> {
    if !crate::OPS.contains(&op) {
        return Err("unknown op".into());
    }
    let serde_json::Value::Object(mut fields) = request else {
        return Err("the request must be an object".into());
    };
    if fields
        .get("op")
        .is_some_and(|named| named.as_str() != Some(op))
    {
        return Err("the request names another op".into());
    }
    fields.insert("op".into(), op.into());
    serde_json::from_value(serde_json::Value::Object(fields))
        .map_err(|_| format!("not a request for {op}"))
}

fn answer_wait(request: &Request) -> Duration {
    match request {
        // The daemon answers a send within 135 s.
        Request::Send { .. } => Duration::from_secs(150),
        Request::Message { .. } | Request::NetworkRelayAdd { .. } => Duration::from_secs(60),
        Request::Join { .. }
        | Request::ComputerRemove { .. }
        | Request::Leave {}
        | Request::NetworkJoin { .. }
        | Request::NetworkComputerRemove { .. }
        | Request::NetworkScopeSet { .. }
        | Request::NetworkWorkTogetherSet { .. }
        | Request::NetworkComputerAccept { .. }
        | Request::NetworkLeave { .. }
        // Up to three requests to the relay, 30 s each.
        | Request::NetworkRelayRemove { .. } => Duration::from_secs(120),
        _ => TIMEOUT,
    }
}

fn exchange(
    mut stream: UnixStream,
    value: &serde_json::Value,
    wait: Duration,
) -> Result<(Response, String), String> {
    timeout_set(stream.set_read_timeout(Some(wait)))?;
    timeout_set(stream.set_write_timeout(Some(TIMEOUT)))?;
    // A refused caller may receive an answer before the peer reads anything.
    let sent = write_line(&mut stream, value).and_then(|()| stream.shutdown(Shutdown::Write));
    if sent.is_err_and(|error| {
        !matches!(
            error.kind(),
            std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::NotConnected
        )
    }) {
        return Err(NO_ANSWER.into());
    }
    let mut line = Vec::new();
    BufReader::new((&stream).take((RESPONSE_MAX_BYTES + 1) as u64))
        .read_until(b'\n', &mut line)
        .map_err(|_| NO_ANSWER)?;
    if line.len() > RESPONSE_MAX_BYTES || !line.ends_with(b"\n") {
        return Err(NO_ANSWER.into());
    }
    line.pop();
    let line = String::from_utf8(line).map_err(|_| NO_ANSWER)?;
    let response = serde_json::from_str(&line).map_err(|_| NO_ANSWER)?;
    Ok((response, line))
}

// macOS refuses socket options once both directions are shut (EINVAL): Radio has answered and closed, so
// the answer is already buffered and a read cannot block.
fn timeout_set(result: std::io::Result<()>) -> Result<(), &'static str> {
    match result {
        Err(error) if error.kind() != std::io::ErrorKind::InvalidInput => Err(NO_ANSWER),
        _ => Ok(()),
    }
}

fn write_line(stream: &mut UnixStream, value: &serde_json::Value) -> std::io::Result<()> {
    serde_json::to_writer(&mut *stream, value)?;
    stream.write_all(b"\n")
}

#[cfg(test)]
#[path = "transport_tests.rs"]
mod tests;
