use radio_link::relay::{
    Limits, PER_IP_DEFAULT, PER_IP_MAX, Registry, RelayOptions, TOKEN_TTL_DEFAULT, TOKEN_TTL_MAX,
    TOKEN_TTL_MIN, Tls, relay_url, serve,
};
use std::{
    collections::BTreeMap,
    future::Future,
    io::{self, Write},
    net::SocketAddr,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

const USAGE: &str = "usage: radio-relay serve --http <addr> [--state <folder>] [--url <https url>] [--per-ip <n>] [--tls-cert <pem> --tls-key <pem> --https <addr> [--quic <addr>]]\n       radio-relay status [--state <folder>]\n       radio-relay admit [--state <folder>] [--ttl <seconds>] [--members <n>] [--rate <bytes per second>]";

enum Command {
    Status(PathBuf),
    Admit(PathBuf, u64, Limits),
    Serve(PathBuf, RelayOptions),
}

fn digits(value: std::ffi::OsString) -> Result<u64, ()> {
    let text = value.to_str().ok_or(())?;
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(());
    }
    text.parse().map_err(|_| ())
}

fn parse() -> Result<Command, ()> {
    let mut args = std::env::args_os().skip(1);
    let command = args.next().ok_or(())?;
    let mut flags = BTreeMap::new();
    while let Some(flag) = args.next() {
        let flag = flag.into_string().map_err(|_| ())?;
        if !matches!(
            flag.as_str(),
            "--state"
                | "--http"
                | "--tls-cert"
                | "--tls-key"
                | "--https"
                | "--quic"
                | "--ttl"
                | "--url"
                | "--members"
                | "--rate"
                | "--per-ip"
        ) {
            return Err(());
        }
        let value = args.next().ok_or(())?;
        if flags.insert(flag, value).is_some() {
            return Err(());
        }
    }
    let state = match flags.remove("--state") {
        Some(path) => PathBuf::from(path),
        None => PathBuf::from(std::env::var_os("HOME").ok_or(())?)
            .join(".local/state/radio-relay/networks"),
    };
    if !state.is_absolute() {
        return Err(());
    }
    if command == "status" && flags.is_empty() {
        return Ok(Command::Status(state));
    }
    if command == "admit" {
        let ttl = flags
            .remove("--ttl")
            .map(digits)
            .transpose()?
            .unwrap_or(TOKEN_TTL_DEFAULT);
        let members = flags
            .remove("--members")
            .map(digits)
            .transpose()?
            .unwrap_or(Limits::DEFAULT.members as u64);
        let rate = flags
            .remove("--rate")
            .map(digits)
            .transpose()?
            .unwrap_or(Limits::DEFAULT.rate as u64);
        let limits = Limits {
            members: members.try_into().map_err(|_| ())?,
            rate: rate.try_into().map_err(|_| ())?,
        };
        if !flags.is_empty() || !limits.valid() || !(TOKEN_TTL_MIN..=TOKEN_TTL_MAX).contains(&ttl) {
            return Err(());
        }
        return Ok(Command::Admit(state, ttl, limits));
    }
    if command != "serve" {
        return Err(());
    }
    let per_ip = flags
        .remove("--per-ip")
        .map(digits)
        .transpose()?
        .unwrap_or(PER_IP_DEFAULT as u64);
    if !(1..=PER_IP_MAX as u64).contains(&per_ip) {
        return Err(());
    }
    let per_ip = per_ip as usize;
    let url = flags
        .remove("--url")
        .map(|value| {
            let url = value.into_string().map_err(|_| ())?;
            if !relay_url(&url) {
                return Err(());
            }
            Ok(url)
        })
        .transpose()?;
    let mut address = |name| -> Result<SocketAddr, ()> {
        flags
            .remove(name)
            .ok_or(())?
            .to_str()
            .ok_or(())?
            .parse()
            .map_err(|_| ())
    };
    let http = address("--http")?;
    let tls = if flags.is_empty() {
        None
    } else {
        let cert = PathBuf::from(flags.remove("--tls-cert").ok_or(())?);
        let key = PathBuf::from(flags.remove("--tls-key").ok_or(())?);
        let https = flags
            .remove("--https")
            .ok_or(())?
            .to_str()
            .ok_or(())?
            .parse()
            .map_err(|_| ())?;
        let quic = flags
            .remove("--quic")
            .map(|value| value.to_str().ok_or(())?.parse().map_err(|_| ()))
            .transpose()?;
        Some(Tls {
            cert,
            key,
            https,
            quic,
        })
    };
    if !flags.is_empty() {
        return Err(());
    }
    Ok(Command::Serve(
        state,
        RelayOptions {
            per_ip,
            http,
            tls,
            url,
        },
    ))
}

async fn until_stopped<T>(
    stop: impl Future<Output = ()>,
    ended: impl Future<Output = T>,
) -> Result<(), String> {
    tokio::select! {
        _ = stop => Ok(()),
        _ = ended => Err("the relay stopped".into()),
    }
}

fn now() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(|_| "the clock is not usable".into())
}

async fn run(command: Command) -> Result<i32, String> {
    match command {
        Command::Admit(state, ttl, limits) => {
            let token = Registry::open(&state)?.mint_token(ttl, now()?, limits)?;
            writeln!(io::stdout().lock(), "{token}")
                .map_err(|_| "the token could not be written")?;
        }
        Command::Status(state) => {
            let registry = Registry::open_existing(&state)?;
            let mut stdout = io::stdout().lock();
            let mut write_failed = false;
            for (id, members, limits) in registry.networks() {
                write_failed |= writeln!(
                    stdout,
                    "{id} {members} of {} rate {}",
                    limits.members, limits.rate
                )
                .is_err();
            }
            let unreadable = registry.unreadable();
            for file in &unreadable {
                write_failed |= writeln!(stdout, "unreadable {file}").is_err();
            }
            let tokens = registry.live_tokens(now()?);
            write_failed |= match &tokens {
                Ok(count) => writeln!(stdout, "tokens {count}"),
                Err(_) => writeln!(stdout, "tokens unreadable"),
            }
            .is_err();
            write_failed |= stdout.flush().is_err();
            if write_failed {
                return Err("the status could not be written".into());
            }
            return Ok(if unreadable.is_empty() && tokens.is_ok() {
                0
            } else {
                3
            });
        }
        Command::Serve(state, options) => {
            let registry = Registry::open(&state)?;
            let count = registry.networks().len();
            for file in registry.unreadable() {
                eprintln!("radio-relay: unreadable {file}");
            }
            if options.tls.is_none() {
                eprintln!(
                    "radio-relay: serving without TLS; member keys cross the network in the clear (use this behind a TLS proxy or for tests)"
                );
            }
            let mut interrupt =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
                    .map_err(|_| "signals are not usable")?;
            let mut terminate =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                    .map_err(|_| "signals are not usable")?;
            let url = options.url.clone();
            let mut server = serve(options, registry).await?;
            let mut line = format!(
                "radio-relay: serving {count} networks on {}",
                server.http_addr().ok_or("the relay did not start")?
            );
            if let Some(https) = server.https_addr() {
                line.push_str(&format!(", https {https}"));
            }
            if let Some(quic) = server.quic_addr() {
                line.push_str(&format!(", quic {quic}"));
            }
            if let Some(url) = url {
                line.push_str(&format!(", url {url}"));
            }
            let _ = writeln!(io::stdout().lock(), "{line}");
            let stop = async {
                tokio::select! {
                    _ = interrupt.recv() => {},
                    _ = terminate.recv() => {},
                }
            };
            until_stopped(stop, server.join()).await?;
            server
                .shutdown()
                .await
                .map_err(|_| "the relay could not shut down")?;
        }
    }
    Ok(0)
}

#[tokio::main]
async fn main() {
    let command = match parse() {
        Ok(command) => command,
        Err(()) => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    match run(command).await {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("radio-relay: {error}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::until_stopped;
    use std::future::{pending, ready};

    #[tokio::test]
    async fn a_stop_signal_ends_the_wait_successfully() {
        assert_eq!(until_stopped(ready(()), pending::<()>()).await, Ok(()));
    }

    #[tokio::test]
    async fn a_server_ending_without_a_signal_is_an_error() {
        assert_eq!(
            until_stopped(pending(), ready(())).await,
            Err("the relay stopped".into())
        );
    }
}
