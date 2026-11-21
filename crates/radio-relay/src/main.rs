use radio_link::relay::{Registry, RelayOptions, Tls, serve};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    net::SocketAddr,
    path::PathBuf,
};

const USAGE: &str = "usage: radio-relay serve --http <addr> [--state <folder>] [--tls-cert <pem> --tls-key <pem> --https <addr> [--quic <addr>]]\n       radio-relay status [--state <folder>]";

enum Command {
    Status(PathBuf),
    Serve(PathBuf, RelayOptions),
}

fn parse() -> Result<Command, ()> {
    let mut args = std::env::args_os().skip(1);
    let command = args.next().ok_or(())?;
    let mut flags = BTreeMap::new();
    while let Some(flag) = args.next() {
        let flag = flag.into_string().map_err(|_| ())?;
        if !matches!(
            flag.as_str(),
            "--state" | "--http" | "--tls-cert" | "--tls-key" | "--https" | "--quic"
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
    if command != "serve" {
        return Err(());
    }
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
    Ok(Command::Serve(state, RelayOptions { http, tls }))
}

async fn run(command: Command) -> Result<i32, String> {
    match command {
        Command::Status(state) => {
            let registry = Registry::open_existing(&state)?;
            let mut stdout = io::stdout().lock();
            for (id, members) in registry.networks() {
                let _ = writeln!(stdout, "{id} {members}");
            }
            let unreadable = registry.unreadable();
            for file in &unreadable {
                let _ = writeln!(stdout, "unreadable {file}");
            }
            return Ok(if unreadable.is_empty() { 0 } else { 3 });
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
            let _ = writeln!(io::stdout().lock(), "{line}");
            tokio::select! {
                _ = interrupt.recv() => {},
                _ = terminate.recv() => {},
                _ = server.join() => return Err("the relay stopped".into()),
            }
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
