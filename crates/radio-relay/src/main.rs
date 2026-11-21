use radio_link::relay::{Registry, RelayOptions, serve};
use std::{collections::BTreeMap, net::SocketAddr, path::PathBuf};

const USAGE: &str = "usage: radio-relay serve --http <addr> [--state <folder>] [--tls-cert <pem> --tls-key <pem> --https <addr> --quic <addr>]\n       radio-relay status [--state <folder>]";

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
            .ok_or(())?
            .to_str()
            .ok_or(())?
            .parse()
            .map_err(|_| ())?;
        Some((cert, key, https, quic))
    };
    if !flags.is_empty() {
        return Err(());
    }
    Ok(Command::Serve(state, RelayOptions { http, tls }))
}

async fn run(command: Command) -> Result<(), String> {
    match command {
        Command::Status(state) => {
            let registry = Registry::open(&state)?;
            for (id, members) in registry.networks() {
                println!("{id} {members}");
            }
            for file in registry.unreadable() {
                println!("unreadable {file}");
            }
        }
        Command::Serve(state, options) => {
            let registry = Registry::open(&state)?;
            let count = registry.networks().len();
            let mut interrupt =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
                    .map_err(|_| "signals are not usable")?;
            let mut terminate =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                    .map_err(|_| "signals are not usable")?;
            let server = serve(options, registry).await?;
            let mut line = format!(
                "radio-relay: serving {count} networks on {}",
                server.http_addr().ok_or("the relay did not start")?
            );
            if let (Some(https), Some(quic)) = (server.https_addr(), server.quic_addr()) {
                line.push_str(&format!(", https {https}, quic {quic}"));
            }
            println!("{line}");
            tokio::select! { _ = interrupt.recv() => {}, _ = terminate.recv() => {} }
            server
                .shutdown()
                .await
                .map_err(|_| "the relay could not shut down")?;
        }
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let command = match parse() {
        Ok(command) => command,
        Err(()) => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    if let Err(error) = run(command).await {
        eprintln!("radio-relay: {error}");
        std::process::exit(1);
    }
}
