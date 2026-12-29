use radio::install::{
    self, InstallArgs, Installed, Installer, Paths, RoomsOutcome, SocketProbe, Timing, Uninstalled,
};
use radio::log::{Field, Log};
use std::{
    env,
    io::{self, Write},
    path::PathBuf,
    sync::{TryLockError, atomic::Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

// Stay below the installer’s roughly 4.5 s bootout wait even with a stalled client.
const STOP_WAIT: Duration = Duration::from_secs(2);

const USAGE: &str = "usage: radio serve [--name <name>]\n       radio install --app <name> --app-version <version> --handler <path> [--rooms <path>]\n       radio uninstall --app <name>\n       radio status\n       radio restart\n       radio hello\n       radio id\n       radio network list\n       radio network scope <network> <internal|external>\n       radio network work-together <network> on|off\n       radio outbox list [--network <network>]\n       radio outbox approve <id> [--body <text>] [--leak-check passed|flagged] [--as <kind>:<name>]\n       radio outbox decline <id>\n       radio about\n       radio log [--after <n>] [--limit <n>]\n       radio network init <name> [--scope internal|external]\n       radio network code create <network> [--name <name>] [--ttl <seconds>|<n>m|<n>h] [--uses <count>]\n       radio network code list <network>\n       radio network code revoke <network> <id>\n       radio network admitter add <network> <computer>\n       radio network admitter remove <network> <computer>\n       radio network moderator add <network> <computer>\n       radio network moderator remove <network> <computer>\n       radio network moderate remove <network> <computer>\n       radio network moderate hide <network> <room> <seq>\n       radio network moderate mute <network> <room> <computer>\n       radio network moderate undo hide <network> <room> <seq>\n       radio network moderate undo mute <network> <room> <computer>\n       radio network participant block <network> <computer>\n       radio network participant unblock <network> <computer>\n       radio network participant blocked <network>\n       radio network participant list <network> [--after <computer>] [--limit <n>]\n       radio network participant vouch <network> <computer> <name>\n       radio network participant unvouch <network> <computer>\n       radio network name <network> <name>\n       radio network rate <network> [<posts a minute> <posts a day>]\n       radio network relay add <network> <url> [--weight <n>] (reads the token on standard input)\n       radio network relay weight <network> <url> <n>\n       radio network relay remove <network> <url>\n       radio network relay list <network>\n       radio network relay known [<url>] [--unmark]\n       radio network computer list <network>\n       radio network computer accept <network> <computer>\n       radio network computer block <network> <computer>\n       radio network computer trust <network> <computer>\n       radio network join [--shared [--port <port>]] [--name <name>] (reads the code on standard input)\n       radio network computer remove <network> <computer>\n       radio network leave <network>\n       radio network forget <network>\n       radio network left list [--after <network>] [--limit <n>]\n       radio network left delete <network>\n       radio network link list <network>\n       radio network link request <network> <other>\n       radio network link accept <network> <computer> <entry>\n       radio network link decline <network> <computer> <entry>\n       radio network link unlink <network> <entry>\n       radio network link mark <network> <entry> <internal|external>\n       radio message <computer> --app <app> (reads the body on standard input)\n       radio keep [<computer>]... --app <app>\n       radio kept --app <app>\n       radio send <computer> <file> --app <app> [--name <name>]\n       radio delivery folder set <folder> --app <app> [--personal-only on|off]\n       radio delivery folder clear --app <app>\n       radio deliveries --app <app> [--after <id>] [--limit <n>]\n       radio resign --app <app> [--section <text> | --section-file <path|->] [--roles <role>,...]\n       radio computer records --app <app> [--after <id>] [--limit <n>]\n       radio link address add <address>\n       radio link address list\n       radio link address remove <address>\n       radio register --app <app> --app-version <version> [--member <kind>:<name>]...\n       radio room create <room> --title <title>\n       radio rooms [--after <room>] [--limit <n>]\n       radio post <room> --as <kind>:<name> (--body <text> | --body-file <path|->)\n       radio read <room> [--as <kind>:<name>] [--since <seq>] [--limit <n>]\n       radio quote <from> <room> --as human:<name> [--messages <seq>,<seq> | --result on|off] [--note <text>] [--assistants-may-read on|off]\n       radio line list <room>\n       radio line set <room> <key> <line> --as <kind>:<name> [--expires-at <seconds>]\n       radio line clear <room> <key> --as <kind>:<name>\n       radio deliberation convene <room> --title <title> --as <kind>:<name> --kind list|text [--n <n>] --seat <kind>:<name>... [--time-box 15m|1h|deadlock]\n       radio deliberation turn <room> --as <kind>:<name> (--body <text> | --body-file <path|->)\n       radio deliberation state <room>\n       radio deliberation time-box <room> --as <kind>:<name> --time-box 15m|1h|deadlock\n       radio deliberation step <room> --as <kind>:<name>\n       radio deliberation result <room>";

fn host_name(explicit: Option<&str>, detected: &str) -> Result<String, ()> {
    if let Some(name) = explicit {
        return if !name.is_empty()
            && name.len() <= 64
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            Ok(name.into())
        } else {
            Err(())
        };
    }
    let name: String = detected
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
        .take(64)
        .collect();
    Ok(if name.is_empty() {
        "local".into()
    } else {
        name
    })
}

fn detected_name() -> String {
    let mut buffer = [0u8; 256];
    // SAFETY: buffer is writable for the provided length; a trailing NUL is checked below.
    if unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) } != 0 {
        return String::new();
    }
    let end = buffer
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(buffer.len());
    String::from_utf8_lossy(&buffer[..end]).into_owned()
}

enum Cli {
    Serve(Option<String>),
    Install(InstallArgs),
    Uninstall(String),
    Status,
    Restart,
    Operation(Box<radio::cli::Command>),
}

fn parse(args: &[String]) -> Result<Cli, ()> {
    match args {
        [serve] if serve == "serve" => Ok(Cli::Serve(None)),
        [serve, flag, name] if serve == "serve" && flag == "--name" => {
            Ok(Cli::Serve(Some(name.clone())))
        }
        [status] if status == "status" => Ok(Cli::Status),
        [restart] if restart == "restart" => Ok(Cli::Restart),
        [uninstall, flag, app]
            if uninstall == "uninstall" && flag == "--app" && !app.starts_with("--") =>
        {
            Ok(Cli::Uninstall(app.clone()))
        }
        [install, flags @ ..] if install == "install" => {
            let (mut app, mut app_version, mut handler, mut rooms) = (None, None, None, None);
            let (pairs, remainder) = flags.as_chunks::<2>();
            for pair in pairs {
                let slot = match pair[0].as_str() {
                    "--app" => &mut app,
                    "--app-version" => &mut app_version,
                    "--handler" => &mut handler,
                    "--rooms" => &mut rooms,
                    _ => return Err(()),
                };
                if slot.is_some() || pair[1].starts_with("--") {
                    return Err(());
                }
                *slot = Some(pair[1].clone());
            }
            if !remainder.is_empty() {
                return Err(());
            }
            Ok(Cli::Install(InstallArgs {
                app: app.ok_or(())?,
                app_version: app_version.ok_or(())?,
                handler: handler.ok_or(())?.into(),
                rooms: rooms.map(PathBuf::from),
            }))
        }
        _ => radio::cli::parse(args).map(|command| Cli::Operation(Box::new(command))),
    }
}

fn print_install(outcome: install::InstallOutcome, app: &str) -> Result<(), (i32, String)> {
    if outcome.record_unreadable {
        println!("the install record could not be read, so radio was installed again");
    }
    if outcome.binary_changed {
        println!("the installed radio binary was missing or changed, so radio was installed again");
    }
    match outcome.installed {
        Installed::Fresh { version } => println!("radio {version} installed for {app}"),
        Installed::Upgraded { from, to } => {
            println!("radio upgraded from {from} to {to} for {app}");
        }
        Installed::Kept { installed } => {
            println!("radio {installed} is already installed; {app} is now a client");
        }
    }
    if outcome.off {
        println!("radio is turned off on this computer, so it was not started or upgraded");
    }
    match outcome.rooms {
        Some(RoomsOutcome::Imported(report)) => println!(
            "rooms imported: {} added, {} merged, {} messages, {} status lines, {} skipped",
            report.rooms_added,
            report.rooms_merged,
            report.messages,
            report.statuses,
            report.skipped
        ),
        Some(RoomsOutcome::AlreadyImported) => println!("rooms: that store was imported before"),
        Some(RoomsOutcome::Failed(phrase)) => {
            return Err((
                4,
                format!("radio: installed, but the rooms were not imported: {phrase}"),
            ));
        }
        None => {}
    }
    Ok(())
}

fn home() -> Result<PathBuf, (i32, String)> {
    env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| (1, "radio: HOME is not set".into()))
}

/// Changes one of the person's marks in Radio's own stores, or deletes what is left of a network from
/// them, while Radio is stopped, once they say yes here. A computer that cannot show Radio's alert,
/// and a shared one, have only this way.
fn change_mark_while_stopped(
    home: &std::path::Path,
    request: radio_client::Request,
) -> Result<(radio_client::Response, String), String> {
    let response = radio::server::Stopped {
        socket: radio_client::socket_path(home),
        rooms_db: home.join(".local/state/radio/rooms.db"),
        link_dir: home.join(".config/radio"),
        fleet_db: Paths::new(home)?.fleet,
    }
    .change_mark(request, |question| {
        radio::cli::confirm_here(question, &mut io::stderr().lock(), io::stdin().lock())
    })?;
    let line = serde_json::to_string(&response).map_err(|_| radio_client::NO_ANSWER)?;
    Ok((response, line))
}

fn stop_signals() -> Result<libc::sigset_t, &'static str> {
    let mut signals = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: sigemptyset initializes the writable signal set before any use.
    if unsafe { libc::sigemptyset(signals.as_mut_ptr()) } != 0 {
        return Err("stop signals could not be set up");
    }
    // SAFETY: sigemptyset succeeded, so the signal set is initialized.
    let mut signals = unsafe { signals.assume_init() };
    // SAFETY: signals is initialized and writable; both signal numbers are valid.
    if unsafe {
        libc::sigaddset(&mut signals, libc::SIGTERM) != 0
            || libc::sigaddset(&mut signals, libc::SIGINT) != 0
            || libc::pthread_sigmask(libc::SIG_BLOCK, &signals, std::ptr::null_mut()) != 0
    } {
        return Err("stop signals could not be set up");
    }
    Ok(signals)
}

fn run(args: &[String]) -> Result<(), (i32, String)> {
    let command = parse(args).map_err(|()| (2, USAGE.into()))?;
    if let Cli::Operation(operation) = command {
        let request = operation.resolve(io::stdin().lock())?;
        let home = home()?;
        let (response, line) =
            match radio_client::request_line(&radio_client::socket_path(&home), &request) {
                Err(phrase)
                    if phrase == radio_client::NOT_RUNNING
                        && radio::server::changes_mark(&request) =>
                {
                    change_mark_while_stopped(&home, request)
                }
                answered => answered,
            }
            .map_err(|phrase| (1, format!("radio: {phrase}")))?;
        if radio::cli::write_answer(
            &mut io::stdout().lock(),
            &mut io::stderr().lock(),
            &response,
            &line,
        )
        .is_err()
        {
            std::process::exit(1);
        }
        std::process::exit(if response.ok {
            0
        } else if response.refused == Some(true) {
            3
        } else {
            1
        });
    }
    let host = if let Cli::Serve(explicit) = &command {
        Some(host_name(explicit.as_deref(), &detected_name()).map_err(|()| (2, USAGE.into()))?)
    } else {
        None
    };
    let home = home()?;
    if let Some(host) = host {
        let paths = Paths::new(&home).unwrap_or_else(|error| {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |time| time.as_secs());
            let _ = io::stderr().write_all(
                radio::log::line(now, "serve", "stopped", &[("error", Field::Text(&error))])
                    .as_bytes(),
            );
            std::process::exit(1);
        });
        let log = Log::stderr(&paths.log);
        let protocol = format!(
            "{}.{}",
            radio_client::PROTOCOL_MAJOR,
            radio_client::PROTOCOL_MINOR
        );
        log.event(
            "serve",
            "start",
            &[
                ("version", Field::Text(env!("CARGO_PKG_VERSION"))),
                ("protocol", Field::Text(&protocol)),
                ("name", Field::Text(&host)),
            ],
        );
        let signals = stop_signals().unwrap_or_else(|error| {
            log.event("serve", "stopped", &[("error", Field::Text(error))]);
            std::process::exit(1);
        });
        let socket = radio_client::socket_path(&home);
        let db = home.join(".local/state/radio/rooms.db");
        let server = radio::server::Server::bind(&socket, &db, host).unwrap_or_else(|error| {
            log.event("serve", "stopped", &[("error", Field::Text(&error))]);
            std::process::exit(1);
        });
        log.event("serve", "bound", &[("socket", Field::Text("radio.sock"))]);
        let busy = server.busy();
        let stopping = server.stopping();
        let stop_log = log.clone();
        let db = db.clone();
        std::thread::spawn(move || {
            loop {
                let mut signal = 0;
                // SAFETY: signals is initialized; signal points to writable storage.
                if unsafe { libc::sigwait(&signals, &mut signal) } == 0 {
                    stopping.store(true, Ordering::SeqCst);
                    let deadline = Instant::now() + STOP_WAIT;
                    let guard = loop {
                        match busy.try_lock() {
                            Ok(guard) => break Some(guard),
                            Err(TryLockError::Poisoned(poison)) => break Some(poison.into_inner()),
                            Err(TryLockError::WouldBlock) => {}
                        }
                        if Instant::now() >= deadline {
                            break None;
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    };
                    if guard.is_some() {
                        // The log is already durable; merging it only tidies it.
                        let _ = radio_rooms::checkpoint_store(
                            &db,
                            deadline.saturating_duration_since(Instant::now()),
                        );
                    }
                    stop_log.event(
                        "serve",
                        "stop",
                        &[(
                            "signal",
                            Field::Text(if signal == libc::SIGTERM {
                                "TERM"
                            } else {
                                "INT"
                            }),
                        )],
                    );
                    std::process::exit(0);
                }
            }
        });
        let audit = Log::open(&socket.with_file_name("audit.log")).unwrap_or_else(|_| {
            log.event(
                "serve",
                "stopped",
                &[("error", Field::Text("audit.log could not be opened"))],
            );
            std::process::exit(1);
        });
        let handlers = std::sync::Arc::new(radio::handler::Handler::new(
            Some(paths.clients.clone()),
            home.clone(),
            audit,
            radio_link::admit::Limits::default().handler,
        ));
        server
            .with_handlers(handlers)
            .with_link_dir(home.join(".config/radio"))
            .with_fleet_db(paths.fleet)
            .with_clients_dir(paths.clients)
            .with_state_files(paths.log, paths.record)
            .with_log(log)
            .start_link_now()
            .serve();
        // The signal thread ends the process after logging the stop.
        loop {
            std::thread::park();
        }
    }
    let failed = |message| (1, format!("radio: {message}"));
    let paths = Paths::new(&home).map_err(failed)?;
    if matches!(command, Cli::Status) {
        let status = install::status(&paths, &SocketProbe);
        print!("{}", install::render(&status));
        std::process::exit(if status.ok { 0 } else { 1 });
    }
    // SAFETY: geteuid has no arguments or memory preconditions.
    let uid = unsafe { libc::geteuid() };
    let stand_in = env::var_os(match install::HOST {
        install::Platform::Launchd => "RADIO_LAUNCHCTL",
        install::Platform::Systemd => "RADIO_SYSTEMCTL",
    });
    let manager = resolve_manager(stand_in.as_deref(), &home, install::account_home(), uid)
        .map_err(failed)?;
    let source = env::current_exe()
        .and_then(|path| path.canonicalize())
        .map_err(|_| failed("this binary's path could not be read".into()))?;
    let installer = Installer {
        paths,
        manager: manager.as_ref(),
        probe: &SocketProbe,
        timing: Timing::REAL,
        version: env!("CARGO_PKG_VERSION").into(),
        source,
        uid,
    };
    let failure = |error: install::Failure| (error.code, format!("radio: {}", error.message));
    match command {
        Cli::Restart => {
            let version = installer.restart_service().map_err(failure)?;
            println!("Radio restarted (version {version})");
            Ok(())
        }
        Cli::Install(args) => {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| failed("the current time could not be read".into()))?
                .as_secs();
            print_install(installer.install(&args, now).map_err(failure)?, &args.app)
        }
        Cli::Uninstall(app) => {
            match installer.uninstall(&app).map_err(failure)? {
                Uninstalled::NotAClient => println!("{app} was not a client"),
                Uninstalled::Removed { last: false } => {
                    println!("{app} removed; radio stays for the other clients");
                }
                Uninstalled::Removed { last: true } => println!(
                    "{app} removed; it was the last client, so radio was removed (rooms and other data are kept in ~/.local/state/radio)"
                ),
            }
            Ok(())
        }
        Cli::Serve(_) | Cli::Status | Cli::Operation(_) => unreachable!(),
    }
}

fn main() {
    let args = env::args_os()
        .skip(1)
        .map(|arg| arg.into_string().map_err(|_| (2, USAGE.into())))
        .collect::<Result<Vec<_>, _>>();
    if let Err((code, message)) = args.and_then(|args| run(&args)) {
        let _ = writeln!(io::stderr(), "{message}");
        std::process::exit(code);
    }
}

fn resolve_manager(
    stand_in: Option<&std::ffi::OsStr>,
    home: &std::path::Path,
    account_home: Option<PathBuf>,
    uid: u32,
) -> Result<Box<dyn awna_launch::Manager>, String> {
    let foreign_home = match install::HOST {
        install::Platform::Launchd => install::OTHER_HOME,
        install::Platform::Systemd => {
            "HOME is not this account's own, so no real user unit is started from it; set RADIO_SYSTEMCTL to a stand-in"
        }
    };
    let account_home = account_home.unwrap_or_default();
    let resolve_failed = |error| match error {
        awna_launch::ResolveError::ForeignHome => foreign_home.into(),
        error => error.to_string(),
    };
    let manager: Box<dyn awna_launch::Manager> = match install::HOST {
        install::Platform::Launchd => Box::new(
            awna_launch::Launchctl::resolve(stand_in, home, &account_home, uid)
                .map_err(resolve_failed)?,
        ),
        install::Platform::Systemd => Box::new(
            awna_launch::Systemctl::resolve(stand_in, home, &account_home, uid)
                .map_err(resolve_failed)?,
        ),
    };
    Ok(manager)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_stand_in_resolves_without_an_account_home() {
        assert!(
            resolve_manager(
                Some(std::ffi::OsStr::new("/stand-in-manager")),
                std::path::Path::new("/test-home"),
                None,
                123,
            )
            .is_ok()
        );
    }

    #[test]
    fn no_account_home_without_a_stand_in_keeps_the_foreign_home_answer() {
        let error = resolve_manager(None, std::path::Path::new("/test-home"), None, 123)
            .err()
            .expect("a real manager must refuse an unknown account home");
        let expected = match install::HOST {
            install::Platform::Launchd => install::OTHER_HOME,
            install::Platform::Systemd => {
                "HOME is not this account's own, so no real user unit is started from it; set RADIO_SYSTEMCTL to a stand-in"
            }
        };
        assert_eq!(error, expected);
    }

    #[test]
    fn help_lists_scoped_network_words_and_keeps_unrenamed_words() {
        for line in [
            "radio network list",
            "radio network scope <network> <internal|external>",
            "radio network init <name> [--scope internal|external]",
            "radio network code create <network> [--name <name>] [--ttl <seconds>|<n>m|<n>h] [--uses <count>]",
            "radio network code list <network>",
            "radio network code revoke <network> <id>",
            "radio network admitter add <network> <computer>",
            "radio network admitter remove <network> <computer>",
            "radio network moderator add <network> <computer>",
            "radio network moderator remove <network> <computer>",
            "radio network moderate remove <network> <computer>",
            "radio network moderate hide <network> <room> <seq>",
            "radio network moderate mute <network> <room> <computer>",
            "radio network moderate undo hide <network> <room> <seq>",
            "radio network moderate undo mute <network> <room> <computer>",
            "radio network participant block <network> <computer>",
            "radio network participant unblock <network> <computer>",
            "radio network participant blocked <network>",
            "radio network participant list <network> [--after <computer>] [--limit <n>]",
            "radio network participant vouch <network> <computer> <name>",
            "radio network participant unvouch <network> <computer>",
            "radio network name <network> <name>",
            "radio network rate <network> [<posts a minute> <posts a day>]",
            "radio network relay add <network> <url> [--weight <n>]",
            "radio network relay weight <network> <url> <n>",
            "radio network relay remove <network> <url>",
            "radio network relay list <network>",
            "radio network relay known [<url>] [--unmark]",
            "radio network join",
            "radio network leave <network>",
            "radio network forget <network>",
            "radio network left list [--after <network>] [--limit <n>]",
            "radio network left delete <network>",
            "radio network link list <network>",
            "radio network link request <network> <other>",
            "radio network link accept <network> <computer> <entry>",
            "radio network link decline <network> <computer> <entry>",
            "radio network link unlink <network> <entry>",
            "radio network link mark <network> <entry> <internal|external>",
            "radio network computer list <network>",
            "radio network computer accept <network> <computer>",
            "radio network computer block <network> <computer>",
            "radio network computer trust <network> <computer>",
            "radio network computer remove <network> <computer>",
            "radio computer records",
            "radio resign",
            "radio link address",
        ] {
            assert!(USAGE.contains(line), "missing {line}");
        }
        for line in [
            "radio fleet init",
            "radio code create",
            "radio code list",
            "radio code revoke",
            "radio computer list",
            "radio computer accept",
            "radio computer block",
            "radio computer trust",
            "radio computer remove",
            "radio join",
            "radio leave",
        ] {
            assert!(!USAGE.contains(line), "old help line {line}");
        }
    }

    #[test]
    fn name_rules() {
        assert_eq!(
            host_name(None, "Garden-Shed.local").ok().as_deref(),
            Some("garden-shed")
        );
        assert_eq!(host_name(None, "..").ok().as_deref(), Some("local"));
        assert_eq!(host_name(None, "_A!7-é.local").ok().as_deref(), Some("a7-"));
        assert_eq!(host_name(None, &"A".repeat(80)).unwrap(), "a".repeat(64));
        for valid in ["Garden-Shed", "a._-0", &"a".repeat(64)] {
            assert_eq!(host_name(Some(valid), "ignored").unwrap(), valid);
        }
        for invalid in ["", ".bad/path", "a b", "é", &"a".repeat(65)] {
            assert!(host_name(Some(invalid), "ignored").is_err());
        }
    }
}
